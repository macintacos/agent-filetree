//! Which of the lines git names a hunk after say what the hunk is in.

/// The words that open a scope.
const OPENERS: [&str; 24] = [
    "class",
    "contract",
    "def",
    "enum",
    "extension",
    "fn",
    "fun",
    "func",
    "function",
    "impl",
    "interface",
    "macro_rules",
    "mod",
    "module",
    "namespace",
    "object",
    "protocol",
    "record",
    "service",
    "struct",
    "trait",
    "type",
    "union",
    "defmodule",
];
/// The words that can come before one of [`OPENERS`].
const MODIFIERS: [&str; 25] = [
    "abstract",
    "async",
    "const",
    "data",
    "declare",
    "default",
    "export",
    "extern",
    "\"C\"",
    "fileprivate",
    "final",
    "inline",
    "internal",
    "open",
    "override",
    "partial",
    "private",
    "protected",
    "pub",
    "public",
    "sealed",
    "static",
    "suspend",
    "unsafe",
    "virtual",
];
/// The words that start a statement, which a call can follow.
const STATEMENTS: [&str; 14] = [
    "await", "case", "catch", "do", "else", "for", "if", "match", "new", "return", "switch",
    "throw", "while", "yield",
];

/// The function, type, impl or module that `line`, the text git gives after a hunk's marks, opens,
/// from the word that opens it and without the bracket or colon that opens its body; the whole of a
/// function without such a word, and `None` for any other line, such as an import. Git takes the
/// nearest line above the hunk that starts with a letter, whatever it says.
pub(super) fn opened_by(line: &str) -> Option<&str> {
    let line = line.trim();
    // What it opens it also ends, or it is prose.
    if line.ends_with([';', '}', '.', ',']) {
        return None;
    }

    let opened = line.trim_end_matches(['{', ':', '(']).trim_end();
    let unmodified = past_modifiers(opened);
    if OPENERS.contains(&first_word(unmodified)) {
        return Some(unmodified);
    }

    let is_function = is_function_value(opened) || is_bare_function(opened, line.ends_with('{'));
    is_function.then_some(opened)
}

/// `line` from its first word that is no modifier.
fn past_modifiers(line: &str) -> &str {
    let scoped = line.strip_prefix("pub(").and_then(|it| it.split_once(')'));
    let mut rest = scoped.map_or(line, |(_, rest)| rest).trim_start();

    while MODIFIERS.contains(&first_word(rest))
        && let Some((_, after)) = rest.split_once(char::is_whitespace)
    {
        rest = after.trim_start();
    }

    rest
}

/// The first word of `line`, without the brackets or marks that follow it.
fn first_word(line: &str) -> &str {
    let is_end = |c: char| c.is_whitespace() || matches!(c, '<' | '(' | '!' | ':');

    line.split(is_end).next().unwrap_or(line)
}

/// Whether `line` ends in an arrow, or gives a name to a `function`.
fn is_function_value(line: &str) -> bool {
    let is_named_function = line
        .split_once('=')
        .is_some_and(|(_, value)| first_word(past_modifiers(value)) == "function");

    line.ends_with("=>") || is_named_function
}

/// Whether `line` opens a function as C, Java or a shell do, with no word that says so: a name right
/// before its parameters, after a type unless `has_body` starts on the line too.
fn is_bare_function(line: &str, has_body: bool) -> bool {
    let Some((before, _)) = line.split_once('(') else {
        return false;
    };
    let count = |bracket| line.matches(bracket).count();
    let words: Vec<&str> = before.split_whitespace().collect();

    before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
        && !before.contains('=')
        && !words.first().is_some_and(|word| STATEMENTS.contains(word))
        && count('(') == count(')')
        && (has_body || (words.len() > 1 && line.ends_with(')')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_starts_at_the_word_that_opens_it_or_is_the_whole_line() {
        for (line, scope) in [
            ("impl Sessions {", "impl Sessions"),
            (
                "impl<T: Clone> From<T> for Store<T> {",
                "impl<T: Clone> From<T> for Store<T>",
            ),
            (
                "pub(crate) async fn load(id: Id) -> Row {",
                "fn load(id: Id) -> Row",
            ),
            ("pub(in crate::app) const fn len(&self)", "fn len(&self)"),
            ("mod tests {", "mod tests"),
            ("pub struct Session {", "struct Session"),
            ("unsafe impl Send for Store {", "impl Send for Store"),
            ("extern \"C\" fn load(id: u8) {", "fn load(id: u8)"),
            ("abstract class Store {", "class Store"),
            ("export default function App() {", "function App()"),
            (
                "export const useSession = () => {",
                "export const useSession = () =>",
            ),
            (
                "export const load = async function (id) {",
                "export const load = async function (id)",
            ),
            ("class Store(Base):", "class Store(Base)"),
            ("async def load(self, id):", "def load(self, id)"),
            (
                "func (s *Store) Load(id string) (*Session, error) {",
                "func (s *Store) Load(id string) (*Session, error)",
            ),
            ("type Store struct {", "type Store struct"),
            (
                "static int load(struct store *s)",
                "static int load(struct store *s)",
            ),
            (
                "public void close() throws IOException {",
                "public void close() throws IOException",
            ),
        ] {
            assert_eq!(opened_by(line), Some(scope), "{line}");
        }
    }

    #[test]
    fn any_other_line_names_none() {
        for line in [
            "",
            "use std::time::Duration;",
            "import { useState } from \"react\";",
            "import os",
            "from store import load",
            "package main",
            "const LIMIT: usize = 4;",
            "export const API = \"/v1\";",
            "pub struct Unit;",
            "fn one() -> u8 { 1 }",
            "return load(id)",
            "if session.is_expired(now) {",
            "dependencies:",
            "The page (and its header) covers the pane.",
            "#include <stdio.h>",
        ] {
            assert_eq!(opened_by(line), None, "{line}");
        }
    }
}
