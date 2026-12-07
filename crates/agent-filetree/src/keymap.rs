//! Key actions, the keys bound to them, and the vim notation keys are written in.

use std::fmt;
use std::str::FromStr;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::de::{self, DeserializeSeed, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::config::Config;

/// One key press: a crossterm key code and its modifiers. A `Char` key never carries `SHIFT`
/// (the char's case says it), and with `CONTROL` its char is lowercase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    code: KeyCode,
    modifiers: KeyModifiers,
}

impl Key {
    fn new(code: KeyCode, mut modifiers: KeyModifiers) -> Self {
        let code = match code {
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
            _ => named_code(&name.to_ascii_lowercase())?,
        };

        Some(Self::new(code, modifiers))
    }
}

fn named_code(name: &str) -> Option<KeyCode> {
    Some(match name {
        "esc" => KeyCode::Esc,
        "cr" | "enter" | "return" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "bs" | "backspace" => KeyCode::Backspace,
        "space" => KeyCode::Char(' '),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "del" | "delete" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "lt" => KeyCode::Char('<'),
        _ => {
            let n = name.strip_prefix('f')?.parse().ok()?;
            return (1..=12).contains(&n).then_some(KeyCode::F(n));
        }
    })
}

impl From<&KeyEvent> for Key {
    fn from(event: &KeyEvent) -> Self {
        Self::new(event.code, event.modifiers)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let name = match self.code {
            KeyCode::Char(' ') => "Space".to_owned(),
            KeyCode::Char('<') => "lt".to_owned(),
            KeyCode::Char(c) if self.modifiers.is_empty() => return write!(f, "{c}"),
            KeyCode::Char(c) => c.to_string(),
            KeyCode::Esc => "Esc".to_owned(),
            KeyCode::Enter => "CR".to_owned(),
            KeyCode::Tab => "Tab".to_owned(),
            KeyCode::Backspace => "BS".to_owned(),
            KeyCode::Delete => "Del".to_owned(),
            KeyCode::F(n) => format!("F{n}"),
            code => format!("{code:?}"),
        };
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
}

/// Every registered action and the key sequences bound to it.
#[derive(Debug, PartialEq, Eq)]
pub struct Keymap {
    bindings: Vec<(&'static Action, Vec<KeySequence>)>,
}

impl Keymap {
    /// Binds `actions` to their default keys, then applies the `[keymap]` table: each entry
    /// replaces that action's keys.
    ///
    /// # Errors
    ///
    /// When the file is not TOML, or `[keymap]` names an unknown action or a bad key.
    ///
    /// # Panics
    ///
    /// When a registered action's default key doesn't parse.
    pub fn load(config: &mut Config, actions: &[&'static Action]) -> Result<Self, toml::de::Error> {
        let mut bindings: Vec<_> = actions
            .iter()
            .map(|&action| {
                let keys = action.default_keys.iter().map(|text| {
                    text.parse().unwrap_or_else(|e| {
                        panic!(
                            "action `{}` should have valid default keys: {e}",
                            action.name
                        )
                    })
                });
                (action, keys.collect())
            })
            .collect();

        let overrides = config
            .section_with("keymap", Overrides(actions))?
            .unwrap_or_default();
        for (action, keys) in overrides {
            if let Some(binding) = bindings.iter_mut().find(|(bound, _)| *bound == action) {
                binding.1 = keys;
            }
        }

        Ok(Self { bindings })
    }

    /// The keys bound to `action`; empty when it is unbound or unregistered.
    #[must_use]
    pub fn keys(&self, action: &Action) -> &[KeySequence] {
        self.bindings
            .iter()
            .find(|(bound, _)| *bound == action)
            .map_or(&[], |(_, keys)| keys)
    }

    /// The action a single key press triggers: one bound to a one-key sequence equal to it.
    #[must_use]
    pub fn action_for(&self, key: &KeyEvent) -> Option<&'static Action> {
        let pressed = [Key::from(key)];
        self.bindings
            .iter()
            .find(|(_, keys)| keys.iter().any(|keys| keys.0 == pressed))
            .map(|(action, _)| *action)
    }
}

struct Overrides<'a>(&'a [&'static Action]);

impl<'de> DeserializeSeed<'de> for Overrides<'_> {
    type Value = Vec<(&'static Action, Vec<KeySequence>)>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Overrides<'_> {
    type Value = Vec<(&'static Action, Vec<KeySequence>)>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a table of actions and their keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut overrides = Vec::new();
        while let Some(action) = map.next_key_seed(ActionName(self.0))? {
            overrides.push((action, map.next_value()?));
        }
        Ok(overrides)
    }
}

struct ActionName<'a>(&'a [&'static Action]);

impl<'de> DeserializeSeed<'de> for ActionName<'_> {
    type Value = &'static Action;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        let name = String::deserialize(deserializer)?;
        if let Some(action) = self.0.iter().find(|action| action.name == name) {
            return Ok(action);
        }
        let mut names: Vec<_> = self.0.iter().map(|action| action.name).collect();
        names.sort_unstable();
        Err(de::Error::custom(format!(
            "unknown action `{name}`, expected one of: {}",
            names.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIT: Action = Action {
        name: "quit",
        default_keys: &["q", "<C-c>"],
    };
    const TOP: Action = Action {
        name: "top",
        default_keys: &["gg"],
    };

    fn seq(text: &str) -> KeySequence {
        text.parse().unwrap()
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Key {
        Key { code, modifiers }
    }

    fn keymap(text: &str) -> Result<Keymap, toml::de::Error> {
        Keymap::load(&mut Config::new(text), &[&QUIT, &TOP])
    }

    fn shown(keys: &[KeySequence]) -> Vec<String> {
        keys.iter().map(ToString::to_string).collect()
    }

    const CANONICAL: &[&str] = &[
        "q", "G", "gg", "<C-c>", "<Esc>", "<CR>", "<Space>", "<lt>", "<A-x>", "<F5>", "<C-A-x>",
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
        ];
        for (text, keys) in cases {
            assert_eq!(text.parse::<KeySequence>(), Ok(KeySequence(keys)), "{text}");
        }
    }

    #[test]
    fn rejects_bad_key_notation() {
        for text in ["", "<", "<C-", "<Nope>", "<>", "<X-a>"] {
            assert!(text.parse::<KeySequence>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn notation_round_trips() {
        for text in CANONICAL {
            assert_eq!(seq(text).to_string(), *text);
        }
        assert_eq!(seq("<cr>").to_string(), "<CR>");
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
        let text = keymap("[keymap]\nquit = [\"x\"]\nqiut = [\"y\"]\n")
            .unwrap_err()
            .to_string();
        assert!(text.contains("line 3") && text.contains("qiut"), "{text}");
    }

    #[test]
    fn a_bad_key_is_an_error_with_its_line() {
        let text = keymap("[keymap]\nquit = [\"<C-\"]\n")
            .unwrap_err()
            .to_string();
        assert!(text.contains("line 2"), "{text}");
    }

    #[test]
    fn single_key_presses_find_their_action() {
        let defaults = keymap("").unwrap();
        let q = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(defaults.action_for(&q), Some(&QUIT));
        assert_eq!(defaults.action_for(&ctrl_c), Some(&QUIT));

        let remapped = keymap("[keymap]\nquit = [\"G\"]\n").unwrap();
        let shift_g = KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(remapped.action_for(&shift_g), Some(&QUIT));
    }

    #[test]
    fn a_longer_sequence_does_not_match_its_first_key() {
        let g = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE);
        assert_eq!(keymap("").unwrap().action_for(&g), None);
    }
}
