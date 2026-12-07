use agent_filetree_core::{GuardFile, repo_key};
use serde::Deserialize;

use crate::support::{assert_round_trips, cases, fixture_lines};

#[test]
fn contract_examples() {
    for case in cases("contracts/guard-file-valid.jsonl") {
        assert_round_trips::<GuardFile>(&case.value, &case.case);
    }
    for case in cases("contracts/guard-file-invalid.jsonl") {
        assert!(
            serde_json::from_value::<GuardFile>(case.value).is_err(),
            "{}: parsed but should not",
            case.case
        );
    }
}

#[derive(Deserialize)]
struct Vector {
    root: String,
    key: String,
}

#[test]
fn repo_key_vectors() {
    for line in fixture_lines("contracts/repo-keys.jsonl") {
        let vector: Vector = serde_json::from_str(&line).expect("parses");
        assert_eq!(repo_key(&vector.root), vector.key, "root {}", vector.root);
    }
}
