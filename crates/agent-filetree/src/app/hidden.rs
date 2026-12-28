//! Showing and hiding dotfiles, and saying why the tree doesn't show a path a key asked for.

use std::path::Path;

use agent_filetree::keymap::Action;

use super::{App, Cause, Flow, Notice};

const TOGGLE_DOTFILES: Action = Action {
    name: "toggle_dotfiles",
    default_keys: &["H"],
    description: "show or hide dotfiles",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_DOTFILES];

/// Performs `action` when it is this module's: shows or hides dotfiles, says which in the footer,
/// and searches again for a kept name search.
pub(super) fn perform(app: &mut App, action: &Action) -> Option<Flow> {
    if action != &TOGGLE_DOTFILES {
        return None;
    }
    let keep = app.cursor_node();
    let mut filter = app.tree.name_filter().clone();
    let will_show = filter.hides_dotfiles;
    filter.hides_dotfiles = !will_show;
    app.tree.set_name_filter(filter);

    app.refresh_rows(Cause::User(keep));
    app.repeat_search();
    app.notice = Some(Notice::Dotfiles(will_show));

    Some(Flow::Redraw)
}

impl App {
    /// Says in the footer that the tree hides `path` by its name; does nothing for any other path.
    pub(super) fn note_hidden(&mut self, path: &Path) -> Flow {
        if !self.tree.hides(path) {
            return Flow::Continue;
        }
        self.notice = Some(Notice::HiddenName);

        Flow::Redraw
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use agent_filetree::follow::Followed;
    use agent_filetree::recent::{Place, PlaceKind, Ranking};
    use agent_filetree::search::Found;
    use agent_filetree::theme::GlyphSet;
    use agent_filetree::tree::{SortOrder, Tree};
    use agent_filetree_core::{Activity, Kind, Phase};

    use super::*;
    use crate::app::hands::tests::blur;
    use crate::app::outside::tests::{edit, fold};
    use crate::app::tests::feed;
    use crate::app::{AppEvent, flow_for_event};
    use crate::test_fs::{self, MemFs, dir, file};

    /// `/w` and `/w/app`, each holding a dotfile and a `vendor` folder, and `/w/.config`.
    fn small_fs() -> MemFs {
        MemFs {
            dirs: HashMap::from([
                (
                    "/w".into(),
                    vec![
                        dir(".config", 0),
                        dir("app", 0),
                        dir("vendor", 0),
                        file(".env", 1, 0),
                        file("a.txt", 1, 0),
                    ],
                ),
                (
                    "/w/.config".into(),
                    vec![file("one", 1, 0), file("two", 1, 0)],
                ),
                (
                    "/w/app".into(),
                    vec![dir("vendor", 0), file(".env", 1, 0), file("main.rs", 1, 0)],
                ),
            ]),
            ..MemFs::default()
        }
    }

    fn app_at(root: &str, config: &str, fs: &MemFs) -> App {
        let tree = Tree::new(Path::new(root), SortOrder::default(), fs).unwrap();
        App::new(tree, GlyphSet::Nerd, crate::load_config(config).unwrap())
    }

    /// The rows' paths, relative to the root.
    fn rows(app: &App) -> Vec<PathBuf> {
        app.rows()
            .iter()
            .map(|row| {
                let path = app.tree().path(row.id);
                path.strip_prefix(app.root()).unwrap().to_path_buf()
            })
            .collect()
    }

    fn follow(app: &mut App, followed: Followed, fs: &MemFs) {
        flow_for_event(app, AppEvent::Followed(followed), fs);
    }

    /// Answers the queued walk with `paths` as its only batch.
    fn finish_walk(app: &mut App, paths: &[&str], fs: &MemFs) {
        let job = app.take_search_job().expect("a walk is queued");
        let found = Found {
            generation: job.generation,
            paths: paths.iter().map(PathBuf::from).collect(),
            done: true,
        };
        flow_for_event(app, AppEvent::Found(found), fs);
    }

    fn jump_to_recent(app: &mut App, fs: &MemFs) {
        feed(app, "zi", fs);
        let ranking = Ranking {
            root: app.root().to_path_buf(),
            folders: vec![Place {
                path: "/w".into(),
                label: "/w".into(),
                kind: PlaceKind::Folder,
            }],
        };
        flow_for_event(app, AppEvent::Ranked(ranking), fs);
        feed(app, "<CR>", fs);
    }

    fn jump_to_outside_file(app: &mut App, fs: &MemFs) {
        fold(app, edit("1", "/w/a.txt", Phase::Succeeded), fs);
        feed(app, "go<CR>", fs);
    }

    fn move_with_the_agent(app: &mut App, fs: &MemFs) {
        let call = Activity {
            commands: vec!["ls".into()],
            location: "/w".into(),
            ..test_fs::activity("1", Kind::Shell, Phase::Started)
        };
        follow(app, Followed::Activity(vec![call]), fs);
        blur(app);
        assert!(app.make_agent_move(test_fs::now(), fs));
    }

    #[test]
    fn the_name_filter_holds_across_every_re_root() {
        type Move = fn(&mut App, &MemFs);
        let moves: [(&str, Move); 5] = [
            ("-", |app, fs| {
                feed(app, "-", fs);
            }),
            ("zi", jump_to_recent),
            ("go", jump_to_outside_file),
            ("the agent's directory", move_with_the_agent),
            ("a session switch", |app, fs| {
                follow(app, test_fs::shows("ses_b", "/w"), fs);
            }),
        ];
        let fs = small_fs();

        for (case, re_root) in moves {
            let mut app = app_at("/w/app", "[tree]\nignore = [\"vendor\"]\n", &fs);
            follow(&mut app, test_fs::shows("ses_a", "/w/app"), &fs);
            feed(&mut app, "H", &fs);
            assert_eq!(rows(&app), [Path::new("main.rs")], "{case}");

            re_root(&mut app, &fs);

            assert_eq!(app.root(), Path::new("/w"), "{case}");
            assert_eq!(rows(&app), [Path::new("app"), Path::new("a.txt")], "{case}");
        }
    }

    #[test]
    fn show_dotfiles_sets_how_the_tree_starts_and_the_key_flips_it() {
        let fs = small_fs();
        let mut app = app_at("/w/app", "[tree]\nshow_dotfiles = false\n", &fs);
        assert_eq!(rows(&app), ["vendor", "main.rs"].map(PathBuf::from));

        let flow = feed(&mut app, "H", &fs);

        assert_eq!(flow, Flow::Redraw);
        assert_eq!(app.notice(), Some(Notice::Dotfiles(true)));
        assert_eq!(rows(&app), ["vendor", ".env", "main.rs"].map(PathBuf::from));
    }

    #[test]
    fn going_up_out_of_a_hidden_folder_lands_on_the_first_row() {
        let fs = small_fs();
        let mut app = app_at("/w/.config", "[tree]\nshow_dotfiles = false\n", &fs);
        feed(&mut app, "j", &fs);
        assert_eq!(app.cursor(), 1);

        feed(&mut app, "-", &fs);

        assert_eq!(app.root(), Path::new("/w"));
        assert_eq!(app.cursor(), 0);
    }

    #[test]
    fn the_key_searches_again_for_a_kept_query() {
        let fs = small_fs();
        let mut app = app_at("/w", "", &fs);
        feed(&mut app, "/z<CR>", &fs);

        let mut counts = Vec::new();
        for keys in ["", "H", "H"] {
            if !keys.is_empty() {
                feed(&mut app, keys, &fs);
            }
            finish_walk(&mut app, &["/w/.config/one", "/w/a.txt"], &fs);
            counts.push(app.search().match_count());
        }

        assert_eq!(counts, [2, 1, 2]);
    }

    #[test]
    fn a_jump_waiting_for_its_first_match_survives_the_key() {
        let fs = small_fs();
        let mut app = app_at("/w", "", &fs);
        feed(&mut app, "/a<CR>H", &fs);

        finish_walk(&mut app, &["/w/.config/one", "/w/a.txt"], &fs);

        assert_eq!(rows(&app)[app.cursor()], Path::new("a.txt"));
    }

    #[test]
    fn the_key_keeps_the_cursor_when_the_search_had_ended_without_a_match() {
        let fs = small_fs();
        let mut app = app_at("/w", "[tree]\nshow_dotfiles = false\n", &fs);
        feed(&mut app, "/env<CR>", &fs);
        finish_walk(&mut app, &["/w/.env"], &fs);
        assert_eq!(app.search().match_count(), 0);

        feed(&mut app, "H", &fs);
        finish_walk(&mut app, &["/w/.env"], &fs);

        assert_eq!(app.search().match_count(), 1);
        assert_eq!(rows(&app)[app.cursor()], Path::new("app"));
    }
}
