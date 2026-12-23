//! The lines the agent's replies named as `file:line`, which `gr` lists.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use agent_filetree::follow::REFERENCE_CAP;
use agent_filetree_core::{Reference, Replied};

/// Session families' references, by root session id.
#[derive(Debug, Default)]
pub(super) struct References {
    /// Each family's, newest reply first, and in reply order within one.
    families: HashMap<String, Vec<Listed>>,
}

/// A reference and when the newest reply that named it came, in epoch milliseconds.
#[derive(Debug)]
struct Listed {
    reference: Reference,
    at: u64,
}

impl References {
    /// Lists what `replies` in the family of `root` named. A line already listed moves to its
    /// newest reply, so a Backfill that repeats a live reply adds nothing.
    // ponytail: keeps REFERENCE_CAP per family; raise it if users miss older references.
    pub(super) fn record(&mut self, root: &str, replies: Vec<Replied>) {
        let family = self.families.entry(root.to_owned()).or_default();
        for Replied { at, references } in replies {
            family.extend(
                references
                    .into_iter()
                    .map(|reference| Listed { reference, at }),
            );
        }

        // Stable, so each reply keeps its own order.
        family.sort_by_key(|listed| Reverse(listed.at));
        let mut seen = HashSet::new();
        family.retain(|listed| seen.insert(listed.reference.clone()));
        family.truncate(REFERENCE_CAP);
    }

    /// The references of the family of `root`, newest reply first.
    pub(super) fn listed(&self, root: &str) -> impl Iterator<Item = &Reference> {
        self.families
            .get(root)
            .into_iter()
            .flatten()
            .map(|listed| &listed.reference)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::num::NonZeroUsize;

    use super::*;

    pub(in crate::app) fn reference(path: &str, line: usize) -> Reference {
        Reference {
            path: path.into(),
            line: NonZeroUsize::new(line).unwrap(),
        }
    }

    fn replied(at: u64, named: &[(&str, usize)]) -> Replied {
        Replied {
            at,
            references: named
                .iter()
                .map(|&(path, line)| reference(path, line))
                .collect(),
        }
    }

    fn listed<'a>(references: &'a References, root: &str) -> Vec<(&'a str, usize)> {
        references
            .listed(root)
            .map(|reference| (reference.path.to_str().unwrap(), reference.line.get()))
            .collect()
    }

    #[test]
    fn lists_the_newest_reply_first_and_each_in_its_own_order() {
        let mut references = References::default();

        references.record(
            "ses_a",
            vec![
                replied(20, &[("/b", 2), ("/a", 1)]),
                replied(30, &[("/d", 4), ("/c", 3)]),
            ],
        );
        // An older reply arriving late, as a history that loads does.
        references.record("ses_a", vec![replied(10, &[("/e", 5)])]);

        assert_eq!(
            listed(&references, "ses_a"),
            [("/d", 4), ("/c", 3), ("/b", 2), ("/a", 1), ("/e", 5)]
        );
    }

    #[test]
    fn a_line_named_again_lists_once_at_its_newest_reply() {
        let mut references = References::default();
        references.record(
            "ses_a",
            vec![
                replied(10, &[("/a", 1), ("/b", 2)]),
                replied(20, &[("/c", 3)]),
            ],
        );

        references.record("ses_a", vec![replied(30, &[("/a", 1), ("/a", 9)])]);
        references.record("ses_a", vec![replied(5, &[("/c", 3)])]);

        assert_eq!(
            listed(&references, "ses_a"),
            [("/a", 1), ("/a", 9), ("/c", 3), ("/b", 2)]
        );
    }

    #[test]
    fn keeps_the_newest_two_hundred_of_a_family() {
        let mut references = References::default();

        for line in (1..=REFERENCE_CAP + 1).rev() {
            let at = u64::try_from(line).unwrap();
            references.record("ses_a", vec![replied(at, &[("/a", line)])]);
        }

        let lines = listed(&references, "ses_a");
        assert_eq!(lines.len(), 200);
        assert_eq!((lines[0], lines[199]), (("/a", 201), ("/a", 2)));
    }

    #[test]
    fn keeps_families_apart() {
        let mut references = References::default();

        references.record("ses_a", vec![replied(10, &[("/a", 1)])]);
        references.record("ses_b", vec![replied(20, &[("/b", 2)])]);

        assert_eq!(listed(&references, "ses_a"), [("/a", 1)]);
        assert_eq!(listed(&references, "ses_b"), [("/b", 2)]);
        assert_eq!(listed(&references, "ses_c"), []);
    }
}
