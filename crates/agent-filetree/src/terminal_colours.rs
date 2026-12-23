//! The terminal's own colours, asked for at start-up and again on focus, and a filter that
//! reads the replies crossterm turns into keys.

use std::io::Write;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};
use std::{io, mem};

use anstyle_parse::{Params, Parser, Perform};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::unistd;

use crate::theme::{Rgb, TerminalColours};

/// The most bytes [`read`] takes; a full answer is about 500.
const MAX_ANSWER: usize = 4096;

/// The most keys [`ReplyFilter`] takes inside one reply; a colour's has about 20.
const MAX_REPLY_KEYS: u8 = 32;

/// Longer than crossterm takes to read the rest of a split sequence, and shorter than a
/// person takes to press the next key. Each `Esc` and `Alt+]` the user presses waits up to
/// this long.
const HELD_KEY_WAIT: Duration = Duration::from_millis(20);

/// Long enough for a slow link to finish a reply it began.
const REPLY_WAIT: Duration = Duration::from_secs(1);

/// Asks for the foreground, the background and slots 0–15, then DA1, which every terminal
/// answers.
#[must_use]
pub fn request() -> String {
    colour_queries() + "\x1b[c"
}

/// Asks for the colours again while crossterm reads the input, logging a write error; a
/// [`ReplyFilter`] reads the answer.
pub fn ask_again(out: &mut impl Write) {
    // Without DA1: crossterm never hands its reply over, and keeps every one it reads in its
    // queue, so one more would pile up on each focus.
    if let Err(error) = out
        .write_all(colour_queries().as_bytes())
        .and_then(|()| out.flush())
    {
        tracing::warn!(%error, "terminal colours not asked for again");
    }
}

/// The queries for the foreground, the background and slots 0–15. Slot 15 stays last: its reply
/// tells [`ReplyFilter`] that an answer is over.
fn colour_queries() -> String {
    // One request per slot: a single one for all 16 has more parameters than some terminals'
    // parsers keep.
    let slots: [String; 16] = std::array::from_fn(|slot| format!("\x1b]4;{slot};?\x1b\\"));

    format!("\x1b]10;?\x1b\\\x1b]11;?\x1b\\{}", slots.concat())
}

/// Reads the terminal's answer from `input` until its DA1 reply, for `timeout` at most. `None`
/// unless every colour came.
///
/// It reads the descriptor itself, because `Stdin`'s buffer would keep bytes from crossterm.
///
/// # Errors
///
/// When `input` can't be polled or read.
pub fn read(
    input: impl AsFd,
    timeout: Duration,
    now: impl Fn() -> Instant,
) -> io::Result<Option<TerminalColours>> {
    let input = input.as_fd();
    let deadline = now() + timeout;
    let mut answer = Answer::default();
    let mut buffer = [0; MAX_ANSWER];
    let mut bytes_left = MAX_ANSWER;

    while bytes_left > 0 && !answer.replies.da1_received {
        let time_left = deadline.saturating_duration_since(now());
        if time_left.is_zero() {
            break;
        }

        let wait = PollTimeout::try_from(time_left).unwrap_or(PollTimeout::MAX);
        let mut polled = [PollFd::new(input, PollFlags::POLLIN)];
        match poll(&mut polled, wait) {
            Ok(0) | Err(Errno::EINTR) => continue,
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }

        // macOS can't poll `/dev/tty` and says so at once; a read would then block past the
        // deadline.
        let readable = PollFlags::POLLIN | PollFlags::POLLHUP;
        if !polled[0]
            .revents()
            .is_some_and(|events| events.intersects(readable))
        {
            return Err(io::Error::other("the terminal can't be polled"));
        }

        match unistd::read(input, &mut buffer[..bytes_left]) {
            Err(Errno::EINTR) => {}
            Err(error) => return Err(error.into()),
            Ok(0) => break,
            Ok(count) => {
                answer.feed(&buffer[..count]);
                bytes_left -= count;
            }
        }
    }

    Ok(answer.colours())
}

/// The terminal's answer so far.
#[derive(Debug, Default)]
struct Answer {
    parser: Parser,
    replies: Replies,
}

impl Answer {
    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.parser.advance(&mut self.replies, byte);
        }
    }

    fn colours(&self) -> Option<TerminalColours> {
        let mut slots = [Rgb::default(); 16];
        for (slot, reply) in slots.iter_mut().zip(self.replies.slots) {
            *slot = reply?;
        }

        Some(TerminalColours {
            foreground: self.replies.foreground?,
            background: self.replies.background?,
            slots,
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Target {
    Foreground,
    Background,
    Slot(usize),
}

/// The replies a parser's calls make up.
#[derive(Debug, Default)]
struct Replies {
    foreground: Option<Rgb>,
    background: Option<Rgb>,
    slots: [Option<Rgb>; 16],
    /// A colour whose reply an escape ended. The parser reports a reply cut short the same
    /// way, so it counts only once that escape proves to be ST.
    pending: Option<(Target, Rgb)>,
    /// Whether the DA1 reply came.
    da1_received: bool,
}

impl Replies {
    fn store(&mut self, (target, colour): (Target, Rgb)) {
        let reply = match target {
            Target::Foreground => &mut self.foreground,
            Target::Background => &mut self.background,
            Target::Slot(slot) => &mut self.slots[slot],
        };
        *reply = Some(colour);
    }
}

impl Perform for Replies {
    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        self.pending = colour_reply(params);
        if bell_terminated && let Some(reply) = self.pending.take() {
            self.store(reply);
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, byte: u8) {
        if let Some(reply) = self.pending.take()
            && byte == b'\\'
        {
            self.store(reply);
        }
    }

    fn csi_dispatch(&mut self, _params: &Params, intermediates: &[u8], _ignore: bool, action: u8) {
        self.pending = None;
        self.da1_received |= intermediates == b"?" && action == b'c';
    }

    fn print(&mut self, _c: char) {
        self.pending = None;
    }

    fn execute(&mut self, _byte: u8) {
        self.pending = None;
    }

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: u8) {
        self.pending = None;
    }
}

fn colour_reply(params: &[&[u8]]) -> Option<(Target, Rgb)> {
    let (target, colour) = match params {
        [b"10", colour] => (Target::Foreground, colour),
        [b"11", colour] => (Target::Background, colour),
        [b"4", slot, colour] => {
            // Not `parse`, which takes a leading `+`.
            let slot = (0..16).find(|n: &usize| n.to_string().as_bytes() == *slot)?;
            (Target::Slot(slot), colour)
        }
        _ => return None,
    };

    Some((target, rgb(colour)?))
}

/// An `rgb:<red>/<green>/<blue>` colour.
fn rgb(text: &[u8]) -> Option<Rgb> {
    let mut channels = text.strip_prefix(b"rgb:")?.split(|&byte| byte == b'/');
    let colour = [
        channel(channels.next()?)?,
        channel(channels.next()?)?,
        channel(channels.next()?)?,
    ];

    channels.next().is_none().then_some(colour)
}

/// A channel of 1 to 4 hex digits, scaled to 8 bits.
fn channel(digits: &[u8]) -> Option<u8> {
    if !(1..=4).contains(&digits.len()) {
        return None;
    }

    let (value, max) = digits.iter().try_fold((0, 0), |(value, max), &digit| {
        Some((value * 16 + char::from(digit).to_digit(16)?, max * 16 + 15))
    })?;

    u8::try_from((value * 255 + max / 2) / max).ok()
}

/// What the terminal sent for crossterm to make `key` of it. Only for a key [`Stage::after`]
/// took as a reply's; any other gives the wrong text.
fn source_text(key: KeyEvent) -> String {
    match key.code {
        KeyCode::Esc => "\x1b".to_owned(),
        KeyCode::Char('g') if key.modifiers == KeyModifiers::CONTROL => "\x07".to_owned(),
        KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::ALT) => format!("\x1b{c}"),
        KeyCode::Char(c) => c.to_string(),
        _ => String::new(),
    }
}

/// Takes the keys crossterm makes of a reply out of the input, and reads the colours they
/// carry.
#[derive(Debug, Default)]
pub struct ReplyFilter {
    answer: Answer,
    stage: Stage,
    /// Keys that may open a reply, or end one, until the next key tells.
    held: Vec<KeyEvent>,
}

impl ReplyFilter {
    /// The events to pass on now that `event` has arrived, in order.
    pub fn filter(&mut self, event: Event) -> Vec<Event> {
        let Event::Key(key) = event else {
            let mut passed = if self.stage.in_reply() {
                Vec::new()
            } else {
                self.give_up()
            };
            passed.push(event);
            return passed;
        };

        let mut passed = Vec::new();
        let mut next = self.stage.after(key);
        if next.is_none() {
            // No reply has this key here, so the held keys were the user's.
            passed.extend(self.held.drain(..).map(Event::Key));
            next = Stage::Outside.after(key);
        }

        self.stage = next.unwrap_or_default();
        match next {
            None => passed.push(event),
            Some(stage) if stage.holds_its_key() => self.held.push(key),
            // The held keys were the reply's.
            Some(_) => {
                self.held.push(key);
                for key in self.held.drain(..) {
                    self.answer.feed(source_text(key).as_bytes());
                }
            }
        }

        passed
    }

    /// The colours of an answer whose last reply is in, once; `None` when a colour is missing.
    pub fn take_colours(&mut self) -> Option<TerminalColours> {
        // Slot 15 is asked for last, so its reply ends an answer, whole or not.
        self.answer.replies.slots[15]?;
        mem::take(&mut self.answer).colours()
    }

    /// How long to wait for the next event before [`give_up`](Self::give_up); `None` outside
    /// a reply, with nothing held.
    #[must_use]
    pub fn patience(&self) -> Option<Duration> {
        match self.stage {
            Stage::Outside => None,
            stage if stage.in_reply() => Some(REPLY_WAIT),
            _ => Some(HELD_KEY_WAIT),
        }
    }

    /// Ends the wait: the held keys were the user's, and a reply cut short is over.
    pub fn give_up(&mut self) -> Vec<Event> {
        let held = mem::take(&mut self.held);

        if mem::take(&mut self.stage).in_reply() {
            Vec::new()
        } else {
            held.into_iter().map(Event::Key).collect()
        }
    }
}

/// How far into a reply the keys so far reach.
#[derive(Debug, Default, Clone, Copy)]
enum Stage {
    #[default]
    Outside,
    /// After an `Esc` that may open either reply.
    Escape,
    /// After `Alt+]`, or `Esc` then `]`.
    ColourOpening,
    /// After `Esc` then `[`.
    Da1Opening,
    /// Inside a colour reply, this many keys after its opening.
    Colour(u8),
    /// After an `Esc` inside a colour reply, which may be the first half of its ST.
    ColourEscape,
    /// Inside a DA1 reply, this many keys after its opening.
    Da1(u8),
}

impl Stage {
    /// The stage `key` leads to; `None` when no reply has `key` here.
    fn after(self, key: KeyEvent) -> Option<Self> {
        // crossterm marks a capital hex digit as shifted.
        let modifiers = key.modifiers.difference(KeyModifiers::SHIFT);
        let plain = match key.code {
            KeyCode::Char(c) if modifiers.is_empty() => Some(c),
            _ => None,
        };

        match self {
            Self::Outside if key.code == KeyCode::Esc => Some(Self::Escape),
            Self::Outside if (key.code, modifiers) == (KeyCode::Char(']'), KeyModifiers::ALT) => {
                Some(Self::ColourOpening)
            }
            // No `Alt+[`: crossterm drops a whole DA1 reply itself, so only a split one
            // arrives as keys.
            Self::Outside => None,

            Self::Escape => match plain? {
                ']' => Some(Self::ColourOpening),
                '[' => Some(Self::Da1Opening),
                _ => None,
            },
            // OSC 10, 11 or 4, as `request` asks.
            Self::ColourOpening => matches!(plain?, '1' | '4').then_some(Self::Colour(0)),
            Self::Da1Opening => (plain? == '?').then_some(Self::Da1(0)),

            Self::Colour(count) => match (key.code, modifiers) {
                (KeyCode::Esc, _) => Some(Self::ColourEscape),
                (KeyCode::Char('\\'), KeyModifiers::ALT)
                | (KeyCode::Char('g'), KeyModifiers::CONTROL) => Some(Self::Outside),
                _ => {
                    let c = plain?;
                    let in_colour = c.is_ascii_hexdigit() || ";:/rg".contains(c);
                    (in_colour && count < MAX_REPLY_KEYS).then_some(Self::Colour(count + 1))
                }
            },
            Self::ColourEscape if plain == Some('\\') => Some(Self::Outside),
            // Not ST, so the reply was cut short and the `Esc` may open the next one.
            Self::ColourEscape => Self::Escape.after(key),

            Self::Da1(count) => match plain? {
                'c' => Some(Self::Outside),
                '0'..='9' | ';' if count < MAX_REPLY_KEYS => Some(Self::Da1(count + 1)),
                _ => None,
            },
        }
    }

    fn in_reply(self) -> bool {
        matches!(self, Self::Colour(_) | Self::ColourEscape | Self::Da1(_))
    }

    /// Whether the key that led here may still be the user's.
    fn holds_its_key(self) -> bool {
        matches!(
            self,
            Self::Escape | Self::ColourOpening | Self::Da1Opening | Self::ColourEscape
        )
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::cell::Cell;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use proptest::prelude::*;

    use super::*;

    const ST: &str = "\x1b\\";
    const BEL: &str = "\x07";
    const DA1: &str = "\x1b[?62;22c";

    /// Every colour's reply, ended by `end`: slot `n` is `[n, 0x40 + n, 0x80 + n]`.
    fn replies(end: &str) -> Vec<String> {
        let mut replies = vec![
            format!("\x1b]10;rgb:f8f8/f8f8/f2f2{end}"),
            format!("\x1b]11;rgb:0b0b/0d0d/0f0f{end}"),
        ];
        replies.extend((0..16).map(|n| {
            let (red, green, blue) = (n, 0x40 + n, 0x80 + n);
            format!(
                "\x1b]4;{n};rgb:{red:02x}{red:02x}/{green:02x}{green:02x}/{blue:02x}{blue:02x}{end}"
            )
        }));
        replies
    }

    fn full_answer(end: &str) -> String {
        replies(end).concat() + DA1
    }

    fn full_colours() -> TerminalColours {
        TerminalColours {
            foreground: [0xf8, 0xf8, 0xf2],
            background: [0x0b, 0x0d, 0x0f],
            slots: std::array::from_fn(|n| {
                let n = u8::try_from(n).unwrap();
                [n, 0x40 + n, 0x80 + n]
            }),
        }
    }

    fn parse(parts: &[&[u8]]) -> Option<TerminalColours> {
        let mut answer = Answer::default();
        for part in parts {
            answer.feed(part);
        }
        answer.colours()
    }

    #[test]
    fn asks_for_every_colour_then_da1() {
        let request = request();

        assert!(
            request.starts_with("\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]4;0;?\x1b\\\x1b]4;1;?\x1b\\"),
            "{request:?}"
        );
        assert!(
            request.ends_with("\x1b]4;14;?\x1b\\\x1b]4;15;?\x1b\\\x1b[c"),
            "{request:?}"
        );
    }

    #[test]
    fn asking_again_leaves_out_da1() {
        let mut out = Vec::new();

        ask_again(&mut out);

        let asked = String::from_utf8(out).unwrap();
        assert_eq!(format!("{asked}\x1b[c"), request());
    }

    #[test]
    fn reads_an_answer_ended_by_st_or_bel() {
        for end in [ST, BEL] {
            let (reader, mut writer) = std::io::pipe().unwrap();
            writer.write_all(full_answer(end).as_bytes()).unwrap();

            // The writer stays open and the clock still, so only DA1 can end the read.
            let start = Instant::now();
            let colours = read(reader, Duration::from_secs(60), || start).unwrap();

            assert_eq!(colours, Some(full_colours()), "{end:?}");
        }
    }

    #[test]
    fn reads_one_to_four_digits_a_channel() {
        for (digits, value) in [
            ("f", 255),
            ("8", 136),
            ("0f", 15),
            ("0F", 15),
            ("0f0", 15),
            ("7ff", 127),
            ("0f0f", 15),
            ("0080", 0),
            ("0081", 1),
        ] {
            let mut replies = replies(ST);
            replies[0] = format!("\x1b]10;rgb:{digits}/{digits}/{digits}{ST}");

            let colours = parse(&[replies.concat().as_bytes()]).unwrap();

            assert_eq!(colours.foreground, [value; 3], "{digits}");
        }
    }

    #[test]
    fn reads_an_answer_split_at_any_byte() {
        for end in [ST, BEL] {
            let answer = full_answer(end);
            for at in 0..=answer.len() {
                let (first, second) = answer.as_bytes().split_at(at);

                assert_eq!(
                    parse(&[first, second]),
                    Some(full_colours()),
                    "{end:?} {at}"
                );
            }
        }
    }

    #[test]
    fn refuses_a_malformed_reply() {
        for malformed in [
            "\x1b]4;5;rgb:0g05/4545/8585\x07",
            "\x1b]4;5;rgb:+f/45/85\x07",
            "\x1b]4;5;rgb:/4545/8585\x07",
            "\x1b]4;5;rgb:00505/4545/8585\x07",
            "\x1b]4;5;rgb:0505/4545\x07",
            "\x1b]4;5;rgb:0505/4545/8585/ffff\x07",
            "\x1b]4;5;rgba:0505/4545/8585/ffff\x07",
            "\x1b]4;5;rgb:0505/4545/8585;\x07",
            "\x1b]4;16;rgb:0505/4545/8585\x07",
            "\x1b]4;x;rgb:0505/4545/8585\x07",
            "\x1b]4;+5;rgb:0505/4545/8585\x07",
            // Whole colours, cut off before their terminator.
            "\x1b]4;5;rgb:0505/4545/8585",
            "\x1b]4;5;rgb:0505/4545/8585\x18",
            "\x1b]4;5;rgb:0505/4545/8585\x18\x1b\\",
            "\x1b]4;5;rgb:0505/4545/8585\x1b[0m\x1b\\",
            "\x1b]4;5;rgb:0505/4545/8585\x1bPq\x1b\\",
            "\x1b]4;5;rgb:0505/4545/8585\x1b7\x1b\\",
        ] {
            let mut replies = replies(ST);
            replies[2 + 5] = malformed.to_owned();

            assert_eq!(parse(&[replies.concat().as_bytes()]), None, "{malformed:?}");
        }
    }

    #[test]
    fn a_missing_colour_leaves_no_answer() {
        for missing in 0..18 {
            let mut replies = replies(ST);
            replies.remove(missing);

            assert_eq!(parse(&[replies.concat().as_bytes()]), None, "{missing}");
        }
    }

    proptest! {
        #[test]
        fn any_bytes_never_panic(
            bytes in proptest::collection::vec(any::<u8>(), 0..64),
            opening in prop::sample::select(vec!["", "\x1b]10;", "\x1b]4;", "\x1b]4;5;rgb:"]),
        ) {
            parse(&[opening.as_bytes(), &bytes, ST.as_bytes()]);
        }
    }

    #[test]
    fn the_read_stops_at_its_limit() {
        let limit = Duration::from_millis(20);

        let (silent, _writer) = std::io::pipe().unwrap();
        assert_eq!(read(silent, limit, Instant::now).unwrap(), None);

        let (late, mut writer) = std::io::pipe().unwrap();
        writer.write_all(full_answer(ST).as_bytes()).unwrap();
        let clock = Cell::new(Instant::now());
        let now = || clock.replace(clock.get() + limit);
        assert_eq!(read(late, limit, now).unwrap(), None);
    }

    #[test]
    fn the_read_stops_at_its_size_cap() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(&[b' '; 4096]).unwrap();
        writer.write_all(full_answer(ST).as_bytes()).unwrap();

        let start = Instant::now();
        assert_matches!(read(reader, Duration::from_secs(60), || start), Ok(None));
    }

    #[test]
    fn the_read_stops_at_the_end_of_its_input() {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(writer);

        let start = Instant::now();
        assert_matches!(read(reader, Duration::from_secs(60), || start), Ok(None));
    }

    #[test]
    fn a_failed_read_is_an_error() {
        // A pipe's write end can't be read, and with the reader gone, polling it returns at once.
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);

        let failed = read(writer, Duration::from_secs(5), Instant::now);

        assert!(failed.is_err(), "{failed:?}");
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    fn typed(text: &str) -> Vec<Event> {
        text.chars()
            .map(|c| key(KeyCode::Char(c), KeyModifiers::NONE))
            .collect()
    }

    fn escape() -> Event {
        key(KeyCode::Esc, KeyModifiers::NONE)
    }

    /// The keys crossterm makes of `chunk` when one read returns it: an escape joins the
    /// character after it as Alt, and stands alone at the chunk's end.
    fn keys(chunk: &str) -> Vec<Event> {
        let mut keys = Vec::new();
        let mut chars = chunk.chars();
        while let Some(c) = chars.next() {
            keys.push(match c {
                '\x1b' => chars
                    .next()
                    .map_or_else(escape, |c| key(KeyCode::Char(c), KeyModifiers::ALT)),
                '\x07' => key(KeyCode::Char('g'), KeyModifiers::CONTROL),
                c if c.is_uppercase() => key(KeyCode::Char(c), KeyModifiers::SHIFT),
                c => key(KeyCode::Char(c), KeyModifiers::NONE),
            });
        }
        keys
    }

    /// What `filter` passes on of `chunks`, each one read.
    fn filtered(filter: &mut ReplyFilter, chunks: &[&str]) -> Vec<Event> {
        chunks
            .iter()
            .flat_map(|chunk| keys(chunk))
            .flat_map(|event| filter.filter(event))
            .collect()
    }

    #[test]
    fn a_late_reply_makes_no_key() {
        for chunks in [
            &["\x1b]11;rgb:0c0c/0d0d/0e0e\x1b\\"][..],
            &["\x1b]11;rgb:0c0c/0d0d/0e0e\x07"],
            &["\x1b]4;15;rgb:FFFF/AAAA/0E0E\x07"],
            &["\x1b", "]11;rgb:0c0c/0d0d/0e0e\x1b\\"],
            &["\x1b]11;rgb:0c0c/0d0d/0e0e\x1b", "\\"],
            &["\x1b]10;rgb:0c0c/0d0d/0e0e\x1b\\\x1b]4;7;rgb:0c0c/0d0d/0e0e\x1b\\"],
            &["\x1b", "[?62;22c"],
            // The first reply is cut short, and the second split after its escape.
            &["\x1b]11;rgb:0c0c/0d\x1b", "]11;rgb:0c0c/0d0d/0e0e\x07"],
        ] {
            let mut filter = ReplyFilter::default();

            let mut passed = filtered(&mut filter, chunks);
            passed.extend(filtered(&mut filter, &["j"]));

            assert_eq!(passed, typed("j"), "{chunks:?}");
            assert_eq!(filter.patience(), None, "{chunks:?}");
        }
    }

    #[test]
    fn a_truncated_late_reply_lets_the_next_key_through() {
        let cut = "\x1b]11;rgb:0c0c/0d";

        let mut filter = ReplyFilter::default();
        assert_eq!(filtered(&mut filter, &[cut, "j"]), typed("j"));

        for chunks in [&[cut][..], &[cut, "\x1b"]] {
            let mut filter = ReplyFilter::default();
            assert_eq!(filtered(&mut filter, chunks), [], "{chunks:?}");
            assert_eq!(
                filter.patience(),
                Some(Duration::from_secs(1)),
                "{chunks:?}"
            );
            assert_eq!(filter.give_up(), [], "{chunks:?}");
            assert_eq!(filtered(&mut filter, &["a"]), typed("a"), "{chunks:?}");
        }
    }

    #[test]
    fn a_late_reply_swallows_at_most_32_keys() {
        let mut filter = ReplyFilter::default();
        assert_eq!(
            filtered(&mut filter, &["\x1b]1", &"a".repeat(32), "aj"]),
            typed("aj")
        );

        let mut filter = ReplyFilter::default();
        assert_eq!(
            filtered(&mut filter, &["\x1b", "[?", &"6".repeat(32), "6j"]),
            typed("6j")
        );
    }

    #[test]
    fn the_users_own_keys_pass() {
        let key_wait = Some(Duration::from_millis(20));

        let mut filter = ReplyFilter::default();
        assert_eq!(filtered(&mut filter, &["\x1b"]), []);
        assert_eq!(filter.patience(), key_wait);
        assert_eq!(
            filtered(&mut filter, &["j"]),
            [vec![escape()], typed("j")].concat()
        );
        assert_eq!(filter.patience(), None);

        let mut filter = ReplyFilter::default();
        assert_eq!(filtered(&mut filter, &["\x1b"]), []);
        assert_eq!(filter.give_up(), [escape()]);
        assert_eq!(filter.patience(), None);

        let mut filter = ReplyFilter::default();
        assert_eq!(filtered(&mut filter, &["\x1b]"]), []);
        assert_eq!(filter.patience(), key_wait);
        assert_eq!(filtered(&mut filter, &["x"]), keys("\x1b]x"));
        assert_eq!(filter.patience(), None);

        let mut filter = ReplyFilter::default();
        assert_eq!(filtered(&mut filter, &["\x1b", "]"]), []);
        assert_eq!(filter.patience(), key_wait);
        assert_eq!(
            filtered(&mut filter, &["x"]),
            [vec![escape()], typed("]x")].concat()
        );
        assert_eq!(filter.patience(), None);
    }

    #[test]
    fn a_resize_passes_after_the_held_keys_and_leaves_a_reply_open() {
        let resize = Event::Resize(80, 24);

        let mut filter = ReplyFilter::default();
        assert_eq!(filtered(&mut filter, &["\x1b"]), []);
        assert_eq!(filter.filter(resize.clone()), [escape(), resize.clone()]);
        assert_eq!(filter.patience(), None);

        let mut filter = ReplyFilter::default();
        assert_eq!(
            filtered(&mut filter, &["\x1b]11;rgb:0c0c/0d0d/0e0e\x1b"]),
            []
        );
        assert_eq!(filter.filter(resize.clone()), [resize]);
        assert_eq!(filtered(&mut filter, &["\\j"]), typed("j"));
    }

    #[test]
    fn reads_the_colours_from_a_replys_keys() {
        for end in [ST, BEL] {
            // Without DA1, a whole one of which crossterm never makes keys.
            let answer = replies(end).concat();
            for at in 0..=answer.len() {
                let (first, second) = answer.split_at(at);
                let mut filter = ReplyFilter::default();

                assert_eq!(filtered(&mut filter, &[first, second]), [], "{end:?} {at}");
                assert_eq!(filter.take_colours(), Some(full_colours()), "{end:?} {at}");
                assert_eq!(filter.take_colours(), None, "{end:?} {at}");
            }
        }
    }

    /// Replies in colours that share none with [`replies`], and those colours.
    fn other_answer() -> (Vec<String>, TerminalColours) {
        let mut replies = vec![
            format!("\x1b]10;rgb:1f/1f/1f{ST}"),
            format!("\x1b]11;rgb:f7/f5/f2{ST}"),
        ];
        replies.extend((0..16).map(|n| format!("\x1b]4;{n};rgb:ee/dd/c{n:x}{ST}")));

        let colours = TerminalColours {
            foreground: [0x1f; 3],
            background: [0xf7, 0xf5, 0xf2],
            slots: std::array::from_fn(|n| [0xee, 0xdd, 0xc0 + u8::try_from(n).unwrap()]),
        };

        (replies, colours)
    }

    /// Checks that `filter` gives the other answer's colours at its last reply and no sooner.
    #[track_caller]
    fn assert_reads_the_other_answer(filter: &mut ReplyFilter) {
        let (replies, colours) = other_answer();
        let (last, earlier) = replies.split_last().unwrap();

        for reply in earlier {
            assert_eq!(filtered(filter, &[reply]), []);
            assert_eq!(filter.take_colours(), None, "{reply:?}");
        }
        assert_eq!(filtered(filter, &[last]), []);
        assert_eq!(filter.take_colours(), Some(colours));
    }

    #[test]
    fn a_second_answer_replaces_the_first() {
        let mut filter = ReplyFilter::default();
        filtered(&mut filter, &[&replies(ST).concat()]);
        assert_eq!(filter.take_colours(), Some(full_colours()));

        assert_reads_the_other_answer(&mut filter);
    }

    #[test]
    fn a_reply_cut_short_leaves_the_colours_to_the_next_answer() {
        for slot in [5, 15] {
            let mut replies = replies(ST);
            replies[2 + slot] = format!("\x1b]4;{slot};rgb:0505/45");
            let mut filter = ReplyFilter::default();

            assert_eq!(filtered(&mut filter, &[&replies.concat()]), [], "{slot}");
            assert_eq!(filter.take_colours(), None, "{slot}");
            if slot == 15 {
                assert_eq!(filter.give_up(), []);
            }

            assert_reads_the_other_answer(&mut filter);
        }
    }
}
