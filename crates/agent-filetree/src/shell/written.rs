//! Reads a sub-command's text for what names it: its words as written, and a commit's message.

use brush_parser::{Token, unquote_str};

use super::line::{byte_range, opens_heredoc, tokens};

/// The program that `command`, a [`SubCommand::text`](super::SubCommand::text), runs and its
/// arguments, each as the agent wrote it, up to the first redirect; its assignments when it runs
/// none.
// shortcut: the feed calls this for each row it draws. A normal command takes 2 µs, but 40 KB of
// arguments after a heredoc's tag take 26 ms; keep the words with the call if that ever shows.
#[must_use]
pub fn written_words(command: &str) -> Vec<String> {
    let mut words = tokens(command).map_or_else(Vec::new, |tokens| before_redirect(&tokens));
    // Only a comment, too long, a quote left open, or a heredoc stored without its closing tag, as
    // older session files hold.
    if words.is_empty() {
        words = first_line_words(command);
    }

    from_program(words)
}

/// Every word of `text`, split at blanks as a shell splits it, without its quotes; `None` when it is
/// too long or leaves a quote open.
#[must_use]
pub fn split_words(text: &str) -> Option<Vec<String>> {
    let words = words(&tokens(text)?);

    Some(words.iter().map(|word| unquote_str(word)).collect())
}

/// The message that `command` holds when it is a `git commit`: in a heredoc, else in its first
/// `-m`, which may end a cluster such as `-am`, or `--message`. `None` when it is another command
/// or holds no message. One that can't be split gives only a heredoc's, with all that follows it.
#[must_use]
pub fn commit_message(command: &str) -> Option<String> {
    let Some(tokens) = tokens(command) else {
        return unsplit_heredoc(command);
    };
    if !is_commit(&from_program(before_redirect(&tokens))) {
        return None;
    }

    heredoc(&tokens).or_else(|| {
        let option = message_option(&tokens)?;
        Some(substituted_heredoc(option).unwrap_or_else(|| unquote_str(option)))
    })
}

/// Whether `word` sets a variable for the program after it, such as `LESS=R`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
            && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
    })
}

/// `words` without the assignments before the program, or all of them when there is no program.
fn from_program(mut words: Vec<String>) -> Vec<String> {
    let program_at = words.iter().position(|word| !is_assignment(word));

    words.split_off(program_at.unwrap_or(0))
}

/// Whether `words`, from the program on, run `git commit`.
fn is_commit(words: &[String]) -> bool {
    let program = words.first().and_then(|word| word.rsplit('/').next());

    program == Some("git") && words.iter().any(|word| word == "commit")
}

/// The words of `tokens` before its first redirect.
fn before_redirect(tokens: &[Token]) -> Vec<String> {
    let redirect_at = tokens
        .iter()
        .position(is_redirect)
        .filter(|_| !compares(tokens));
    let (mut leading_tokens, rest) = tokens.split_at(redirect_at.unwrap_or(tokens.len()));
    // The descriptor of `2>&1` is a word of its own.
    if let ([before @ .., descriptor], [operator, ..]) = (leading_tokens, rest)
        && touch(descriptor, operator)
        && descriptor
            .to_str()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        leading_tokens = before;
    }

    words(leading_tokens)
}

/// The words `tokens` make, quotes kept. Tokens that touch, as in `f()`, are one.
fn words(tokens: &[Token]) -> Vec<String> {
    tokens
        .split(|token| token.to_str() == "\n")
        .flat_map(|line| line.chunk_by(touch))
        .map(|word| word.iter().map(Token::to_str).collect())
        .collect()
}

fn is_redirect(token: &Token) -> bool {
    matches!(token, Token::Operator(operator, _) if operator.contains(['<', '>']))
}

/// Whether `tokens` are a `[[ … ]]` or a `((…))`, where `<` and `>` compare.
fn compares(tokens: &[Token]) -> bool {
    match tokens {
        [open, ..] if open.to_str() == "[[" => true,
        [open, inner, ..] => open.to_str() == "(" && inner.to_str() == "(" && touch(open, inner),
        _ => false,
    }
}

/// Whether nothing stands between `token` and `next`.
fn touch(token: &Token, next: &Token) -> bool {
    byte_range(token.location()).end == byte_range(next.location()).start
}

/// The blank-separated words of `command`'s first line, before its first redirect.
fn first_line_words(command: &str) -> Vec<String> {
    let first_line = command.trim_start().lines().next().unwrap_or_default();

    first_line
        .split_whitespace()
        .take_while(|word| redirect(word).is_none())
        .map(str::to_owned)
        .collect()
}

/// The redirect that `word` starts, without its descriptor: `>&1` for `2>&1`.
fn redirect(word: &str) -> Option<&str> {
    let redirect = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');

    redirect.starts_with(['<', '>']).then_some(redirect)
}

/// What follows the first line of `command`, when that is a `git commit` that opens a heredoc.
fn unsplit_heredoc(command: &str) -> Option<String> {
    let (first_line, rest) = command.trim_start().split_once('\n')?;
    let has_heredoc = first_line
        .split_whitespace()
        .filter_map(redirect)
        .any(|redirect| redirect.starts_with("<<") && !redirect.starts_with("<<<"));

    (has_heredoc && is_commit(&from_program(first_line_words(first_line)))).then(|| rest.to_owned())
}

/// The body of the first heredoc that `tokens` opens.
fn heredoc(tokens: &[Token]) -> Option<String> {
    tokens
        .array_windows()
        .find_map(|[opening, _, body]| opens_heredoc(opening).then(|| body.to_str().to_owned()))
}

/// The body of the heredoc in the `$(…)` of `word`, as in `"$(cat <<'EOF' …)"`.
fn substituted_heredoc(word: &str) -> Option<String> {
    let (_, substitution) = word.split_once("$(")?;
    let (command, _) = substitution.rsplit_once(')')?;

    heredoc(&tokens(command)?)
}

/// The value of the first option that gives a message, as written.
fn message_option(tokens: &[Token]) -> Option<&str> {
    let mut words = tokens.iter().map(Token::to_str);
    while let Some(word) = words.next() {
        if let Some(message) = word.strip_prefix("--message=") {
            return Some(message);
        }
        let is_short = word.starts_with('-') && !word.starts_with("--") && word.ends_with('m');
        if is_short || word == "--message" {
            return words.next();
        }
    }

    None
}
