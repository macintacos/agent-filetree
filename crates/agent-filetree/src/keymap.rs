//! Key actions, the keys bound to them, and the vim notation keys are written in.

use std::borrow::Cow;
use std::fmt;
use std::num::NonZeroUsize;
use std::str::FromStr;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::de::{self, DeserializeSeed, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::config::{Config, unknown};

/// One key press: a crossterm key code and its modifiers. A `Char` key never carries `SHIFT`
/// (the char's case says it), and with `CONTROL` its char is lowercase. crossterm's `BackTab`
/// is stored as `Tab` with `SHIFT`, the key `<S-Tab>` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    code: KeyCode,
    modifiers: KeyModifiers,
}

impl Key {
    fn new(code: KeyCode, mut modifiers: KeyModifiers) -> Self {
        let code = match code {
            KeyCode::BackTab => {
                modifiers |= KeyModifiers::SHIFT;
                KeyCode::Tab
            }
            KeyCode::Char(c) if modifiers.contains(KeyModifiers::CONTROL) => {
                KeyCode::Char(c.to_ascii_lowercase())
            }
            KeyCode::Char(c) if modifiers.contains(KeyModifiers::SHIFT) => {
                KeyCode::Char(c.to_ascii_uppercase())
            }
            code => code,
        };
        if matches!(code, KeyCode::Char(_)) {
            modifiers.remove(KeyModifiers::SHIFT);
        }
        Self { code, modifiers }
    }

    /// The `<…>` notation's inside: modifier prefixes, then a key name.
    fn from_bracketed(inside: &str) -> Option<Self> {
        let mut modifiers = KeyModifiers::NONE;
        let mut name = inside;
        while let Some((prefix, rest)) = name.split_once('-')
            && !rest.is_empty()
        {
            modifiers |= match prefix.to_ascii_lowercase().as_str() {
                "c" => KeyModifiers::CONTROL,
                "a" | "m" => KeyModifiers::ALT,
                "s" => KeyModifiers::SHIFT,
                _ => return None,
            };
            name = rest;
        }

        let mut chars = name.chars();
        let code = match (chars.next(), chars.next()) {
            (Some(c), None) => KeyCode::Char(c),
            _ => named_code(name)?,
        };

        Some(Self::new(code, modifiers))
    }
}

/// Key names inside `<…>`. A code's first name is the one `Display` writes; the rest are aliases.
const NAMED: &[(&str, KeyCode)] = &[
    ("Esc", KeyCode::Esc),
    ("CR", KeyCode::Enter),
    ("Enter", KeyCode::Enter),
    ("Return", KeyCode::Enter),
    ("Tab", KeyCode::Tab),
    ("BS", KeyCode::Backspace),
    ("Backspace", KeyCode::Backspace),
    ("Del", KeyCode::Delete),
    ("Delete", KeyCode::Delete),
    ("Space", KeyCode::Char(' ')),
    ("lt", KeyCode::Char('<')),
    ("Up", KeyCode::Up),
    ("Down", KeyCode::Down),
    ("Left", KeyCode::Left),
    ("Right", KeyCode::Right),
    ("Home", KeyCode::Home),
    ("End", KeyCode::End),
    ("PageUp", KeyCode::PageUp),
    ("PageDown", KeyCode::PageDown),
    ("Insert", KeyCode::Insert),
];

fn named_code(name: &str) -> Option<KeyCode> {
    NAMED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|&(_, code)| code)
        .or_else(|| {
            let n = name.strip_prefix(['f', 'F'])?.parse().ok()?;
            (1..=12).contains(&n).then_some(KeyCode::F(n))
        })
}

fn key_name(code: KeyCode) -> Option<Cow<'static, str>> {
    NAMED
        .iter()
        .find(|&&(_, c)| c == code)
        .map(|&(name, _)| name.into())
        .or_else(|| match code {
            KeyCode::F(n) => Some(format!("F{n}").into()),
            KeyCode::Char(c) => Some(c.to_string().into()),
            _ => None,
        })
}

impl From<&KeyEvent> for Key {
    fn from(event: &KeyEvent) -> Self {
        Self::new(event.code, event.modifiers)
    }
}

impl Key {
    fn label(&self, enter: &str) -> String {
        let name = match self.code {
            KeyCode::Char(' ') => "space".to_owned(),
            KeyCode::Char(c) => c.to_string(),
            KeyCode::Enter => enter.to_owned(),
            // Only a key event can carry a code with no notation, and those are never displayed.
            code => key_name(code).unwrap_or(Cow::Borrowed("?")).to_lowercase(),
        };

        let prefixes = [
            (KeyModifiers::CONTROL, "^"),
            (KeyModifiers::ALT, "alt-"),
            (KeyModifiers::SHIFT, "shift-"),
        ];
        prefixes
            .into_iter()
            .filter(|&(modifier, _)| self.modifiers.contains(modifier))
            .map(|(_, prefix)| prefix)
            .chain([name.as_str()])
            .collect()
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if let KeyCode::Char(c) = self.code
            && self.modifiers.is_empty()
            && !matches!(c, ' ' | '<')
        {
            return write!(f, "{c}");
        }
        // Only a key event can carry a code with no notation, and those are never displayed.
        let name = key_name(self.code).unwrap_or(Cow::Borrowed("?"));

        let prefixes = [
            (KeyModifiers::CONTROL, "C-"),
            (KeyModifiers::ALT, "A-"),
            (KeyModifiers::SHIFT, "S-"),
        ];
        f.write_str("<")?;
        for (modifier, prefix) in prefixes {
            if self.modifiers.contains(modifier) {
                f.write_str(prefix)?;
            }
        }
        write!(f, "{name}>")
    }
}

/// Keys pressed in order, such as `gg`, bound to one action.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeySequence(Vec<Key>);

impl FromStr for KeySequence {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.is_empty() {
            return Err("a key sequence can't be empty".to_owned());
        }

        let mut keys = Vec::new();
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            if c.is_control() {
                return Err(format!(
                    "write {c:?} as a named key such as `<Tab>` or `<Esc>`"
                ));
            }
            if c != '<' {
                keys.push(Key::new(KeyCode::Char(c), KeyModifiers::NONE));
                rest = &rest[c.len_utf8()..];
                continue;
            }
            let Some((inside, after)) = rest[1..].split_once('>') else {
                return Err(format!("`{rest}` has no closing `>`"));
            };
            keys.push(
                Key::from_bracketed(inside).ok_or_else(|| format!("unknown key `<{inside}>`"))?,
            );
            rest = after;
        }

        Ok(Self(keys))
    }
}

impl KeySequence {
    /// One key event per key, in the keymap's normalized form, which `Key::from` reads back
    /// unchanged.
    pub fn events(&self) -> impl Iterator<Item = KeyEvent> + '_ {
        self.0
            .iter()
            .map(|key| KeyEvent::new(key.code, key.modifiers))
    }
}

impl KeySequence {
    /// The keys as they read on a keyboard, in fewer cells than their notation: `^d` for `<C-d>`,
    /// `space` for `<Space>`, and `enter` for `<CR>`.
    #[must_use]
    pub fn label(&self, enter: &str) -> String {
        self.0.iter().map(|key| key.label(enter)).collect()
    }
}

impl fmt::Display for KeySequence {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|key| write!(f, "{key}"))
    }
}

impl<'de> Deserialize<'de> for KeySequence {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// Something the companion does on a key press, registered by the feature module that does it.
#[derive(Debug, PartialEq, Eq)]
pub struct Action {
    /// Its name in the config file's `[keymap]` table.
    pub name: &'static str,
    /// The keys bound to it when the config file doesn't remap it, in vim notation.
    pub default_keys: &'static [&'static str],
    /// What it does, as the docs word it and the keys sheet's filter finds it, such as "move down".
    pub description: &'static str,
}

/// Where a binding's keys apply. The same keys may be bound once in each layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    /// Everywhere the keymap is read, the feed included.
    Base,
    /// Only while the feed holds the keys, where they win over the base layer's.
    Feed,
    /// Only during a review, where they win over the base layer's.
    Review,
}

/// The actions that have keys only in one place, where those win over the same keys bound to any
/// other action.
#[derive(Debug, Clone, Copy, Default)]
pub struct OnlyIn<'a> {
    /// While the feed holds the keys, through [`Keymap::press_in_feed`].
    pub feed: &'a [&'static Action],
    /// During a review, through [`Keymap::press_in_review`].
    pub review: &'a [&'static Action],
}

impl OnlyIn<'_> {
    fn layer_of(self, action: &'static Action) -> Layer {
        if self.feed.contains(&action) {
            Layer::Feed
        } else if self.review.contains(&action) {
            Layer::Review
        } else {
            Layer::Base
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Binding {
    action: &'static Action,
    layer: Layer,
    keys: Vec<KeySequence>,
}

/// How far typed keys match a bound sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Match {
    /// They are the whole of this action's sequence.
    Complete(&'static Action),
    /// They start a longer sequence.
    Partial,
}

/// Every registered action and the key sequences bound to it.
#[derive(Debug, PartialEq, Eq)]
pub struct Keymap {
    bindings: Vec<Binding>,
}

impl Keymap {
    /// Binds `actions` to their default keys, then applies the `[keymap]` table: each entry
    /// replaces that action's keys. The actions `only_in` names fire only there.
    ///
    /// # Errors
    ///
    /// When the file is not TOML, or `[keymap]` names an unknown action or a bad key; when one bound
    /// sequence equals or starts another that works in the same place; when one starts with a count
    /// digit `1`–`9`, or has `<Esc>` after its first key.
    ///
    /// # Panics
    ///
    /// When a registered action's default key doesn't parse, or two actions share a name.
    pub fn load(
        config: &mut Config,
        actions: &[&'static Action],
        only_in: OnlyIn<'_>,
    ) -> Result<Self, toml::de::Error> {
        let mut bindings: Vec<_> = actions
            .iter()
            .map(|&action| {
                let default_keys = action.default_keys.iter().map(|text| {
                    text.parse().unwrap_or_else(|e| {
                        panic!(
                            "action `{}` should have valid default keys: {e}",
                            action.name
                        )
                    })
                });
                Binding {
                    action,
                    layer: only_in.layer_of(action),
                    keys: default_keys.collect(),
                }
            })
            .collect();

        for (i, action) in actions.iter().enumerate() {
            assert!(
                actions[..i].iter().all(|other| other.name != action.name),
                "action `{}` registered twice",
                action.name
            );
        }

        let mut remapped = Vec::new();
        let overrides = Overrides {
            bindings: &mut bindings,
            remapped: &mut remapped,
        };
        config.section_with("keymap", overrides)?;

        for layer in [Layer::Base, Layer::Feed, Layer::Review] {
            let in_layer = bindings.iter().filter(|binding| binding.layer == layer);
            check_conflicts(in_layer, &remapped).map_err(de::Error::custom)?;
        }

        Ok(Self { bindings })
    }

    /// Every registered action in registration order, with the keys bound to it.
    pub fn bindings(&self) -> impl Iterator<Item = (&'static Action, &[KeySequence])> {
        self.bindings
            .iter()
            .map(|binding| (binding.action, binding.keys.as_slice()))
    }

    /// Feeds one key press into `pending`, returning the action whose sequence it completes,
    /// never one that has keys only in one place.
    ///
    /// Digits typed while no key is pending build a count (`0` only continues one). A key that
    /// continues no bound sequence drops the pending keys and count, then is tried on its own.
    /// `<Esc>` after pending keys or a count only cancels them, as in vim.
    pub fn press(&self, pending: &mut Pending, event: &KeyEvent) -> Option<Fired> {
        self.press_in(&[Layer::Base], pending, event)
    }

    /// [`Self::press`] while the feed holds the keys: a feed-only action's keys win over the
    /// same keys bound to any other action.
    pub fn press_in_feed(&self, pending: &mut Pending, event: &KeyEvent) -> Option<Fired> {
        self.press_in(&[Layer::Feed, Layer::Base], pending, event)
    }

    /// [`Self::press`] during a review, whose own actions' keys win over the same keys bound to
    /// any other action.
    pub fn press_in_review(&self, pending: &mut Pending, event: &KeyEvent) -> Option<Fired> {
        self.press_in(&[Layer::Review, Layer::Base], pending, event)
    }

    /// Matches a press against `layers` in turn: the first with a sequence the pending keys
    /// complete or continue takes it.
    fn press_in(&self, layers: &[Layer], pending: &mut Pending, event: &KeyEvent) -> Option<Fired> {
        if event.code == KeyCode::Esc && !pending.is_empty() {
            *pending = Pending::default();
            return None;
        }

        let key = Key::from(event);

        if pending.keys.is_empty()
            && let Some(digit) = count_digit(key, pending.count)
        {
            let count = pending.count.map_or(0, NonZeroUsize::get);
            pending.count = NonZeroUsize::new(count.saturating_mul(10).saturating_add(digit));
            return None;
        }

        pending.keys.push(key);
        let matched = layers
            .iter()
            .find_map(|&layer| self.match_in(layer, &pending.keys));
        match matched {
            Some(Match::Complete(action)) => {
                let count = pending.count;
                *pending = Pending::default();
                Some(Fired { action, count })
            }
            Some(Match::Partial) => None,
            None => {
                let retry = pending.keys.len() > 1;
                *pending = Pending::default();
                if retry {
                    self.press_in(layers, pending, event)
                } else {
                    None
                }
            }
        }
    }

    /// What `typed` comes to among `layer`'s sequences; `None` when it starts none of them.
    fn match_in(&self, layer: Layer, typed: &[Key]) -> Option<Match> {
        let mut bindings = self
            .bindings
            .iter()
            .filter(|binding| binding.layer == layer);
        if let Some(binding) = bindings
            .clone()
            .find(|binding| binding.keys.iter().any(|keys| keys.0 == typed))
        {
            return Some(Match::Complete(binding.action));
        }

        bindings
            .any(|binding| binding.keys.iter().any(|keys| keys.0.starts_with(typed)))
            .then_some(Match::Partial)
    }

    /// The keys bound to `action`; empty when it is unbound or unregistered.
    #[must_use]
    pub fn keys(&self, action: &Action) -> &[KeySequence] {
        self.bindings
            .iter()
            .find(|binding| binding.action == action)
            .map_or(&[], |binding| &binding.keys)
    }

    /// Whether `event` alone is one of the key sequences bound to `action`.
    #[must_use]
    pub fn binds_key(&self, action: &Action, event: &KeyEvent) -> bool {
        self.keys(action)
            .iter()
            .any(|keys| keys.0 == [Key::from(event)])
    }
}

/// Keys typed so far toward a sequence, and the count typed before them.
#[derive(Debug, Default)]
pub struct Pending {
    count: Option<NonZeroUsize>,
    keys: Vec<Key>,
}

impl Pending {
    /// Whether no key and no count is waiting.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count.is_none() && self.keys.is_empty()
    }
}

/// An action to perform, with the count typed before it.
#[derive(Debug, PartialEq, Eq)]
pub struct Fired {
    /// The action to perform.
    pub action: &'static Action,
    /// The count typed before it; `None` when none was.
    pub count: Option<NonZeroUsize>,
}

/// The digit `key` adds to `count`: `1`–`9` start one, and `0` only continues one.
fn count_digit(key: Key, count: Option<NonZeroUsize>) -> Option<usize> {
    let KeyCode::Char(c) = key.code else {
        return None;
    };
    let digit = usize::try_from(c.to_digit(10)?).ok()?;

    (key.modifiers.is_empty() && (digit != 0 || count.is_some())).then_some(digit)
}

/// Rejects a sequence that another one equals or starts, since the longer could never fire,
/// one starting with `1`–`9`, which types a count instead, and one with `<Esc>` after its first
/// key, which cancels instead. `remapped` names the actions the config file binds.
fn check_conflicts<'b>(
    bindings: impl Iterator<Item = &'b Binding>,
    remapped: &[&str],
) -> Result<(), String> {
    let bound: Vec<_> = bindings
        .flat_map(|binding| {
            binding
                .keys
                .iter()
                .map(move |keys| (binding.action.name, keys))
        })
        .collect();

    for (i, &(name, keys)) in bound.iter().enumerate() {
        if keys
            .0
            .first()
            .and_then(|&key| count_digit(key, None))
            .is_some()
        {
            return Err(format!(
                "`{name}` key `{keys}` starts with a digit, which types a count"
            ));
        }
        if keys.0.iter().skip(1).any(|key| key.code == KeyCode::Esc) {
            return Err(format!(
                "`{name}` key `{keys}` has `<Esc>` after its first key, which cancels the sequence"
            ));
        }
        for &(other_name, other_keys) in &bound[i + 1..] {
            let fix = || clash_fix(name, other_name, remapped);
            if keys == other_keys {
                return Err(format!(
                    "`{name}` and `{other_name}` are both bound to `{keys}`. {}",
                    fix()
                ));
            }
            let (short, long) = if keys.0.len() < other_keys.0.len() {
                ((name, keys), (other_name, other_keys))
            } else {
                ((other_name, other_keys), (name, keys))
            };
            if long.1.0.starts_with(&short.1.0) {
                return Err(format!(
                    "`{}` key `{}` starts `{}` key `{}`, so `{}` could never fire. {}",
                    short.0,
                    short.1,
                    long.0,
                    long.1,
                    long.1,
                    fix()
                ));
            }
        }
    }

    Ok(())
}

/// What to change under `[keymap]` when keys of actions `a` and `b` clash.
fn clash_fix(a: &str, b: &str, remapped: &[&str]) -> String {
    if a == b {
        return format!("Under `[keymap]`, take one of them out of `{a}`.");
    }

    let (theirs, default) = match (remapped.contains(&a), remapped.contains(&b)) {
        (true, false) => (a, b),
        (false, true) => (b, a),
        _ => return "Under `[keymap]`, give either one another key.".to_owned(),
    };

    format!(
        "Under `[keymap]`, give `{theirs}` another key, or free the default with `{default} = []`."
    )
}

/// Writes each `[keymap]` entry over its action's default keys, noting which actions it names.
struct Overrides<'b> {
    bindings: &'b mut [Binding],
    remapped: &'b mut Vec<&'static str>,
}

impl<'de> DeserializeSeed<'de> for Overrides<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Overrides<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a table of actions and their keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(i) = map.next_key_seed(ActionName(&*self.bindings))? {
            self.bindings[i].keys = map.next_value()?;
            self.remapped.push(self.bindings[i].action.name);
        }
        Ok(())
    }
}

/// An action's name, deserialized to its binding's index.
struct ActionName<'b>(&'b [Binding]);

impl<'de> DeserializeSeed<'de> for ActionName<'_> {
    type Value = usize;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<usize, D::Error> {
        let name = String::deserialize(deserializer)?;
        self.0
            .iter()
            .position(|binding| binding.action.name == name)
            .ok_or_else(|| {
                let names: Vec<_> = self.0.iter().map(|binding| binding.action.name).collect();
                unknown("action", &name, &names)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIT: Action = Action {
        name: "quit",
        default_keys: &["q", "<C-c>"],
        description: "quit",
    };
    const TOP: Action = Action {
        name: "top",
        default_keys: &["gg"],
        description: "go to the first row",
    };

    fn press_all(keymap: &Keymap, pending: &mut Pending, text: &str) -> Option<Fired> {
        let mut last = None;
        for event in seq(text).events() {
            last = keymap.press(pending, &event);
        }
        last
    }

    #[test]
    fn a_key_is_labelled_as_a_keyboard_labels_it() {
        for (notation, label) in [
            ("gg", "gg"),
            ("<C-d>", "^d"),
            ("<C-w>+", "^w+"),
            ("<CR>", "enter"),
            ("<Space>", "space"),
            ("<S-Tab>", "shift-tab"),
            ("<C-A-x>", "^alt-x"),
            ("<lt><lt>", "<<"),
        ] {
            let keys: KeySequence = notation.parse().unwrap();
            assert_eq!(keys.label("enter"), label, "{notation}");
        }
    }

    #[test]
    fn press_matches_the_events_a_terminal_sends() {
        let cases = [
            ("", KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            (
                "[keymap]\nquit = [\"G\"]\n",
                KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            ),
            (
                "[keymap]\nquit = [\"<S-Tab>\"]\n",
                KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
            ),
        ];
        for case @ (config, event) in cases {
            let keymap = keymap(config).unwrap();

            let fired = keymap.press(&mut Pending::default(), &event);

            assert_eq!(fired, Some(self::fired(&QUIT, None)), "{case:?}");
        }
    }

    fn fired(action: &'static Action, count: Option<usize>) -> Fired {
        Fired {
            action,
            count: count.and_then(NonZeroUsize::new),
        }
    }

    #[test]
    fn sequences_fire_on_their_last_key() {
        let keymap = keymap("").unwrap();

        let mut pending = Pending::default();
        assert_eq!(press_all(&keymap, &mut pending, "g"), None);
        assert_eq!(pending.keys, [seq("g").0[0]]);

        let cases = [
            ("gg", Some(fired(&TOP, None))),
            ("gx", None),
            ("g<C-c>", Some(fired(&QUIT, None))),
        ];
        for (text, expected) in cases {
            let mut pending = Pending::default();
            assert_eq!(press_all(&keymap, &mut pending, text), expected, "{text}");
            assert!(pending.keys.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_count_prefixes_the_action() {
        let keymap = keymap("").unwrap();
        let cases = [
            ("5gg", fired(&TOP, Some(5))),
            ("12gg", fired(&TOP, Some(12))),
            ("0gg", fired(&TOP, None)),
            ("5<Esc>gg", fired(&TOP, None)),
        ];
        for (text, expected) in cases {
            let mut pending = Pending::default();
            assert_eq!(
                press_all(&keymap, &mut pending, text),
                Some(expected),
                "{text}"
            );
        }

        let mut pending = Pending::default();
        assert_eq!(press_all(&keymap, &mut pending, "0"), None);
        assert_eq!(pending.count, None);
    }

    #[test]
    fn an_esc_after_pending_keys_or_a_count_only_cancels_them() {
        const CLEAR: Action = Action {
            name: "clear",
            default_keys: &["<Esc>"],
            description: "clear",
        };
        let keymap =
            Keymap::load(&mut Config::new(""), &[&TOP, &CLEAR], OnlyIn::default()).unwrap();

        for text in ["g<Esc>", "5<Esc>"] {
            let mut pending = Pending::default();
            assert_eq!(press_all(&keymap, &mut pending, text), None, "{text}");
            assert!(pending.keys.is_empty() && pending.count.is_none(), "{text}");
        }
        assert_eq!(
            press_all(&keymap, &mut Pending::default(), "<Esc>"),
            Some(fired(&CLEAR, None))
        );
    }

    #[test]
    fn a_huge_count_saturates() {
        let keymap = keymap("").unwrap();
        let mut pending = Pending::default();
        let text = format!("{}gg", "9".repeat(40));
        assert_eq!(
            press_all(&keymap, &mut pending, &text),
            Some(fired(&TOP, Some(usize::MAX)))
        );
    }

    #[test]
    fn a_clash_names_both_actions_and_says_how_to_fix_it() {
        let cases = [
            (
                "quit = [\"gg\"]",
                "`quit` and `top` are both bound to `gg`. \
                 Under `[keymap]`, give `quit` another key, or free the default with `top = []`.",
            ),
            (
                "top = [\"q\"]",
                "`quit` and `top` are both bound to `q`. \
                 Under `[keymap]`, give `top` another key, or free the default with `quit = []`.",
            ),
            (
                "quit = [\"g\"]",
                "`quit` key `g` starts `top` key `gg`, so `gg` could never fire. \
                 Under `[keymap]`, give `quit` another key, or free the default with `top = []`.",
            ),
            (
                "quit = [\"x\"]\ntop = [\"x\"]",
                "`quit` and `top` are both bound to `x`. \
                 Under `[keymap]`, give either one another key.",
            ),
            (
                "quit = [\"x\", \"xy\"]",
                "`quit` key `x` starts `quit` key `xy`, so `xy` could never fire. \
                 Under `[keymap]`, take one of them out of `quit`.",
            ),
        ];
        for (config, expected) in cases {
            let message = keymap(&format!("[keymap]\n{config}\n"))
                .unwrap_err()
                .to_string();

            assert_eq!(message.trim_end(), expected, "{config}");
        }
    }

    #[test]
    fn esc_after_the_first_key_of_a_sequence_is_an_error() {
        let message = keymap("[keymap]\nquit = [\"g<Esc>\"]\n")
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("`quit`") && message.contains("<Esc>"),
            "{message}"
        );
    }

    #[test]
    fn a_sequence_starting_with_a_digit_is_an_error() {
        let message = keymap("[keymap]\nquit = [\"5x\"]\n")
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("`quit`") && message.contains("count"),
            "{message}"
        );
    }

    #[test]
    fn bindings_list_every_action_in_registration_order() {
        let listed = |keymap: &Keymap| -> Vec<(&str, Vec<String>)> {
            keymap
                .bindings()
                .map(|(action, keys)| (action.name, shown(keys)))
                .collect()
        };

        let defaults = keymap("").unwrap();
        assert_eq!(
            listed(&defaults),
            [
                ("quit", vec!["q".to_owned(), "<C-c>".to_owned()]),
                ("top", vec!["gg".to_owned()]),
            ]
        );

        let remapped = keymap("[keymap]\nquit = []\ntop = [\"t\"]\n").unwrap();
        assert_eq!(
            listed(&remapped),
            [("quit", vec![]), ("top", vec!["t".to_owned()])]
        );
    }

    #[test]
    fn binds_key_matches_single_key_sequences_only() {
        const REGEX: Action = Action {
            name: "regex",
            default_keys: &["<C-r>", "gr"],
            description: "toggle regex",
        };
        let keymap =
            Keymap::load(&mut Config::new(""), &[&QUIT, &REGEX], OnlyIn::default()).unwrap();
        let event = |text: &str| seq(text).events().next().unwrap();

        assert!(keymap.binds_key(&REGEX, &event("<C-r>")));
        assert!(!keymap.binds_key(&REGEX, &event("g")));
        assert!(!keymap.binds_key(&TOP, &event("g")));
    }

    #[test]
    fn a_sequence_types_its_own_key_events() {
        let sequence = seq("<C-d>G");
        let keys: Vec<Key> = sequence.events().map(|event| Key::from(&event)).collect();
        assert_eq!(keys, sequence.0);
    }

    fn seq(text: &str) -> KeySequence {
        text.parse().unwrap()
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Key {
        Key { code, modifiers }
    }

    fn keymap(text: &str) -> Result<Keymap, toml::de::Error> {
        Keymap::load(&mut Config::new(text), &[&QUIT, &TOP], OnlyIn::default())
    }

    const PEEK: Action = Action {
        name: "peek",
        default_keys: &["gg"],
        description: "peek",
    };

    /// `quit` and `top` everywhere, and `peek` only in the feed.
    fn keymap_with_peek(text: &str) -> Result<Keymap, toml::de::Error> {
        let only_in = OnlyIn {
            feed: &[&PEEK],
            ..OnlyIn::default()
        };
        Keymap::load(&mut Config::new(text), &[&QUIT, &TOP, &PEEK], only_in)
    }

    type PressIn = fn(&Keymap, &mut Pending, &KeyEvent) -> Option<Fired>;

    /// The action that `keys`, pressed one by one through `press`, end on.
    fn fires(keymap: &Keymap, press: PressIn, keys: &str) -> Option<&'static Action> {
        let mut pending = Pending::default();
        let mut last = None;
        for event in seq(keys).events() {
            last = press(keymap, &mut pending, &event);
        }

        last.map(|fired| fired.action)
    }

    #[test]
    fn a_feed_only_action_takes_its_keys_in_the_feed_alone() {
        let cases = [
            ("", "gg", Some(&PEEK), Some(&TOP)),
            ("", "q", Some(&QUIT), Some(&QUIT)),
            ("peek = [\"gx\"]", "gg", Some(&TOP), Some(&TOP)),
            ("peek = [\"gx\"]", "gx", Some(&PEEK), None),
            ("peek = [\"g\"]", "g", Some(&PEEK), None),
            ("peek = [\"qq\"]", "q", None, Some(&QUIT)),
            ("peek = []", "gg", Some(&TOP), Some(&TOP)),
        ];
        for case @ (config, keys, in_feed, elsewhere) in cases {
            let keymap = keymap_with_peek(&format!("[keymap]\n{config}\n")).unwrap();
            let fires = |press| fires(&keymap, press, keys);

            assert_eq!(fires(Keymap::press_in_feed), in_feed, "{case:?}");
            assert_eq!(fires(Keymap::press), elsewhere, "{case:?}");
        }
    }

    #[test]
    fn a_review_only_action_takes_its_keys_in_a_review_alone() {
        let only_in = OnlyIn {
            review: &[&PEEK],
            ..OnlyIn::default()
        };
        let keymap = Keymap::load(&mut Config::new(""), &[&QUIT, &TOP, &PEEK], only_in).unwrap();
        let cases: [(PressIn, _, _); 5] = [
            (Keymap::press_in_review, "gg", &PEEK),
            (Keymap::press_in_review, "q", &QUIT),
            (Keymap::press_in_feed, "gg", &TOP),
            (Keymap::press, "gg", &TOP),
            (Keymap::press, "q", &QUIT),
        ];

        for (press, keys, expected) in cases {
            assert_eq!(fires(&keymap, press, keys), Some(expected), "{keys}");
        }
    }

    #[test]
    fn a_feed_only_key_is_still_checked() {
        for (config, expected) in [
            ("peek = [\"5x\"]", "count"),
            ("peek = [\"x\", \"xy\"]", "could never fire"),
        ] {
            let message = keymap_with_peek(&format!("[keymap]\n{config}\n"))
                .unwrap_err()
                .to_string();
            assert!(
                message.contains("`peek`") && message.contains(expected),
                "{message}"
            );
        }
    }

    fn shown(keys: &[KeySequence]) -> Vec<String> {
        keys.iter().map(ToString::to_string).collect()
    }

    const CANONICAL: &[&str] = &[
        "q", "G", "gg", "<C-c>", "<A-x>", "<F5>", "<C-A-x>", "<S-Tab>",
    ];

    #[test]
    fn parses_key_notation() {
        use KeyCode::{Char, Enter, Esc, F};
        let none = KeyModifiers::NONE;
        let ctrl = KeyModifiers::CONTROL;
        let alt = KeyModifiers::ALT;
        let cases = [
            ("q", vec![key(Char('q'), none)]),
            ("G", vec![key(Char('G'), none)]),
            ("gg", vec![key(Char('g'), none), key(Char('g'), none)]),
            ("<C-c>", vec![key(Char('c'), ctrl)]),
            ("<C-C>", vec![key(Char('c'), ctrl)]),
            ("<S-a>", vec![key(Char('A'), none)]),
            ("<Esc>", vec![key(Esc, none)]),
            ("<cr>", vec![key(Enter, none)]),
            ("<CR>", vec![key(Enter, none)]),
            ("<Space>", vec![key(Char(' '), none)]),
            (" ", vec![key(Char(' '), none)]),
            ("<lt>", vec![key(Char('<'), none)]),
            ("<A-x>", vec![key(Char('x'), alt)]),
            ("<M-x>", vec![key(Char('x'), alt)]),
            ("<F5>", vec![key(F(5), none)]),
            ("<C-A-x>", vec![key(Char('x'), ctrl | alt)]),
            ("<S-Tab>", vec![key(KeyCode::Tab, KeyModifiers::SHIFT)]),
        ];
        for (text, keys) in cases {
            assert_eq!(text.parse::<KeySequence>(), Ok(KeySequence(keys)), "{text}");
        }
    }

    #[test]
    fn rejects_bad_key_notation() {
        for text in ["", "<", "<C-", "<Nope>", "<>", "<X-a>", "\t"] {
            assert!(text.parse::<KeySequence>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn notation_round_trips() {
        for text in CANONICAL {
            assert_eq!(seq(text).to_string(), *text);
        }
        for &(name, code) in NAMED {
            let text = format!("<{name}>");
            let canonical = Key::new(code, KeyModifiers::NONE).to_string();
            assert_eq!(seq(&text).to_string(), canonical, "{text}");
            assert_eq!(seq(&canonical).to_string(), canonical, "{text}");
        }
        assert_eq!(seq("<cr>").to_string(), "<CR>");
    }

    #[test]
    #[should_panic(expected = "registered twice")]
    fn a_duplicate_action_name_panics() {
        let again = Action {
            name: "quit",
            default_keys: &[],
            description: "quit",
        };
        let again: &'static Action = Box::leak(Box::new(again));
        let _ = Keymap::load(&mut Config::new(""), &[&QUIT, again], OnlyIn::default());
    }

    #[test]
    fn defaults_apply_without_a_keymap_section() {
        let keymap = keymap("").unwrap();
        assert_eq!(shown(keymap.keys(&QUIT)), ["q", "<C-c>"]);
        assert_eq!(shown(keymap.keys(&TOP)), ["gg"]);
    }

    #[test]
    fn an_override_replaces_the_default_keys() {
        let keymap = keymap("[keymap]\nquit = [\"x\", \"<C-q>\"]\n").unwrap();
        assert_eq!(shown(keymap.keys(&QUIT)), ["x", "<C-q>"]);
        assert_eq!(shown(keymap.keys(&TOP)), ["gg"]);

        let unbound = self::keymap("[keymap]\nquit = []\n").unwrap();
        assert_eq!(unbound.keys(&QUIT), []);
    }

    #[test]
    fn an_unknown_action_is_an_error_with_its_line() {
        let message = keymap("[keymap]\nquit = [\"x\"]\nqiut = [\"y\"]\n")
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("line 3") && message.contains("qiut"),
            "{message}"
        );
        assert!(
            message.contains("expected one of `quit`, `top`"),
            "{message}"
        );
    }

    #[test]
    fn a_bad_key_is_an_error_with_its_line() {
        let message = keymap("[keymap]\nquit = [\"<C-\"]\n")
            .unwrap_err()
            .to_string();
        assert!(message.contains("line 2"), "{message}");
    }
}
