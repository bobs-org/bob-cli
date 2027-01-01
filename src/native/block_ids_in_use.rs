//! The one "is this block ID taken?" check for writers that name rows or
//! carry them between places: capture, move, archive, split, and demote.
//!
//! An ID is in use when any live row of the note ends in it, ignoring case,
//! because Obsidian opens `[[note#^QA]]` and `[[note#^qa]]` as one link.
//! Frontmatter, code fences, and multiline comments are not live. A quoted
//! row is, since a link opens it too.
//!
//! The two notes of an idea-note pair share one set of IDs, because a task
//! keeps its ID when it moves between them (`docs/idea-notes.md`).

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

use super::{idea_notes::Partner, task_move::transplant::live_block_id_rows};

/// One live row that ends in a block ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockIdRow {
    /// The ID as the row spells it.
    pub(crate) id: String,
    /// Zero-based line.
    pub(crate) line: usize,
}

/// Every block ID a note uses, folded to lower case, with its rows. An ID
/// that is claimed before its row is written has no row yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BlockIdsInUse {
    rows_by_id: BTreeMap<String, Vec<BlockIdRow>>,
    partner: Option<PartnerIds>,
}

/// The IDs, in lower case, of the other note of an idea-note pair.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PartnerIds {
    note: PathBuf,
    ids: BTreeSet<String>,
}

fn fold(id: &str) -> String {
    id.to_ascii_lowercase()
}

impl BlockIdsInUse {
    pub(crate) fn in_note(contents: &str) -> Self {
        let mut in_use = Self::default();
        for (line, id) in live_block_id_rows(contents) {
            in_use.add_row(&id, line);
        }
        in_use
    }

    /// Also take every ID of the other note of this note's pair. They have no
    /// rows here.
    pub(crate) fn with_partner(self, partner: Option<Partner<'_>>) -> Self {
        match partner {
            Some(partner) => {
                let ids = Self::in_note(&partner.contents);
                self.with_partner_ids(partner.path, ids.folded_ids())
            }
            None => self,
        }
    }

    /// [`Self::with_partner`] for a caller that has only the other note's IDs.
    pub(crate) fn with_partner_ids<S: AsRef<str>>(
        mut self,
        note: PathBuf,
        ids: impl IntoIterator<Item = S>,
    ) -> Self {
        let ids = ids.into_iter().map(|id| fold(id.as_ref())).collect();
        self.partner = Some(PartnerIds { note, ids });
        self
    }

    /// The other note of the pair, when that is the note that uses `id`.
    pub(crate) fn partner_with(&self, id: &str) -> Option<&Path> {
        let partner = self.partner.as_ref()?;
        let is_only_there =
            self.rows(id).is_empty() && partner.ids.contains(&fold(id));
        is_only_there.then_some(partner.note.as_path())
    }

    /// The other note of the pair.
    pub(crate) fn partner_note(&self) -> Option<&Path> {
        Some(self.partner.as_ref()?.note.as_path())
    }

    /// The other note of the pair, when both notes have a row with `id`.
    pub(crate) fn shared_with_partner(&self, id: &str) -> Option<&Path> {
        let partner = self.partner.as_ref()?;
        let is_shared =
            !self.rows(id).is_empty() && partner.ids.contains(&fold(id));
        is_shared.then_some(partner.note.as_path())
    }

    /// The first row whose ID is new since `before` and taken by the other
    /// note of the pair, with that note.
    pub(crate) fn newly_shared_since(
        &self,
        before: &Self,
    ) -> Option<(&BlockIdRow, &Path)> {
        let partner = self.partner.as_ref()?;
        partner
            .ids
            .iter()
            .filter(|id| before.rows(id).is_empty())
            .filter_map(|id| self.first_row(id))
            .min_by_key(|row| row.line)
            .map(|row| (row, partner.note.as_path()))
    }

    /// Record that the row at `line` ends in `id`.
    pub(crate) fn add_row(&mut self, id: &str, line: usize) {
        let rows = self.rows_by_id.entry(fold(id)).or_default();
        if rows.iter().all(|row| row.line != line) {
            rows.push(BlockIdRow {
                id: id.to_string(),
                line,
            });
        }
    }

    /// Take `id` for a row that is not written yet.
    pub(crate) fn claim(&mut self, id: &str) {
        self.rows_by_id.entry(fold(id)).or_default();
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        let id = fold(id);
        self.rows_by_id.contains_key(&id)
            || self
                .partner
                .as_ref()
                .is_some_and(|partner| partner.ids.contains(&id))
    }

    /// Every row that ends in `id`, in the order they were added.
    pub(crate) fn rows(&self, id: &str) -> &[BlockIdRow] {
        self.rows_by_id.get(&fold(id)).map_or(&[], Vec::as_slice)
    }

    /// The first row that ends in `id`, when one is written.
    pub(crate) fn first_row(&self, id: &str) -> Option<&BlockIdRow> {
        self.rows(id).iter().min_by_key(|row| row.line)
    }

    /// Every ID in use, in lower case, which is how Bob mints new ones.
    pub(crate) fn folded_ids(&self) -> impl Iterator<Item = &str> {
        let partner = self.partner.iter().flat_map(|partner| &partner.ids);
        self.rows_by_id.keys().chain(partner).map(String::as_str)
    }

    /// The IDs of the rows in `ranges`, as spelled.
    pub(crate) fn ids_in<'a>(
        &'a self,
        ranges: &'a [RangeInclusive<usize>],
    ) -> impl Iterator<Item = &'a str> {
        self.rows_by_id
            .values()
            .flatten()
            .filter(|row| ranges.iter().any(|range| range.contains(&row.line)))
            .map(|row| row.id.as_str())
    }

    /// The first row whose ID an edit gave to one more row than `before` did,
    /// leaving two or more rows with it.
    pub(crate) fn repeated_since(&self, before: &Self) -> Option<&BlockIdRow> {
        self.rows_by_id
            .iter()
            .filter(|(id, rows)| {
                rows.len() > before.rows(id.as_str()).len().max(1)
            })
            .filter_map(|(id, _)| self.first_row(id))
            .min_by_key(|row| row.line)
    }

    /// The first row in `lines` whose ID another row of the note also ends
    /// in, together with that other row.
    pub(crate) fn duplicate_in(
        &self,
        lines: &RangeInclusive<usize>,
    ) -> Option<(&BlockIdRow, &BlockIdRow)> {
        self.rows_by_id
            .values()
            .filter_map(|rows| {
                let row = rows.iter().find(|row| lines.contains(&row.line))?;
                let other = rows.iter().find(|other| *other != row)?;
                Some((row, other))
            })
            .min_by_key(|(row, _)| row.line)
    }
}

/// Why rows that share an ID stop a write: a link to it could mean either.
pub(crate) fn duplicate_message(one: &BlockIdRow, two: &BlockIdRow) -> String {
    let (first, second) = if one.line < two.line {
        (one, two)
    } else {
        (two, one)
    };
    let ids = if first.id == second.id {
        format!("both end in ^{}", first.id)
    } else {
        format!(
            "end in ^{} and ^{}, the same ID to Obsidian",
            first.id, second.id
        )
    };
    format!(
        "Lines {} and {} {ids} — rename one first",
        first.line + 1,
        second.line + 1
    )
}

/// IDs that have no rows to point at, such as those of a note being built.
impl<S: AsRef<str>> FromIterator<S> for BlockIdsInUse {
    fn from_iter<I: IntoIterator<Item = S>>(ids: I) -> Self {
        let mut in_use = Self::default();
        in_use.extend(ids);
        in_use
    }
}

impl<S: AsRef<str>> Extend<S> for BlockIdsInUse {
    fn extend<I: IntoIterator<Item = S>>(&mut self, ids: I) {
        for id in ids {
            self.claim(id.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, line: usize) -> BlockIdRow {
        BlockIdRow {
            id: id.to_string(),
            line,
        }
    }

    #[test]
    fn only_live_rows_put_an_id_in_use() {
        let in_use = BlockIdsInUse::in_note(concat!(
            "---\n",
            "summary: about ^yaml\n",
            "---\n",
            "- [ ] #task Test it ^QA\n",
            "  - a note ^note\n",
            "    ```text\n",
            "    - an example ^fenced\n",
            "    ```\n",
            "> a quote ^quoted\n",
            "%%\n",
            "- hidden ^comment\n",
            "%%\n",
            "- mid ^middle line\n",
        ));
        assert_eq!(
            in_use.folded_ids().collect::<Vec<_>>(),
            ["note", "qa", "quoted"]
        );
        assert!(in_use.contains("qa") && in_use.contains("Qa"));
        assert!(!in_use.contains("fenced"));
    }

    #[test]
    fn only_an_edit_that_repeats_an_id_counts_as_repeated() {
        let before = BlockIdsInUse::in_note("- a ^old\n- b ^OLD\n- c ^one\n");
        let after = |text| BlockIdsInUse::in_note(text);
        // An old duplicate, a moved row, and a new ID are all fine.
        let kept = after("- c ^one\n- a ^old\n- b ^OLD\n- d ^new\n");
        assert_eq!(kept.repeated_since(&before), None);
        let again = after("- a ^old\n- b ^OLD\n- c ^one\n- d ^One\n");
        assert_eq!(again.repeated_since(&before), Some(&row("one", 2)));
        let twice = after("- a ^x\n- b ^X\n");
        assert_eq!(
            twice.repeated_since(&BlockIdsInUse::default()),
            Some(&row("x", 0))
        );
    }

    #[test]
    fn a_duplicate_names_the_row_in_range_first_and_ignores_case() {
        let in_use = BlockIdsInUse::in_note(
            "- a ^Docs\n- b ^same\n- c ^docs\n- d ^same\n- e ^alone\n",
        );
        assert_eq!(
            in_use.duplicate_in(&(2..=4)),
            Some((&row("docs", 2), &row("Docs", 0)))
        );
        assert_eq!(
            in_use.duplicate_in(&(1..=3)),
            Some((&row("same", 1), &row("same", 3)))
        );
        assert_eq!(in_use.duplicate_in(&(4..=4)), None);
    }

    #[test]
    fn the_partner_note_takes_ids_without_making_duplicates() {
        let in_use = BlockIdsInUse::in_note("- a ^docs\n- b ^both\n")
            .with_partner(Some(Partner {
                path: PathBuf::from("sase_ideas.md"),
                contents: "- c ^Parked\n- d ^both\n".into(),
                is_owner: false,
            }));
        assert!(in_use.contains("PARKED") && in_use.contains("docs"));
        assert!(in_use.folded_ids().any(|id| id == "parked"));
        let partner = Path::new("sase_ideas.md");
        assert_eq!(in_use.partner_with("parked"), Some(partner));
        // This note uses it too, so this note is the one to name.
        assert_eq!(in_use.partner_with("both"), None);
        assert_eq!(in_use.shared_with_partner("Both"), Some(partner));
        assert_eq!(in_use.shared_with_partner("docs"), None);
        assert_eq!(in_use.shared_with_partner("parked"), None);
        assert_eq!(in_use.duplicate_in(&(0..=1)), None);
        let before = BlockIdsInUse::default();
        assert_eq!(in_use.repeated_since(&before), None);
        assert_eq!(
            in_use.newly_shared_since(&before),
            Some((&row("both", 1), partner))
        );
        assert_eq!(in_use.newly_shared_since(&in_use), None);
    }

    #[test]
    fn a_claimed_id_is_taken_without_being_a_duplicate() {
        let mut in_use = BlockIdsInUse::in_note("- a ^docs\n");
        in_use.claim("DOCS");
        in_use.claim("New");
        assert!(in_use.contains("new"));
        assert_eq!(in_use.duplicate_in(&(0..=0)), None);
    }
}
