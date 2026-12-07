//! The agent-agnostic model, built from the normalized events it consumes: Activity and Gap
//! from each agent's adapter, and Focus from each agent's reporter. It also defines the guard
//! file the companion writes and the guards plugin reads.
//!
//! It depends on no async runtime, filesystem-watching, network or terminal crate.

mod activity;
mod focus;
mod guard;

pub use activity::{Activity, Agent, Gap, GitAction, Kind, Phase, WriteKind};
pub use focus::{Focus, Multiplexer, Source};
pub use guard::{GuardFile, GuardPath, repo_key};
