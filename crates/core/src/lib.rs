//! The agent-agnostic model, built from the normalized events it consumes: Activity, Gap and
//! turn ends from each agent's adapter, and Focus from each agent's reporter. It also defines
//! the records of the files a prompt named and the lines a reply named, which its store ignores,
//! and the guard file the companion writes and the guards plugin reads. Its store folds Activity
//! into each session family's badges, feed and touches.
//!
//! It depends on no async runtime, filesystem-watching, network or terminal crate.

mod activity;
mod focus;
mod guard;
mod store;

pub use activity::{
    Activity, Agent, Gap, GitAction, Kind, Phase, Prompted, Reference, Replied, SessionLine,
    TurnEnded, WriteKind,
};
pub use focus::{ChannelPaths, Focus, MAX_SOCKET_PATH_BYTES, Multiplexer, Source, channel_paths};
pub use guard::{GuardFile, GuardPath, repo_key};
pub use store::{
    Badge, FAMILIES, FEED_LINES, Family, FeedLine, FileBadge, MARKS, Outcome, RIPPLE_CAP, Store,
    Touch,
};

/// The lowercase hex SHA-256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;

    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            write!(hex, "{byte:02x}").expect("writing to a String should not fail");
            hex
        })
}
