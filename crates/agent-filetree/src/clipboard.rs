//! Putting text on the system clipboard through the terminal (OSC 52).

use std::io::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// The OSC 52 sequence that sets the clipboard to `text`; base64 keeps control characters in
/// `text` from reaching the terminal.
pub fn osc52(text: &[u8]) -> String {
    format!("\x1b]52;c;{}\x07", STANDARD.encode(text))
}

/// Writes `text` to `out` as OSC 52, logging a write error.
pub fn copy(out: &mut impl Write, text: &[u8]) {
    if let Err(error) = out
        .write_all(osc52(text).as_bytes())
        .and_then(|()| out.flush())
    {
        tracing::warn!(%error, "copying to the clipboard failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc52_wraps_base64_of_the_text() {
        assert_eq!(
            osc52(b"crates/Cargo.toml"),
            "\x1b]52;c;Y3JhdGVzL0NhcmdvLnRvbWw=\x07"
        );
    }

    #[test]
    fn osc52_encodes_control_characters_inert() {
        let path = b"a\x07b\x1b]52;c;x\nc\x9b";

        let sequence = osc52(path);

        let middle = sequence
            .strip_prefix("\x1b]52;c;")
            .and_then(|rest| rest.strip_suffix('\x07'))
            .unwrap();
        assert!(!middle.chars().any(char::is_control), "{middle:?}");
        assert_eq!(STANDARD.decode(middle).unwrap(), path);
    }

    #[test]
    fn copy_writes_the_sequence() {
        let mut out = Vec::new();

        copy(&mut out, b"a");

        assert_eq!(out, b"\x1b]52;c;YQ==\x07");
    }
}
