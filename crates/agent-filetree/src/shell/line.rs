//! Reads a command line into the steps a shell takes to run it.

use std::ops::Range;

use brush_parser::ast::{
    self, AndOr, AndOrList, Command, CommandPrefixOrSuffixItem as Item, CompoundCommand,
    CompoundList, CompoundListItem, ExtendedTestExpr, IoFileRedirectKind, IoFileRedirectTarget,
    IoRedirect, Pipeline, PipelineOperator, SeparatorOperator, SimpleCommand, SourceLocation,
};
use brush_parser::word::{self, WordPiece, WordPieceWithSource};
use brush_parser::{ParserOptions, SourceSpan, Token, parse_tokens, uncached_tokenize_str};
use tracing::{Dispatch, dispatcher};

use super::programs::Input;

/// The deepest nesting a line is read at. The parser recurses into each level, so a deeper line
/// could overflow the stack.
const MAX_NESTING: usize = 16;

/// One step of running a line.
#[derive(Debug)]
pub(super) enum Step {
    Run(Segment),
    /// What follows, up to its `Leave`, changes folder only for itself.
    Enter,
    Leave,
    /// The shell may now be in another folder.
    Lost,
}

/// One simple command, or the redirects of a compound one, which have no words.
#[derive(Debug)]
pub(super) struct Segment {
    /// As the agent wrote it, then the body of each heredoc it opens.
    pub text: String,
    pub words: Vec<Word>,
    pub write_targets: Vec<Word>,
    /// The files its input is redirected from.
    pub read_sources: Vec<Word>,
    pub reach: Reach,
}

/// What is known of a command from where it stands in the line.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reach {
    /// Whether it runs unless a command before it fails.
    pub is_certain: bool,
    /// Whether the line exiting 0 proves it ran and succeeded.
    pub is_proven: bool,
    pub input: Input,
}

impl Reach {
    /// A command that `is_last` decides the exit status of what holds it.
    fn deciding(self, is_last: bool) -> Self {
        Self {
            is_proven: self.is_proven && is_last,
            ..self
        }
    }

    /// A command that may never run.
    fn uncertain(self) -> Self {
        Self {
            is_certain: false,
            is_proven: false,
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

/// The steps of running `line`. A line that can't be parsed is one unread segment.
pub(super) fn read(line: &str) -> Vec<Step> {
    // The parser logs the text it reads, which can hold a file's content.
    dispatcher::with_default(&Dispatch::none(), || {
        let mut reader = Reader {
            line,
            steps: Vec::new(),
            functions: Vec::new(),
            has_left: false,
        };
        if let Some(program) = parse(line) {
            let reach = Reach {
                is_certain: true,
                is_proven: true,
                input: Input::Inherited,
            };
            reader.list(
                program.complete_commands.iter().flat_map(|list| &list.0),
                reach,
            );
        }

        if reader.steps.is_empty() && !line.trim().is_empty() {
            return vec![Step::Run(Segment::unread(line.trim())), Step::Lost];
        }
        reader.steps
    })
}

/// Whether `steps` may leave the shell in another folder.
pub(super) fn may_change_folder(steps: &[Step]) -> bool {
    let mut depth = 0;
    steps.iter().any(|step| {
        match step {
            Step::Enter => depth += 1,
            Step::Leave => depth -= 1,
            Step::Run(_) | Step::Lost => {}
        }

        depth == 0
            && match step {
                Step::Run(segment) => segment.may_change_folder(),
                Step::Lost => true,
                Step::Enter | Step::Leave => false,
            }
    })
}

fn parse(line: &str) -> Option<ast::Program> {
    let options = ParserOptions::default();
    let tokens = uncached_tokenize_str(line, &options.tokenizer_options()).ok()?;

    is_safe_to_parse(&tokens)
        .then(|| parse_tokens(&tokens, &options).ok())
        .flatten()
}

/// Whether `tokens` nest no deeper than [`MAX_NESTING`] and close every `(`: the parser takes
/// time exponential in the unclosed ones.
fn is_safe_to_parse(tokens: &[Token]) -> bool {
    let mut open = Vec::new();
    for token in tokens {
        let text = token.to_str();
        match text {
            "(" => open.push(")"),
            "{" => open.push("}"),
            "if" => open.push("fi"),
            "case" => open.push("esac"),
            "for" | "select" | "while" | "until" => open.push("done"),
            // It holds the command after it, and has no closing word.
            "coproc" => open.push("coproc"),
            _ => {
                if let Some(at) = open.iter().rposition(|&close| close == text) {
                    open.truncate(at);
                }
            }
        }
        if open.len() > MAX_NESTING {
            return false;
        }
    }

    !open.contains(&")")
}

#[derive(Debug)]
struct Reader<'a> {
    line: &'a str,
    steps: Vec<Step>,
    /// The names of the functions the line has defined so far.
    functions: Vec<String>,
    /// Whether the shell may have left the line with a status of 0.
    has_left: bool,
}

impl Reader<'_> {
    fn list<'b>(&mut self, items: impl IntoIterator<Item = &'b CompoundListItem>, reach: Reach) {
        let mut items = items.into_iter().peekable();
        while let Some(CompoundListItem(and_or, separator)) = items.next() {
            let is_last = items.peek().is_none();
            match separator {
                SeparatorOperator::Sequence => self.and_or(and_or, reach.deciding(is_last)),
                SeparatorOperator::Async => {
                    self.subshell(|reader| reader.and_or(and_or, reach.deciding(false)));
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
                PipelineOperator::And => reach.deciding(last_fallback.is_none_or(|at| i > at)),
                PipelineOperator::Or => reach.uncertain(),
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
        let reach = reach.deciding(!pipeline.bang);
        if let [command] = pipeline.seq.as_slice() {
            self.command(command, reach);
            return;
        }

        let last = pipeline.seq.len().saturating_sub(1);
        for (i, command) in pipeline.seq.iter().enumerate() {
            let input = if i == 0 { reach.input } else { Input::Piped };
            let reach = Reach {
                input,
                ..reach.deciding(i == last)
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
                redirected.set_text(self.line, spans);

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
        let maybe = reach.uncertain();
        match command {
            CompoundCommand::BraceGroup(group) => self.list(&group.list.0, reach),
            CompoundCommand::Subshell(group) => {
                self.subshell(|reader| reader.list(&group.list.0, reach));
            }
            CompoundCommand::IfClause(clause) => {
                self.list(&clause.condition.0, reach.deciding(false));
                self.branch(None, &clause.then, maybe);
                for other in clause.elses.iter().flatten() {
                    self.branch(other.condition.as_ref(), &other.body, maybe);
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
                    reader.list(&clause.0.0, reach.deciding(false));
                    reader.list(&clause.1.list.0, maybe);
                });
            }
            CompoundCommand::Coprocess(coprocess) => {
                self.subshell(|reader| reader.command(&coprocess.body, reach.deciding(false)));
            }
            CompoundCommand::ExtendedTest(test) => {
                let mut segment = Segment::new(reach);
                segment.words.push(Word::literal("[["));
                segment.words.extend(tested(&test.expr));
                segment.set_text(self.line, [bytes(&test.loc)]);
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
            spans.extend(self.item(item, &mut segment));
        }
        if let Some(program) = &command.word_or_name {
            segment.words.push(Word::read(program));
            spans.extend(program.loc.as_ref().map(bytes));
        }
        for item in suffix {
            spans.extend(self.item(item, &mut segment));
        }
        segment.set_text(self.line, spans);

        self.run(segment);
    }

    /// Adds `item` to `segment`, and returns where it stands in the line.
    fn item(&self, item: &Item, segment: &mut Segment) -> Option<Range<usize>> {
        match item {
            Item::Word(word) | Item::AssignmentWord(_, word) => {
                segment.words.push(Word::read(word));
                word.loc.as_ref().map(bytes)
            }
            Item::IoRedirect(redirect) => {
                segment.redirect(redirect);
                self.redirect_span(redirect)
            }
            Item::ProcessSubstitution(_, command) => {
                let span = bytes(&command.loc);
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
        let Range { start, end } = bytes(span?);
        let before = slice(self.line, 0..start)
            .trim_end()
            .trim_end_matches(['<', '>', '&', '|', '-'])
            .trim_end_matches(|c: char| c.is_ascii_digit());

        Some(before.len()..end)
    }

    /// Adds a command at `span` whose words are left unread.
    fn unread(&mut self, span: Option<&SourceSpan>, reach: Reach) {
        let mut segment = Segment::new(reach);
        segment.set_text(self.line, span.map(bytes));
        self.run(segment);
    }

    fn run(&mut self, mut segment: Segment) {
        if self.has_left {
            segment.reach = segment.reach.uncertain();
        }
        // What a function does is not followed, so it may do either.
        let calls_function = segment
            .program()
            .is_some_and(|(program, _)| self.functions.contains(&program.text));
        self.has_left |= calls_function || segment.may_leave();
        self.steps.push(Step::Run(segment));
        if calls_function {
            self.steps.push(Step::Lost);
        }
    }

    /// Reads what runs in a shell of its own, and returns whether it may change folder there.
    fn subshell(&mut self, read: impl FnOnce(&mut Self)) -> bool {
        let has_left = self.has_left;
        let moves = self.scope(read);
        self.has_left = has_left;

        moves
    }

    /// Reads a body that may never run, after the condition that only it follows.
    fn branch(&mut self, condition: Option<&CompoundList>, body: &CompoundList, reach: Reach) {
        let moves = self.scope(|reader| {
            reader.list(condition.iter().flat_map(|list| &list.0), reach);
            reader.list(&body.0, reach);
        });
        if moves {
            self.steps.push(Step::Lost);
        }
    }

    /// Reads a loop, each round of which starts where the one before it ended.
    fn repeat(&mut self, read: impl FnOnce(&mut Self)) {
        let start = self.steps.len();
        if self.scope(read) {
            self.steps.insert(start + 1, Step::Lost);
            self.steps.push(Step::Lost);
        }
    }

    /// Reads steps whose folder ends with them, and returns whether they may change it.
    fn scope(&mut self, read: impl FnOnce(&mut Self)) -> bool {
        self.steps.push(Step::Enter);
        let start = self.steps.len();
        read(self);
        let moves = may_change_folder(&self.steps[start..]);
        self.steps.push(Step::Leave);

        moves
    }
}

impl Segment {
    fn new(reach: Reach) -> Self {
        Self {
            text: String::new(),
            words: Vec::new(),
            write_targets: Vec::new(),
            read_sources: Vec::new(),
            reach,
        }
    }

    fn unread(text: &str) -> Self {
        let reach = Reach {
            is_certain: false,
            is_proven: false,
            input: Input::Inherited,
        };

        Self {
            text: text.to_owned(),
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
                self.text.push('\n');
                self.text.push_str(document.doc.value.trim_end());
            }
        }
    }

    /// Puts what `line` holds from the first of `spans` to the last before the heredocs' bodies.
    fn set_text(&mut self, line: &str, spans: impl IntoIterator<Item = Range<usize>>) {
        let whole = spans
            .into_iter()
            .reduce(|whole, span| whole.start.min(span.start)..whole.end.max(span.end));
        let written = whole.map_or("", |whole| slice(line, whole).trim());
        self.text.insert_str(0, written);
    }

    fn names_files(&self) -> bool {
        !(self.write_targets.is_empty() && self.read_sources.is_empty())
    }

    /// The words that set variables for the program.
    pub fn assignments(&self) -> &[Word] {
        let count = self
            .words
            .iter()
            .take_while(|word| is_assignment(&word.text))
            .count();

        &self.words[..count]
    }

    /// The program, then its arguments.
    pub fn program(&self) -> Option<(&Word, &[Word])> {
        self.words[self.assignments().len()..].split_first()
    }

    /// Whether running it can leave the shell in another folder.
    pub fn may_change_folder(&self) -> bool {
        self.program().is_some_and(|(program, args)| {
            !program.is_known_program()
                || match program.text.as_str() {
                    "cd" | "pushd" | "popd" | "source" | "." | "eval" | "exec" => true,
                    "builtin" | "command" => args
                        .first()
                        .is_some_and(|arg| matches!(arg.text.as_str(), "cd" | "pushd" | "popd")),
                    _ => false,
                }
        })
    }

    /// Whether it can end the shell with a status of 0, so that nothing after it runs.
    fn may_leave(&self) -> bool {
        self.program().is_some_and(|(program, args)| {
            let fails = |status: &Word| status.text.parse::<u8>().is_ok_and(|status| status != 0);
            matches!(program.text.as_str(), "exit" | "return") && !args.first().is_some_and(fails)
        })
    }
}

fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Word {
    fn literal(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            form: Form::Literal,
        }
    }

    fn read(word: &ast::Word) -> Self {
        let raw = word.value.as_str();
        let mut read = Self::literal("");
        if let Ok(pieces) = word::parse(raw, &ParserOptions::default()) {
            read.extend(raw, &pieces);
            if has_braces(&pieces) {
                read.form = Form::Unknown;
            }
        } else {
            raw.clone_into(&mut read.text);
            read.form = Form::Unknown;
        }

        read
    }

    fn extend(&mut self, raw: &str, pieces: &[WordPieceWithSource]) {
        for piece in pieces {
            match &piece.piece {
                WordPiece::Text(text) => {
                    if self.form == Form::Literal
                        && let Some(at) = text.find(['*', '?', '['])
                    {
                        self.form = Form::Glob(self.text.len() + at);
                    }
                    self.text.push_str(text);
                }
                WordPiece::SingleQuotedText(text) => self.text.push_str(text),
                WordPiece::EscapeSequence(escape) => {
                    let escaped = escape.strip_prefix('\\').unwrap_or(escape);
                    self.text.push_str(escaped.trim_start_matches('\n'));
                }
                WordPiece::DoubleQuotedSequence(pieces)
                | WordPiece::GettextDoubleQuotedSequence(pieces) => {
                    let form = self.form;
                    self.extend(raw, pieces);
                    if matches!(self.form, Form::Glob(_)) {
                        self.form = form;
                    }
                }
                WordPiece::AnsiCQuotedText(_)
                | WordPiece::TildeExpansion(_)
                | WordPiece::ParameterExpansion(_)
                | WordPiece::CommandSubstitution(_)
                | WordPiece::BackquotedCommandSubstitution(_)
                | WordPiece::ArithmeticExpression(_) => {
                    self.form = Form::Unknown;
                    self.text
                        .push_str(slice(raw, piece.start_index..piece.end_index));
                }
            }
        }
    }

    /// Whether its text says which program runs.
    pub fn is_known_program(&self) -> bool {
        // A lone `[` or `[[` is the test command, not a glob.
        self.form == Form::Literal || matches!(self.text.as_str(), "[" | "[[")
    }
}

/// Whether the shell may make several words of `pieces`, as of `{a,b}`. The parser's own check
/// overflows the stack on a long run of `{`.
fn has_braces(pieces: &[WordPieceWithSource]) -> bool {
    let unquoted: String = pieces
        .iter()
        .filter_map(|piece| match &piece.piece {
            WordPiece::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();

    unquoted
        .split_once('{')
        .and_then(|(_, rest)| rest.rsplit_once('}'))
        .is_some_and(|(inside, _)| inside.contains(',') || inside.contains(".."))
}

/// The operands of a `[[ … ]]`, in order.
fn tested(test: &ExtendedTestExpr) -> Vec<Word> {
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

fn bytes(span: &SourceSpan) -> Range<usize> {
    span.start.byte_offset..span.end.byte_offset
}

/// What `text` holds at `span`; nothing when the parser's place for it is off.
fn slice(text: &str, span: Range<usize>) -> &str {
    text.get(span).unwrap_or_default()
}
