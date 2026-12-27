//! The `OpenCode` adapter: finds the running `OpenCode` service and talks to it.
//!
//! A running service registers itself in a [`ServiceFile`]. A [`Client`] sends
//! authenticated requests to the service one names. [`follow`] reads the service file on
//! every attempt, subscribes to its event stream, and sends every event and each
//! [`ConnectionState`](crate::follow::ConnectionState) change as an [`Update`]. An [`Adapter`]
//! turns the stream's events into records, each an Activity whose paths are still to be looked up,
//! and each reconnect into a Gap. [`fetch_backfill`] loads a session family's earlier calls, the
//! lines its root's replies named and its root's [`TurnEnd`]s as a [`Backfill`], and a
//! [`BackfillGate`] folds the calls before the live events that arrive meanwhile.
//! [`follow_session`] runs them for the followed session family and sends each change as
//! [`Followed`](crate::follow::Followed); [`TESTED_VERSION`] is the version the footer's corner
//! doesn't call untested. [`send_context`] puts or removes a session's instructions entry listing
//! the user's picked files.

mod adapter;
mod backfill;
mod context;
mod follower;
mod sse;
mod stream;
mod text;
mod turn;

pub use adapter::Adapter;
pub use backfill::{BACKFILL_CAP, Backfill, BackfillGate, Released, fetch_backfill};
pub use context::{
    CONTEXT_KEY, ContextDone, ContextError, ContextJob, context_entry, send_context,
};
pub use follower::{Follow, FollowConfig, follow_session};
pub use stream::{StreamLimits, Update, follow};
pub use turn::TurnEnd;

/// The `OpenCode` version the adapter is tested against.
pub const TESTED_VERSION: &str = "2.6.7";

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use serde::Deserialize;

/// The Basic-auth user every `OpenCode` service expects; any other gets 401.
const USER: &str = "opencode";

/// Where a running `OpenCode` service registers itself: `$XDG_STATE_HOME/opencode/service.json`,
/// or `$HOME/.local/state/opencode/service.json` when `XDG_STATE_HOME` is unset, empty or
/// relative. `None` when neither gives a directory.
#[must_use]
pub fn default_service_file(
    xdg_state_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    Some(crate::state_home(xdg_state_home, home)?.join("opencode/service.json"))
}

/// What a running `OpenCode` service writes about itself. Its other fields are ignored, and
/// any version is accepted.
#[derive(Clone, Debug, Deserialize)]
pub struct ServiceFile {
    /// The service's `OpenCode` version, in the form of [`TESTED_VERSION`].
    pub version: String,
    /// The service's base URL, such as `http://127.0.0.1:4096`. `OpenCode` writes it without a trailing
    /// slash, which `Client::request` and `Client::get` rely on.
    pub url: String,
    password: Password,
}

impl ServiceFile {
    /// Parses a service file's contents.
    ///
    /// # Errors
    ///
    /// When `json` is not an object with string `version`, `url` and `password` fields.
    pub fn parse(json: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(json)
    }
}

/// The service's password. It has no `Display`, and its `Debug` never shows it.
#[derive(Clone, Deserialize)]
#[serde(transparent)]
struct Password(String);

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

/// An HTTP client for one `OpenCode` service that sends its Basic auth with every request.
#[derive(Clone, Debug)]
pub struct Client {
    http: reqwest::Client,
    url: String,
    password: Password,
}

impl Client {
    /// A client for the service `service` describes.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new(service: &ServiceFile) -> reqwest::Result<Self> {
        // The service is always local, so never let a proxy from the environment reroute it.
        let http = reqwest::Client::builder().no_proxy().build()?;
        Ok(Self {
            http,
            url: service.url.clone(),
            password: service.password.clone(),
        })
    }

    /// A request for `path` on the service, such as `/api/session`, with Basic auth set.
    pub fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.authorized(self.http.request(method, format!("{}{path}", self.url)))
    }

    /// A GET for `path` on the service with `query` percent-encoded onto it, Basic auth set.
    ///
    /// # Errors
    ///
    /// When the service URL and `path` don't form a valid URL.
    pub fn get(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> anyhow::Result<reqwest::RequestBuilder> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.url))?;
        // On an empty query this would leave a trailing `?`.
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }

        Ok(self.authorized(self.http.get(url)))
    }

    fn authorized(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder.basic_auth(USER, Some(&self.password.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_service_file_prefers_an_absolute_xdg_state_home() {
        assert_eq!(
            default_service_file(Some("/state".into()), Some("/home/u".into())),
            Some(PathBuf::from("/state/opencode/service.json"))
        );
    }

    #[test]
    fn default_service_file_falls_back_to_home() {
        for xdg_state_home in [None, Some(OsString::new()), Some("state".into())] {
            assert_eq!(
                default_service_file(xdg_state_home, Some("/home/u".into())),
                Some(PathBuf::from("/home/u/.local/state/opencode/service.json"))
            );
        }
    }

    #[test]
    fn default_service_file_needs_a_directory() {
        assert_eq!(default_service_file(None, None), None);
    }

    #[test]
    fn parses_any_version_and_hides_the_password() {
        let service = ServiceFile::parse(
            br#"{"id":"svc","version":"9.9.9","url":"http://127.0.0.1:4096","pid":42,"password":"hunter2"}"#,
        )
        .unwrap();

        assert_eq!(service.version, "9.9.9");
        assert_eq!(service.url, "http://127.0.0.1:4096");
        assert!(!format!("{service:?}").contains("hunter2"));
    }
}
