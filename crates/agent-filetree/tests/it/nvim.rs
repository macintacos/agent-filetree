//! The embedded Neovim, a real one, with a config of the test's own.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use agent_filetree::nvim::{
    Background, Button, Colours, Gesture, Link, Map, Mouse, News, Request, Screen, Spot, Start,
    Step, TreeSide,
};
use crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Size};
use tempfile::TempDir;

use crate::support::{git, isolated_command, write_script};

const WAIT: Duration = Duration::from_secs(10);

/// Maps some of the companion's keys itself, one of them late and to the buffer as a plugin does,
/// and turns off what keeps unsaved text.
const CONFIG: &str = r"
vim.o.swapfile = false
vim.keymap.set('n', ']f', function() vim.cmd('normal! x') end, { desc = 'mine' })
vim.api.nvim_create_autocmd('BufReadPost', {
  callback = function(event)
    vim.defer_fn(function()
      vim.keymap.set('n', ']c', 'x', { buffer = event.buf })
      -- A message could be cleared before a screen shows it.
      vim.o.statusline = 'remapped'
    end, 50)
  end,
})
";

/// A repo with two files and a Neovim to run in it.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new(config: &str) -> Self {
        let home = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir(home.dir.path().join("work")).unwrap();
        let work = home.work();
        let config_dir = home.dir.path().join("config/nvim");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(config_dir.join("init.lua"), config).unwrap();

        git(&work, &["init", "-q"]);
        fs::write(work.join("one.txt"), "alpha\nbeta\ngamma\ndelta\n").unwrap();
        fs::write(work.join("two words.txt"), "other\n").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-qm", "start"]);

        let mut nvim = isolated_command("nvim", &work);
        nvim.env_remove("NVIM");
        for (name, folder) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            nvim.env(name, home.dir.path().join(folder));
        }
        write_script(&nvim, &home.program());

        home
    }

    fn work(&self) -> PathBuf {
        // Neovim names its files by the folder's real path.
        self.dir.path().canonicalize().unwrap().join("work")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.work().join(name)
    }

    fn program(&self) -> PathBuf {
        self.dir.path().join("run-nvim")
    }

    fn start(&self, spot: Spot) -> Request {
        let map = |keys: &str, action| Map {
            keys: keys.to_owned(),
            action,
            description: action,
        };

        Request::Start(Box::new(Start {
            directory: self.work(),
            spot,
            size: Size::new(40, 10),
            background: Some(Background::Dark),
            tree_side: TreeSide::Right,
            maps: vec![
                map("]f", "next_changed"),
                map("]c", "next_change"),
                map("<C-w>w", "switch_region"),
            ],
        }))
    }

    /// A Neovim that shows one.txt.
    fn open(&self) -> Nvim {
        self.open_until("alpha")
    }

    /// A Neovim asked for one.txt, once its screen shows `words`.
    fn open_until(&self, words: &str) -> Nvim {
        let (link, news) = Link::spawn(self.program().into(), Colours::True);
        let mut nvim = Nvim {
            link,
            news,
            told: Vec::new(),
        };
        nvim.ask(self.start(at(self.file("one.txt"), None)));
        nvim.shows(words);
        nvim
    }
}

fn at(path: PathBuf, line: Option<usize>) -> Spot {
    Spot {
        path,
        line: line.map(|line| line.try_into().unwrap()),
    }
}

struct Nvim {
    link: Link,
    news: Receiver<News>,
    /// What it told besides screens, until a test takes it.
    told: Vec<News>,
}

impl Nvim {
    fn ask(&self, request: Request) {
        self.link.submit(request);
    }

    fn press(&self, keys: &str) {
        let keys: agent_filetree::keymap::KeySequence = keys.parse().unwrap();
        for key in keys.events() {
            self.ask(Request::Press(KeyEvent::new(key.code, key.modifiers)));
        }
    }

    /// The first screen from now on that `is_right`.
    fn screen(&mut self, what: &str, is_right: impl Fn(&Screen, &str) -> bool) -> Screen {
        let deadline = Instant::now() + WAIT;
        let mut last = String::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.news.recv_timeout(left) {
                Ok(News::Screen(screen)) => {
                    last = text(&screen);
                    if is_right(&screen, &last) {
                        return *screen;
                    }
                }
                Ok(told) => self.told.push(told),
                Err(error) => panic!("no screen with {what}: {error}, {:?}\n{last}", self.told),
            }
        }
    }

    fn shows(&mut self, words: &str) -> Screen {
        self.screen(words, |_, text| text.contains(words))
    }

    fn is_at_line(&mut self, line: u16) {
        self.screen(&format!("the cursor on row {line}"), |screen, _| {
            screen.cursor.is_some_and(|cursor| cursor.y == line)
        });
    }

    /// Changes line 1 to `not saved`, up to the screen that shows it. Neovim says that text is unsaved
    /// at the first key, and one that ends then never reads the rest.
    fn types_unsaved_text(&mut self) {
        self.press("ccnot saved<Esc>");
        self.shows("not saved");
        self.tells(&News::Unsaved(1));
    }

    /// Waits until it asks what to do with a swap file.
    fn is_asked_about_a_swap_file(&mut self) {
        self.shows("Found a swap file");
        self.press("G");
        self.shows("(E)dit anyway");
    }

    /// Has it recover the file it asks about, up to the screen that shows `words` of it.
    fn recovers(&mut self, words: &str) {
        self.press("r");
        // Then past what it says of the recovery.
        let is_waiting = |text: &str| text.contains("-- More --") || text.contains("Press ENTER");
        while is_waiting(&text(&self.screen("the file or a prompt", |_, text| {
            is_waiting(text) || text.contains(words)
        }))) {
            self.press("<CR>");
        }
    }

    /// Waits until it tells `expected`.
    fn tells(&mut self, expected: &News) {
        let deadline = Instant::now() + WAIT;
        while !self.told.contains(expected) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.news.recv_timeout(left) {
                Ok(News::Screen(_)) => {}
                Ok(told) => self.told.push(told),
                Err(error) => panic!("did not tell {expected:?}: {error}, {:?}", self.told),
            }
        }
        self.told.retain(|told| told != expected);
    }
}

fn text(screen: &Screen) -> String {
    let rows = screen
        .cells
        .content
        .chunks(usize::from(screen.cells.area.width));
    let row = |row: &[ratatui::buffer::Cell]| -> String {
        row.iter().map(ratatui::buffer::Cell::symbol).collect()
    };
    rows.map(row).collect::<Vec<_>>().join("\n")
}

fn action(name: &str) -> News {
    News::Action(name.to_owned())
}

fn shows(path: PathBuf, by_user: bool) -> News {
    News::Shows { path, by_user }
}
#[test]
fn keys_paste_and_the_mouse_edit_the_file_on_its_screen() {
    let home = Home::new("");
    let mut nvim = home.open();

    nvim.press("ccfirst<Esc>");
    // The line it replaced shows above it.
    nvim.screen("the old line, then the new", |_, text| {
        let mut rows = text.lines().map(str::trim_end);
        rows.next() == Some("alpha") && rows.next() == Some("first")
    });
    nvim.tells(&News::Unsaved(1));

    nvim.ask(Request::Mouse(Mouse {
        gesture: Gesture::Press(Button::Left),
        modifiers: KeyModifiers::NONE,
        at: Position::new(0, 3),
    }));
    nvim.is_at_line(3);
    nvim.ask(Request::Paste("pasted ".to_owned()));
    nvim.shows("pasted");

    nvim.press(":w<CR>");
    nvim.tells(&News::Unsaved(0));
    let saved = fs::read_to_string(home.file("one.txt")).unwrap();
    assert!(
        saved.starts_with("first\nbeta\n") && saved.contains("pasted"),
        "{saved}"
    );

    nvim.ask(Request::Resize(Size::new(20, 5)));
    let screen = nvim.screen("the new size", |screen, _| screen.cells.area.width == 20);
    assert_eq!(screen.cells.area.as_size(), Size::new(20, 5));
}

#[test]
fn the_companions_keys_win_over_the_users() {
    let home = Home::new(CONFIG);
    // By then the config has taken `]c` back.
    let mut nvim = home.open_until("remapped");

    nvim.press("]f");
    nvim.tells(&action("next_changed"));
    nvim.press("]c");
    nvim.tells(&action("next_change"));
    // Either of the config's own would have deleted a letter.
    assert!(!nvim.told.contains(&News::Unsaved(1)));
}

#[test]
fn the_way_to_the_tree_leads_past_the_last_window() {
    for keys in ["<C-w>w", "<C-w>l"] {
        let home = Home::new("");
        let mut nvim = home.open();
        nvim.press(keys);
        nvim.tells(&action("switch_region"));

        nvim.press(":vsplit<CR>");
        nvim.shows("│alpha");
        nvim.press("<C-w>h");
        nvim.press(keys);
        nvim.press(":echo 'window '..winnr()<CR>");
        nvim.shows("window 2");
        assert!(!nvim.told.contains(&action("switch_region")), "{keys}");

        nvim.press(keys);
        nvim.tells(&action("switch_region"));
    }
}

#[test]
fn a_step_goes_through_the_changes_since_the_commit_and_then_leaves_the_file() {
    let home = Home::new("");
    fs::write(home.file("one.txt"), "alpha\nBETA\ngamma\ndelta\nmore\n").unwrap();
    let mut nvim = home.open();
    // The line that went shows above the one in its place.
    nvim.screen("the old line", |_, text| {
        text.contains("beta") && text.contains("BETA")
    });

    nvim.press("]c");
    nvim.shows(" 2,1 ");
    nvim.ask(Request::Step(Step::Next));
    nvim.shows(" 5,1 ");
    assert!(!nvim.told.contains(&action("next_change")));

    nvim.press("]c");
    nvim.tells(&action("next_change"));

    nvim.ask(Request::Step(Step::Prev));
    nvim.shows(" 2,1 ");
    nvim.ask(Request::Step(Step::Prev));
    nvim.tells(&action("prev_change"));
}

#[test]
fn lines_that_went_from_the_top_show_above_the_first() {
    for (now, top) in [
        ("ALPHA\nbeta\ngamma\ndelta\n", ["alpha", "ALPHA", "beta"]),
        ("gamma\ndelta\n", ["alpha", "beta", "gamma"]),
    ] {
        let home = Home::new("");
        fs::write(home.file("one.txt"), now).unwrap();
        let mut nvim = home.open_until(top[2]);
        let is_whole = |_: &Screen, text: &str| text.lines().map(str::trim_end).take(3).eq(top);

        nvim.ask(Request::Open(at(home.file("one.txt"), Some(2))));
        nvim.screen(
            "the lines that went and the cursor under them",
            |screen, text| {
                is_whole(screen, text) && screen.cursor.is_some_and(|cursor| cursor.y > 1)
            },
        );

        // They scroll away, and back, as any line does.
        nvim.press("<C-e>");
        nvim.screen("a line less", |_, text| text.starts_with(top[1]));
        nvim.press("<C-y>");
        nvim.screen("them all again", is_whole);
    }
}

#[test]
fn a_step_back_to_the_first_line_shows_what_it_replaced() {
    let home = Home::new("");
    let more = "more\n".repeat(40);
    fs::write(
        home.file("one.txt"),
        format!("ALPHA\nbeta\ngamma\ndelta\n{more}"),
    )
    .unwrap();
    // Only the marks draw the old line, so a step has changes to go to from then on.
    let mut nvim = home.open_until("alpha");
    nvim.ask(Request::Open(at(home.file("one.txt"), Some(40))));
    nvim.shows(" 40,1 ");

    nvim.ask(Request::Step(Step::Prev));
    nvim.shows(" 5,1 ");
    nvim.ask(Request::Step(Step::Prev));

    nvim.screen("the old line on top", |_, text| {
        text.contains(" 1,1 ") && text.starts_with("alpha")
    });
}

#[test]
fn a_commit_takes_the_marks_away() {
    let home = Home::new("");
    fs::write(home.file("one.txt"), "alpha\nBETA\ngamma\ndelta\n").unwrap();
    let mut nvim = home.open_until("beta");

    git(&home.work(), &["commit", "-qam", "change"]);
    nvim.ask(Request::ReadHead);

    nvim.screen("no old line", |_, text| {
        text.contains("BETA") && !text.contains("beta")
    });
}

#[test]
fn it_goes_to_another_file_past_unsaved_text_the_config_would_not_hide() {
    let home = Home::new("vim.o.hidden = false");
    let mut nvim = home.open();
    let [one, two] = ["one.txt", "two words.txt"].map(|name| home.file(name));
    nvim.types_unsaved_text();

    nvim.ask(Request::Open(at(two.clone(), Some(1))));
    nvim.shows("other");
    nvim.tells(&shows(two, false));

    nvim.ask(Request::Open(at(one, None)));
    nvim.shows("not saved");
}

#[test]
fn it_tells_which_file_it_stays_on_when_it_cannot_go_to_another() {
    let home = Home::new("");
    let mut nvim = home.open();
    let [one, two] = ["one.txt", "two words.txt"].map(|name| home.file(name));
    nvim.press(":set winfixbuf | echo 'fixed'<CR>");
    nvim.screen("fixed", |_, text| text.contains("\nfixed"));

    nvim.ask(Request::Open(at(two.clone(), Some(3))));
    nvim.tells(&shows(one, true));

    assert!(!nvim.told.contains(&shows(two, false)), "{:?}", nvim.told);
}

#[test]
fn a_file_the_user_goes_to_after_a_failed_open_is_still_the_users() {
    let home = Home::new("");
    let mut nvim = home.open();
    let two = home.file("two words.txt");
    nvim.press(":copen<CR>:autocmd WinEnter * ++once throw 'mine'<CR>:echo 'set'<CR>");
    nvim.screen("set", |_, text| text.contains("\nset"));

    nvim.ask(Request::Open(at(two.clone(), None)));
    nvim.ask(Request::Step(Step::Next));
    // It answers in order.
    nvim.tells(&action("next_change"));

    nvim.press(":1wincmd w<CR>:edit two words.txt<CR>");
    nvim.tells(&shows(two, true));
}

#[test]
fn unsaved_text_with_no_file_counts() {
    let home = Home::new("");
    let mut nvim = home.open();

    nvim.press(":enew<CR>inowhere<Esc>");

    nvim.tells(&News::Unsaved(1));
}

#[test]
fn it_tells_a_file_the_user_went_to_from_one_it_was_asked_for() {
    let home = Home::new("");
    let mut nvim = home.open();
    let [one, two] = ["one.txt", "two words.txt"].map(|name| home.file(name));
    nvim.tells(&shows(one.clone(), false));

    nvim.ask(Request::Open(at(two.clone(), None)));
    nvim.shows("other");
    nvim.tells(&shows(two, false));

    nvim.press(":edit one.txt<CR>");
    nvim.shows("alpha");
    nvim.tells(&shows(one.clone(), true));

    nvim.ask(Request::Open(at(one, Some(3))));
    nvim.is_at_line(2);
}

#[test]
fn a_file_changed_on_disk_is_read_again() {
    let home = Home::new("");
    let mut nvim = home.open();

    fs::write(home.file("one.txt"), "from the agent\n").unwrap();
    nvim.ask(Request::ReadDisk);

    nvim.shows("from the agent");
}

#[test]
fn quitting_ends_it_and_another_can_start() {
    let home = Home::new("");
    let mut nvim = home.open();

    nvim.press(":q<CR>");
    nvim.tells(&News::Ended);

    nvim.ask(home.start(at(home.file("two words.txt"), None)));
    nvim.shows("other");
}

#[test]
fn a_program_that_is_not_there_ends_at_once() {
    let home = Home::new("");
    let (link, news) = Link::spawn("agent-filetree-no-such-program".into(), Colours::True);

    link.submit(home.start(at(home.file("one.txt"), None)));

    assert_eq!(news.recv_timeout(WAIT), Ok(News::Ended));
}

#[test]
fn unsaved_text_outlives_the_companion() {
    let home = Home::new(CONFIG);
    let mut nvim = home.open();
    nvim.types_unsaved_text();

    // What reads Neovim's news ends first, as at the companion's own end.
    drop(nvim.news);
    drop(nvim.link);

    let copy = home.file("copy.txt");
    let recovered = Command::new(home.program())
        .current_dir(home.work())
        .args(["--headless", "-r", "one.txt"])
        .args(["-c", &format!("write! {}", copy.display()), "-c", "qall!"])
        .output()
        .unwrap();
    assert_eq!(
        read(&copy).as_deref(),
        Some("not saved\nbeta\ngamma\ndelta\n"),
        "{}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    assert_eq!(
        read(&home.file("one.txt")).as_deref(),
        Some("alpha\nbeta\ngamma\ndelta\n")
    );
}

#[test]
fn the_next_one_offers_to_recover_unsaved_text() {
    for config in ["", CONFIG] {
        let home = Home::new(config);
        let mut nvim = home.open();
        nvim.types_unsaved_text();
        drop(nvim);

        let (link, news) = Link::spawn(home.program().into(), Colours::True);
        let mut nvim = Nvim {
            link,
            news,
            told: Vec::new(),
        };
        nvim.ask(home.start(at(home.file("one.txt"), None)));
        nvim.shows("E325: ATTENTION");
        nvim.press("G");
        nvim.shows("(E)dit anyway");
        // The companion draws it only once it hears of a file.
        nvim.tells(&shows(home.file("one.txt"), false));

        nvim.recovers("not saved");
    }
}

/// A Neovim on one.txt, asked for two words.txt, whose unsaved text another left in a swap file.
fn asked_for_a_file_with_unsaved_text(home: &Home) -> Nvim {
    let two = home.file("two words.txt");
    let mut nvim = home.open();
    nvim.ask(Request::Open(at(two.clone(), None)));
    nvim.shows("other");
    nvim.types_unsaved_text();
    drop(nvim);

    let mut nvim = home.open();
    nvim.ask(Request::Open(at(two, None)));
    nvim.is_asked_about_a_swap_file();
    nvim
}

#[test]
fn a_file_asked_for_later_offers_to_recover_its_unsaved_text() {
    let home = Home::new("");
    let [one, two] = ["one.txt", "two words.txt"].map(|name| home.file(name));
    let mut nvim = asked_for_a_file_with_unsaved_text(&home);

    nvim.recovers("not saved");
    nvim.tells(&shows(two, false));

    nvim.press(":edit one.txt<CR>");
    nvim.tells(&shows(one, true));
}

#[test]
fn quitting_at_a_swap_file_goes_to_the_file_asked_for_meanwhile() {
    let home = Home::new("");
    let [one, three] = ["one.txt", "three.txt"].map(|name| home.file(name));
    let mut nvim = asked_for_a_file_with_unsaved_text(&home);
    nvim.ask(Request::Open(at(three.clone(), None)));

    nvim.press("q");
    nvim.tells(&shows(three, false));
    nvim.shows("three.txt");
    nvim.ask(Request::Step(Step::Next));
    // It answers in order.
    nvim.tells(&action("next_change"));

    assert!(!nvim.told.contains(&shows(one, true)), "{:?}", nvim.told);
}

#[test]
fn quitting_at_a_swap_file_stays_on_the_file_before() {
    let home = Home::new("");
    let one = home.file("one.txt");
    let mut nvim = asked_for_a_file_with_unsaved_text(&home);

    nvim.press("q");
    nvim.tells(&shows(one.clone(), true));

    nvim.ask(Request::Open(at(home.file("two words.txt"), None)));
    nvim.is_asked_about_a_swap_file();
    nvim.press("q");
    nvim.tells(&shows(one, true));

    nvim.press(":edit three.txt<CR>");
    nvim.tells(&shows(home.file("three.txt"), true));
}

fn read(file: &Path) -> Option<String> {
    fs::read_to_string(file).ok()
}
