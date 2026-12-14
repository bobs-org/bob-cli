//! Story order: the beat plan as the one sort key for generated lists.
//!
//! The records index, the track pages, and the PDF editions all read a
//! [`Story`], so they can't disagree about what comes next. An album without
//! a working `prose:` block has none, and keeps the title order it had.

use std::{cmp::Ordering, collections::HashMap};

use super::{
    grouping::{title_order, GroupingRecord},
    prose_plan::{plan_album, ProsePlan},
    AlbumDeclaration,
};
use crate::native::prose::PostOutline;

/// How a section's page sets one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// At the section's own level.
    Beat,
    /// One level down, under the anchor listed before it.
    Fold,
    /// After the beats: it is not in this draft.
    Parked,
}

/// Every record of one prose album, in the order the story tells them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Story {
    section_field: String,
    spots: HashMap<String, (usize, Place)>,
}

impl Story {
    /// The album's story, or `None` when it is unbound or its binding is
    /// held. `ready` is what the vault says about the bound note.
    pub(crate) fn of(
        declaration: &AlbumDeclaration,
        ready: bool,
        records: &[GroupingRecord],
    ) -> Option<Self> {
        let block = declaration
            .prose
            .as_ref()
            .filter(|block| ready && block.valid)?;
        // Order never depends on the post's headings.
        let plan = plan_album(declaration, records, &PostOutline::default())?;
        Some(Self {
            section_field: block.section_field.clone(),
            spots: spots(&plan),
        })
    }

    /// Record paths, first to last.
    pub(crate) fn paths(&self) -> Vec<String> {
        let mut paths = self.spots.iter().collect::<Vec<_>>();
        paths.sort_by_key(|(_, (rank, _))| *rank);
        paths.into_iter().map(|(path, _)| path.clone()).collect()
    }

    /// A record's place on the pages of one track field. Only section pages
    /// nest; every other page lists its records flat.
    pub(crate) fn place_on(&self, field: &str, path: &str) -> Place {
        match self.spots.get(path) {
            Some((_, place)) if field == self.section_field => *place,
            _ => Place::Beat,
        }
    }

    fn rank(&self, record: &GroupingRecord) -> usize {
        self.spots
            .get(&record.path)
            .map_or(usize::MAX, |(rank, _)| *rank)
    }
}

fn spots(plan: &ProsePlan) -> HashMap<String, (usize, Place)> {
    let mut places = plan
        .beats()
        .map(|beat| (beat.path.as_str(), Place::Parked))
        .collect::<HashMap<_, _>>();
    places.extend(
        plan.active_beats()
            .map(|beat| (beat.path.as_str(), Place::Beat)),
    );
    places.extend(
        plan.sections
            .iter()
            .flat_map(|section| &section.anchors)
            .flat_map(|anchor| &anchor.folds)
            .map(|fold| (fold.path.as_str(), Place::Fold)),
    );
    plan.beats()
        .enumerate()
        .map(|(rank, beat)| {
            (beat.path.clone(), (rank, places[beat.path.as_str()]))
        })
        .collect()
}

/// Story order on a prose album, title order on every other one.
pub(crate) fn member_order(
    story: Option<&Story>,
    left: &GroupingRecord,
    right: &GroupingRecord,
) -> Ordering {
    story
        .map_or(Ordering::Equal, |story| {
            story.rank(left).cmp(&story.rank(right))
        })
        .then_with(|| title_order(left, right))
}

#[cfg(test)]
mod tests {
    use super::{member_order, Place, Story};
    use crate::native::{
        albums::{
            grouping::GroupingRecord, parse_album_declaration, AlbumDeclaration,
        },
        records::IndexedFieldValue,
    };
    use std::path::Path;

    fn album(prose: &str) -> AlbumDeclaration {
        let text = format!(
            "---\ntype: \"[[album]]\"\nparent: \"[[blog]]\"\nsummary: Pieces.\n{prose}record:\n  noun: zettel\n  fields:\n    status:\n      values: {{seed: S, to_write: T, placed: P, later: L, cut: C}}\n    section:\n      values: {{intro: Intro, what: What}}\n    role:\n      values: {{anchor: A, fold: F}}\n    host: {{values: link}}\n    placement: {{}}\n    order: {{values: number}}\n---\n"
        );
        parse_album_declaration(Path::new("z.md"), &text).expect("album")
    }

    /// `status section role host order`, with `-` for an unset field.
    fn record(title: &str, facts: &str) -> GroupingRecord {
        let keys = ["status", "section", "role", "host", "order"];
        GroupingRecord {
            path: format!("z/{title}.md"),
            stem: title.to_owned(),
            title: title.to_owned(),
            created: None,
            fields: keys
                .into_iter()
                .zip(facts.split(' '))
                .filter(|(_, value)| *value != "-")
                .map(|(key, value)| {
                    let value = IndexedFieldValue::Scalar(value.to_owned());
                    (key.to_owned(), value)
                })
                .collect(),
        }
    }

    fn records() -> Vec<GroupingRecord> {
        [
            ("apple", "cut what fold [[z/pear]] -"),
            ("banana", "to_write what fold [[z/pear]] 20"),
            ("cherry", "to_write what - - 5"),
            ("grape", "to_write - - - -"),
            ("kiwi", "to_write intro anchor - -"),
            ("mango", "placed what fold [[z/pear]] 10"),
            ("pear", "to_write what anchor - 10"),
            ("quince", "seed intro - - -"),
        ]
        .map(|(title, facts)| record(title, facts))
        .into()
    }

    const BOUND: &str = "prose:\n  note: \"[[post]]\"\n";

    fn titles(story: Option<&Story>) -> Vec<String> {
        let mut records = records();
        records.reverse();
        records.sort_by(|left, right| member_order(story, left, right));
        records.into_iter().map(|record| record.title).collect()
    }

    #[test]
    fn a_story_puts_folds_after_their_anchor_and_parked_records_last() {
        let story =
            Story::of(&album(BOUND), true, &records()).expect("a story");
        let order = [
            "kiwi", "pear", "mango", "banana", "cherry", "grape", "quince",
            "apple",
        ];
        assert_eq!(titles(Some(&story)), order);
        assert_eq!(
            story.paths(),
            order.map(|title| format!("z/{title}.md")).to_vec()
        );

        let place =
            |title: &str| story.place_on("section", &format!("z/{title}.md"));
        assert_eq!(place("pear"), Place::Beat);
        assert_eq!(place("mango"), Place::Fold);
        assert_eq!(place("cherry"), Place::Beat);
        // A parked fold is not set under its anchor, only listed.
        assert_eq!(place("apple"), Place::Parked);
        assert_eq!(place("quince"), Place::Parked);
        // Only section pages nest.
        assert_eq!(story.place_on("status", "z/mango.md"), Place::Beat);
        assert_eq!(story.place_on("status", "z/apple.md"), Place::Beat);
    }

    #[test]
    fn without_a_working_binding_there_is_no_story() {
        let records = records();
        assert_eq!(Story::of(&album(""), true, &records), None);
        assert_eq!(Story::of(&album(BOUND), false, &records), None);
        let held = format!("{BOUND}  section_field: chapter\n");
        assert_eq!(Story::of(&album(&held), true, &records), None);
        let mut by_title = titles(None);
        by_title.sort();
        assert_eq!(titles(None), by_title);
    }
}
