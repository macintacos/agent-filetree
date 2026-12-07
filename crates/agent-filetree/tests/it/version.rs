use std::process::{Command, Stdio};

#[test]
fn version_prints_without_touching_the_terminal() {
    // An exact stdout match also proves `ratatui::try_init` never ran: it writes the alternate-screen escape to stdout.
    let output = Command::new(env!("CARGO_BIN_EXE_agent-filetree"))
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!("agent-filetree ", env!("CARGO_PKG_VERSION"), "\n"),
    );
}
