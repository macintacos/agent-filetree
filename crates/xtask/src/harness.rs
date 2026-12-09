//! The agent harnesses `try`, `test opencode` and `test claude` drive, one module each.

pub mod claude;
pub mod opencode;

/// `cargo test` selecting the companion's integration tests; building and running share it so
/// a prebuild leaves nothing for the run to rebuild.
pub(crate) const COMPANION_TESTS: [&str; 6] =
    ["test", "-p", "agent-filetree", "--locked", "--test", "it"];

/// What follows `COMPANION_TESTS` and precedes the name of one of the companion's ignored live
/// tests.
pub(crate) const LIVE_TEST_FILTER: [&str; 3] = ["--", "--ignored", "--exact"];
