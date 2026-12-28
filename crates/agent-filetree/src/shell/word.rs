//! What the shell makes of a line's words, as far as the line itself tells.

use std::collections::HashMap;

use brush_parser::ast;

/// The most words that one word, or one loop's list, is read as: a line can nest them.
const MAX_WORDS: usize = 64;

/// Linux's `PATH_MAX`: a longer value can be no path, and `s=$s$s` doubles one each time.
const LONGEST_PATH: usize = 4096;

/// The most bytes that all the variables hold, or that the words made of one word do. Each pipeline
/// copies the variables, and each word of a loop's body may repeat a long one for every value.
const MAX_HELD: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Word {
    pub text: String,
    pub form: Form,
}

/// Whether a word's text is what the program receives.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Form {
    #[default]
    Literal,
    /// Its first unquoted glob character is at this byte of the text.
    Glob(usize),
    /// The shell puts something else in its place, such as a command's output.
    Unknown,
}

/// The variables whose value the line tells, each with that value, or with every value that a loop
/// gives it in turn.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Variables(HashMap<String, Vec<Word>>);

impl Variables {
    /// Gives `name` each of `values` in turn, and returns whether all of them are known. When they
    /// are not, or there is no room for them, `name` is not known either.
    pub fn set(&mut self, name: &str, values: Vec<Word>) -> bool {
        self.forget(name);
        let held_bytes: usize = self.0.values().map(|values| total_bytes(values)).sum();
        let is_known = (1..=MAX_WORDS).contains(&values.len())
            && values.iter().all(|value| value.form != Form::Unknown)
            && held_bytes + total_bytes(&values) <= MAX_HELD;
        if is_known {
            self.0.insert(name.to_owned(), values);
        }

        is_known
    }

    /// Forgets each variable whose value is not the one it had in `earlier`.
    pub fn keep_unchanged_since(&mut self, earlier: &Self) {
        self.0
            .retain(|name, values| earlier.0.get(name) == Some(values));
    }

    pub fn forget(&mut self, name: &str) {
        self.0.remove(name);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The words the shell makes of `word`: one for each alternative in its braces, and one for each
    /// value of a loop's variable in it, as if the loop ran its command once with all of them.
    pub fn words(&self, word: &ast::Word) -> Vec<Word> {
        let words: Vec<Word> = alternatives(&word.value)
            .iter()
            .flat_map(|raw| self.values(raw))
            .take(MAX_WORDS + 1)
            .collect();

        if are_too_many(&words) {
            vec![Word::unknown(&word.value)]
        } else {
            words
        }
    }

    /// The word the shell makes of `word`, unknown when it makes several of it.
    pub fn word(&self, word: &ast::Word) -> Word {
        match self.words(word).as_slice() {
            [one] => one.clone(),
            _ => Word::unknown(&word.value),
        }
    }

    /// `raw` read once for each value of the loop's variable in it, without repeats, until
    /// they [are too many](are_too_many).
    fn values(&self, raw: &str) -> Vec<Word> {
        let only = |name: &str| match self.0.get(name)?.as_slice() {
            [value] => Some(value),
            _ => None,
        };
        let looped = raw
            .match_indices('$')
            .filter_map(|(at, dollar)| variable(&raw[at + dollar.len()..]))
            .filter_map(|(name, _)| self.0.get_key_value(name))
            .find(|(_, values)| values.len() > 1);

        // Another loop's variable in the same word stays unknown, or each pair of values would make
        // a word.
        let Some((looped, values)) = looped else {
            return vec![Word::read(raw, only)];
        };
        let mut words = Vec::new();
        for value in values {
            let word = Word::read(raw, |name| {
                if name == looped {
                    Some(value)
                } else {
                    only(name)
                }
            });
            if words.last() != Some(&word) {
                words.push(word);
            }
            if are_too_many(&words) {
                break;
            }
        }

        words
    }
}

impl Word {
    pub fn literal(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            form: Form::Literal,
        }
    }

    pub fn unknown(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            form: Form::Unknown,
        }
    }

    /// Reads `raw`, with what `value_of` knows in place of its variables, in one pass. The parser's
    /// own word reader recurses into expansions, and takes time exponential in how deep they nest.
    fn read<'a>(raw: &str, value_of: impl Fn(&str) -> Option<&'a Word>) -> Self {
        let mut read = Self::literal("");
        let mut unquoted = String::new();
        let mut quote = None;
        let mut chars = raw.chars();
        if raw.starts_with('~') {
            read.form = Form::Unknown;
        }

        while let Some(char) = chars.next() {
            let next = chars.clone().next();
            match (char, quote) {
                ('\\', None) => read.text.extend(chars.next().filter(|next| *next != '\n')),
                ('\\', Some('"')) => match next.filter(|next| "$`\"\\\n".contains(*next)) {
                    Some(escaped) => {
                        chars.next();
                        read.text.extend((escaped != '\n').then_some(escaped));
                    }
                    None => read.text.push(char),
                },
                (_, Some(open)) if char == open => quote = None,
                ('\'' | '"', None) => quote = Some(char),
                (_, Some('\'')) => read.text.push(char),
                _ => {
                    if char == '$'
                        && let Some((name, after)) = variable(chars.as_str())
                        && let Some(value) = value_of(name)
                        && (quote.is_some() || !value.may_split())
                        // What a glob matches with more text around it is not what it matches.
                        && (value.form == Form::Literal
                            || read.text.is_empty() && matches!(after, "" | "\""))
                    {
                        if read.text.len() + value.text.len() > LONGEST_PATH {
                            return Self::unknown(raw);
                        }
                        read.text.push_str(&value.text);
                        read.form = read.form.max(value.form);
                        chars = after.chars();
                        continue;
                    }

                    if starts_expansion(char, next, quote.is_some()) {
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

    /// Whether some shells make several words of this value outside quotes, or look files up by it.
    fn may_split(&self) -> bool {
        self.form == Form::Literal && self.text.contains([' ', '\t', '\n', '*', '?', '['])
    }

    /// Whether its text says which program runs.
    pub fn is_known_program(&self) -> bool {
        // A lone `[` or `[[` is the test command, not a glob.
        self.form == Form::Literal || matches!(self.text.as_str(), "[" | "[[")
    }
}

/// Whether `words`, made of one word, are more than it is read as. One alone never is: it is no
/// longer than the line and a path.
fn are_too_many(words: &[Word]) -> bool {
    words.len() > MAX_WORDS || words.len() > 1 && total_bytes(words) > MAX_HELD
}

fn total_bytes(words: &[Word]) -> usize {
    words
        .iter()
        .map(|word| size_of::<Word>() + word.text.len())
        .sum()
}

/// The name of the variable that a `$` before `rest` stands for, and what follows it. What does more
/// than give a variable's whole value comes back as a name that no variable has, or as `None`.
fn variable(rest: &str) -> Option<(&str, &str)> {
    if let Some(braced) = rest.strip_prefix('{') {
        return braced.split_once('}');
    }

    let end = rest.find(|c: char| !(c == '_' || c.is_ascii_alphanumeric()));
    let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
    // zsh reads an index or a modifier there.
    (!after.starts_with(['[', ':'])).then_some((name, after))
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

/// `raw` once for each alternative of its first `{a,b}`; `raw` alone when it has none, or holds
/// anything that could make the braces mean something else.
fn alternatives(raw: &str) -> Vec<String> {
    let split = || {
        let (before, rest) = raw.split_once('{')?;
        let (inside, after) = rest.split_once('}')?;
        let is_plain = !raw.contains(['\'', '"', '\\', '`'])
            && !before.ends_with('$')
            && inside.contains(',')
            && !inside.contains('{');

        is_plain.then_some((before, inside, after))
    };

    split().map_or_else(
        || vec![raw.to_owned()],
        |(before, inside, after)| {
            let each = inside.split(',').take(MAX_WORDS + 1);
            each.map(|one| format!("{before}{one}{after}")).collect()
        },
    )
}
