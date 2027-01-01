//! A box that text is typed in: the text, a caret, and the editing keys a shell's line has, over as
//! many lines as the text takes.

use std::ops::Range;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Span;

use super::EditorKey;
use super::document::{byte_at, drawn_row, graphemes, line_start, text_rows};
use crate::app::step::Direction;

#[derive(Debug, Clone, Default)]
pub(super) struct TextBox {
    text: String,
    /// The byte before which the next character goes.
    caret: usize,
    /// The column that moves up and down aim for, from the first of them on.
    goal: Option<usize>,
}

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Typed {
    Edited,
    Pressed(EditorKey),
    /// Asked for the type of comment after the one it has, or before it.
    StepKind(Direction),
    /// Moved the caret to this end of the text, past which a box beside it may take it.
    AtEdge(Direction),
    Ignored,
}

impl TextBox {
    /// A box that holds `text`, with the caret at its end.
    pub(super) fn new(text: String) -> Self {
        Self {
            caret: text.len(),
            text,
            goal: None,
        }
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    /// Applies `key` to text that wraps at `width` columns.
    pub(super) fn press(&mut self, key: &KeyEvent, width: usize) -> Typed {
        let goal = self.goal.take();
        let is_control = key.modifiers.contains(KeyModifiers::CONTROL);
        let is_alt = key.modifiers.contains(KeyModifiers::ALT);

        match key.code {
            KeyCode::Char('s') if is_control => return Typed::Pressed(EditorKey::Save),
            _ if is_leaving(key) => return Typed::Pressed(EditorKey::Leave),
            // A terminal sends a pasted newline as ctrl-j.
            KeyCode::Char('j') if is_control => self.insert("\n"),
            KeyCode::Enter => self.insert("\n"),
            KeyCode::Char('g') if is_control => return Typed::Pressed(EditorKey::Suggest),
            KeyCode::BackTab => return Typed::StepKind(Direction::Prev),
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => {
                return Typed::StepKind(Direction::Prev);
            }
            KeyCode::Tab => return Typed::StepKind(Direction::Next),

            KeyCode::Char('w') if is_control => self.delete(self.word_before()..self.caret),
            KeyCode::Backspace if is_alt || is_control => {
                self.delete(self.word_before()..self.caret);
            }
            KeyCode::Char('u') if is_control => self.delete(self.line().start..self.caret),
            KeyCode::Char('k') if is_control => self.delete(self.caret..self.line().end),
            KeyCode::Char('h') if is_control => self.delete(self.before()..self.caret),
            KeyCode::Backspace => self.delete(self.before()..self.caret),
            KeyCode::Delete => self.delete(self.caret..self.after()),

            KeyCode::Char('a') if is_control => self.caret = self.line().start,
            KeyCode::Char('e') if is_control => self.caret = self.line().end,
            KeyCode::Home => self.caret = self.line().start,
            KeyCode::End => self.caret = self.line().end,
            KeyCode::Char('b') if is_alt => self.caret = self.word_before(),
            KeyCode::Char('f') if is_alt => self.caret = self.word_after(),
            KeyCode::Left if is_alt || is_control => self.caret = self.word_before(),
            KeyCode::Right if is_alt || is_control => self.caret = self.word_after(),
            KeyCode::Char('b') if is_control => return self.move_by_character(Direction::Prev),
            KeyCode::Char('f') if is_control => return self.move_by_character(Direction::Next),
            KeyCode::Left => return self.move_by_character(Direction::Prev),
            KeyCode::Right => return self.move_by_character(Direction::Next),
            KeyCode::Up => return self.move_by_row(width, goal, Direction::Prev),
            KeyCode::Char('p') if is_control => {
                return self.move_by_row(width, goal, Direction::Prev);
            }
            KeyCode::Down => return self.move_by_row(width, goal, Direction::Next),
            KeyCode::Char('n') if is_control => {
                return self.move_by_row(width, goal, Direction::Next);
            }

            KeyCode::Char(typed) if !is_control && !is_alt => {
                self.insert(typed.encode_utf8(&mut [0; 4]));
            }
            _ => {
                self.goal = goal;
                return Typed::Ignored;
            }
        }

        Typed::Edited
    }

    /// The row the caret is on, counted from the text's first, and its column in it, for text that
    /// wraps at `width` columns.
    pub(super) fn caret_at(&self, width: usize) -> (usize, usize) {
        let rows = text_rows(&self.text, width);
        // The spaces at a break belong to no row, so a caret among them is at the row's end.
        let row = rows
            .iter()
            .rposition(|row| row.start <= self.caret)
            .unwrap_or(0);
        let before = drawn_row(&self.text, &(rows[row].start..self.caret));

        (row, Span::raw(before).width().min(width))
    }

    /// Puts the caret at `column` of `row`, or at that row's end, for text that wraps at `width`
    /// columns. A `row` past the last stands for that.
    pub(super) fn put_caret(&mut self, row: usize, column: usize, width: usize) {
        let rows = text_rows(&self.text, width);
        self.caret = byte_at(&self.text, &rows[row.min(rows.len() - 1)], column);
        self.goal = None;
    }

    pub(super) fn put_caret_at_first_lines_end(&mut self) {
        self.caret = self.text.find('\n').unwrap_or(self.text.len());
        self.goal = None;
    }

    pub(super) fn put_caret_at_end(&mut self) {
        self.caret = self.text.len();
        self.goal = None;
    }

    /// Takes the caret from `other`, the box it left in this `direction`, in the same column when it
    /// moved by rows.
    pub(super) fn enter_from(&mut self, other: &TextBox, direction: Direction, width: usize) {
        match (direction, other.goal) {
            (Direction::Next, goal) => self.put_caret(0, goal.unwrap_or(0), width),
            (Direction::Prev, Some(goal)) => self.put_caret(usize::MAX, goal, width),
            (Direction::Prev, None) => self.put_caret_at_end(),
        }
        self.goal = other.goal;
    }

    pub(super) fn insert(&mut self, text: &str) {
        self.text.insert_str(self.caret, text);
        self.caret += text.len();
        self.goal = None;
    }

    fn delete(&mut self, range: Range<usize>) {
        self.caret = range.start;
        self.text.drain(range);
    }

    fn move_by_character(&mut self, direction: Direction) -> Typed {
        let to = match direction {
            Direction::Prev => self.before(),
            Direction::Next => self.after(),
        };
        if to == self.caret {
            return Typed::AtEdge(direction);
        }
        self.caret = to;

        Typed::Edited
    }

    /// Moves to the next row in `direction`, at the `goal` column or the caret's own; to the end of the
    /// text that way where there is no such row.
    fn move_by_row(&mut self, width: usize, goal: Option<usize>, direction: Direction) -> Typed {
        let (row, column) = self.caret_at(width);
        let goal = goal.unwrap_or(column);
        let last = text_rows(&self.text, width).len() - 1;
        let to = match direction {
            Direction::Prev => row.checked_sub(1),
            Direction::Next => (row < last).then_some(row + 1),
        };

        let typed = if let Some(row) = to {
            self.put_caret(row, goal, width);
            Typed::Edited
        } else {
            self.caret = match direction {
                Direction::Prev => 0,
                Direction::Next => self.text.len(),
            };
            Typed::AtEdge(direction)
        };
        self.goal = Some(goal);

        typed
    }

    /// The caret's line, without the newlines around it.
    fn line(&self) -> Range<usize> {
        let end = self.text[self.caret..]
            .find('\n')
            .map_or(self.text.len(), |at| self.caret + at);

        line_start(&self.text, self.caret)..end
    }

    /// Where the character before the caret starts.
    fn before(&self) -> usize {
        let before = &self.text[line_start(&self.text, self.caret)..self.caret];
        let last = self.text[..self.caret].chars().next_back();
        let len = match last {
            // A newline or a tab is no grapheme to ratatui.
            Some(c) if c.is_control() => c.len_utf8(),
            _ => graphemes(before).last().unwrap_or_default(),
        };

        self.caret - len
    }

    /// Where the character after the caret ends.
    fn after(&self) -> usize {
        let after = &self.text[self.caret..self.line().end];
        let next = self.text[self.caret..].chars().next();
        let len = match next {
            Some(c) if c.is_control() => c.len_utf8(),
            _ => graphemes(after).next().unwrap_or_default(),
        };

        self.caret + len
    }

    fn word_before(&self) -> usize {
        let before = self.text[..self.caret].trim_end();
        before.trim_end_matches(|c: char| !c.is_whitespace()).len()
    }

    fn word_after(&self) -> usize {
        let after = &self.text[self.caret..];
        let word = after.len() - after.trim_start().len();
        let len = after[word..].find(char::is_whitespace);

        len.map_or(self.text.len(), |len| self.caret + word + len)
    }
}

/// Whether `key` stops typing.
pub(super) fn is_leaving(key: &KeyEvent) -> bool {
    let is_control = key.modifiers.contains(KeyModifiers::CONTROL);
    key.code == KeyCode::Esc || (is_control && key.code == KeyCode::Char('c'))
}

#[cfg(test)]
mod tests {
    use agent_filetree::keymap::KeySequence;
    use proptest::prelude::*;

    use super::*;

    const WIDTH: usize = 12;

    /// Types `keys`, in the keymap's notation.
    fn typed(text: &str, keys: &str) -> TextBox {
        let mut text_box = TextBox::new(text.to_owned());
        for key in keys.parse::<KeySequence>().unwrap().events() {
            text_box.press(&key, WIDTH);
        }

        text_box
    }

    /// The text with `|` where the caret is.
    fn shown(text_box: &TextBox) -> String {
        let mut shown = text_box.text.clone();
        shown.insert(text_box.caret, '|');
        shown
    }

    #[test]
    fn keys_edit_the_text_where_the_caret_is() {
        for (text, keys, expected) in [
            ("", "a<Space>b", "a b|"),
            ("ab", "<Left>x", "ax|b"),
            ("ab", "<CR>c", "ab\nc|"),
            ("ab", "<C-j>c", "ab\nc|"),
            ("ab", "<BS>", "a|"),
            ("a\nb", "<Left><BS>", "a|b"),
            ("ab", "<Left><Del>", "a|"),
            ("a\nb", "<Left><Left><Del>", "a|b"),
            ("one two", "<C-w>", "one |"),
            ("one two  ", "<C-w>", "one |"),
            ("a\none two", "<C-u>", "a\n|"),
            ("a\none two", "<C-a><C-k>", "a\n|"),
            ("é👩‍🚀", "<BS>", "é|"),
            ("é👩‍🚀", "<Left><Left>x", "x|é👩‍🚀"),
            ("é\t", "<BS>", "é|"),
            ("\té", "<Home><Right>x", "\tx|é"),
            ("é\u{a0}b", "<C-w>", "é\u{a0}|"),
            ("", "<BS><Del><Left><Right><C-w>", "|"),
        ] {
            assert_eq!(shown(&typed(text, keys)), expected, "{text:?} {keys}");
        }
    }

    #[test]
    fn keys_move_by_word_and_line() {
        for (keys, expected) in [
            ("<A-b>", "one two\nsix |ten"),
            ("<A-b><A-b>", "one two\n|six ten"),
            ("<A-b><A-b><A-b>", "one |two\nsix ten"),
            ("<C-a>", "one two\n|six ten"),
            ("<C-a><A-f>", "one two\nsix| ten"),
            ("<C-a><C-e>", "one two\nsix ten|"),
        ] {
            assert_eq!(shown(&typed("one two\nsix ten", keys)), expected, "{keys}");
        }
    }

    #[test]
    fn up_and_down_go_by_the_rows_on_screen_and_keep_the_column() {
        // Wraps after "words".
        let text = "a few words here\nx\nthe end";
        for (keys, expected) in [
            ("<Up>", "a few words here\nx|\nthe end"),
            ("<Up><Up>", "a few words here|\nx\nthe end"),
            ("<Up><Up><Up>", "a few w|ords here\nx\nthe end"),
            ("<Up><Up><Up><Up>", "|a few words here\nx\nthe end"),
            ("<Down>", "a few words here\nx\nthe end|"),
            ("<Up><Down>", "a few words here\nx\nthe end|"),
        ] {
            assert_eq!(shown(&typed(text, keys)), expected, "{keys}");
        }
    }

    #[test]
    fn the_caret_follows_the_spaces_typed_at_a_rows_end() {
        for (text, expected) in [
            ("", (0, 0)),
            ("a few words", (0, 11)),
            ("a few words ", (0, 12)),
            ("a few words h", (1, 1)),
            ("a\n", (1, 0)),
            ("\ta\tb", (0, 9)),
        ] {
            assert_eq!(
                TextBox::new(text.to_owned()).caret_at(WIDTH),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn control_s_saves_and_escape_leaves() {
        for (keys, expected) in [
            ("<C-s>", Typed::Pressed(EditorKey::Save)),
            ("<Esc>", Typed::Pressed(EditorKey::Leave)),
            ("<C-c>", Typed::Pressed(EditorKey::Leave)),
            ("<F5>", Typed::Ignored),
        ] {
            let key = keys
                .parse::<KeySequence>()
                .unwrap()
                .events()
                .next()
                .unwrap();
            assert_eq!(TextBox::default().press(&key, WIDTH), expected, "{keys}");
        }
    }

    proptest! {
        /// Any keys leave the caret between two characters, on a row the text has.
        #[test]
        fn the_caret_stays_in_the_text(
            text in prop::sample::select(vec!["", "\tlet é = 1;\n\t\tb\tc\u{a0}\n"]),
            keys in prop::collection::vec(0usize..18, 0..60),
        ) {
            const KEYS: [&str; 18] = [
                "a", "é", "👩‍🚀", "<Space>", "<CR>", "<BS>", "<Del>", "<Left>", "<Right>", "<Up>",
                "<Down>", "<C-w>", "<C-u>", "<C-k>", "<A-b>", "<A-f>", "<Tab>", "w",
            ];
            let mut text_box = TextBox::new(text.to_owned());
            for key in keys {
                let event = match KEYS[key].parse::<KeySequence>() {
                    Ok(keys) => keys.events().next().unwrap(),
                    Err(_) => continue,
                };
                if text_box.press(&event, WIDTH) == Typed::StepKind(Direction::Next) {
                    text_box.insert("\t");
                }

                prop_assert!(text_box.text.is_char_boundary(text_box.caret));
                let (row, column) = text_box.caret_at(WIDTH);
                prop_assert!(row < text_rows(&text_box.text, WIDTH).len());
                prop_assert!(column <= WIDTH);
            }
        }
    }
}
