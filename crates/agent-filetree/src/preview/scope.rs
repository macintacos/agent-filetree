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
/// without the bracket or colon that opens its body; `None` for any other line, such as an import.
/// Git takes the nearest line above the hunk that starts with a letter, whatever it says.
pub(super) fn opened_by(line: &str) -> Option<&str> {
    let line = line.trim();
    // What it opens it also ends, or it is prose.
    if line.ends_with([';', '}', '.', ',']) {
        return None;
    }

    let opened = line.trim_end_matches(['{', ':', '(']).trim_end();
    let is_scope = first_word(opened).is_some_and(|word| OPENERS.contains(&word))
        || is_function_value(opened)
        || is_bare_function(opened, line.ends_with('{'));

    is_scope.then_some(opened)
}

/// The first word of `line` past its modifiers.
fn first_word(line: &str) -> Option<&str> {
    let line = match line.strip_prefix("pub(") {
        Some(scoped) => scoped.split_once(')')?.1,
        None => line,
    };

    line.split_whitespace()
        .map(|word| word.split(['<', '(', '!', ':']).next().unwrap_or(word))
        .find(|word| !MODIFIERS.contains(word))
}

/// Whether `line` ends in an arrow, or gives a name to a `function`.
fn is_function_value(line: &str) -> bool {
    let is_named_function = line
        .split_once('=')
        .is_some_and(|(_, value)| first_word(value) == Some("function"));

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
    fn a_line_that_opens_a_body_names_the_scope() {
        for (line, scope) in [
            ("impl Sessions {", "impl Sessions"),
            (
                "impl<T: Clone> From<T> for Store<T> {",
                "impl<T: Clone> From<T> for Store<T>",
            ),
            (
                "pub(crate) async fn load(id: Id) -> Row {",
                "pub(crate) async fn load(id: Id) -> Row",
            ),
            (
                "pub(in crate::app) const fn len(&self)",
                "pub(in crate::app) const fn len(&self)",
            ),
            ("mod tests {", "mod tests"),
            ("pub struct Session {", "pub struct Session"),
            (
                "export default function App() {",
                "export default function App()",
            ),
            (
                "export const useSession = () => {",
                "export const useSession = () =>",
            ),
            (
                "export const load = async function (id) {",
                "export const load = async function (id)",
            ),
            ("class Store(Base):", "class Store(Base)"),
            ("async def load(self, id):", "async def load(self, id)"),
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
