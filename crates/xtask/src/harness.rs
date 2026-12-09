//! The agent harnesses `try`, `test opencode` and `test claude` drive, one module each.

pub mod claude;
pub mod opencode;

///`cargo test` up to the name of one of the companion's ignored live tests.
pub(crate) const LIVE_TEST_ARGS: [&str; 9] = [
    "test",
    "-p",
    "agent-filetree",
    "--locked",
    "--test",
    "it",
    "--",
    "--ignored",
    "--exact",
];
