//! Which of a row's facts fit at its right end. The name wins: a fact shows only while the whole
//! name still fits beside it.

use ratatui::text::Span;

use super::name::width;

/// Where a fact stands, from the row's right edge inward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Place {
    Mark,
    /// The sign of something done to the row, by how many were done after it.
    Sign(usize),
    Word,
}

/// One thing a row's right end says.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fact {
    text: Span<'static>,
    /// What to say where `text` does not fit.
    short: Option<Span<'static>>,
    place: Place,
}

impl Fact {
    pub fn new(place: Place, text: Span<'static>) -> Self {
        Self {
            text,
            short: None,
            place,
        }
    }

    pub fn word(text: Span<'static>) -> Self {
        Self::new(Place::Word, text)
    }

    pub fn or(self, short: Span<'static>) -> Self {
        Self {
            short: Some(short),
            ..self
        }
    }
}

/// The facts a row shows at its right end, from the edge inward, and the cells they take with the
/// gap before them.
#[derive(Debug, Default, PartialEq)]
pub(super) struct RightEnd {
    pub facts: Vec<Span<'static>>,
    pub width: u16,
}

impl RightEnd {
    /// The `facts`, most important first, that fit in `room` beside a name `name_width` cells
    /// wide. When the name alone is too long, the first lone glyph still shows.
    pub fn fit(facts: impl IntoIterator<Item = Fact>, name_width: u16, room: u16) -> Self {
        let mut end = Self::default();
        let mut places = Vec::new();

        for fact in facts {
            let forms = [Some(fact.text), fact.short].into_iter().flatten();
            let fitting = forms
                .map(|form| (end.width_with(&form), form))
                .find(|(width, form)| {
                    let outlives_the_name = end.facts.is_empty() && is_glyph(form) && *width < room;
                    name_width.saturating_add(*width) <= room || outlives_the_name
                });
            if let Some((width, form)) = fitting {
                let index = places.partition_point(|&place| place <= fact.place);
                places.insert(index, fact.place);
                end.facts.insert(index, form);
                end.width = width;
            }
        }

        end
    }

    /// The cells it takes once `fact` joins it: two blanks part text from the name, and one a
    /// lone glyph or another fact.
    fn width_with(&self, fact: &Span<'_>) -> u16 {
        let gap = if is_glyph(fact) || !self.facts.is_empty() {
            1
        } else {
            2
        };
        self.width + gap + width(&fact.content)
    }
}

fn is_glyph(fact: &Span<'_>) -> bool {
    width(fact.content.trim_end()) == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fitting(facts: &[&'static str], name_width: u16, room: u16) -> (String, u16) {
        let facts = facts.iter().map(|&fact| Fact::word(Span::raw(fact)));
        shown(&RightEnd::fit(facts, name_width, room))
    }

    fn shown(end: &RightEnd) -> (String, u16) {
        let facts: Vec<&str> = end.facts.iter().map(|fact| fact.content.as_ref()).collect();
        (facts.join(" "), end.width)
    }

    #[test]
    fn a_fact_shows_while_the_whole_name_fits_beside_it() {
        for (facts, name, expected) in [
            // Two blanks before text, one before a lone glyph, one between facts.
            (&["+4 -9"][..], 13, ("+4 -9", 7)),
            (&["+4 -9"], 14, ("", 0)),
            (&["#"], 18, ("#", 2)),
            (&["#", "+4 -9"], 12, ("# +4 -9", 8)),
            // A narrower fact can take the room a wider, more important one could not.
            (&["*", "+1234 -5678", "ok"], 14, ("* ok", 5)),
        ] {
            let (shown, width) = fitting(facts, name, 20);
            assert_eq!((shown.as_str(), width), expected, "{facts:?} beside {name}");
        }
    }

    #[test]
    fn a_name_too_long_still_gives_way_to_one_glyph() {
        assert_eq!(fitting(&["+4 -9", "*", "#"], 40, 20), ("*".to_owned(), 2));
        assert_eq!(fitting(&["+4 -9"], 40, 20), (String::new(), 0));
    }

    #[test]
    fn a_fact_takes_its_short_form_where_the_long_one_does_not_fit() {
        let conflict = || [Fact::word(Span::raw("conflict")).or(Span::raw("U"))];

        for (name, expected) in [(10, ("conflict", 10)), (11, ("U", 2)), (40, ("U", 2))] {
            let (text, width) = shown(&RightEnd::fit(conflict(), name, 20));
            assert_eq!((text.as_str(), width), expected, "beside {name}");
        }
    }

    #[test]
    fn an_older_sign_gives_way_before_the_counts_and_stands_between_them_and_the_newest() {
        let facts = || {
            [
                (Place::Sign(0), "E"),
                (Place::Word, "+4 -9"),
                (Place::Sign(1), "R"),
            ]
            .map(|(place, text)| Fact::new(place, Span::raw(text)))
        };

        for (name, expected) in [
            (10, ("E R +4 -9", 10)),
            (11, ("E +4 -9", 8)),
            (13, ("E R", 4)),
            (17, ("E", 2)),
        ] {
            let (text, width) = shown(&RightEnd::fit(facts(), name, 20));
            assert_eq!((text.as_str(), width), expected, "beside {name}");
        }
    }
}
