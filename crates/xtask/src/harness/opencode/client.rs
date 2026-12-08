//! The `opencode` server API client: the password, the [`Api`] seam, its `curl`
//! implementation with the credentials on stdin, and the API targets it requests.

use std::fmt::{self, Write as _};
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::Context;

/// The server password. Reach the string only through [`Password::expose`].
pub(super) struct Password(String);

impl Password {
    /// The password the sandbox's command reads from `OPENCODE_PASSWORD`.
    pub(super) fn new(password: String) -> Self {
        Self(password)
    }

    /// The password as lowercase hex.
    pub(super) fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(hex(bytes))
    }

    /// The password itself, for an env value, curl's stdin config or the service file.
    pub(super) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

/// `bytes` as lowercase hex.
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The server's HTTP API. Each call fails when the request fails or answers an error
/// status.
pub(super) trait Api {
    /// The body of a `GET` of `target`.
    fn get(&self, target: &str) -> anyhow::Result<String>;

    /// `DELETE`s `target`.
    fn delete(&self, target: &str) -> anyhow::Result<()>;
}

/// `bytes` percent-encoded, keeping only `A-Z a-z 0-9 - _ . ~`.
fn percent_encode(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut encoded, &byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
        encoded
    })
}

/// `GET` target listing the sessions under `project_dir`.
pub(super) fn session_list_target(project_dir: &Path) -> String {
    format!("/api/session?directory={}", directory_query(project_dir))
}

/// `GET` target listing the plugins loaded for `project_dir`.
pub(super) fn plugin_list_target(project_dir: &Path) -> String {
    format!("/api/plugin?directory={}", directory_query(project_dir))
}

/// curl's arguments for one call; the credentials go on stdin as [`curl_config`]. `-q`,
/// which must come first, skips the user's `.curlrc`; the server is local, so no proxy.
fn curl_args<'a>(method: &'a str, url: &'a str) -> [&'a str; 12] {
    [
        "-q",
        "--noproxy",
        "*",
        "-sS",
        "-f",
        "--max-time",
        "10",
        "-K",
        "-",
        "-X",
        method,
        url,
    ]
}

/// The config curl reads from stdin, holding the credentials.
pub(super) fn curl_config(password: &Password) -> String {
    format!("user = \"opencode:{}\"\n", password.expose())
}

/// The sandbox server's API over `curl`, the credentials on its stdin.
#[derive(Debug)]
pub(super) struct Curl<'a> {
    pub(super) url: &'a str,
    pub(super) password: &'a Password,
}

impl Curl<'_> {
    /// The body of `method target`; fails on an error status or after 10 s.
    pub(super) fn call(&self, method: &str, target: &str) -> anyhow::Result<String> {
        let url = format!("{}{target}", self.url);
        let mut child = Command::new("curl")
            .args(curl_args(method, &url))
            .process_group(0) // a second Ctrl-C must not kill a teardown request
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting curl")?;
        child
            .stdin
            .take()
            .expect("curl's stdin is piped")
            .write_all(curl_config(self.password).as_bytes())
            .context("writing curl's config")?;

        let output = child.wait_with_output().context("running curl")?;
        if !output.status.success() {
            anyhow::bail!(
                "{method} {target} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Api for Curl<'_> {
    fn get(&self, target: &str) -> anyhow::Result<String> {
        self.call("GET", target)
    }

    fn delete(&self, target: &str) -> anyhow::Result<()> {
        self.call("DELETE", target).map(drop)
    }
}

/// `project_dir` percent-encoded for a query value.
pub(super) fn directory_query(project_dir: &Path) -> String {
    percent_encode(project_dir.as_os_str().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "/private/var/x y";
    const LIST: &str = "/api/session?directory=%2Fprivate%2Fvar%2Fx%20y";

    #[test]
    fn percent_encode_keeps_only_unreserved_bytes() {
        assert_eq!(
            percent_encode(b"/private/var/x y"),
            "%2Fprivate%2Fvar%2Fx%20y"
        );
        assert_eq!(percent_encode(b"Az09-_.~"), "Az09-_.~");
        assert_eq!(percent_encode("é".as_bytes()), "%C3%A9");
    }

    #[test]
    fn the_password_reaches_curl_only_through_its_config() {
        let password = Password::from_bytes(&[0xab; 32]);

        assert!(
            !curl_args("GET", "http://127.0.0.1:1/x")
                .iter()
                .any(|arg| arg.contains(password.expose()))
        );
        assert!(curl_config(&password).contains(password.expose()));
        assert!(!format!("{password:?}").contains(password.expose()));
    }

    #[test]
    fn a_password_is_64_hex_characters() {
        let pw = Password::from_bytes(&[0xab; 32]);

        assert_eq!(pw.expose().len(), 64);
        assert!(pw.expose().chars().all(|c| c == 'a' || c == 'b'));
    }

    #[test]
    fn targets_filter_by_the_project_dir() {
        assert_eq!(session_list_target(Path::new(DIR)), LIST);
        assert_eq!(
            plugin_list_target(Path::new(DIR)),
            "/api/plugin?directory=%2Fprivate%2Fvar%2Fx%20y"
        );
    }
}
