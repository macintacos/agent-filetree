//! The header: the project and its branch, over a row that shows where in the project the root is.
//! While the pointer is on the header, the tree's toggles take the branch's place, and the row below
//! says what the hovered one does, or what the header had no room for.

use std::ffi::OsStr;
use std::path::Path;
use std::time::SystemTime;

use agent_filetree::git_status::{Branch, Head};
use agent_filetree::theme::{Glyphs, Ink};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Clear;

use super::{cells, cut_end, feed, ground, printable, root_name, saturate, switch, toggles};
use crate::app::{App, Target, Toggle};

/// The fewest cells of a cut branch's name worth showing.
const LEAST_BRANCH: usize = 6;

/// The blank cells kept before whatever sits at the header's right end.
const GAP: usize = 2;

/// Draws the header in `row` and places what the pointer can rest on there: the project, then
/// its branch and the repo's state, or, unless a bar under it has them, the toggles while the
/// pointer is on the row.
pub(super) fn draw(frame: &mut Frame, app: &mut App, row: Rect, has_bar: bool) {
    let project = project_name(app);
    app.place_target(row, Target::Header);

    if app.is_header_hovered() && !has_bar {
        draw_toggles(frame, app, &project, row);
    } else {
        draw_resting(frame, app, &project, row);
    }
}

/// Draws the project and its branch in `row`, and nothing for the pointer.
pub(super) fn draw_project(frame: &mut Frame, app: &App, row: Rect) {
    draw_branch(frame, app, &project_name(app), row);
}

fn project_name(app: &App) -> String {
    app.main_checkout().map_or_else(
        || root_name(app.project()),
        |name| printable(OsStr::new(name)),
    )
}

fn draw_toggles(frame: &mut Frame, app: &mut App, project: &str, row: Rect) {
    let strip_width = Toggle::CELLS * saturate(Toggle::ALL.len());
    let [project_area, _, strip] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(saturate(GAP)),
        Constraint::Length(strip_width),
    ])
    .areas(row);

    let room = usize::from(project_area.width);
    let project = cut_end(project, room, app.glyphs().ellipsis);
    frame.render_widget(Span::raw(project), project_area);

    toggles::draw(frame, app, strip);
}

// tests/it/lifecycle.rs waits for the project's name as its first-frame signal.
fn draw_resting(frame: &mut Frame, app: &App, project: &str, row: Rect) {
    let state = draw_branch(frame, app, project, row);

    // A line's own style would colour its whole area, the project's name too.
    let state = Line::from(Span::styled(state, app.shades().ink(Ink::Quiet)));
    frame.render_widget(state.right_aligned(), row);
}

/// Draws `project` and its branch, and returns the repo's state that fits beside them.
fn draw_branch(frame: &mut Frame, app: &App, project: &str, row: Rect) -> String {
    let branch = app.repo().map(|repo| &repo.branch);
    let text = Resting::fit(project, branch, app.glyphs(), usize::from(row.width));

    let place = Line::from(vec![
        Span::raw(text.project),
        Span::styled(text.branch, app.shades().ink(Ink::Quiet)),
    ]);
    frame.render_widget(place, row);

    text.state
}

/// The header's text at rest, fitted to its row.
#[derive(Debug, Default)]
struct Resting {
    project: String,
    /// The branch's mark and name, with the blank before them; empty without room for it.
    branch: String,
    /// The repo's state, for the row's right end; empty without room for it.
    state: String,
}

impl Resting {
    /// Shows the state in its longest form that leaves the branch whole. A branch too long for
    /// `width` is cut, then left out, and then the project is cut.
    fn fit(project: &str, branch: Option<&Branch>, glyphs: &Glyphs, width: usize) -> Self {
        let project_alone = || Self {
            project: cut_end(project, width, glyphs.ellipsis),
            ..Self::default()
        };
        let Some(branch) = branch else {
            return project_alone();
        };

        let (mark, name) = head(branch, glyphs);
        let name_start = cells(project) + 1 + cells(mark) + 1;
        let name_room = width.saturating_sub(name_start);
        let name_width = cells(&name);
        if name_width > name_room && name_room < LEAST_BRANCH {
            return project_alone();
        }

        let state = [Form::Words, Form::Signs, Form::ChangesAlone]
            .into_iter()
            .map(|form| state(branch, glyphs, form))
            .find(|state| name_start + name_width + GAP + cells(state) <= width)
            .unwrap_or_default();

        Self {
            project: project.to_owned(),
            branch: format!(" {mark} {}", cut_end(&name, name_room, glyphs.ellipsis)),
            state,
        }
    }
}

/// The mark that says what HEAD points at, and its branch's or commit's name.
fn head(branch: &Branch, glyphs: &Glyphs) -> (&'static str, String) {
    let (mark, name) = match &branch.head {
        Head::Branch(name) => (glyphs.branch, name),
        Head::Detached(commit) => (glyphs.detached, commit),
    };

    (mark, printable(OsStr::new(name)))
}

/// How the header words the repo's state.
#[derive(Debug, Clone, Copy)]
enum Form {
    /// `⇡1 · 5 changed`
    Words,
    /// `⇡1 ±5`
    Signs,
    /// `±5`
    ChangesAlone,
}

/// The commits ahead of and behind the upstream, and the changed entries, leaving out zeros.
fn state(branch: &Branch, glyphs: &Glyphs, form: Form) -> String {
    let commits = commits_apart(branch, glyphs);
    let signed = |count| format!("{}{count}", glyphs.changed);

    match (branch.dirty, form) {
        (0, Form::Words | Form::Signs) => commits,
        (0, Form::ChangesAlone) => String::new(),
        (dirty, Form::ChangesAlone) => signed(dirty),
        (dirty, Form::Words) if commits.is_empty() => format!("{dirty} changed"),
        (dirty, Form::Signs) if commits.is_empty() => signed(dirty),
        (dirty, Form::Words) => format!("{commits} {} {dirty} changed", glyphs.separator),
        (dirty, Form::Signs) => format!("{commits} {}", signed(dirty)),
    }
}

/// `⇡1 ⇣2`: the commits ahead of and behind the upstream, leaving out zeros.
fn commits_apart(branch: &Branch, glyphs: &Glyphs) -> String {
    let (ahead, behind) = branch.ahead_behind.unwrap_or_default();
    let counts: Vec<String> = [(glyphs.ahead, ahead), (glyphs.behind, behind)]
        .into_iter()
        .filter(|&(_, count)| count > 0)
        .map(|(mark, count)| format!("{mark}{count}"))
        .collect();

    counts.join(" ")
}

/// Draws in `row`, the one under the header, the switch between every file and the touched ones, and
/// before it the root's path in its project, while the root is not the project's top. The path goes
/// on, quieter, to the cursor's folder once that folder's row has scrolled away.
pub(super) fn draw_place(frame: &mut Frame, app: &mut App, row: Rect) {
    let row = switch::draw(frame, app, row);
    let folder = app.folder_above();
    let folder = folder.as_deref().unwrap_or(app.root());
    let path = printable(relative(folder, app.project()));
    if path.is_empty() || row.is_empty() {
        return;
    }

    let (room, ellipsis) = (usize::from(row.width), app.glyphs().ellipsis);
    let onward = printable(relative(folder, app.root()));
    let (text, roots_len) = if let Some(text) = feed::fit_folder(&path, room, ellipsis) {
        let roots_len = text.strip_suffix(&onward).map_or(0, str::len);
        (text, roots_len)
    } else {
        let text = cut_end(&path, room, ellipsis);
        let kept = text.len().saturating_sub(ellipsis.len());
        (text, kept.min(path.len() - onward.len()))
    };

    let (roots_part, onward) = text.split_at(roots_len);
    let quiet = Span::styled(onward, app.shades().ink(Ink::Quiet));
    frame.render_widget(Line::from(vec![Span::raw(roots_part), quiet]), row);
}

/// The path of `folder` from `above`, empty for `above` itself.
fn relative<'a>(folder: &'a Path, above: &Path) -> &'a OsStr {
    folder.strip_prefix(above).unwrap_or(folder).as_os_str()
}

/// While the pointer is on the header, draws its hint in `below`: what a click on the hovered
/// toggle does, at the right, or what the toggles cover, at the left.
pub(super) fn draw_hint(frame: &mut Frame, app: &mut App, below: Rect, now: SystemTime) {
    if !app.is_header_hovered() {
        return;
    }

    let width = usize::from(below.width);
    let hint = match app.hovered_toggle() {
        Some((toggle, _)) => toggles::hint(app, toggle, width).right_aligned(),
        None => covered(app, width, now),
    };
    if hint.width() == 0 {
        return;
    }

    frame.render_widget(Clear, below);
    frame.render_widget(hint, below);
    ground::draw_ends(frame, app, below);
}

/// The branch, then as much as fits of the repo's state, the upstream when the config asks for
/// it, and the agent's last git call; nothing outside a repo.
fn covered(app: &App, width: usize, now: SystemTime) -> Line<'static> {
    let Some(repo) = app.repo() else {
        return Line::default();
    };
    let glyphs = app.glyphs();
    let quiet = Style::new().fg(app.shades().ink(Ink::Quiet));

    let state = Line::styled(state(&repo.branch, glyphs, Form::Words), quiet);
    let upstream = app.shown_upstream().map_or_else(Line::default, |name| {
        Line::styled(printable(OsStr::new(name)), quiet)
    });
    let git_call = app
        .shown_family()
        .and_then(|family| feed::last_git_call(&family.feed, glyphs, now, quiet))
        .unwrap_or_default();

    let (_, name) = head(&repo.branch, glyphs);
    let mut line = Line::raw(cut_end(&name, width, glyphs.ellipsis));
    let separator = Span::styled(format!(" {} ", glyphs.separator), quiet);
    for fact in [state, upstream, git_call] {
        let fact_width = fact.width();
        if fact_width == 0 {
            continue;
        }
        if line.width() + separator.width() + fact_width > width {
            break;
        }
        line.push_span(separator.clone());
        // A line's style is not its spans', which are all that joins another line.
        let style = fact.style;
        line.extend(fact.spans.into_iter().map(|span| span.patch_style(style)));
    }

    line
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use agent_filetree::git_status::{Branch, GitRead, Head, Repo};
    use agent_filetree::rex::{Device, News};
    use agent_filetree::theme::{GlyphSet, Ink};
    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree_core::Phase;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
    use ratatui::style::{Color, Modifier};

    use crate::app::touch::tests::touch_at;
    use crate::app::{App, AppEvent, Flow, Toggle, flow_for_event, flow_for_input};
    use crate::test_fs::{self, MemFs};
    use crate::ui::tests::{
        app_with_config, app_with_glyphs, auto_reveal, click_at, follow_a_push, in_repo, mouse_at,
        on_branch, press, render_sized, row_text, typed, van_helsing_shades,
    };

    fn on_main(ahead_behind: Option<(u64, u64)>, dirty: usize) -> App {
        in_repo(Head::Branch("main".into()), ahead_behind, dirty)
    }

    /// The header of `app`, drawn `width` columns wide, its trailing blanks trimmed.
    fn header(app: &mut App, width: u16) -> String {
        row_text(&render_sized(app, width, 12), 0)
            .trim_end()
            .to_owned()
    }

    /// The row under the header of `app` in a pane 24 rows tall, where it covers nothing.
    fn hint(app: &mut App, width: u16) -> String {
        row_text(&render_sized(app, width, 24), 1)
    }

    #[test]
    fn the_state_takes_its_longest_form_that_leaves_the_branch_whole() {
        let mut app = on_main(Some((1, 2)), 5);
        for (width, expected) in [
            (44, "agent-filetree git main    ^1 v2 - 5 changed"),
            (42, "agent-filetree git main  ^1 v2 - 5 changed"),
            (41, "agent-filetree git main          ^1 v2 *5"),
            (33, "agent-filetree git main  ^1 v2 *5"),
            (32, "agent-filetree git main       *5"),
            (27, "agent-filetree git main  *5"),
            (26, "agent-filetree git main"),
        ] {
            assert_eq!(header(&mut app, width), expected, "{width}");
        }
    }

    #[test]
    fn the_state_leaves_out_what_is_zero() {
        for (ahead_behind, dirty, expected) in [
            (None, 0, "agent-filetree git main"),
            (Some((0, 0)), 0, "agent-filetree git main"),
            (Some((3, 0)), 0, "agent-filetree git main               ^3"),
            (None, 1, "agent-filetree git main        1 changed"),
        ] {
            let mut app = on_main(ahead_behind, dirty);

            assert_eq!(header(&mut app, 40), expected, "{ahead_behind:?} {dirty}");
        }
    }

    #[test]
    fn a_narrow_header_cuts_the_branch_then_drops_it_then_cuts_the_project() {
        let mut app = in_repo(Head::Branch("feat/session-refresh".into()), Some((1, 0)), 5);
        for (width, expected) in [
            (39, "agent-filetree git feat/session-refresh"),
            (38, "agent-filetree git feat/session-refre~"),
            (25, "agent-filetree git feat/~"),
            (24, "agent-filetree"),
            (10, "agent-fil~"),
            (1, "~"),
        ] {
            assert_eq!(header(&mut app, width), expected, "{width}");
        }
    }

    #[test]
    fn a_detached_head_shows_its_commit() {
        let mut app = in_repo(Head::Detached("1a2b3c4".into()), None, 0);

        assert_eq!(header(&mut app, 40), "agent-filetree HEAD 1a2b3c4");
    }

    #[test]
    fn outside_a_repo_the_header_is_the_root_folders_name() {
        for (root, width, expected) in [
            ("/work/orbit", 40, "orbit"),
            ("/", 40, "/"),
            ("/work/evil\u{1b}[2J\u{9b}name", 40, "evil[2Jname"),
            // Each of these characters is two cells wide, and the buffer pads each with a blank.
            ("/work/日本語のプロジェクト", 10, "日 本 語 の ~"),
        ] {
            let fs = MemFs {
                dirs: HashMap::from([(root.into(), Vec::new())]),
                ..MemFs::default()
            };
            let tree = Tree::new(Path::new(root), SortOrder::default(), &fs).unwrap();

            let row = header(&mut app_with_config(tree, ""), width);

            assert_eq!(row, expected);
        }
    }

    #[test]
    fn the_branch_and_the_state_are_quiet_beside_the_project() {
        let mut app = on_main(None, 5);
        app.set_shades(&van_helsing_shades());
        let quiet = app.shades().ink(Ink::Quiet);

        let terminal = render_sized(&mut app, 40, 12);

        let colour_at = |x: u16| terminal.backend().buffer()[(x, 0)].fg;
        assert_eq!(colour_at(0), Color::Reset, "the project");
        assert_eq!(colour_at(19), quiet, "the branch");
        assert_eq!(colour_at(39), quiet, "the state");
    }

    /// The fixture's root as a worktree of the checkout at `/src/orbit`, whose shared git folder is
    /// `common`.
    fn worktree_of(common: &str) -> MemFs {
        let mut fs = test_fs::fixture_fs();
        let git_dir = Path::new(common).join("worktrees/wt");
        fs.files.insert(
            Path::new(test_fs::ROOT).join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        );
        fs.files
            .insert(git_dir.join("commondir"), "../..\n".to_owned());
        fs.links
            .insert(git_dir.join("../.."), Some(PathBuf::from(common)));
        fs
    }

    #[test]
    fn a_worktree_shows_its_main_checkouts_name() {
        let mut submodule = test_fs::fixture_fs();
        submodule.files.insert(
            Path::new(test_fs::ROOT).join(".git"),
            "gitdir: /src/orbit/.git/modules/wt\n".to_owned(),
        );
        submodule
            .dirs
            .insert("/src/orbit/.git/modules/wt".into(), Vec::new());
        for (fs, project) in [
            (worktree_of("/src/orbit/.git"), "orbit"),
            (worktree_of("/src/orbit/.bare"), "orbit"),
            (worktree_of("/src/orbit.git"), "orbit"),
            (submodule, "agent-filetree"),
            (test_fs::fixture_fs(), "agent-filetree"),
        ] {
            let mut app = typed("");
            let read = GitRead {
                root: PathBuf::from(test_fs::ROOT),
                repo: Some(on_branch_repo("main")),
            };

            flow_for_event(&mut app, AppEvent::GitRead(read), &fs);

            assert_eq!(header(&mut app, 60), format!("{project} git main"));
        }
    }

    /// An app whose tree went to `folder` of the fixture's root with the agent.
    fn moved_to(folder: &str, fs: &MemFs) -> App {
        let mut app = typed("");
        let directory = Path::new(test_fs::ROOT).join(folder);
        let shown = AppEvent::Followed(test_fs::shows("ses_a", directory));
        flow_for_event(&mut app, shown, fs);
        app
    }

    #[test]
    fn a_root_inside_the_project_shows_its_path_under_the_projects_name() {
        let fs = test_fs::fixture_fs();
        for (folder, height, expected) in [
            ("crates", 24, ["agent-filetree", "crates", "", "core"]),
            (
                "crates/core",
                24,
                ["agent-filetree", "crates/core", "", "CLAUDE.md"],
            ),
            // Too short for a blank row between the path and the tree.
            (
                "crates/core",
                23,
                ["agent-filetree", "crates/core", "CLAUDE.md", "lib.rs"],
            ),
        ] {
            let terminal = render_sized(&mut moved_to(folder, &fs), 40, height);

            let rows = [0, 1, 2, 3].map(|y| row_text(&terminal, y));
            for (row, text) in rows.iter().zip(expected) {
                assert!(row.contains(text), "{folder} {height}: {rows:?}");
                assert_eq!(row.trim().is_empty(), text.is_empty(), "{rows:?}");
            }
        }
    }

    /// An app that starts in `crates/core` of the fixture's root.
    fn started_in_core(fs: &MemFs) -> App {
        let core = Path::new(test_fs::ROOT).join("crates/core");
        let tree = Tree::new(&core, SortOrder::default(), fs).unwrap();
        let mut app = app_with_config(tree, "");
        app.note_project(fs);
        app
    }

    fn read_git(app: &mut App, repo: Option<Repo>, fs: &MemFs) {
        let root = app.root().to_path_buf();
        flow_for_event(app, AppEvent::GitRead(GitRead { root, repo }), fs);
    }

    #[test]
    fn a_tree_that_starts_inside_the_project_shows_its_path_before_git_is_read() {
        let mut app = started_in_core(&test_fs::fixture_fs());

        assert_eq!(header(&mut app, 40), "agent-filetree");
        assert_eq!(hint(&mut app, 40).trim_end(), "crates/core");
    }

    #[test]
    fn a_root_whose_repo_goes_away_is_its_own_project() {
        let mut fs = test_fs::fixture_fs();
        let mut app = started_in_core(&fs);
        read_git(&mut app, Some(on_branch_repo("main")), &fs);
        assert_eq!(header(&mut app, 40), "agent-filetree git main");

        fs.links.insert(Path::new(test_fs::ROOT).join(".git"), None);
        read_git(&mut app, None, &fs);

        assert_eq!(header(&mut app, 40), "core");
        assert_eq!(hint(&mut app, 40).trim_end(), "");
    }

    #[test]
    fn a_root_that_becomes_a_repo_inside_another_is_its_own_project() {
        let mut fs = test_fs::fixture_fs();
        let mut app = started_in_core(&fs);
        read_git(&mut app, Some(on_branch_repo("main")), &fs);
        assert_eq!(header(&mut app, 40), "agent-filetree git main");

        let git = Path::new(test_fs::ROOT).join("crates/core/.git");
        fs.dirs.insert(git, Vec::new());
        read_git(&mut app, Some(on_branch_repo("trunk")), &fs);

        assert_eq!(header(&mut app, 40), "core git trunk");
        assert_eq!(hint(&mut app, 40).trim_end(), "");
    }

    #[test]
    fn draws_a_tree_inside_the_project_under_its_path() {
        let fs = test_fs::fixture_fs();
        let mut app = started_in_core(&fs);
        read_git(&mut app, Some(on_branch_repo("main")), &fs);

        insta::assert_snapshot!(render_sized(&mut app, 40, 24).backend());
    }

    #[test]
    fn the_roots_path_is_cut_from_the_left_and_a_name_too_long_for_the_row_from_the_right() {
        let fs = test_fs::fixture_fs();
        for (width, expected) in [
            (11, "crates/core"),
            (10, "~/core"),
            (6, "~/core"),
            (5, "crat~"),
        ] {
            let terminal = render_sized(&mut moved_to("crates/core", &fs), width, 24);

            assert_eq!(row_text(&terminal, 1).trim_end(), expected, "{width}");
        }
    }

    #[test]
    fn a_root_inside_a_worktree_keeps_its_main_checkouts_name() {
        let fs = worktree_of("/src/orbit/.git");

        assert_eq!(header(&mut moved_to("crates/core", &fs), 40), "orbit");
    }

    #[test]
    fn the_cursors_folder_goes_on_from_the_roots_path_in_a_quieter_colour() {
        let mut fs = deep_fs();
        fs.dirs.insert("/w/.git".into(), Vec::new());
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_config(tree, "");
        app.set_shades(&van_helsing_shades());
        let shown = AppEvent::Followed(test_fs::shows("ses_a", "/w/crates"));
        flow_for_event(&mut app, shown, &fs);
        open_every_folder(&mut app, &fs);
        render_sized(&mut app, 40, 24);
        press(&mut app, "30j");

        let terminal = render_sized(&mut app, 40, 24);

        assert_eq!(row_text(&terminal, 1).trim_end(), "crates/api/src");
        let colour_at = |x: u16| terminal.backend().buffer()[(x, 1)].fg;
        let quiet = app.shades().ink(Ink::Quiet);
        assert_eq!([0, 6].map(colour_at), [Color::Reset; 2], "crates/");
        assert_eq!([7, 13].map(colour_at), [quiet; 2], "api/src");
    }

    #[test]
    fn the_roots_path_keeps_its_colour_where_the_cursors_folder_is_cut_from_the_right() {
        let long = "regenerated-snapshots-of-the-header";
        let crates = Path::new("/w/crates");
        let mut fs = deep_fs();
        let files = fs.dirs[Path::new("/w/crates/api/src")].clone();
        fs.dirs.insert(crates.into(), vec![test_fs::dir(long, 1)]);
        fs.dirs.insert(crates.join(long), files);
        fs.dirs.insert("/w/.git".into(), Vec::new());
        let tree = Tree::new(crates, SortOrder::default(), &fs).unwrap();
        let mut app = app_with_config(tree, "");
        app.note_project(&fs);
        app.set_shades(&van_helsing_shades());
        open_every_folder(&mut app, &fs);
        render_sized(&mut app, 34, 24);
        press(&mut app, "30j");

        let terminal = render_sized(&mut app, 34, 24);

        assert_eq!(row_text(&terminal, 1), "crates/regenerated-snapshots-of-t~");
        let colour_at = |x: u16| terminal.backend().buffer()[(x, 1)].fg;
        let quiet = app.shades().ink(Ink::Quiet);
        assert_eq!([0, 6].map(colour_at), [Color::Reset; 2], "crates/");
        assert_eq!([7, 33].map(colour_at), [quiet; 2], "the cut folder");
    }

    fn on_branch_repo(name: &str) -> Repo {
        Repo {
            branch: Branch {
                head: Head::Branch(name.into()),
                upstream: None,
                ahead_behind: None,
                dirty: 0,
            },
            statuses: HashMap::new(),
            line_counts: HashMap::new(),
            since: None,
            tracked_ignored: HashSet::new(),
        }
    }

    #[test]
    fn a_pane_of_24_rows_puts_a_blank_row_under_the_header() {
        let first_rows = |height| {
            let terminal = render_sized(&mut typed(""), 40, height);
            [1, 2].map(|y| row_text(&terminal, y).contains(".git"))
        };

        assert_eq!(first_rows(23), [true, false]);
        assert_eq!(first_rows(24), [false, true]);
    }

    /// `/w`, whose `crates/api/src` holds 40 files, with 40 files of its own.
    fn deep_fs() -> MemFs {
        let files = |letter: char| {
            (0..40)
                .map(|i| test_fs::file(&format!("{letter}{i:02}.rs"), 1, 1))
                .collect::<Vec<_>>()
        };
        let mut root = files('z');
        root.insert(0, test_fs::dir("crates", 1));
        MemFs {
            dirs: HashMap::from([
                (PathBuf::from("/w"), root),
                (PathBuf::from("/w/crates"), vec![test_fs::dir("api", 1)]),
                (PathBuf::from("/w/crates/api"), vec![test_fs::dir("src", 1)]),
                (PathBuf::from("/w/crates/api/src"), files('a')),
            ]),
            ..MemFs::default()
        }
    }

    fn open_every_folder(app: &mut App, fs: &MemFs) {
        for key in "zR".chars() {
            let key = Event::Key(KeyEvent::from(KeyCode::Char(key)));
            flow_for_input(app, &key, fs);
        }
    }

    /// An app over [`deep_fs`] with every folder open.
    fn deep() -> App {
        let fs = deep_fs();
        let tree = Tree::new(Path::new("/w"), SortOrder::default(), &fs).unwrap();
        let mut app = app_with_config(tree, "");
        open_every_folder(&mut app, &fs);
        app
    }

    #[test]
    fn the_row_under_the_header_shows_the_cursors_folder_once_its_row_is_off_the_top() {
        for (keys, width, expected) in [
            ("gg", 40, ""),
            // The folder's own row is still the first on screen, then it is not.
            ("21j", 40, ""),
            ("22j", 40, "crates/api/src"),
            ("30j", 40, "crates/api/src"),
            ("30j", 14, "crates/api/src"),
            ("30j", 13, "~/api/src"),
            ("30j", 8, "~/src"),
            ("30j", 4, "cra~"),
            // In the root.
            ("G", 40, ""),
        ] {
            let mut app = deep();
            render_sized(&mut app, width, 24);
            press(&mut app, keys);
            app.set_shades(&van_helsing_shades());

            let terminal = render_sized(&mut app, width, 24);

            assert_eq!(
                row_text(&terminal, 1).trim_end(),
                expected,
                "{keys} {width}"
            );
            let colour = terminal.backend().buffer()[(0, 1)].fg;
            let quiet = app.shades().ink(Ink::Quiet);
            assert_eq!(colour == quiet, !expected.is_empty(), "{keys} {width}");
        }
    }

    #[test]
    fn the_cursors_folder_leaves_with_the_cursor_and_gives_way_to_the_headers_hint() {
        let mut app = deep();
        render_sized(&mut app, 40, 24);
        press(&mut app, "30j");
        assert_eq!(hint(&mut app, 40).trim_end(), "crates/api/src");

        hover(&mut app, 40, column_of(Toggle::Folds, 40));
        assert!(!hint(&mut app, 40).contains("crates/api/src"));

        mouse_at(&mut app, MouseEventKind::Moved, 4, 5);
        for _ in 0..30 {
            mouse_at(&mut app, MouseEventKind::ScrollDown, 4, 5);
        }
        assert_eq!(hint(&mut app, 40).trim_end(), "");
    }

    /// Moves the pointer to `column` of the header of `app`, drawn `width` columns and 24 rows.
    fn hover(app: &mut App, width: u16, column: u16) -> Flow {
        render_sized(app, width, 24);
        mouse_at(app, MouseEventKind::Moved, column, 0)
    }

    fn hide_details(app: &mut App) {
        if app.are_details_shown() {
            press(app, "I");
        }
    }

    /// The column of `toggle`'s glyph in a header `width` columns wide.
    fn column_of(toggle: Toggle, width: u16) -> u16 {
        let index = Toggle::ALL.iter().position(|&t| t == toggle).unwrap();
        width - 14 + 3 * u16::try_from(index).unwrap()
    }

    #[test]
    fn under_the_pointer_the_toggles_take_the_branchs_place() {
        let mut app = on_main(None, 5);
        hide_details(&mut app);

        assert_eq!(hover(&mut app, 40, 0), Flow::Redraw);

        assert_eq!(
            row_text(&render_sized(&mut app, 40, 24), 0),
            "agent-filetree            N  -  a  p  i "
        );
        assert_eq!(
            row_text(&render_sized(&mut app, 28, 24), 0),
            "agent-file~   N  -  a  p  i "
        );
    }

    #[test]
    fn a_toggle_that_is_off_is_faint() {
        let mut app = typed("P");
        app.set_shades(&van_helsing_shades());
        hover(&mut app, 40, 0);

        let terminal = render_sized(&mut app, 40, 24);

        let faint = app.shades().ink(Ink::Faint);
        let colour_of = |toggle| terminal.backend().buffer()[(column_of(toggle, 40), 0)].fg;
        assert_eq!(colour_of(Toggle::AutoCollapse), faint);
        assert_eq!(colour_of(Toggle::Preview), Color::Reset);
    }

    #[test]
    fn a_toggle_is_bold_on_the_hover_ground_and_on_the_band_while_pressed() {
        let mut app = typed("");
        app.set_shades(&van_helsing_shades());
        let toggle = column_of(Toggle::Folds, 40);
        hover(&mut app, 40, toggle);
        let lit = |app: &mut App, ground| -> Vec<u16> {
            let terminal = render_sized(app, 40, 24);
            let buffer = terminal.backend().buffer();
            (0..40)
                .filter(|&x| buffer[(x, 0)].bg == ground)
                .filter(|&x| buffer[(x, 0)].modifier.contains(Modifier::BOLD))
                .collect()
        };

        assert_eq!(lit(&mut app, Color::Rgb(0x1c, 0x1d, 0x1f)), [28, 29, 30]);
        mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), toggle, 0);
        assert_eq!(lit(&mut app, Color::Rgb(0x23, 0x24, 0x26)), [28, 29, 30]);
    }

    #[test]
    fn without_colours_the_hovered_toggle_is_underlined_and_the_pressed_one_reversed() {
        let mut app = typed("");
        let toggle = column_of(Toggle::Folds, 40);
        hover(&mut app, 40, toggle);
        let look = |app: &mut App| {
            let terminal = render_sized(app, 40, 24);
            terminal.backend().buffer()[(toggle, 0)].modifier
        };

        assert_eq!(look(&mut app), Modifier::UNDERLINED | Modifier::BOLD);
        mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), toggle, 0);
        assert!(look(&mut app).contains(Modifier::REVERSED));
    }

    #[test]
    fn the_row_below_says_what_a_click_does_and_its_key() {
        for (keys, toggle, expected) in [
            ("", Toggle::Sort, "             sort: name -> git og"),
            ("og", Toggle::Sort, "         sort: git -> modified om"),
            ("om", Toggle::Sort, "        sort: modified -> name on"),
            ("", Toggle::Folds, "         collapse every folder zM"),
            ("zM", Toggle::Folds, "           expand every folder zR"),
            (
                "",
                Toggle::AutoCollapse,
                "close folders the agent opened zA",
            ),
            (
                "zA",
                Toggle::AutoCollapse,
                " keep folders the agent opened zA",
            ),
            ("", Toggle::Preview, "              peek at each file P"),
            ("P", Toggle::Preview, "          stop peeking at files P"),
        ] {
            let mut app = typed(keys);
            hover(&mut app, 33, column_of(toggle, 33));

            assert_eq!(hint(&mut app, 33), expected, "{toggle:?} after {keys:?}");
        }
    }

    #[test]
    fn a_hint_follows_what_the_agent_opens_and_auto_collapse_closes() {
        let mut app = typed("zMzA");
        hover(&mut app, 40, column_of(Toggle::Folds, 40));
        assert_eq!(hint(&mut app, 40).trim(), "expand every folder zR");

        auto_reveal(&mut app);
        assert_eq!(hint(&mut app, 40).trim(), "collapse every folder zM");

        let later = test_fs::now() + Duration::from_secs(60);
        app.advance(later, &test_fs::fixture_fs());
        hover(&mut app, 40, column_of(Toggle::Folds, 40));
        assert_eq!(hint(&mut app, 40).trim(), "expand every folder zR");
    }

    #[test]
    fn a_hint_too_wide_for_the_pane_drops_its_key_then_cuts_its_words() {
        for (width, expected) in [
            (32, "  close folders the agent opened"),
            (30, "close folders the agent opened"),
            (28, "close folders the agent ope~"),
        ] {
            let mut app = typed("");
            hover(&mut app, width, column_of(Toggle::AutoCollapse, width));

            assert_eq!(hint(&mut app, width), expected);
        }
    }

    #[test]
    fn a_hint_shows_the_first_of_a_rebound_actions_keys_and_none_when_unbound() {
        let config = "[keymap]\nsort_by_git_status = [\"og\", \"gs\"]\ncollapse_all = []\n";
        let mut app = app_with_config(test_fs::fixture(), config);

        hover(&mut app, 40, column_of(Toggle::Sort, 40));
        assert_eq!(hint(&mut app, 40).trim(), "sort: name -> git og");
        hover(&mut app, 40, column_of(Toggle::Folds, 40));
        assert_eq!(hint(&mut app, 40).trim(), "collapse every folder");
    }

    #[test]
    fn beside_the_toggles_the_row_below_says_what_they_cover() {
        let mut app = in_repo(Head::Branch("feat/session-refresh".into()), Some((1, 0)), 5);
        follow_a_push(&mut app, Phase::Succeeded, None);
        for (width, expected) in [
            (53, "feat/session-refresh - ^1 - 5 changed - pushed 2m ago"),
            (52, "feat/session-refresh - ^1 - 5 changed"),
            (36, "feat/session-refresh"),
            (20, "feat/session-refresh"),
            (18, "feat/session-refr~"),
        ] {
            hover(&mut app, width, 0);

            assert_eq!(hint(&mut app, width).trim_end(), expected, "{width}");
        }
    }

    #[test]
    fn the_row_below_names_the_upstream_when_the_config_asks() {
        let branch = Branch {
            head: Head::Branch("main".into()),
            upstream: Some("origin/\u{1b}[2Jmain".into()),
            ahead_behind: Some((2, 0)),
            dirty: 0,
        };
        let mut app = on_branch(branch, "[branch_row]\nupstream = true\n");

        hover(&mut app, 60, 0);

        assert_eq!(hint(&mut app, 60).trim_end(), "main - ^2 - origin/[2Jmain");
    }

    #[test]
    fn a_short_pane_shows_the_hint_over_the_trees_first_row() {
        let mut app = typed("");
        let first_row = row_text(&render_sized(&mut app, 40, 12), 1);

        mouse_at(
            &mut app,
            MouseEventKind::Moved,
            column_of(Toggle::Folds, 40),
            0,
        );
        let hinted = row_text(&render_sized(&mut app, 40, 12), 1);
        assert_eq!(hinted.trim(), "collapse every folder zM");

        press(&mut app, "<F12>");
        assert_eq!(row_text(&render_sized(&mut app, 40, 12), 1), first_row);
    }

    #[test]
    fn the_toggles_leave_with_the_pointer_on_any_key_and_on_a_focus_loss() {
        type Leave = fn(&mut App) -> Flow;
        let leaves: [(&str, Leave); 3] = [
            ("the pointer moves to the tree", |app| {
                mouse_at(app, MouseEventKind::Moved, 20, 5)
            }),
            ("a key that does nothing", |app| {
                let key = Event::Key(KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE));
                flow_for_input(app, &key, &test_fs::fixture_fs())
            }),
            ("a focus loss", |app| {
                flow_for_input(app, &Event::FocusLost, &test_fs::fixture_fs())
            }),
        ];

        for (name, leave) in leaves {
            let mut app = on_main(None, 5);
            let resting = header(&mut app, 40);
            hover(&mut app, 40, column_of(Toggle::Folds, 40));
            assert_ne!(header(&mut app, 40), resting, "{name}");

            assert_eq!(leave(&mut app), Flow::Redraw, "{name}");

            assert_eq!(header(&mut app, 40), resting, "{name}");
            assert_eq!(hint(&mut app, 40).trim(), "", "{name}");
        }
    }

    #[test]
    fn the_toggles_leave_three_seconds_after_the_last_mouse_event() {
        let fs = test_fs::fixture_fs();
        let mut app = on_main(None, 5);
        let resting = header(&mut app, 40);
        let start = test_fs::now();
        let seconds = Duration::from_secs;

        hover(&mut app, 40, 0);
        assert_eq!(app.next_wake(start + seconds(1)), Some(seconds(2)));
        app.advance(start + Duration::from_millis(2_999), &fs);
        assert_ne!(header(&mut app, 40), resting);

        app.advance(start + seconds(3), &fs);

        assert_eq!(header(&mut app, 40), resting);
        assert_eq!(app.next_wake(start + seconds(3)), None);
    }

    #[test]
    fn the_toggles_stay_while_a_button_is_held_on_one() {
        let mut app = typed("");
        hover(&mut app, 40, column_of(Toggle::Folds, 40));
        let hovered = header(&mut app, 40);
        let press = MouseEventKind::Down(MouseButton::Left);
        mouse_at(&mut app, press, column_of(Toggle::Folds, 40), 0);

        let later = test_fs::now() + Duration::from_secs(10);
        app.advance(later, &test_fs::fixture_fs());

        assert_eq!(header(&mut app, 40), hovered);
    }

    /// Clicks `toggle` of a header 40 columns wide.
    fn click_toggle(app: &mut App, toggle: Toggle) -> Flow {
        click_at(app, (column_of(toggle, 40), 0), 0)
    }

    #[test]
    fn a_click_where_no_toggle_was_drawn_only_shows_them() {
        let mut app = typed("");
        render_sized(&mut app, 40, 24);

        assert_eq!(click_toggle(&mut app, Toggle::Folds), Flow::Redraw);
        assert!(app.tree().has_open_folder());
        assert!(header(&mut app, 40).contains("N  -  a  p"));

        click_toggle(&mut app, Toggle::Folds);
        assert!(!app.tree().has_open_folder());
    }

    /// Asserts that a click on `toggle` and the key `key` take two apps from `start` to the same
    /// screen.
    #[track_caller]
    fn assert_click_matches_key(start: impl Fn() -> App, toggle: Toggle, key: &str) {
        let [mut clicked, mut pressed] = [start(), start()];
        for app in [&mut clicked, &mut pressed] {
            hover(app, 40, column_of(toggle, 40));
            render_sized(app, 40, 24);
        }

        click_toggle(&mut clicked, toggle);
        press(&mut pressed, key);
        // The key also put the toggles away.
        mouse_at(
            &mut pressed,
            MouseEventKind::Moved,
            column_of(toggle, 40),
            0,
        );

        let [clicked, pressed] = [clicked, pressed].map(|mut app| render_sized(&mut app, 40, 24));
        assert_eq!(
            clicked.backend().buffer(),
            pressed.backend().buffer(),
            "{toggle:?} against {key}"
        );
    }

    #[test]
    fn a_press_on_a_toggle_does_what_its_key_does() {
        for (setup, toggle, key) in [
            ("", Toggle::Sort, "og"),
            ("og", Toggle::Sort, "om"),
            ("om", Toggle::Sort, "on"),
            ("", Toggle::Folds, "zM"),
            ("zM", Toggle::Folds, "zR"),
            ("", Toggle::AutoCollapse, "zA"),
            ("zA", Toggle::AutoCollapse, "zA"),
            ("", Toggle::Preview, "P"),
            ("P", Toggle::Preview, "P"),
            ("", Toggle::Details, "I"),
            ("I", Toggle::Details, "I"),
        ] {
            assert_click_matches_key(|| typed(setup), toggle, key);
        }
    }

    #[test]
    fn the_toggles_and_their_hints_work_above_the_name_search() {
        let mut app = typed("/");
        hover(&mut app, 40, column_of(Toggle::Sort, 40));
        assert_eq!(hint(&mut app, 40).trim(), "sort: name -> git og");

        click_toggle(&mut app, Toggle::Sort);

        assert_eq!(app.tree().sort(), SortOrder::GitStatus);
        assert!(app.search().prompt().is_open());
    }

    #[test]
    fn the_header_ignores_the_pointer_above_a_list_the_sheet_or_a_menu() {
        for keys in ["?", "g/", "g/x<CR>", "zi", "m"] {
            let mut app = typed(keys);
            let before = render_sized(&mut app, 40, 24);

            hover(&mut app, 40, column_of(Toggle::Sort, 40));

            let after = render_sized(&mut app, 40, 24);
            assert_eq!(after.backend(), before.backend(), "{keys}");
            click_toggle(&mut app, Toggle::Sort);
            assert_eq!(app.tree().sort(), SortOrder::Name, "{keys}");
        }
    }

    #[test]
    fn a_header_under_the_pointer_draws_in_a_pane_of_any_size() {
        for mut app in [on_main(Some((1, 1)), 5), typed("")] {
            for (width, height) in (1..=40).flat_map(|w| (1..=5).map(move |h| (w, h))) {
                render_sized(&mut app, width, height);
                for column in 0..width {
                    mouse_at(&mut app, MouseEventKind::Moved, column, 0);
                    render_sized(&mut app, width, height);
                }
            }
        }
    }

    #[test]
    fn draws_the_header_at_rest_and_under_the_pointer_in_every_glyph_set() {
        for (set, name) in [
            (GlyphSet::Nerd, "nerd"),
            (GlyphSet::Plain, "plain"),
            (GlyphSet::Text, "text"),
        ] {
            let mut app = app_with_glyphs(test_fs::fixture(), set, "");
            let read = GitRead {
                root: PathBuf::from(test_fs::ROOT),
                repo: Some(on_branch_repo("main")),
            };
            flow_for_event(&mut app, AppEvent::GitRead(read), &test_fs::fixture_fs());
            hide_details(&mut app);

            let resting = row_text(&render_sized(&mut app, 40, 24), 0);
            hover(&mut app, 40, column_of(Toggle::Sort, 40));
            let terminal = render_sized(&mut app, 40, 24);

            let rows = [resting, row_text(&terminal, 0), row_text(&terminal, 1)];
            insta::assert_debug_snapshot!(format!("header_in_{name}_glyphs"), rows);
        }
    }

    /// `app` once Rex says a finger uses its pane.
    fn on_a_tablet(mut app: App) -> App {
        let found = AppEvent::Rex(News::Device(Device::Touchscreen));
        flow_for_event(&mut app, found, &test_fs::fixture_fs());
        app
    }

    /// The header of `app` and the two rows under it, in a pane 24 rows tall.
    fn top_rows(app: &mut App, width: u16) -> [String; 3] {
        let terminal = render_sized(app, width, 24);
        [0, 1, 2].map(|y| row_text(&terminal, y).trim_end().to_owned())
    }

    #[test]
    fn on_a_touchscreen_the_toggles_are_labelled_buttons_before_any_touch() {
        let mut app = on_a_tablet(on_main(None, 5));
        hide_details(&mut app);

        assert_eq!(
            top_rows(&mut app, 34),
            [
                "agent-filetree git main  5 changed",
                "  N      -      a      p      i",
                " sort   fold   auto   peek   info",
            ]
        );
        assert_eq!(
            top_rows(&mut app, 26),
            [
                "agent-filetree git main",
                " N     -    a     p    i",
                "sort fold  auto peek  info",
            ]
        );
        assert_eq!(
            top_rows(&mut app, 23),
            ["agent-filetree git main", " N    -    a   p    i", ""]
        );
    }

    #[test]
    fn draws_a_touchscreens_buttons_in_every_glyph_set() {
        for (set, name) in [
            (GlyphSet::Nerd, "nerd"),
            (GlyphSet::Plain, "plain"),
            (GlyphSet::Text, "text"),
        ] {
            let mut app = on_a_tablet(app_with_glyphs(test_fs::fixture(), set, ""));

            insta::assert_debug_snapshot!(
                format!("buttons_in_{name}_glyphs"),
                top_rows(&mut app, 34)
            );
        }
    }

    #[test]
    fn a_tap_anywhere_on_a_button_does_what_its_key_does() {
        for (index, key) in [(0, "og"), (1, "zM"), (2, "zA"), (3, "P"), (4, "I")] {
            for (x, y) in [(0, 1), (5, 1), (0, 2), (5, 2), (3, 3)] {
                let [mut tapped, mut pressed] = [(); 2].map(|()| on_a_tablet(typed("")));
                render_sized(&mut tapped, 34, 24);

                // Past the pane's margin.
                touch_at(&mut tapped, (1 + 7 * index + x, y), 0);
                press(&mut pressed, key);
                for app in [&mut tapped, &mut pressed] {
                    press(app, "<Esc>");
                }

                let [tapped, pressed] =
                    [tapped, pressed].map(|mut app| render_sized(&mut app, 34, 24));
                assert_eq!(
                    tapped.backend().buffer(),
                    pressed.backend().buffer(),
                    "{key} at {x}, {y}"
                );
            }
        }
    }

    #[test]
    fn a_tapped_button_says_what_the_next_tap_does() {
        let mut app = on_a_tablet(typed(""));
        render_sized(&mut app, 40, 24);

        touch_at(&mut app, (3, 1), 0);

        let terminal = render_sized(&mut app, 40, 24);
        assert_eq!(row_text(&terminal, 3).trim(), "sort: git -> modified om");
    }

    #[test]
    fn a_button_is_a_ground_of_its_own_and_steps_up_while_a_finger_holds_it() {
        let mut app = on_a_tablet(on_main(None, 5));
        app.set_shades(&van_helsing_shades());
        let (rest, held) = (Color::Rgb(0x1c, 0x1d, 0x1f), Color::Rgb(0x2c, 0x2e, 0x2f));
        let grounds = |app: &mut App| {
            let terminal = render_sized(app, 34, 24);
            [0, 5, 6, 7].map(|x| terminal.backend().buffer()[(x, 1)].bg)
        };

        assert_eq!(grounds(&mut app), [rest, rest, Color::Reset, rest]);

        mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), 2, 1);

        assert_eq!(grounds(&mut app), [held, held, Color::Reset, rest]);
    }

    #[test]
    fn a_search_opens_under_the_buttons_and_a_list_over_them() {
        let mut searching = on_a_tablet(typed("g/x<CR>"));
        let terminal = render_sized(&mut searching, 34, 24);
        assert!(row_text(&terminal, 2).contains("sort   fold"));
        assert!(row_text(&terminal, 3).starts_with("g/x"));

        let mut listing = on_a_tablet(typed("?"));
        assert!(!top_rows(&mut listing, 34).concat().contains("sort   fold"));
    }

    #[test]
    fn a_pane_of_few_rows_has_no_buttons_and_a_tap_on_its_header_shows_the_toggles() {
        let mut app = on_a_tablet(typed(""));
        for (height, has_buttons) in [(11, false), (12, true), (15, true)] {
            let terminal = render_sized(&mut app, 34, height);
            assert_eq!(
                row_text(&terminal, 2).contains("sort"),
                has_buttons,
                "{height}"
            );
        }

        render_sized(&mut app, 34, 11);
        touch_at(&mut app, (3, 0), 0);
        assert!(row_text(&render_sized(&mut app, 34, 11), 0).contains("N  -  a  p  i"));
    }

    #[test]
    fn a_touchscreens_pane_of_any_size_draws() {
        let mut app = on_a_tablet(on_main(Some((1, 1)), 5));
        for (width, height) in (1..=40).flat_map(|w| (1..=26).map(move |h| (w, h))) {
            render_sized(&mut app, width, height);
        }
    }
}
