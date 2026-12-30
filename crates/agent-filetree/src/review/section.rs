//! Which part of a change a file belongs to.

/// A part of a change, in the order a review goes through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Code,
    Tests,
    Docs,
    Config,
    /// What a tool wrote, such as a lockfile or a snapshot.
    Generated,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Code,
        Section::Tests,
        Section::Docs,
        Section::Config,
        Section::Generated,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Section::Code => "Code",
            Section::Tests => "Tests",
            Section::Docs => "Docs",
            Section::Config => "Config",
            Section::Generated => "Generated",
        }
    }

    /// The section of the file at `path`, repo-relative. The first that fits wins, from
    /// `Generated` to `Tests`, `Docs`, `Config` and `Code`, so `tests/README.md` is a test.
    #[must_use]
    pub fn of(path: &str) -> Section {
        let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
        let is_under = |names: &[&str]| folders.split('/').any(|folder| names.contains(&folder));

        if is_generated(name) || is_under(&["dist", "build", "out", "__snapshots__"]) {
            Section::Generated
        } else if is_test(name) || is_under(&["tests", "test", "spec", "__tests__", "testdata"]) {
            Section::Tests
        } else if is_doc(name) || (has_extension(name, &["txt"]) && is_under(&["doc", "docs"])) {
            Section::Docs
        } else if is_config(name) || (is_under(&[".github"]) && !is_script(name)) {
            Section::Config
        } else {
            Section::Code
        }
    }
}

/// Whether `name` ends in a dot and one of `extensions`.
fn has_extension(name: &str, extensions: &[&str]) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extensions.contains(&extension))
}

/// Whether `name` has one of `infixes` with something after it.
fn has_infix(name: &str, infixes: &[&str]) -> bool {
    infixes.iter().any(|infix| {
        name.split_once(infix)
            .is_some_and(|(_, rest)| !rest.is_empty())
    })
}

fn is_generated(name: &str) -> bool {
    has_extension(name, &["lock", "snap", "lockb"])
        || ["-lock.json", "-lock.yaml"]
            .iter()
            .any(|end| name.ends_with(end))
        || matches!(name, "go.sum" | "npm-shrinkwrap.json")
        || has_infix(name, &[".min."])
}

fn is_test(name: &str) -> bool {
    has_infix(name, &["_spec.", "_test.", ".test.", ".spec."])
        || (name.starts_with("test_") && has_extension(name, &["py"]))
        || name == "conftest.py"
        || has_extension(name, &["bats"])
}

fn is_doc(name: &str) -> bool {
    has_extension(name, &["md", "mdx", "rst"])
        || name.starts_with("README")
        || name.starts_with("CHANGELOG")
}

fn is_config(name: &str) -> bool {
    has_extension(name, &["toml", "yaml", "yml", "pkl", "json", "ini", "cfg"])
        || name.starts_with('.')
        || matches!(name, "Makefile" | "Dockerfile" | "go.mod")
}

fn is_script(name: &str) -> bool {
    has_extension(name, &["sh", "bash", "py", "js", "ts", "rs", "go", "lua"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn assert_section(section: Section, paths: &[&str]) {
        for path in paths {
            assert_eq!(Section::of(path), section, "{path}");
        }
    }

    #[test]
    fn a_file_with_no_other_section_is_code() {
        assert_section(
            Section::Code,
            &[
                "src/main.rs",
                "latest.rs",
                "src/contest.go",
                "docs/build.rs",
                "specs.ts",
            ],
        );
    }

    #[test]
    fn knows_tests_by_their_folder_or_name() {
        assert_section(
            Section::Tests,
            &[
                "tests/it/main.rs",
                "web/__tests__/a.ts",
                "spec/a.rb",
                "a_test.go",
                "a.test.ts",
                "a.spec.ts",
                "a_spec.lua",
                "test_a.py",
                "conftest.py",
                "a.bats",
                "tests/README.md",
                "tests/fixtures/a.json",
            ],
        );
    }

    #[test]
    fn knows_docs_by_their_name_or_folder() {
        assert_section(
            Section::Docs,
            &[
                "README",
                "README.md",
                "a.mdx",
                "a.rst",
                "CHANGELOG",
                "docs/a.md",
                "doc/a.txt",
            ],
        );
    }

    #[test]
    fn knows_config_by_its_name_or_folder() {
        assert_section(
            Section::Config,
            &[
                "Cargo.toml",
                "a.yml",
                "a.json",
                ".gitignore",
                "Makefile",
                "Dockerfile",
                "go.mod",
                ".github/CODEOWNERS",
            ],
        );
        assert_section(Section::Code, &[".github/scripts/a.sh"]);
    }

    #[test]
    fn what_a_tool_wrote_is_generated_wherever_it_is() {
        assert_section(
            Section::Generated,
            &[
                "Cargo.lock",
                "package-lock.json",
                "pnpm-lock.yaml",
                "go.sum",
                "npm-shrinkwrap.json",
                "tests/snapshots/a.snap",
                "web/__snapshots__/a.ts",
                "dist/a.js",
                "app.min.js",
            ],
        );
    }
}
