//! The `curl` client the sandbox reaches its server through, with the credentials on
//! stdin, and the API targets it requests.

use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::Context;

use super::Password;
use super::teardown::Api;

/// `bytes` percent-encoded, keeping only `A-Z a-z 0-9 - _ . ~`.
pub(super) fn percent_encode(bytes: &[u8]) -> String {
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
pub(super) fn curl_args<'a>(method: &'a str, url: &'a str) -> [&'a str; 12] {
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
pub(crate) fn curl_config(password: &Password) -> String {
    format!("user = \"opencode:{}\"\n", password.expose())
}

/// The sandbox server's API over `curl`, the credentials on its stdin.
#[derive(Debug)]
pub(crate) struct Curl<'a> {
    pub(crate) url: &'a str,
    pub(crate) password: &'a Password,
}

impl Curl<'_> {
    /// The body of `method target`; fails on an error status or after 10 s.
    pub(crate) fn call(&self, method: &str, target: &str) -> anyhow::Result<String> {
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
pub(crate) fn directory_query(project_dir: &Path) -> String {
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
    fn targets_filter_by_the_project_dir() {
        assert_eq!(session_list_target(Path::new(DIR)), LIST);
        assert_eq!(
            plugin_list_target(Path::new(DIR)),
            "/api/plugin?directory=%2Fprivate%2Fvar%2Fx%20y"
        );
    }
}
