//! Reads a command line into the steps a shell takes to run it.

use std::mem;
use std::ops::Range;

use brush_parser::ast::{
    self, AndOr, AndOrList, Command, CommandPrefixOrSuffixItem as Item, CompoundCommand,
    CompoundList, CompoundListItem, ExtendedTestExpr, IoFileRedirectKind, IoFileRedirectTarget,
    IoRedirect, Pipeline, PipelineOperator, SeparatorOperator, SimpleCommand, SourceLocation,
};
use brush_parser::{
    ParserOptions, SourceSpan, Token, parse_tokens, uncached_tokenize_str, unquote_str,
};
use tracing::{Dispatch, dispatcher};

use super::programs::Input;

/// The longest line to read. The tokenizer takes time quadratic in what follows a heredoc's tag.
const MAX_LINE_BYTES: usize = 48 * 1024;

/// The most tokens a line is parsed with. The parser recurses once per `&&` inside `[[ ]]`, so a
/// longer line could overflow the stack.
const MAX_TOKENS: usize = 4096;

/// The most work to parse a line with: its bytes, doubled for each word that opens a construct.
/// The parser recurses into each, and may read all that follows a `(` or a `case`'s arm twice,
/// some words character by character.
const MAX_WORK: usize = 1 << 22;

/// One step of running a line.
#[derive(Debug)]
pub(super) enum Step {
    Run(Segment),
    /// Steps that change folder only for themselves.
    Scope(Vec<Step>),
    /// The shell may now be in another folder.
    Lost,
}

/// One command, or the redirects of a compound one. It has no words when it runs no program or is
/// left unread.
#[derive(Debug)]
pub(super) struct Segment {
    /// As the agent wrote it.
    command: String,
    /// The body and the closing tag of each heredoc it opens, each heredoc after a newline.
    heredocs: String,
    /// The words that set variables for the program.
    pub assignments: Vec<Word>,
    /// The program, then its arguments.
    words: Vec<Word>,
    pub write_targets: Vec<Word>,
    /// The files its input is redirected from.
    pub read_sources: Vec<Word>,
    pub reach: Reach,
}

/// What is known of a command from where it stands in the line.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reach {
    pub certainty: Certainty,
    pub input: Input,
}

/// How sure it is that a command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Certainty {
    /// It may never run.
    Maybe,
    /// It runs unless a command before it fails, an `exit 1` included.
    Runs,
    /// The line exiting 0 also proves it succeeded.
    Proven,
}

impl Reach {
    /// At most `certainty`.
    fn capped(self, certainty: Certainty) -> Self {
        Self {
            certainty: self.certainty.min(certainty),
            ..self
        }
    }
}

#[derive(Debug)]
pub(super) struct Word {
    pub text: String,
    pub form: Form,
}

/// Whether a word's text is what the program receives.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    #[default]
    Literal,
    /// Its first unquoted glob character is at this byte of the text.
    Glob(usize),
    /// The shell puts something else in its place, such as a variable's value.
    Unknown,
}

/// The steps of running `line`, none when it is blank. A line that can't be parsed, or that runs
/// nothing, such as a comment, is one unread segment.
pub(super) fn read(line: &str) -> Vec<Step> {
    if line.trim().is_empty() {
        return Vec::new();
    }

    // The parser logs the text it reads, which can hold a file's content.
    dispatcher::with_default(&Dispatch::none(), || {
        let Some(program) = parse(line) else {
            return vec![Step::Run(Segment::unread(line.trim())), Step::Lost];
        };

        let mut reader = Reader {
            line,
            steps: Vec::new(),
            functions: Vec::new(),
            may_have_left: false,
        };
        let reach = Reach {
            certainty: Certainty::Proven,
            input: Input::Inherited,
        };
        reader.list(
            program.complete_commands.iter().flat_map(|list| &list.0),
            reach,
        );

        // Callers take a call with no sub-command for one that ran no shell.
        if reader.steps.is_empty() {
            reader.steps.push(Step::Run(Segment::unread(line.trim())));
        }

        reader.steps
    })
}

/// Whether `steps` may leave the shell in another folder.
pub(super) fn may_change_folder(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::Run(segment) => segment.may_change_folder(),
        Step::Scope(_) => false,
        Step::Lost => true,
    })
}

fn parse(line: &str) -> Option<ast::Program> {
    let tokens = tokens(line)?;

    is_safe_to_parse(line, &tokens)
        .then(|| parse_tokens(&tokens, &ParserOptions::default()).ok())
        .flatten()
}

/// `line` split as a shell splits it, quotes kept; `None` when it is too long or leaves a quote or
/// a heredoc open.
pub(super) fn tokens(line: &str) -> Option<Vec<Token>> {
    if line.len() > MAX_LINE_BYTES {
        return None;
    }

    // The cached tokenizer would keep whole lines, and any file content in them, in memory.
    uncached_tokenize_str(line, &ParserOptions::default().tokenizer_options()).ok()
}

/// Whether `token` opens a heredoc, whose tag and body are the two tokens after it.
pub(super) fn opens_heredoc(token: &Token) -> bool {
    matches!(token, Token::Operator(text, _) if text == "<<" || text == "<<-")
}

/// Whether `line`, made of `tokens`, is short enough, and opens and nests few enough constructs, to
/// parse. No word counts as closing one: `}` or `done` may be an argument, and a `)` may end a
/// `case` pattern.
fn is_safe_to_parse(line: &str, tokens: &[Token]) -> bool {
    let doublings: u32 = tokens
        .iter()
        .map(|token| match token.to_str() {
            // The parser reads an arm with no `;;` twice.
            "case" => 2,
            "(" | "{" | "!" | "if" | "for" | "select" | "while" | "until" | "coproc" => 1,
            _ => 0,
        })
        .sum();

    tokens.len() <= MAX_TOKENS
        && line.len() <= MAX_WORK.checked_shr(doublings).unwrap_or(0)
        && !tokens.iter().enumerate().any(|(at, token)| {
            let is_heredoc_body = at >= 2 && opens_heredoc(&tokens[at - 2]);
            !is_heredoc_body && nests_in_element(token.to_str())
        })
}

/// Whether `word` starts with an array element, such as `a[1]`, whose index could nest something.
/// The parser recurses into it, and takes time exponential in how deep it nests.
fn nests_in_element(word: &str) -> bool {
    word.split_once('[').is_some_and(|(name, rest)| {
        let index = rest.split(']').next().unwrap_or_default();
        !name.is_empty()
            && name.bytes().all(is_name_byte)
            // A quoted or escaped `]` may not end the index, so what follows it counts too.
            && index.contains(['\\', '\'', '"', '`', '(', '[', '{'])
            && rest.contains(['`', '(', '[', '{'])
    })
}

fn is_name_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

#[derive(Debug)]
struct Reader<'a> {
    line: &'a str,
    steps: Vec<Step>,
    /// The names of the functions the line has defined so far.
    functions: Vec<String>,
    /// Whether the shell may have left the line with a status of 0.
    may_have_left: bool,
}

impl Reader<'_> {
    fn list<'b>(&mut self, items: impl IntoIterator<Item = &'b CompoundListItem>, reach: Reach) {
        let mut items = items.into_iter().peekable();
        while let Some(CompoundListItem(and_or, separator)) = items.next() {
            let is_last = items.peek().is_none();
            match separator {
                SeparatorOperator::Sequence if is_last => self.and_or(and_or, reach),
                SeparatorOperator::Sequence => {
                    self.and_or(and_or, reach.capped(Certainty::Runs));
                }
                SeparatorOperator::Async => {
                    self.subshell(|reader| reader.and_or(and_or, reach.capped(Certainty::Runs)));
                }
            }
        }
    }

    fn and_or(&mut self, list: &AndOrList, reach: Reach) {
        // Either side of an `||` can give the status, so only what follows the last one is proven.
        let last_fallback = list
            .additional
            .iter()
            .rposition(|next| matches!(next, AndOr::Or(_)))
            .map(|at| at + 1);
        for (i, (operator, pipeline)) in list.iter().enumerate() {
            let reach = match operator {
                PipelineOperator::And if last_fallback.is_none_or(|at| i > at) => reach,
                PipelineOperator::And => reach.capped(Certainty::Runs),
                PipelineOperator::Or => reach.capped(Certainty::Maybe),
            };
            let start = self.steps.len();
            self.pipeline(pipeline, reach);
            let is_fallback = matches!(operator, PipelineOperator::Or);
            if is_fallback && may_change_folder(&self.steps[start..]) {
                self.steps.push(Step::Lost);
            }
        }
    }

    /// Without `pipefail`, a pipeline's status is its last command's.
    fn pipeline(&mut self, pipeline: &Pipeline, reach: Reach) {
        let runs = reach.capped(Certainty::Runs);
        let reach = if pipeline.bang { runs } else { reach };
        if let [command] = pipeline.seq.as_slice() {
            self.command(command, reach);
            return;
        }

        let last = pipeline.seq.len().saturating_sub(1);
        for (i, command) in pipeline.seq.iter().enumerate() {
            let input = if i == 0 { reach.input } else { Input::Piped };
            let reach = Reach {
                input,
                ..if i == last { reach } else { runs }
            };
            // zsh runs the last command in the shell itself, and bash in a subshell.
            if self.subshell(|reader| reader.command(command, reach)) {
                self.steps.push(Step::Lost);
            }
        }
    }

    fn command(&mut self, command: &Command, reach: Reach) {
        match command {
            Command::Simple(command) => self.simple(command, reach),
            Command::Compound(command, None) => self.compound(command, reach),
            Command::Compound(command, Some(redirects)) => {
                let mut redirected = Segment::new(reach);
                for redirect in &redirects.0 {
                    redirected.redirect(redirect);
                }
                let spans = redirects.0.iter().filter_map(|it| self.redirect_span(it));
                redirected.command = written(self.line, spans);

                let start = self.steps.len();
                self.compound(command, redirected.reach);
                // They resolve in the folder the command started in.
                let is_known = !may_change_folder(&self.steps[start..]);
                if is_known && redirected.names_files() {
                    self.run(redirected);
                }
            }
            Command::Function(function) => {
                self.functions.push(function.fname.value.clone());
                self.unread(function.location().as_ref(), reach);
            }
        }
    }

    fn compound(&mut self, command: &CompoundCommand, reach: Reach) {
        let runs = reach.capped(Certainty::Runs);
        let maybe = reach.capped(Certainty::Maybe);
        match command {
            CompoundCommand::BraceGroup(group) => self.list(&group.list.0, reach),
            CompoundCommand::Subshell(group) => {
                self.subshell(|reader| reader.list(&group.list.0, reach));
            }
            CompoundCommand::IfClause(clause) => {
                self.condition(&clause.condition, runs);
                self.branch(None, &clause.then, maybe);
                for else_clause in clause.elses.iter().flatten() {
                    self.branch(else_clause.condition.as_ref(), &else_clause.body, maybe);
                }
            }
            CompoundCommand::CaseClause(clause) => {
                for body in clause.cases.iter().filter_map(|case| case.cmd.as_ref()) {
                    self.branch(None, body, maybe);
                }
            }
            CompoundCommand::ForClause(clause) => {
                self.repeat(|reader| reader.list(&clause.body.list.0, maybe));
            }
            CompoundCommand::ArithmeticForClause(clause) => {
                self.repeat(|reader| reader.list(&clause.body.list.0, maybe));
            }
            CompoundCommand::WhileClause(clause) | CompoundCommand::UntilClause(clause) => {
                self.repeat(|reader| {
                    reader.condition(&clause.0, runs);
                    reader.list(&clause.1.list.0, maybe);
                });
            }
            CompoundCommand::Coprocess(coprocess) => {
                self.subshell(|reader| reader.command(&coprocess.body, runs));
            }
            CompoundCommand::ExtendedTest(test) => {
                let mut segment = Segment::new(reach);
                segment.words.push(Word::literal("[["));
                segment.words.extend(tested_operands(&test.expr));
                segment.command = written(self.line, [byte_range(&test.loc)]);
                self.run(segment);
            }
            CompoundCommand::Arithmetic(command) => self.unread(Some(&command.loc), reach),
        }
    }

    fn simple(&mut self, command: &SimpleCommand, reach: Reach) {
        let prefix = command.prefix.iter().flat_map(|prefix| &prefix.0);
        let suffix = command.suffix.iter().flat_map(|suffix| &suffix.0);
        let mut segment = Segment::new(reach);
        let mut spans = Vec::new();
        for item in prefix {
            if let Item::AssignmentWord(_, word) = item {
                segment.assignments.push(Word::read(word));
                spans.extend(word.loc.as_ref().map(byte_range));
            } else {
                spans.extend(self.item(item, &mut segment));
            }
        }
        if let Some(program) = &command.word_or_name {
            segment.words.push(Word::read(program));
            spans.extend(program.loc.as_ref().map(byte_range));
        }
        for item in suffix {
            spans.extend(self.item(item, &mut segment));
        }
        segment.command = written(self.line, spans);

        self.run(segment);
    }

    /// Adds `item` to `segment`, and returns where it stands in the line.
    fn item(&self, item: &Item, segment: &mut Segment) -> Option<Range<usize>> {
        match item {
            Item::Word(word) | Item::AssignmentWord(_, word) => {
                segment.words.push(Word::read(word));
                word.loc.as_ref().map(byte_range)
            }
            Item::IoRedirect(redirect) => {
                segment.redirect(redirect);
                self.redirect_span(redirect)
            }
            Item::ProcessSubstitution(_, command) => {
                let span = byte_range(&command.loc);
                segment.words.push(Word {
                    text: slice(self.line, span.clone()).to_owned(),
                    form: Form::Unknown,
                });
                Some(span)
            }
        }
    }

    /// Where `redirect` stands, from its descriptor on: the parser gives only its word's place.
    fn redirect_span(&self, redirect: &IoRedirect) -> Option<Range<usize>> {
        let span = match redirect {
            IoRedirect::File(_, _, target) => match target {
                IoFileRedirectTarget::Filename(word) | IoFileRedirectTarget::Duplicate(word) => {
                    word.loc.as_ref()
                }
                IoFileRedirectTarget::ProcessSubstitution(_, command) => Some(&command.loc),
                IoFileRedirectTarget::Fd(_) => None,
            },
            IoRedirect::HereDocument(_, document) => document.here_end.loc.as_ref(),
            IoRedirect::HereString(_, word) | IoRedirect::OutputAndError(word, _) => {
                word.loc.as_ref()
            }
        };
        let Range { start, end } = byte_range(span?);
        let before_word = slice(self.line, 0..start).trim_end();
        let before_redirect = before_word
            .strip_suffix(operator(redirect).as_str())
            .unwrap_or(before_word)
            .trim_end_matches(|c: char| c.is_ascii_digit());

        Some(before_redirect.len()..end)
    }

    /// Adds a command at `span` whose words are left unread.
    fn unread(&mut self, span: Option<&SourceSpan>, reach: Reach) {
        let mut segment = Segment::new(reach);
        segment.command = written(self.line, span.map(byte_range));
        self.run(segment);
    }

    fn run(&mut self, mut segment: Segment) {
        // What a function does is not followed, so it may leave the line or change folder.
        let calls_function = segment
            .program()
            .is_some_and(|(program, _)| self.functions.contains(&program.text));
        if self.may_have_left || calls_function {
            segment.reach = segment.reach.capped(Certainty::Maybe);
        }
        self.may_have_left |= calls_function || segment.may_leave();
        self.steps.push(Step::Run(segment));
        if calls_function {
            self.steps.push(Step::Lost);
        }
    }

    /// Reads what runs in a shell of its own, and returns whether it may change folder there.
    fn subshell(&mut self, read: impl FnOnce(&mut Self)) -> bool {
        let may_have_left = self.may_have_left;
        let moves = self.scope(read);
        self.may_have_left = may_have_left;

        moves
    }

    /// Reads a body that may never run, after the condition that only it follows.
    fn branch(&mut self, condition: Option<&CompoundList>, body: &CompoundList, reach: Reach) {
        let moves = self.scope(|reader| {
            if let Some(condition) = condition {
                reader.condition(condition, reach);
            }
            reader.list(&body.0, reach);
        });
        if moves {
            self.steps.push(Step::Lost);
        }
    }

    /// Reads what an `if` or a loop tests. What follows may run because a `cd` in it failed.
    fn condition(&mut self, condition: &CompoundList, reach: Reach) {
        let start = self.steps.len();
        self.list(&condition.0, reach);
        if may_change_folder(&self.steps[start..]) {
            self.steps.push(Step::Lost);
        }
    }

    /// Reads a loop, each round of which starts where the one before it ended.
    fn repeat(&mut self, read: impl FnOnce(&mut Self)) {
        let mut round = self.collect(read);
        let moves = may_change_folder(&round);
        if moves {
            round.insert(0, Step::Lost);
        }
        self.steps.push(Step::Scope(round));
        if moves {
            self.steps.push(Step::Lost);
        }
    }

    /// Reads steps whose folder ends with them, and returns whether they may change it.
    fn scope(&mut self, read: impl FnOnce(&mut Self)) -> bool {
        let steps = self.collect(read);
        let moves = may_change_folder(&steps);
        self.steps.push(Step::Scope(steps));

        moves
    }

    /// The steps `read` adds, kept apart from the ones before them.
    fn collect(&mut self, read: impl FnOnce(&mut Self)) -> Vec<Step> {
        let before = mem::take(&mut self.steps);
        read(self);

        mem::replace(&mut self.steps, before)
    }
}

impl Segment {
    fn new(reach: Reach) -> Self {
        Self {
            command: String::new(),
            heredocs: String::new(),
            assignments: Vec::new(),
            words: Vec::new(),
            write_targets: Vec::new(),
            read_sources: Vec::new(),
            reach,
        }
    }

    fn unread(command: &str) -> Self {
        let reach = Reach {
            certainty: Certainty::Maybe,
            input: Input::Inherited,
        };

        Self {
            command: command.to_owned(),
            ..Self::new(reach)
        }
    }

    fn redirect(&mut self, redirect: &IoRedirect) {
        match redirect {
            IoRedirect::File(_, kind, IoFileRedirectTarget::Filename(target)) => match kind {
                IoFileRedirectKind::Read => {
                    self.read_sources.push(Word::read(target));
                    self.reach.input = Input::Given;
                }
                IoFileRedirectKind::Write
                | IoFileRedirectKind::Append
                | IoFileRedirectKind::Clobber
                | IoFileRedirectKind::ReadAndWrite => self.write_targets.push(Word::read(target)),
                IoFileRedirectKind::DuplicateInput | IoFileRedirectKind::DuplicateOutput => {}
            },
            IoRedirect::File(..) => {}
            IoRedirect::OutputAndError(target, _) => self.write_targets.push(Word::read(target)),
            IoRedirect::HereString(..) => self.reach.input = Input::Given,
            IoRedirect::HereDocument(_, document) => {
                self.reach.input = Input::Given;
                self.heredocs.push('\n');
                self.heredocs.push_str(&document.doc.value);
                self.heredocs
                    .push_str(&unquote_str(&document.here_end.value));
            }
        }
    }

    /// As the agent wrote it, then each heredoc it opens, so that it reads as a command again.
    pub fn text(&self) -> String {
        format!("{}{}", self.command, self.heredocs)
    }

    fn names_files(&self) -> bool {
        !(self.write_targets.is_empty() && self.read_sources.is_empty())
    }

    /// The program, then its arguments.
    pub fn program(&self) -> Option<(&Word, &[Word])> {
        self.words.split_first()
    }

    /// Whether running it can leave the shell in another folder.
    pub fn may_change_folder(&self) -> bool {
        self.program().is_some_and(|(program, args)| {
            !program.is_known_program()
                || match program.text.as_str() {
                    "cd" | "pushd" | "popd" | "source" | "." | "eval" => true,
                    // Without a program, it only redirects the shell.
                    "exec" => !args.is_empty(),
                    "builtin" | "command" => args
                        .first()
                        .is_some_and(|arg| matches!(arg.text.as_str(), "cd" | "pushd" | "popd")),
                    _ => false,
                }
        })
    }

    /// Whether it can end or replace the shell and the line still exit 0, so that nothing after
    /// it runs.
    fn may_leave(&self) -> bool {
        self.program().is_some_and(|(program, args)| {
            let fails = |status: &Word| status.text.parse::<u8>().is_ok_and(|status| status != 0);
            match program.text.as_str() {
                "exit" | "return" => !args.first().is_some_and(fails),
                "exec" => !args.is_empty(),
                _ => false,
            }
        })
    }
}

impl Word {
    fn literal(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            form: Form::Literal,
        }
    }

    /// Reads `word` in one pass. The parser's own word reader recurses into expansions, and takes
    /// time exponential in how deep they nest.
    fn read(word: &ast::Word) -> Self {
        let mut read = Self::literal("");
        let mut unquoted = String::new();
        let mut quote = None;
        let mut chars = word.value.chars().peekable();
        if chars.peek() == Some(&'~') {
            read.form = Form::Unknown;
        }

        while let Some(char) = chars.next() {
            match (char, quote) {
                ('\\', None) => read.text.extend(chars.next().filter(|next| *next != '\n')),
                ('\\', Some('"')) => match chars.next_if(|next| "$`\"\\\n".contains(*next)) {
                    Some('\n') => {}
                    escaped => read.text.push(escaped.unwrap_or(char)),
                },
                (_, Some(open)) if char == open => quote = None,
                ('\'' | '"', None) => quote = Some(char),
                (_, Some('\'')) => read.text.push(char),
                _ => {
                    if starts_expansion(char, chars.peek().copied(), quote.is_some()) {
                        read.form = Form::Unknown;
                    }
                    if quote.is_none() {
                        unquoted.push(char);
                        // An unquoted `(` in a word is an extended glob's, as in `!(a)`.
                        if read.form == Form::Literal && "*?[(".contains(char) {
                            read.form = Form::Glob(read.text.len());
                        }
                    }
                    read.text.push(char);
                }
            }
        }

        if has_braces(&unquoted) {
            read.form = Form::Unknown;
        }

        read
    }

    /// Whether its text says which program runs.
    pub fn is_known_program(&self) -> bool {
        // A lone `[` or `[[` is the test command, not a glob.
        self.form == Form::Literal || matches!(self.text.as_str(), "[" | "[[")
    }
}

/// Whether the shell puts something else in place of `char` and what follows it, outside single
/// quotes.
fn starts_expansion(char: char, next: Option<char>, in_double_quotes: bool) -> bool {
    match char {
        '`' => true,
        '$' => next.is_some_and(|next| {
            next.is_ascii_alphanumeric()
                || "_{([@*#?-$!".contains(next)
                || !in_double_quotes && matches!(next, '\'' | '"')
        }),
        _ => false,
    }
}

/// Whether the shell may make several words of one that holds `unquoted` outside its quotes, as of
/// `{a,b}`.
fn has_braces(unquoted: &str) -> bool {
    unquoted
        .split_once('{')
        .and_then(|(_, rest)| rest.rsplit_once('}'))
        .is_some_and(|(inside, _)| inside.contains(',') || inside.contains(".."))
}

/// The operands of a `[[ … ]]`, in order.
fn tested_operands(test: &ExtendedTestExpr) -> Vec<Word> {
    let mut words = Vec::new();
    let mut rest = vec![test];
    while let Some(test) = rest.pop() {
        match test {
            ExtendedTestExpr::And(left, right) | ExtendedTestExpr::Or(left, right) => {
                rest.extend([right.as_ref(), left.as_ref()]);
            }
            ExtendedTestExpr::Not(inner) | ExtendedTestExpr::Parenthesized(inner) => {
                rest.push(inner);
            }
            ExtendedTestExpr::UnaryTest(_, operand) => words.push(Word::read(operand)),
            ExtendedTestExpr::BinaryTest(_, left, right) => {
                words.extend([Word::read(left), Word::read(right)]);
            }
        }
    }

    words
}

/// What `line` holds from the first of `spans` to the last, trimmed, without the line continuations
/// it ends in.
fn written(line: &str, spans: impl IntoIterator<Item = Range<usize>>) -> String {
    spans
        .into_iter()
        .reduce(|whole, span| whole.start.min(span.start)..whole.end.max(span.end))
        // A word's span takes in a newline only when a backslash continues the line there.
        .map_or("", |whole| slice(line, whole).trim_end_matches("\\\n"))
        .trim()
        .to_owned()
}

fn operator(redirect: &IoRedirect) -> String {
    match redirect {
        IoRedirect::File(_, kind, _) => kind.to_string(),
        IoRedirect::HereDocument(_, document) if document.remove_tabs => "<<-".to_owned(),
        IoRedirect::HereDocument(..) => "<<".to_owned(),
        IoRedirect::HereString(..) => "<<<".to_owned(),
        IoRedirect::OutputAndError(_, true) => "&>>".to_owned(),
        IoRedirect::OutputAndError(_, false) => "&>".to_owned(),
    }
}

pub(super) fn byte_range(span: &SourceSpan) -> Range<usize> {
    span.start.byte_offset..span.end.byte_offset
}

/// What `text` holds at `span`; nothing when the parser's place for it is off.
fn slice(text: &str, span: Range<usize>) -> &str {
    text.get(span).unwrap_or_default()
}
