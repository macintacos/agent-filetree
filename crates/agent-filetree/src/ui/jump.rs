//! The jump picker's rows: the recent folders (`zi`), outside files (`go`) or named lines (`gr`)
//! its filter finds, or why there are none.

use std::ffi::OsStr;

use agent_filetree::theme::{self, Glyphs};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::app::{App, Jump, Offer};
use crate::ui::palette::{Palette, Row};
use crate::ui::printable;
use crate::ui::search::PromptLine;

/// The jump picker: the filter, then as many matching places from `jump`'s offset on as
/// `list_area` fits.
pub(super) fn palette<'a>(app: &'a App, jump: &'a Jump, list_area: Rect) -> Palette<'a> {
    let glyphs = app.glyphs();
    let (sigil, status) = match jump.offer() {
        Offer::Ranking | Offer::RecentFolders(_) => ("zi ", "recent folders"),
        Offer::OutsideFiles(_) => ("go ", "edited outside"),
        Offer::References(_) => ("gr ", "named in replies"),
    };
    let rows: Vec<Row> = jump
        .matching()
        .skip(jump.offset())
        .take(usize::from(list_area.height))
        .map(|place| {
            let label = printable(OsStr::new(&place.label));
            let (icon, style) = match jump.offer() {
                Offer::Ranking | Offer::RecentFolders(_) => (glyphs.folder_closed, theme::FOLDER),
                Offer::OutsideFiles(_) | Offer::References(_) => {
                    let name = printable(place.path.file_name().unwrap_or_default());
                    (glyphs.file_icon(&name), Style::new())
                }
            };
            Row {
                line: row_line(
                    &Span::styled(icon, style),
                    &label,
                    glyphs.ellipsis,
                    usize::from(list_area.width),
                ),
                label: Span::raw(""),
            }
        })
        .collect();

    Palette {
        filter: PromptLine {
            sigil,
            prompt: jump.filter(),
            status: vec![Span::styled(status, theme::MUTED)],
        },
        notice: rows.is_empty().then(|| notice(glyphs, jump)),
        cursor: jump.cursor().checked_sub(jump.offset()),
        rows,
        shades: app.shades(),
        cursor_ground: app.cursor_ground(),
    }
}

/// Why no place shows.
fn notice(glyphs: &Glyphs, jump: &Jump) -> Line<'static> {
    let text = match jump.offer() {
        Offer::Ranking => format!("ranking{}", glyphs.ellipsis),
        Offer::RecentFolders(places) if places.is_empty() => "no recent folders".to_owned(),
        Offer::OutsideFiles(places) if places.is_empty() => "no files edited outside".to_owned(),
        Offer::References(places) if places.is_empty() => "no lines named in replies".to_owned(),
        Offer::RecentFolders(_) | Offer::OutsideFiles(_) | Offer::References(_) => {
            "no matches".to_owned()
        }
    };

    Line::styled(text, theme::MUTED)
}

/// ` <icon> <parent/><name>` in at most `width` columns, the name in the icon's style, and the
/// label cut from the left behind `ellipsis` when it does not fit so the name stays.
fn row_line(icon: &Span, label: &str, ellipsis: &str, width: usize) -> Line<'static> {
    let style = icon.style;
    let prefix = format!(" {} ", icon.content);
    let room = width.saturating_sub(Span::raw(&prefix).width());
    let label = fit(label, room, ellipsis);
    let name_start = label.rfind('/').map_or(0, |i| i + 1);
    let (parent, name) = label.split_at(name_start);

    Line::from(vec![
        Span::styled(prefix, style),
        Span::styled(parent.to_owned(), theme::MUTED),
        Span::styled(name.to_owned(), style),
    ])
}

/// `label`, or its longest tail behind `ellipsis` that fits `room` columns when it is wider.
pub(super) fn fit(label: &str, room: usize, ellipsis: &str) -> String {
    if Span::raw(label).width() <= room {
        return label.to_owned();
    }
    let room = room.saturating_sub(Span::raw(ellipsis).width());
    let start = label
        .char_indices()
        .map(|(i, _)| i)
        .find(|&i| Span::raw(&label[i..]).width() <= room)
        .unwrap_or(label.len());

    format!("{ellipsis}{}", &label[start..])
}

/// `text`, or its longest start before `ellipsis` that fits `room` columns when it is wider.
pub(super) fn cut_end(text: &str, room: usize, ellipsis: &str) -> String {
    if Span::raw(text).width() <= room {
        return text.to_owned();
    }
    let room = room.saturating_sub(Span::raw(ellipsis).width());
    let end = text
        .char_indices()
        .map(|(i, _)| i)
        .take_while(|&i| Span::raw(&text[..i]).width() <= room)
        .last()
        .unwrap_or(0);

    format!("{}{ellipsis}", &text[..end])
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

    use super::*;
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
            palette.rows[0].line.to_string(),
            format!(" {icon} /tmp/main.rs")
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
    fn cuts_a_wide_label_from_the_left() {
        let labels = ["~/code/a/very/deeply/nested/path/to/a-folder-named-target"];

        insta::assert_snapshot!("cut_label", draw_frame(&labels, 0, 40, 12).backend());
    }

    #[test]
    fn cuts_a_label_of_wide_characters_from_the_left() {
        let labels = ["~/写真/プロジェクト/とても長いフォルダの名前"];

        let terminal = draw_frame(&labels, 0, 30, 12);

        insta::assert_snapshot!("cut_wide_characters", terminal.backend());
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

        let text: String = palette
            .rows
            .iter()
            .map(|row| row.line.to_string())
            .collect();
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
