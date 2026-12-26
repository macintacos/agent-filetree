//! What the user has in front of them, read from the Rex app that the companion's pane has its size
//! from: the one they last used the pane from, or before that, the last one to show it.

use anyhow::Context;
use serde::Deserialize;

/// A device that shows the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Device {
    /// One with a mouse, or one Rex can't name.
    #[default]
    Computer,
    /// A phone or a tablet.
    Touchscreen,
}

/// The client that sets the pane's size, by `size`, the JSON a terminal's `size` answers with: its
/// owner, or without one the last to have asked for a size; `None` when no client has.
///
/// # Errors
///
/// When `size` is not that JSON.
pub(super) fn client(size: &[u8]) -> anyhow::Result<Option<String>> {
    let Size { owner, desired } = serde_json::from_slice(size).context("reading a pane's size")?;
    let last_to_ask = || {
        // Rex writes them all in its own time zone, so they sort as text.
        let last = (desired.into_iter().flatten()).max_by(|a, b| a.updated_at.cmp(&b.updated_at));
        last.map(|desired| desired.client_id)
    };

    Ok(owner.or_else(last_to_ask))
}

#[derive(Debug, Deserialize)]
struct Size {
    owner: Option<String>,
    desired: Option<Vec<Desired>>,
}

/// The size a client that shows the pane has asked for.
#[derive(Debug, Deserialize)]
struct Desired {
    client_id: String,
    updated_at: String,
}

/// The device of `client`, the JSON `client.inspect` answers with.
///
/// # Errors
///
/// When `client` is not that JSON.
pub(super) fn parse(client: &[u8]) -> anyhow::Result<Device> {
    let Answer { client } = serde_json::from_slice(client).context("reading client.inspect")?;
    let platform = client.info.and_then(|info| info.platform);

    Ok(match platform.as_deref() {
        Some("ios") => Device::Touchscreen,
        _ => Device::Computer,
    })
}

#[derive(Debug, Deserialize)]
struct Answer {
    client: Client,
}

#[derive(Debug, Deserialize)]
struct Client {
    info: Option<Info>,
}

#[derive(Debug, Deserialize)]
struct Info {
    platform: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use serde_json::json;

    use super::*;

    #[test]
    fn only_ios_has_a_touchscreen() {
        let cases = [
            (json!({"platform": "ios"}), Device::Touchscreen),
            (json!({"platform": "macos"}), Device::Computer),
            (json!({"platform": "web"}), Device::Computer),
            (json!({}), Device::Computer),
            (json!(null), Device::Computer),
        ];
        for (info, device) in cases {
            let client = json!({"client": {"client_id": "client:c", "info": info}, "actions": []});
            assert_eq!(
                parse(client.to_string().as_bytes()).unwrap(),
                device,
                "{client}"
            );
        }
        assert_matches!(parse(b"not json"), Err(_));
    }
}
