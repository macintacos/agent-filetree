use std::fs;
use std::process::{Command, Output, Stdio};

/// Runs the companion with `text` as its config file, inside a sandbox.
fn run_with_config(text: &str) -> Output {
    let sandbox = tempfile::tempdir().unwrap();
    let config_dir = sandbox.path().join("config/agent-filetree");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("config.toml"), text).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_agent-filetree"))
        .arg("--root")
        .arg(sandbox.path())
        .env("XDG_CONFIG_HOME", sandbox.path().join("config"))
        .env("XDG_STATE_HOME", sandbox.path().join("state"))
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert!(
        !sandbox.path().join("state").exists(),
        "logging started before the config was read"
    );
    output
}

#[test]
fn bad_config_exits_naming_the_key_and_line() {
    let cases: &[(&str, &[&str])] = &[
        (
            "[shimmer]\nenabled = true\nspeed = 2\n",
            &["line 3", "speed"],
        ),
        (
            "\n[theme]\nglyphs = \"bogus\"\n",
            &["line 3", "glyphs", "bogus"],
        ),
        (
            "[tree]\ncolumns = [\"size\", \"date\"]\n",
            &["line 2", "columns", "date"],
        ),
        (
            "[tree]\nlong_file_lines = 0\n",
            &["line 2", "long_file_lines", "above 0, or \"off\""],
        ),
        (
            "[tree]\nlong_file_lines = \"on\"\n",
            &["line 2", "long_file_lines", "above 0, or \"off\""],
        ),
        (
            "[tree]\nshow_dotfiles = \"no\"\n",
            &["line 2", "show_dotfiles"],
        ),
        (
            "[tree]\nignore = [\"src/gen\"]\n",
            &["line 2", "ignore", "a file or folder name", "src/gen"],
        ),
        (
            "[activity]\nkinds = [\"reads\"]\n",
            &["line 2", "kinds", "reads"],
        ),
        ("[theme.palette]\npink = \"#ff80bf\"\n", &["line 2", "pink"]),
        (
            "[theme.palette]\nred = \"#fff\"\n",
            &["line 2", "red", "#fff"],
        ),
        ("[shimer]\nenabled = false\n", &["line 1", "shimer"]),
        ("[keymap]\nqiut = [\"x\"]\n", &["line 2", "qiut"]),
        ("[keymap]\nquit = [\"<C-\"]\n", &["line 2", "<C-"]),
        ("[feed]\nheight = 0\n", &["line 2", "height"]),
        ("[pane]\ntitle_icon = 1\n", &["line 2", "title_icon"]),
        ("[feed\n", &["line 1"]),
    ];

    for (text, expected) in cases {
        let output = run_with_config(text);

        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{text:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{text:?}: {:?}", output.stdout);
        assert!(stderr.starts_with("agent-filetree: "), "{text:?}: {stderr}");
        assert!(stderr.contains("config.toml"), "{text:?}: {stderr}");
        for needle in *expected {
            assert!(
                stderr.contains(needle),
                "{text:?} lacks {needle:?}: {stderr}"
            );
        }
    }
}
