//! Where the companion's pane sits in its Rex window, read from `session.view`.

use anyhow::Context;
use serde::Deserialize;

use super::OwnBlock;

/// A window of a Rex session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub session: String,
    pub id: String,
}

/// Where the companion's pane sits, as of one `session.view`.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub window: Window,
    pub focus: Focus,
    /// Whether the pane has its window's focus, which reaches it once the window shows.
    pub has_window_focus: bool,
    /// Whether the pane already fills the window, by whoever's zoom.
    pub is_zoomed: bool,
    /// The pane's part of the window's width; `None` in a floating layer.
    pub share: Option<Share>,
    pub visibility: Visibility,
}

/// Whether the companion's pane can be on anyone's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    /// It can, or nothing says otherwise.
    #[default]
    Shown,
    /// Its window isn't the one its session shows, or something in that window hides it.
    Hidden,
}

/// Where typing goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// To the companion's pane.
    Own,
    /// To another pane of the shown window, or to another window while the pane has its
    /// window's focus.
    Elsewhere,
}

/// The part of a window's width a pane takes, as fractions of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Share {
    pub left: f64,
    pub width: f64,
}

/// Which edge of its window a pane sits nearer to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Share {
    /// The edge with the least of the window between it and the pane.
    #[must_use]
    pub fn side(self) -> Side {
        let right = 1.0 - self.left - self.width;
        if self.left > right {
            Side::Right
        } else {
            Side::Left
        }
    }

    /// The window's width, given the pane's own in `columns`.
    #[must_use]
    pub fn window_columns(self, columns: u16) -> u16 {
        cells(f64::from(columns) / self.width)
    }

    /// The pane's width in a window `columns` wide.
    #[must_use]
    pub fn columns_of(self, columns: u16) -> u16 {
        cells(f64::from(columns) * self.width)
    }
}

/// `columns` as whole cells, the largest `u16` standing for anything wider.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float cast saturates, which is what a width needs"
)]
fn cells(columns: f64) -> u16 {
    columns.round() as u16
}

/// Finds `own` in `view`, the JSON `session.view` answers with.
///
/// # Errors
///
/// When `view` is not that JSON, or no window holds `own`.
pub(super) fn find(view: &[u8], own: &OwnBlock) -> anyhow::Result<Place> {
    let view: View = serde_json::from_slice(view).context("reading session.view")?;
    let own = own
        .as_os_str()
        .to_str()
        .context("a block id is not UTF-8")?;
    let (window, layer, is_minimized, rect) = view
        .windows
        .into_iter()
        .flatten()
        .find_map(|window| {
            let (layer, rect) = window.find(own)?;
            let (kind, is_minimized) = (layer.kind, layer.is_minimized());
            Some((window, kind, is_minimized, rect))
        })
        .with_context(|| format!("no window of {} holds {own}", view.session_id))?;

    let has_window_focus = window.focused_block_id.as_deref() == Some(own);
    let is_shown = view.active_window_id.as_deref() == Some(window.window_id.as_str());
    let is_hidden = !is_shown || is_minimized || window.is_covered(own, layer);
    let [left, _, width, _] = rect;

    Ok(Place {
        window: Window {
            session: view.session_id,
            id: window.window_id,
        },
        focus: if has_window_focus && is_shown {
            Focus::Own
        } else {
            Focus::Elsewhere
        },
        has_window_focus,
        is_zoomed: window.tiled_zoomed_block_id.as_deref() == Some(own),
        share: (layer == LayerKind::Tiled).then_some(Share { left, width }),
        visibility: if is_hidden {
            Visibility::Hidden
        } else {
            Visibility::Shown
        },
    })
}

#[derive(Debug, Deserialize)]
struct View {
    session_id: String,
    active_window_id: Option<String>,
    windows: Option<Vec<WindowView>>,
}

#[derive(Debug, Deserialize)]
struct WindowView {
    window_id: String,
    focused_block_id: Option<String>,
    /// The tiled pane that fills the window, behind the floating layers.
    tiled_zoomed_block_id: Option<String>,
    /// The focused pane when it fills the window: the tiled one above, or a floating one, in front
    /// of every layer.
    zoomed_block_id: Option<String>,
    layers: Option<Vec<Layer>>,
}

impl WindowView {
    /// The layer that holds `block`, and where `block` lies in it.
    fn find(&self, block: &str) -> Option<(&Layer, [f64; 4])> {
        self.layers.iter().flatten().find_map(|layer| {
            let rect = layer.layout.as_ref()?.find(block)?;
            Some((layer, rect))
        })
    }

    /// Whether a zoomed pane covers `block`, which is in a layer of `kind`.
    fn is_covered(&self, block: &str, kind: LayerKind) -> bool {
        let tiled = self.tiled_zoomed_block_id.as_deref();
        let floating = self
            .zoomed_block_id
            .as_deref()
            .filter(|&id| tiled != Some(id));
        let covers = |zoomed: Option<&str>| zoomed.is_some_and(|zoomed| zoomed != block);

        covers(floating) || (kind == LayerKind::Tiled && covers(tiled))
    }
}

#[derive(Debug, Deserialize)]
struct Layer {
    kind: LayerKind,
    /// Rex asks its clients to take a state they don't know as normal.
    state: Option<String>,
    layout: Option<Node>,
}

impl Layer {
    fn is_minimized(&self) -> bool {
        self.state.as_deref() == Some("minimized")
    }
}

/// Rex asks its clients to take a kind they don't know as floating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum LayerKind {
    Tiled,
    #[serde(other)]
    Floating,
}

/// One block, or a split of two nodes.
#[derive(Debug, Deserialize)]
struct Node {
    /// `[x, y, w, h]`, as fractions of the window.
    rect: [f64; 4],
    block_id: Option<String>,
    split: Option<Box<Split>>,
}

impl Node {
    fn find(&self, block: &str) -> Option<[f64; 4]> {
        if self.block_id.as_deref() == Some(block) {
            return Some(self.rect);
        }

        let split = self.split.as_ref()?;
        split.before.find(block).or_else(|| split.after.find(block))
    }
}

#[derive(Debug, Deserialize)]
struct Split {
    before: Node,
    after: Node,
}

#[cfg(test)]
pub(super) mod tests {
    use std::assert_matches;

    use serde_json::{Value, json};

    use super::*;

    fn own(block: &str) -> OwnBlock {
        OwnBlock::new(Some(block.into())).unwrap()
    }

    fn pane(block: &str, x: f64, w: f64) -> Value {
        json!({"rect": [x, 0, w, 1], "block_id": block})
    }

    fn window(id: &str, focused: &str) -> Value {
        window_of(id, focused, None)
    }

    /// A window holding the agent's pane on the left and the tree's, 30% wide, on its right,
    /// with `focused` holding its focus and `zoomed` filling it.
    pub(in crate::rex) fn window_of(id: &str, focused: &str, zoomed: Option<&str>) -> Value {
        json!({
            "window_id": id,
            "label": "work",
            "focused_block_id": focused,
            "tiled_zoomed_block_id": zoomed,
            "layers": [{
                "layer_id": "layer:1",
                "kind": "tiled",
                "bounds": [0, 0, 1, 1],
                "layout": {
                    "rect": [0, 0, 1, 1],
                    "split": {
                        "split_id": "split:1",
                        "direction": "horizontal",
                        "ratio": 0.7,
                        "before": pane("block:agent", 0.0, 0.7),
                        "after": pane("block:tree", 0.7, 0.3),
                    }
                }
            }]
        })
    }

    /// The view of a session that shows `active` of `windows`.
    pub(in crate::rex) fn view(active: &str, windows: &[Value]) -> Vec<u8> {
        let view = json!({
            "revision": 7,
            "session_id": "session:s",
            "label": "s",
            "active_window_id": active,
            "windows": windows,
        });
        view.to_string().into_bytes()
    }

    #[test]
    fn finds_the_panes_window_and_its_share_of_the_width() {
        let view = view(
            "window:w",
            &[
                json!({"window_id": "window:other", "layers": []}),
                window("window:w", "block:tree"),
            ],
        );

        let place = find(&view, &own("block:tree")).unwrap();

        assert_eq!(
            place,
            Place {
                window: Window {
                    session: "session:s".into(),
                    id: "window:w".into()
                },
                focus: Focus::Own,
                has_window_focus: true,
                is_zoomed: false,
                share: Some(Share {
                    left: 0.7,
                    width: 0.3
                }),
                visibility: Visibility::Shown,
            }
        );
    }

    #[test]
    fn typing_reaches_the_pane_only_with_its_windows_focus_in_the_shown_window() {
        let cases = [
            ("window:w", "block:tree", Focus::Own),
            ("window:w", "block:agent", Focus::Elsewhere),
            ("window:x", "block:tree", Focus::Elsewhere),
        ];
        for (active, focused, focus) in cases {
            let view = view(active, &[window("window:w", focused)]);
            let place = find(&view, &own("block:tree")).unwrap();
            assert_eq!(place.focus, focus, "{active} {focused}");
        }
    }

    #[test]
    fn a_zoom_counts_only_on_the_pane_itself() {
        for (zoomed, is_zoomed) in [("block:tree", true), ("block:agent", false)] {
            let window = window_of("window:w", zoomed, Some(zoomed));
            let place = find(&view("window:w", &[window]), &own("block:tree")).unwrap();
            assert_eq!(place.is_zoomed, is_zoomed, "{zoomed}");
        }
    }

    #[test]
    fn a_floating_pane_has_no_share_of_the_window() {
        let mut window = window("window:w", "block:float");
        window["layers"].as_array_mut().unwrap().push(json!({
            "kind": "floating",
            "layout": pane("block:float", 0.0, 1.0),
        }));

        let place = find(&view("window:w", &[window]), &own("block:float")).unwrap();

        assert_eq!((place.focus, place.share), (Focus::Own, None));
    }

    #[test]
    fn a_pane_shows_in_the_shown_window_unless_a_zoomed_pane_covers_it() {
        let cases = [
            // The shown window, the tiled pane that fills it, and the focused one that does.
            ("window:w", None, None, Visibility::Shown),
            ("window:x", None, None, Visibility::Hidden),
            ("window:w", Some("block:tree"), None, Visibility::Shown),
            ("window:w", Some("block:agent"), None, Visibility::Hidden),
            (
                "window:w",
                Some("block:tree"),
                Some("block:tree"),
                Visibility::Shown,
            ),
            ("window:w", None, Some("block:float"), Visibility::Hidden),
        ];
        for (active, tiled, focused, visibility) in cases {
            let mut window = window_of("window:w", "block:agent", tiled);
            window["zoomed_block_id"] = json!(focused);

            let place = find(&view(active, &[window]), &own("block:tree")).unwrap();

            assert_eq!(
                place.visibility, visibility,
                "{active} {tiled:?} {focused:?}"
            );
        }
    }

    #[test]
    fn a_floating_pane_shows_over_a_zoomed_one_until_its_layer_is_minimized() {
        for (state, visibility) in [
            (json!(null), Visibility::Shown),
            (json!("minimized"), Visibility::Hidden),
        ] {
            let mut window = window_of("window:w", "block:agent", Some("block:agent"));
            window["layers"].as_array_mut().unwrap().push(json!({
                "kind": "floating",
                "state": state,
                "layout": pane("block:float", 0.0, 1.0),
            }));

            let place = find(&view("window:w", &[window]), &own("block:float")).unwrap();

            assert_eq!(place.visibility, visibility, "{state}");
        }
    }

    #[test]
    fn a_view_without_the_pane_is_an_error() {
        let view = view("window:w", &[window("window:w", "block:agent")]);

        assert_matches!(find(&view, &own("block:gone")), Err(_));
        assert_matches!(find(b"not json", &own("block:tree")), Err(_));
    }

    #[test]
    fn the_side_is_the_edge_the_pane_is_nearer_to() {
        let share = |left, width| Share { left, width };

        assert_eq!(share(0.7, 0.3).side(), Side::Right);
        assert_eq!(share(0.0, 0.3).side(), Side::Left);
        assert_eq!(share(0.2, 0.3).side(), Side::Left);
        assert_eq!(share(0.6, 0.2).side(), Side::Right);
    }

    #[test]
    fn columns_convert_between_the_pane_and_its_window() {
        let share = Share {
            left: 0.7,
            width: 0.3,
        };

        assert_eq!(share.window_columns(34), 113);
        assert_eq!(share.columns_of(113), 34);
        let nothing = Share {
            left: 0.0,
            width: 0.0,
        };
        assert_eq!(nothing.window_columns(34), u16::MAX);
    }
}
