//! Showing, hiding and resizing the activity feed.

use std::num::{NonZeroU16, NonZeroUsize};

use agent_filetree::keymap::Action;

use super::{App, Flow};

const TOGGLE_FEED: Action = Action {
    name: "toggle_feed",
    default_keys: &["F"],
    group: "Feed",
    description: "show or hide the feed",
};
const FEED_TALLER: Action = Action {
    name: "feed_taller",
    default_keys: &["<C-w>+"],
    group: "Feed",
    description: "grow the feed",
};
const FEED_SHORTER: Action = Action {
    name: "feed_shorter",
    default_keys: &["<C-w>-"],
    group: "Feed",
    description: "shrink the feed",
};
/// The key actions this module performs.
pub(super) const ACTIONS: &[&Action] = &[&TOGGLE_FEED, &FEED_TALLER, &FEED_SHORTER];

/// Whether the feed shows, and its rows, title rule included.
#[derive(Debug)]
pub(super) struct FeedState {
    pub shown: bool,
    pub height: NonZeroU16,
}

impl FeedState {
    pub(super) fn new(height: NonZeroU16) -> Self {
        Self {
            shown: true,
            height,
        }
    }
}

/// Performs `action` when it is one of this module's: a resize moves the feed's edge by
/// `count` rows, never below one row nor past leaving the tree one.
pub(super) fn perform(app: &mut App, action: &Action, count: Option<NonZeroUsize>) -> Option<Flow> {
    let count = count.map_or(1, NonZeroUsize::get);
    let count = u16::try_from(count).unwrap_or(u16::MAX);
    let height = app.feed.height.get();
    match action {
        a if a == &TOGGLE_FEED => app.feed.shown = !app.feed.shown,
        a if a == &FEED_TALLER => {
            let tree = u16::try_from(app.view.height().get()).unwrap_or(u16::MAX);
            let most = height.saturating_add(tree - 1);
            app.feed.height = NonZeroU16::new(height.saturating_add(count).min(most))
                .expect("the feed grows from at least one row");
        }
        a if a == &FEED_SHORTER => {
            app.feed.height =
                NonZeroU16::new(height.saturating_sub(count)).unwrap_or(NonZeroU16::MIN);
        }
        _ => return None,
    }

    Some(Flow::Redraw)
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{app, feed};
    use crate::test_fs;

    #[test]
    fn toggling_hides_and_shows_the_feed() {
        let mut app = app();
        let fs = test_fs::fixture_fs();

        feed(&mut app, "F", &fs);
        assert!(!app.is_feed_shown());

        feed(&mut app, "F", &fs);
        assert!(app.is_feed_shown());
    }

    #[test]
    fn the_feed_grows_and_shrinks_within_bounds() {
        let mut app = app();
        let fs = test_fs::fixture_fs();
        app.set_viewport(5);

        feed(&mut app, "9<C-w>-", &fs);
        assert_eq!(app.feed_height().get(), 1);
        feed(&mut app, "<C-w>-", &fs);
        assert_eq!(app.feed_height().get(), 1);

        feed(&mut app, "2<C-w>+", &fs);
        assert_eq!(app.feed_height().get(), 3);
        feed(&mut app, "20<C-w>+", &fs);
        assert_eq!(app.feed_height().get(), 7);
    }
}
