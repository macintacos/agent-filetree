//! Readers for the shared fixtures under `tests/fixtures/` and the JSON assertions the contract
//! tests share.

use std::fs;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The non-empty lines of a fixture file, given relative to `tests/fixtures/`.
#[track_caller]
pub fn fixture_lines(relative: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(relative);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    let lines: Vec<String> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect();
    assert!(!lines.is_empty(), "{}: no records", path.display());
    lines
}

/// One example from a contract fixture: what it shows, and the JSON value.
#[derive(serde::Deserialize)]
pub struct Case {
    pub case: String,
    pub value: Value,
}

#[track_caller]
pub fn cases(relative: &str) -> Vec<Case> {
    fixture_lines(relative)
        .iter()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|err| panic!("{relative}: bad case line {line}: {err}"))
        })
        .collect()
}

/// Asserts `value` deserializes into `T` and serializes back to the same JSON.
#[track_caller]
pub fn assert_round_trips<T: Serialize + DeserializeOwned>(value: &Value, label: &str) {
    let parsed: T = serde_json::from_value(value.clone())
        .unwrap_or_else(|err| panic!("{label}: does not parse: {err}"));
    let reserialized = serde_json::to_value(&parsed).expect("serializes");
    assert_eq!(&reserialized, value, "{label}: does not round-trip");
}

/// Asserts each variant serializes to its spelling and parses back from it.
#[track_caller]
pub fn assert_spellings<T>(table: &[(T, &str)])
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    for (variant, spelling) in table {
        assert_eq!(
            serde_json::to_value(variant).expect("serializes"),
            Value::from(*spelling)
        );
        let parsed: T = serde_json::from_value(Value::from(*spelling)).expect("parses");
        assert_eq!(&parsed, variant);
    }
}
