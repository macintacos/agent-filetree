//! The companion's state and how inputs and events change the loop's course.

use std::path::{Path, PathBuf};

use agent_filetree::opencode::ConnectionState;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

/// The state views read.
pub struct App {
    root: PathBuf,
    // TODO: the activity shimmer sets this.
    animating: bool,
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            animating: false,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether anything on screen animates, which is what arms the frame tick.
    pub fn is_animating(&self) -> bool {
        self.animating
    }
}

/// What the loop hears besides terminal input.
#[derive(Debug)]
pub enum AppEvent {
    /// The `--parent-pid` process has exited.
    ParentExited,
    /// SIGTERM or SIGHUP arrived.
    Terminated,
    /// The `OpenCode` connection changed.
    Connection(ConnectionState),
}

/// What the loop does after one input, event or frame tick.
#[derive(Debug, PartialEq, Eq)]
pub enum Flow {
    /// Nothing visible changed.
    Continue,
    /// Something visible changed; draw before waiting again.
    Redraw,
    /// Leave the loop.
    Quit,
}

/// `q` and Ctrl-C quit (key presses only); a resize redraws; anything else is ignored.
pub fn flow_for_input(input: &Event) -> Flow {
    match input {
        Event::Key(key)
            if key.kind == KeyEventKind::Press
                && (key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))) =>
        {
            Flow::Quit
        }
        Event::Resize(..) => Flow::Redraw,
        _ => Flow::Continue,
    }
}

/// Exits and terminations quit; connection changes draw nothing yet.
pub fn flow_for_event(event: &AppEvent) -> Flow {
    match event {
        AppEvent::ParentExited | AppEvent::Terminated => Flow::Quit,
        // TODO: redraw once the header shows the connection state. Until then only the derived
        // Debug reads the state, which dead-code analysis ignores, so the arm names its variants.
        AppEvent::Connection(
            ConnectionState::Connected { .. }
            | ConnectionState::Reconnecting
            | ConnectionState::NoService,
        ) => Flow::Continue,
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    use super::*;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn q_and_ctrl_c_quit() {
        assert_eq!(
            flow_for_input(&press(KeyCode::Char('q'), KeyModifiers::NONE)),
            Flow::Quit
        );
        assert_eq!(
            flow_for_input(&press(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Flow::Quit
        );
    }

    #[test]
    fn resize_redraws() {
        assert_eq!(flow_for_input(&Event::Resize(80, 24)), Flow::Redraw);
    }

    #[test]
    fn other_keys_and_key_releases_do_nothing() {
        let release = Event::Key(KeyEvent::new_with_kind_and_state(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
            KeyEventState::NONE,
        ));

        assert_eq!(
            flow_for_input(&press(KeyCode::Char('c'), KeyModifiers::NONE)),
            Flow::Continue
        );
        assert_eq!(flow_for_input(&release), Flow::Continue);
    }

    #[test]
    fn parent_exit_and_termination_quit() {
        assert_eq!(flow_for_event(&AppEvent::ParentExited), Flow::Quit);
        assert_eq!(flow_for_event(&AppEvent::Terminated), Flow::Quit);
    }

    #[test]
    fn connection_changes_draw_nothing_yet() {
        assert_eq!(
            flow_for_event(&AppEvent::Connection(ConnectionState::NoService)),
            Flow::Continue
        );
    }
}
