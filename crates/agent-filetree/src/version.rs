//! Which build of the companion this is: its release's number, and the commit it was built from.

use std::fmt;

/// The companion's repository on GitHub.
pub(crate) const REPO: &str = "macintacos/agent-filetree";

/// A build, written `0.1.0` at that release's own commit and `0.1.0-4f2a91c` at any other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Version {
    /// `Cargo.toml`'s version.
    pub number: &'static str,
    /// The full id of the commit it was built from; `None` when the build couldn't tell.
    pub commit: Option<&'static str>,
    /// What `git describe` calls the commit: its tag alone when it has one. `None` when the build
    /// couldn't tell.
    pub described: Option<&'static str>,
}

impl Version {
    /// The running program's.
    pub const OWN: Self = Self {
        number: env!("CARGO_PKG_VERSION"),
        commit: option_env!("AGENT_FILETREE_COMMIT"),
        described: option_env!("AGENT_FILETREE_DESCRIBED"),
    };

    /// The commit's page on GitHub.
    #[must_use]
    pub fn commit_url(&self) -> Option<String> {
        self.commit
            .map(|commit| format!("https://github.com/{REPO}/commit/{commit}"))
    }

    /// The version, then its commit's page on a line of its own.
    #[must_use]
    pub fn with_url(&self) -> String {
        match self.commit_url() {
            Some(url) => format!("{self}\n{url}"),
            None => self.to_string(),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tagged = self.described.and_then(|name| name.strip_prefix('v'));
        let is_release = tagged == Some(self.number);

        match self.commit {
            Some(commit) if !is_release => write!(f, "{}-{commit:.7}", self.number),
            _ => f.write_str(self.number),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "4f2a91c7d03be58a6c1f9e2457b80d3ac6e91f52";

    fn built_at(commit: Option<&'static str>, described: Option<&'static str>) -> Version {
        Version {
            number: "0.1.0",
            commit,
            described,
        }
    }

    #[test]
    fn names_the_commit_unless_it_is_the_releases_own() {
        for (commit, described, expected) in [
            (Some(COMMIT), Some("v0.1.0"), "0.1.0"),
            (Some(COMMIT), Some("v0.1.0-3-g4f2a91c"), "0.1.0-4f2a91c"),
            // The number was raised, and its tag is still to come.
            (Some(COMMIT), Some("v0.0.2"), "0.1.0-4f2a91c"),
            // A clone without tags.
            (Some(COMMIT), None, "0.1.0-4f2a91c"),
            (None, None, "0.1.0"),
        ] {
            assert_eq!(
                built_at(commit, described).to_string(),
                expected,
                "{commit:?} {described:?}"
            );
        }
    }

    #[test]
    fn links_to_the_commit_at_a_release_too() {
        let url = format!("https://github.com/macintacos/agent-filetree/commit/{COMMIT}");

        for described in ["v0.1.0", "v0.1.0-3-g4f2a91c"] {
            let version = built_at(Some(COMMIT), Some(described));
            assert_eq!(version.commit_url().as_ref(), Some(&url));
            assert_eq!(version.with_url(), format!("{version}\n{url}"));
        }
        assert_eq!(built_at(None, None).with_url(), "0.1.0");
    }
}
