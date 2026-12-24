//! This machine's own mouse, which tells a click that Rex keeps from the pane from a key.

use std::time::Duration;

/// This Mac's mouse at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostMouse {
    /// How long ago the left button went down.
    pub pressed: Duration,
    /// How long ago it last moved, scrolled, or pressed or released the left button.
    pub used: Duration,
    /// Where the pointer is on the screen, in points.
    pub at: (f64, f64),
}

impl HostMouse {
    #[cfg(target_os = "macos")]
    #[must_use]
    pub fn read() -> Option<Self> {
        use objc2_core_graphics::{CGEvent, CGEventSource, CGEventSourceStateID, CGEventType};

        let since = |kind| {
            let seconds = CGEventSource::seconds_since_last_event_type(
                CGEventSourceStateID::CombinedSessionState,
                kind,
            );
            Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
        };
        let pressed = since(CGEventType::LeftMouseDown);
        let used = [
            CGEventType::MouseMoved,
            CGEventType::LeftMouseDragged,
            CGEventType::LeftMouseUp,
            CGEventType::ScrollWheel,
        ]
        .map(since)
        .into_iter()
        .fold(pressed, Duration::min);
        let at = CGEvent::location(Some(&*CGEvent::new(None)?));

        Some(Self {
            pressed,
            used,
            at: (at.x, at.y),
        })
    }

    /// `None`: only macOS says what its mouse last did.
    #[cfg(not(target_os = "macos"))]
    #[must_use]
    pub fn read() -> Option<Self> {
        None
    }
}
