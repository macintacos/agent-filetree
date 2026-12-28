//! Reads a command line into the steps a shell takes to run it.

use std::mem;
use std::ops::Range;

use brush_parser::ast::{
    self, AndOr, AndOrList, AssignmentName, AssignmentValue, Command,
    CommandPrefixOrSuffixItem as Item, CompoundCommand, CompoundList, CompoundListItem,
    ExtendedTestExpr, IoFileRedirectKind, IoFileRedirectTarget, IoRedirect, Pipeline,
    PipelineOperator, SeparatorOperator, SimpleCommand, SourceLocation,
};
use brush_parser::{
    ParserOptions, SourceSpan, Token, parse_tokens, uncached_tokenize_str, unquote_str,
};
use tracing::{Dispatch, dispatcher};

use super::programs::Input;
use super::word::{Form, Variables, Word};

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
            variables: Variables::default(),
            may_have_left: false,
            may_have_skipped: false,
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
    variables: Variables,
    /// Whether the shell may have left the line with a status of 0.
    may_have_left: bool,
    /// Whether the loop being read may have left out the rest of its round.
    may_have_skipped: bool,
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
        // The first pipeline surely runs, and what it sets stays known. What a later one sets is
        // known only as far as the `&&`s after it reach.
        let mut after_first = None;
        for (i, (operator, pipeline)) in list.iter().enumerate() {
            if i == 1 {
                after_first = Some(self.variables.clone());
            }
            let reach = match operator {
                PipelineOperator::And if last_fallback.is_none_or(|at| i > at) => reach,
                PipelineOperator::And => reach.capped(Certainty::Runs),
                PipelineOperator::Or => reach.capped(Certainty::Maybe),
            };
            let is_fallback = matches!(operator, PipelineOperator::Or);
            if is_fallback && let Some(after_first) = &after_first {
                self.variables.keep_unchanged_since(after_first);
            }
            let start = self.steps.len();
            self.pipeline(pipeline, reach);
            if is_fallback && may_change_folder(&self.steps[start..]) {
                self.steps.push(Step::Lost);
            }
        }
        if let Some(after_first) = &after_first {
            self.variables.keep_unchanged_since(after_first);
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
            let mut variables = Variables::default();
            let moves = self.subshell(|reader| {
                reader.command(command, reach);
                variables.clone_from(&reader.variables);
            });
            // zsh runs the last command in the shell itself, and bash in a subshell.
            if moves {
                self.steps.push(Step::Lost);
            }
            if i == last && variables != self.variables {
                self.variables.clear();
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
                    redirected.redirect(redirect, &self.variables);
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
                let name = &clause.variable_name;
                let values = clause.values.iter().flatten();
                let values = values.flat_map(|word| self.variables.words(word)).collect();
                // A list that the line tells has a value, so the body runs.
                // shortcut: a body that may `break` still names every value, cap it once a search
                // loop, which breaks at its first match, can still name what it searched.
                let is_known = self.variables.set(name, values);
                let reach = if is_known { runs } else { maybe };

                self.repeat(|reader| reader.list(&clause.body.list.0, reach));
                self.variables.forget(name);
            }
            CompoundCommand::ArithmeticForClause(clause) => {
                self.variables.clear();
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
                segment
                    .words
                    .extend(tested_operands(&test.expr, &self.variables));
                segment.command = written(self.line, [byte_range(&test.loc)]);
                self.run(segment);
            }
            CompoundCommand::Arithmetic(command) => {
                self.variables.clear();
                self.unread(Some(&command.loc), reach);
            }
        }
    }

    fn simple(&mut self, command: &SimpleCommand, reach: Reach) {
        let prefix = command.prefix.iter().flat_map(|prefix| &prefix.0);
        let suffix = command.suffix.iter().flat_map(|suffix| &suffix.0);
        let mut segment = Segment::new(reach);
        let mut spans = Vec::new();
        for item in prefix {
            if let Item::AssignmentWord(_, word) = item {
                segment.assignments.push(self.variables.word(word));
                spans.extend(word.loc.as_ref().map(byte_range));
            } else {
                spans.extend(self.item(item, &mut segment));
            }
        }
        if let Some(program) = &command.word_or_name {
            segment.words.push(self.variables.word(program));
            spans.extend(program.loc.as_ref().map(byte_range));
        }
        for item in suffix {
            spans.extend(self.item(item, &mut segment));
        }
        segment.command = written(self.line, spans);

        self.note_variables(command, &segment);
        self.run(segment);
    }

    /// Keeps what `command`, read as `segment`, sets variables to. When it may never run, they may
    /// hold either value, so they are not known.
    fn note_variables(&mut self, command: &SimpleCommand, segment: &Segment) {
        let is_certain = self.reach_of(segment).certainty >= Certainty::Runs;
        let items = match segment.program() {
            None => command.prefix.as_ref().map(|prefix| &prefix.0),
            Some((program, _)) if program.is_known_program() => match program.text.as_str() {
                "export" | "readonly" | "declare" | "typeset" | "local" => {
                    command.suffix.as_ref().map(|suffix| &suffix.0)
                }
                "." | "source" | "eval" | "read" | "mapfile" | "readarray" | "getopts" | "let"
                | "printf" | "unset" => return self.variables.clear(),
                _ => return,
            },
            Some(_) => return self.variables.clear(),
        };

        for item in items.into_iter().flatten() {
            let Item::AssignmentWord(assignment, _) = item else {
                continue;
            };
            let name = assignment.name.base_name();
            let value = match (&assignment.name, &assignment.value) {
                (AssignmentName::VariableName(_), AssignmentValue::Scalar(value))
                    if is_certain && !assignment.append =>
                {
                    Some(self.variables.word(value))
                }
                _ => None,
            };
            // A shell that expands globs does so where the variable is used.
            let value = value.filter(|value| value.form == Form::Literal);
            self.variables.set(name, value.into_iter().collect());
        }
    }

    /// Adds `item` to `segment`, and returns where it stands in the line.
    fn item(&self, item: &Item, segment: &mut Segment) -> Option<Range<usize>> {
        match item {
            Item::Word(word) | Item::AssignmentWord(_, word) => {
                segment.words.extend(self.variables.words(word));
                word.loc.as_ref().map(byte_range)
            }
            Item::IoRedirect(redirect) => {
                segment.redirect(redirect, &self.variables);
                self.redirect_span(redirect)
            }
            Item::ProcessSubstitution(_, command) => {
                let span = byte_range(&command.loc);
                let text = slice(self.line, span.clone());
                segment.words.push(Word::unknown(text));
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
        // What a function does is not followed, so it may leave the line, change folder or set
        // variables.
        let calls_function = self.calls_function(&segment);
        segment.reach = self.reach_of(&segment);
        self.may_have_left |= calls_function || segment.may_leave();
        self.may_have_skipped |= segment.skips();
        self.steps.push(Step::Run(segment));
        if calls_function {
            self.variables.clear();
            self.steps.push(Step::Lost);
        }
    }

    fn calls_function(&self, segment: &Segment) -> bool {
        segment
            .program()
            .is_some_and(|(program, _)| self.functions.contains(&program.text))
    }

    /// The reach of `segment`, given what may have kept the shell from coming to it.
    fn reach_of(&self, segment: &Segment) -> Reach {
        if self.may_have_left || self.may_have_skipped || self.calls_function(segment) {
            segment.reach.capped(Certainty::Maybe)
        } else {
            segment.reach
        }
    }

    /// Reads what runs in a shell of its own, and returns whether it may change folder there.
    fn subshell(&mut self, read: impl FnOnce(&mut Self)) -> bool {
        let may_have_left = self.may_have_left;
        let variables = self.variables.clone();
        let moves = self.scope(read);
        self.may_have_left = may_have_left;
        self.variables = variables;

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
        let may_have_skipped = self.may_have_skipped;
        let mut round = self.collect(read);
        self.may_have_skipped = may_have_skipped;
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

    fn redirect(&mut self, redirect: &IoRedirect, variables: &Variables) {
        match redirect {
            IoRedirect::File(_, kind, IoFileRedirectTarget::Filename(target)) => match kind {
                IoFileRedirectKind::Read => {
                    self.read_sources.extend(variables.words(target));
                    self.reach.input = Input::Given;
                }
                IoFileRedirectKind::Write
                | IoFileRedirectKind::Append
                | IoFileRedirectKind::Clobber
                | IoFileRedirectKind::ReadAndWrite => {
                    self.write_targets.extend(variables.words(target));
                }
                IoFileRedirectKind::DuplicateInput | IoFileRedirectKind::DuplicateOutput => {}
            },
            IoRedirect::File(..) => {}
            IoRedirect::OutputAndError(target, _) => {
                self.write_targets.extend(variables.words(target));
            }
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

    /// Whether it can leave out the rest of a loop's round.
    fn skips(&self) -> bool {
        self.program()
            .is_some_and(|(program, _)| matches!(program.text.as_str(), "break" | "continue"))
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

/// The operands of a `[[ … ]]`, in order.
fn tested_operands(test: &ExtendedTestExpr, variables: &Variables) -> Vec<Word> {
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
            ExtendedTestExpr::UnaryTest(_, operand) => words.extend(variables.words(operand)),
            ExtendedTestExpr::BinaryTest(_, left, right) => {
                words.extend(
                    [left, right]
                        .into_iter()
                        .flat_map(|word| variables.words(word)),
                );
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
