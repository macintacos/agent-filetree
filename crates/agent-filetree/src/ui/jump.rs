//! The jump picker's rows: the recent folders (`zi`), outside files (`go`) or named lines (`gr`)
//! its filter finds, or why there are none.

use std::ffi::OsStr;
use std::ops::Range;

use agent_filetree::theme::{self, Glyphs, Ink};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::app::{App, Jump, Offer, Query};
use crate::ui::excerpt::Excerpt;
use crate::ui::palette::Palette;
use crate::ui::printable;
use crate::ui::search::PromptLine;

/// The jump picker: the filter, then as many matching places from `jump`'s offset on as
/// `list_area` fits.
pub(super) fn palette<'a>(app: &'a App, jump: &'a Jump, list_area: Rect) -> Palette<'a> {
    let glyphs = app.glyphs();
    let quiet = app.shades().ink(Ink::Quiet);
    let (sigil, title) = match jump.offer() {
        Offer::Ranking | Offer::RecentFolders(_) => ("zi ", "recent folders"),
        Offer::OutsideFiles(_) => ("go ", "edited outside"),
        Offer::References(_) => ("gr ", "named in replies"),
    };
    let lines: Vec<Line> = jump
        .matching()
        .skip(jump.offset())
        .take(usize::from(list_area.height))
        .map(|place| {
            let label = printable(OsStr::new(&place.label));
            let icon = match jump.offer() {
                Offer::Ranking | Offer::RecentFolders(_) => {
                    Span::styled(glyphs.folder_closed, theme::FOLDER)
                }
                Offer::OutsideFiles(_) | Offer::References(_) => {
                    let name = printable(place.path.file_name().unwrap_or_default());
                    Span::raw(glyphs.file_icon(&name))
                }
            };
            let matches: Vec<_> = match jump.filter().query() {
                Query::Valid(matcher) => matcher.ranges(&label).collect(),
                Query::Empty | Query::Invalid => Vec::new(),
            };

            named_line(app, icon, &label, &matches, usize::from(list_area.width))
        })
        .collect();

    Palette {
        filter: PromptLine {
            sigil,
            hint: Span::styled(title, quiet),
            prompt: jump.filter(),
            status: Vec::new(),
        },
        notice: lines
            .is_empty()
            .then(|| Line::styled(notice(glyphs, jump), quiet)),
        cursor: jump.cursor().checked_sub(jump.offset()),
        lit: app.lit_item(jump.offset()),
        lines,
        shades: app.shades(),
        cursor_ground: app.cursor_ground(),
    }
}

/// Why no place shows.
fn notice(glyphs: &Glyphs, jump: &Jump) -> String {
    match jump.offer() {
        Offer::Ranking => format!("ranking{}", glyphs.ellipsis),
        Offer::RecentFolders(places) if places.is_empty() => "no recent folders".to_owned(),
        Offer::OutsideFiles(places) if places.is_empty() => "no files edited outside".to_owned(),
        Offer::References(places) if places.is_empty() => "no lines named in replies".to_owned(),
        Offer::RecentFolders(_) | Offer::OutsideFiles(_) | Offer::References(_) => {
            "no matches".to_owned()
        }
    }
}

/// `<icon> <name>  <folder>` in at most `width` columns, from the path `label` with its parts at
/// `matches` marked. The name is in the icon's style. The folder loses its start first, so the
/// name stays whole while it can.
pub(super) fn named_line(
    app: &App,
    icon: Span<'static>,
    label: &str,
    matches: &[Range<usize>],
    width: usize,
) -> Line<'static> {
    let ellipsis = app.glyphs().ellipsis;
    let style = icon.style;
    // A path that ends in its only `/` is all name.
    let name_start = label
        .rfind('/')
        .map(|slash| slash + 1)
        .filter(|&start| start < label.len())
        .unwrap_or(0);
    let folder = match name_start {
        0 => "",
        1 => "/",
        start => &label[..start - 1],
    };
    let in_name: Vec<_> = matches
        .iter()
        .map(|range| range.start.saturating_sub(name_start)..range.end.saturating_sub(name_start))
        .collect();

    let mut line = Line::from(vec![icon, Span::raw(" ")]);
    let room = width.saturating_sub(line.width());
    line.extend(Excerpt::to_end(&label[name_start..], room, ellipsis).spans(style, &in_name));

    let room = width.saturating_sub(line.width() + 2);
    let folder = Excerpt::to_end(folder, room, ellipsis);
    if !folder.is_blank() {
        line.push_span("  ");
        let quiet = Style::from(app.shades().ink(Ink::Quiet));
        line.extend(folder.spans(quiet, matches));
    }

    line
}

/// `label`, or its longest tail behind `ellipsis` that fits `room` columns when it is wider.
pub(super) fn fit(label: &str, room: usize, ellipsis: &str) -> String {
    Excerpt::to_end(label, room, ellipsis).to_string()
}

/// `text`, or its longest start before `ellipsis` that fits `room` columns when it is wider.
pub(super) fn cut_end(text: &str, room: usize, ellipsis: &str) -> String {
    Excerpt::from_start(text, room, ellipsis).to_string()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};

    use agent_filetree::follow::Followed;
    use agent_filetree::recent::{Place, PlaceKind, Ranking};
    use agent_filetree::theme::GlyphSet;
    use agent_filetree_core::{Activity, Kind, Phase, Reference, Replied};
    use ratatui::Terminal;
    use ratatui::backend::{Backend, TestBackend};
    use ratatui::style::Modifier;

    use super::*;
    use crate::app::mouse::tests::click_at;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs;
    use crate::ui::tests::{
        app_with_glyphs, band_rows, press, render_sized, typed, van_helsing_shades,
    };

    const LABELS: [&str; 3] = ["~/code/agent-filetree", "~/code/rex", "/tmp/scratch"];

    /// The app with the palette open and `labels` ranked into it.
    fn ranked(labels: &[&str]) -> App {
        let mut app = typed("zi");
        let folders = labels
            .iter()
            .map(|label| Place {
                path: PathBuf::from(label.replace('~', "/home")),
                kind: PlaceKind::Folder,
                label: (*label).to_owned(),
            })
            .collect();
        let ranking = Ranking {
            root: app.root().to_path_buf(),
            folders,
        };
        flow_for_event(&mut app, AppEvent::Ranked(ranking), &test_fs::fixture_fs());
        app
    }

    /// Ranks `labels` into the palette, presses `<Down>` `downs` times, and draws a `width` by
    /// `height` frame.
    fn draw_frame(labels: &[&str], downs: usize, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut app = ranked(labels);
        for _ in 0..downs {
            press(&mut app, "<Down>");
        }

        render_sized(&mut app, width, height)
    }

    #[test]
    fn draws_the_ranked_folders() {
        insta::assert_snapshot!("folders", draw_frame(&LABELS, 1, 60, 12).backend());
    }

    #[test]
    fn draws_the_folders_the_filter_finds() {
        for (state, filter) in [("filtered", "agent"), ("no_matches", "zzz")] {
            let mut app = ranked(&LABELS);
            press(&mut app, filter);

            insta::assert_snapshot!(state, render_sized(&mut app, 60, 12).backend());
        }
    }

    #[test]
    fn says_it_is_ranking() {
        let terminal = render_sized(&mut typed("zi"), 60, 12);

        insta::assert_snapshot!("ranking", terminal.backend());
    }

    #[test]
    fn says_when_there_is_nothing_to_offer() {
        insta::assert_snapshot!("no_folders", draw_frame(&[], 0, 60, 12).backend());
    }

    /// The app after `keys`, following a session whose agent wrote `paths` in order.
    fn wrote_outside(paths: &[&str], glyphs: GlyphSet, keys: &str) -> App {
        let mut app = app_with_glyphs(test_fs::fixture(), glyphs, "");
        let writes = paths
            .iter()
            .zip(1..)
            .map(|(path, at)| Activity {
                paths: vec![PathBuf::from(path)],
                at,
                ..test_fs::activity(path, Kind::Write, Phase::Succeeded)
            })
            .collect();
        for followed in [
            test_fs::shows("ses_a", test_fs::ROOT),
            Followed::Activity(writes),
        ] {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }

        press(&mut app, keys);
        app
    }

    #[test]
    fn draws_the_files_edited_outside() {
        let paths = ["/Users/me/.config/tool/config.toml", "/tmp/notes.md"];

        let mut app = wrote_outside(&paths, GlyphSet::Plain, "go");

        insta::assert_snapshot!("outside_files", render_sized(&mut app, 60, 12).backend());
    }

    #[test]
    fn says_when_no_file_was_edited_outside() {
        let mut app = wrote_outside(&[], GlyphSet::Plain, "go");

        insta::assert_snapshot!("no_outside_files", render_sized(&mut app, 60, 12).backend());
    }

    #[test]
    fn an_outside_file_takes_its_own_types_icon() {
        let app = wrote_outside(&["/tmp/main.rs"], GlyphSet::Nerd, "go");

        let palette = palette(&app, app.jump().unwrap(), Rect::new(0, 0, 60, 10));

        let icon = app.glyphs().file_icon("main.rs");
        assert_eq!(
            palette.lines[0].to_string(),
            format!("{icon} main.rs  /tmp")
        );
    }

    /// The app after `gr`, following a session whose agent named `lines` of files under the root,
    /// or of absolute paths, in one reply.
    fn named_in_replies(lines: &[(&str, usize)]) -> App {
        let mut app = app_with_glyphs(test_fs::fixture(), GlyphSet::Plain, "");
        let replied = Replied {
            at: 1,
            references: lines
                .iter()
                .map(|&(path, line)| Reference {
                    path: Path::new(test_fs::ROOT).join(path),
                    line: NonZeroUsize::new(line).unwrap(),
                })
                .collect(),
        };
        for followed in [
            test_fs::shows("ses_a", test_fs::ROOT),
            Followed::Replies {
                root: "ses_a".to_owned(),
                replies: vec![replied],
            },
        ] {
            flow_for_event(
                &mut app,
                AppEvent::Followed(followed),
                &test_fs::fixture_fs(),
            );
        }

        press(&mut app, "gr");
        app
    }

    #[test]
    fn draws_the_lines_named_in_replies() {
        let lines = [
            ("crates/core/lib.rs", 12),
            ("README.md", 3),
            ("/tmp/notes.md", 140),
        ];

        let mut app = named_in_replies(&lines);

        insta::assert_snapshot!("references", render_sized(&mut app, 60, 12).backend());
    }

    #[test]
    fn says_when_no_reply_named_a_line() {
        let mut app = named_in_replies(&[]);

        insta::assert_snapshot!("no_references", render_sized(&mut app, 60, 12).backend());
    }

    #[test]
    fn a_cut_reference_keeps_its_name_and_line() {
        let mut app = named_in_replies(&[("crates/agent-filetree/src/app/references.rs", 1234)]);

        insta::assert_snapshot!("cut_reference", render_sized(&mut app, 30, 12).backend());
    }

    #[test]
    fn a_cut_folder_keeps_its_end() {
        let labels = ["~/code/a/very/deeply/nested/path/to/a-folder-named-target"];

        insta::assert_snapshot!("cut_label", draw_frame(&labels, 0, 40, 12).backend());
    }

    #[test]
    fn a_folder_of_wide_characters_gives_way_to_the_name() {
        let labels = ["~/写真/プロジェクト/長いフォルダの名前"];

        let terminal = draw_frame(&labels, 0, 30, 12);

        insta::assert_snapshot!("cut_wide_characters", terminal.backend());
    }

    #[test]
    fn the_filters_match_is_underlined_in_the_name_and_the_folder() {
        let mut app = ranked(&["~/code/agent-codes"]);
        press(&mut app, "code");

        let terminal = render_sized(&mut app, 34, 12);

        let buffer = terminal.backend().buffer();
        let marked: String = (0..34)
            .filter(|&x| buffer[(x, 2)].modifier.contains(Modifier::UNDERLINED))
            .map(|x| buffer[(x, 2)].symbol())
            .collect();
        assert_eq!(marked, "codecode");
    }

    #[test]
    fn a_click_on_a_place_goes_there() {
        let mut app = named_in_replies(&[("README.md", 3), ("crates/Cargo.toml", 12)]);
        render_sized(&mut app, 34, 12);

        click_at(&mut app, (5, 3), 0);

        assert!(app.jump().is_none());
        let cursor = app.rows()[app.cursor()].id;
        let path = Path::new(test_fs::ROOT).join("crates/Cargo.toml");
        assert_eq!(app.tree().path(cursor), path);
    }

    #[test]
    fn the_selected_row_is_highlighted() {
        let terminal = draw_frame(&LABELS, 1, 60, 12);
        let buffer = terminal.backend().buffer();
        let highlighted_columns = |y: u16| {
            (0..60)
                .filter(|&x| buffer[(x, y)].modifier == theme::CURSOR_ROW.add_modifier)
                .count()
        };

        // The folders start under the title row and the filter line.
        assert_eq!([2, 3, 4].map(highlighted_columns), [0, 60, 0]);
    }

    #[test]
    fn the_selected_row_is_on_the_band() {
        let mut app = ranked(&LABELS);
        app.set_shades(van_helsing_shades());
        press(&mut app, "<Down>");

        assert_eq!(band_rows(&render_sized(&mut app, 60, 12), 0), [3]);
    }

    #[test]
    fn keeps_the_selection_drawn_in_a_short_frame() {
        let terminal = draw_frame(&LABELS, 2, 48, 4);

        assert!(terminal.backend().to_string().contains("scratch"));
    }

    /// The drawn screen can't show this: ratatui drops control characters as it draws.
    #[test]
    fn folder_labels_are_inert() {
        let app = ranked(&["/tmp/evil\x1b]0;x\x07/folder\x1b[2J"]);

        let palette = palette(&app, app.jump().unwrap(), Rect::new(0, 0, 60, 10));

        let text: String = palette.lines.iter().map(ToString::to_string).collect();
        assert!(text.contains("evil") && text.contains("folder"), "{text:?}");
        assert!(!text.contains(char::is_control), "{text:?}");
    }

    #[test]
    fn the_terminal_cursor_sits_in_the_filter() {
        let mut terminal = render_sized(&mut typed("ziab"), 60, 12);

        let cursor = terminal.backend_mut().get_cursor_position().unwrap();

        // Under the title row; the fixture is in no repo, so there is no branch row.
        assert_eq!((cursor.x, cursor.y), (5, 1));
    }
}
