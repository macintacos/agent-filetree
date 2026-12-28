//! Reads a sub-command's text for what names it: its words as written, and a commit's message.

use brush_parser::{Token, unquote_str};

use super::line::{byte_range, opens_heredoc, tokens};

/// The program that `command`, one sub-command, runs and its arguments, each as the agent wrote
/// it, up to the first redirect. When it can't be split, those of its first line.
// shortcut: the feed calls this for each row it draws. A normal command takes 2 µs, but 40 KB of
// arguments after a heredoc's tag take 26 ms; keep the words with the call if that ever shows.
#[must_use]
pub fn written_words(command: &str) -> Vec<String> {
    let mut words = if let Some(tokens) = tokens(command) {
        before_redirect(&tokens)
    } else {
        let first_line = command.trim_start().lines().next().unwrap_or_default();
        first_line.split_whitespace().map(str::to_owned).collect()
    };
    let program = words.iter().position(|word| !is_assignment(word));

    words.split_off(program.unwrap_or(0))
}

/// The message that `command`, a `git commit`, holds: in a heredoc, else in its first `-m`, which
/// may end a cluster such as `-am`, or `--message`.
#[must_use]
pub fn commit_message(command: &str) -> Option<String> {
    let tokens = tokens(command)?;

    heredoc(&tokens).or_else(|| {
        let option = message_option(&tokens)?;
        Some(substituted_heredoc(option).unwrap_or_else(|| unquote_str(option)))
    })
}

/// Whether `word` sets a variable for the program after it, such as `LESS=R`.
pub(crate) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
            && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
    })
}

/// The words of `tokens` before its first redirect. Tokens that touch, as in `f()`, are one.
fn before_redirect(tokens: &[Token]) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut end = None;
    for token in tokens {
        let at = byte_range(token.location());
        let touches = end == Some(at.start);
        let is_newline = token.to_str() == "\n";
        end = (!is_newline).then_some(at.end);
        match token {
            Token::Operator(operator, _) if operator.contains(['<', '>']) => {
                // The descriptor of `2>&1` is a word of its own.
                words.pop_if(|word| touches && word.bytes().all(|byte| byte.is_ascii_digit()));
                break;
            }
            _ if is_newline => {}
            _ => match words.last_mut() {
                Some(word) if touches => word.push_str(token.to_str()),
                _ => words.push(token.to_str().to_owned()),
            },
        }
    }

    words
}

/// The body of the first heredoc that `tokens` opens.
fn heredoc(tokens: &[Token]) -> Option<String> {
    let opening = tokens.iter().position(opens_heredoc)?;
    let body = tokens.get(opening + 2)?;

    Some(body.to_str().to_owned())
}

/// The body of the heredoc in `word`, when it is a `"$(cat <<'EOF' …)"`.
fn substituted_heredoc(word: &str) -> Option<String> {
    let command = word
        .trim_matches('"')
        .strip_prefix("$(")?
        .strip_suffix(')')?;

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
