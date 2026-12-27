//! The one "is this block ID taken?" check for writers that name rows or
//! carry them between places: capture, move, archive, split, and demote.
//!
//! An ID is in use when any live row of the note ends in it, ignoring case,
//! because Obsidian opens `[[note#^QA]]` and `[[note#^qa]]` as one link.
//! Frontmatter, code fences, and multiline comments are not live. A quoted
//! row is, since a link opens it too.

use std::{collections::BTreeMap, ops::RangeInclusive};

use super::task_move::transplant::live_block_id_rows;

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
        self.rows_by_id.contains_key(&fold(id))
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
        self.rows_by_id.keys().map(String::as_str)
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
    fn a_claimed_id_is_taken_without_being_a_duplicate() {
        let mut in_use = BlockIdsInUse::in_note("- a ^docs\n");
        in_use.claim("DOCS");
        in_use.claim("New");
        assert!(in_use.contains("new"));
        assert_eq!(in_use.duplicate_in(&(0..=0)), None);
    }
}
