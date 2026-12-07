//! The companion's config file: TOML whose top-level tables are sections, each owned by the
//! feature module that reads it.

use std::ffi::OsString;
use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;

use serde::Deserialize as _;
use serde::de::{self, DeserializeSeed, Deserializer as _, IgnoredAny, MapAccess, Visitor};

/// One top-level table of the config file, owned by the feature module that reads it. Every key
/// is optional: `Default` is what a missing table or key takes.
pub trait Section: de::DeserializeOwned + Default {
    /// The table's name in the file.
    const NAME: &'static str;
}

/// `$XDG_CONFIG_HOME/agent-filetree/config.toml`, or `$HOME/.config/agent-filetree/config.toml`
/// when `XDG_CONFIG_HOME` is unset, empty or relative. `None` when neither gives a directory.
#[must_use]
pub fn path(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let config_home = xdg_config_home
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(".config"))
        })?;
    Some(config_home.join("agent-filetree").join("config.toml"))
}

/// A config file's text, read one section at a time; `finish` rejects the tables nobody took.
#[derive(Debug)]
pub struct Config<'a> {
    text: &'a str,
    taken: Vec<&'static str>,
}

impl<'a> Config<'a> {
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            taken: Vec::new(),
        }
    }

    /// `T`'s table, or `T::default()` when the file has none.
    ///
    /// # Errors
    ///
    /// When the file is not TOML or the table does not deserialize as `T`.
    pub fn section<T: Section>(&mut self) -> Result<T, toml::de::Error> {
        Ok(self
            .section_with(T::NAME, PhantomData::<T>)?
            .unwrap_or_default())
    }

    /// The `name` table deserialized with `seed`, or `None` when the file has none.
    ///
    /// # Errors
    ///
    /// When the file is not TOML or `seed` rejects the table.
    pub(crate) fn section_with<S: DeserializeSeed<'a>>(
        &mut self,
        name: &'static str,
        seed: S,
    ) -> Result<Option<S::Value>, toml::de::Error> {
        debug_assert!(!self.taken.contains(&name), "section `{name}` taken twice");
        self.taken.push(name);
        // ponytail: each section reparses the whole file; fine for a small file read once at startup.
        toml::Deserializer::parse(self.text)?.deserialize_map(OneTable { name, seed })
    }

    /// Fails on the first top-level table no `section` or `section_with` call took.
    ///
    /// # Errors
    ///
    /// When the file is not TOML or holds a table no section took.
    pub fn finish(self) -> Result<(), toml::de::Error> {
        toml::Deserializer::parse(self.text)?.deserialize_map(TakenOnly(&self.taken))
    }
}

struct OneTable<S> {
    name: &'static str,
    seed: S,
}

impl<'de, S: DeserializeSeed<'de>> Visitor<'de> for OneTable<S> {
    type Value = Option<S::Value>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a table of sections")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut seed = Some(self.seed);
        let mut value = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == self.name
                && let Some(seed) = seed.take()
            {
                value = Some(map.next_value_seed(seed)?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(value)
    }
}

struct TakenOnly<'t>(&'t [&'static str]);

impl<'de> Visitor<'de> for TakenOnly<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a table of sections")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_key_seed(TakenKey(self.0))?.is_some() {
            map.next_value::<IgnoredAny>()?;
        }
        Ok(())
    }
}

struct TakenKey<'t>(&'t [&'static str]);

impl<'de> DeserializeSeed<'de> for TakenKey<'_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        let key = String::deserialize(deserializer)?;
        if self.0.contains(&key.as_str()) {
            return Ok(());
        }
        Err(unknown("section", &key, self.0))
    }
}

/// An unknown-name error worded like serde's: ``unknown <kind> `x`, expected one of `a`, `b` ``.
pub(crate) fn unknown<E: de::Error>(kind: &str, name: &str, known: &[&str]) -> E {
    let mut known = known.to_vec();
    known.sort_unstable();
    let expected = match known.as_slice() {
        [] => "there are none".to_owned(),
        [one] => format!("expected `{one}`"),
        many => format!(
            "expected one of {}",
            many.iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    E::custom(format!("unknown {kind} `{name}`, {expected}"))
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    #[serde(default, deny_unknown_fields)]
    struct Demo {
        level: u8,
    }

    impl Section for Demo {
        const NAME: &'static str = "demo";
    }

    fn demo(text: &str) -> Result<Demo, toml::de::Error> {
        Config::new(text).section::<Demo>()
    }

    fn error_text(result: Result<impl fmt::Debug, toml::de::Error>) -> String {
        result.unwrap_err().to_string()
    }

    const HOME_CONFIG: &str = "/home/me/.config/agent-filetree/config.toml";

    #[test]
    fn path_uses_an_absolute_xdg_config_home() {
        assert_eq!(
            path(Some("/config".into()), Some("/home/me".into())),
            Some(PathBuf::from("/config/agent-filetree/config.toml"))
        );
    }

    #[test]
    fn path_falls_back_to_home_when_xdg_config_home_is_unset_empty_or_relative() {
        for xdg in [None, Some(""), Some("config")] {
            assert_eq!(
                path(xdg.map(OsString::from), Some("/home/me".into())),
                Some(PathBuf::from(HOME_CONFIG)),
                "{xdg:?}"
            );
        }
    }

    #[test]
    fn path_is_none_without_either() {
        assert_eq!(path(None, None), None);
        assert_eq!(path(Some("relative".into()), Some("".into())), None);
        assert_eq!(path(None, Some("relative".into())), None);
    }

    #[test]
    fn a_missing_section_takes_its_defaults() {
        assert_eq!(demo("").unwrap(), Demo::default());
        assert_eq!(demo("[other]\nx = 1\n").unwrap(), Demo::default());
    }

    #[test]
    fn a_section_reads_its_keys() {
        assert_eq!(demo("[demo]\nlevel = 3\n").unwrap(), Demo { level: 3 });
    }

    #[test]
    fn a_section_rejects_an_unknown_key_with_its_line() {
        let message = error_text(demo("[demo]\nlevel = 1\nspeed = 2\n"));
        assert!(
            message.contains("line 3") && message.contains("speed"),
            "{message}"
        );
    }

    #[test]
    fn a_bad_value_names_its_line() {
        let message = error_text(demo("\n[demo]\nlevel = \"high\"\n"));
        assert!(
            message.contains("line 3") && message.contains("level"),
            "{message}"
        );
    }

    #[test]
    fn finish_rejects_a_section_nobody_took_with_its_line() {
        let mut config = Config::new("[demo]\nlevel = 1\n\n[shimer]\nenabled = false\n");
        config.section::<Demo>().unwrap();
        let message = error_text(config.finish());
        assert!(
            message.contains("line 4") && message.contains("shimer") && message.contains("demo"),
            "{message}"
        );
    }

    #[test]
    fn finish_accepts_every_taken_section() {
        let mut config = Config::new("[demo]\nlevel = 1\n");
        config.section::<Demo>().unwrap();
        assert!(config.finish().is_ok());
    }

    #[test]
    #[should_panic(expected = "taken twice")]
    fn a_section_taken_twice_panics() {
        let mut config = Config::new("");
        config.section::<Demo>().unwrap();
        let _ = config.section::<Demo>();
    }
}
