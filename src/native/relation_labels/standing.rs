//! What bob knows about a label before it is written, and the closest
//! label it already has (`docs/task-relations.md` §16, RV11).
//!
//! Obsidian mirrors both rules in JavaScript; the `standing` and
//! `closest` groups in `tests/fixtures/relation_labels/vectors.json`
//! hold the two sides together.

use std::{cmp::Reverse, convert::Infallible};

use crate::native::{
    config::RelationsConfig,
    task_relations::{label::inverse_phrase, CHAIN_INVERSE, CHAIN_LABEL},
};

use super::{relation_label_key, Catalog, HiddenFilter, LabelRecord, Prefs};

/// The sentence for a label only bob writes. Nobody picks these, so they
/// ship with fixed text and cannot be described.
pub(crate) fn fixed_description(key: &str) -> Option<&'static str> {
    match key {
        CHAIN_LABEL => Some("The other task is its previous occurrence."),
        CHAIN_INVERSE => Some("The other task is its next occurrence."),
        _ => None,
    }
}

/// The label's sentence: fixed text for the labels bob writes itself,
/// otherwise the journal's. It needs no vault scan.
pub(crate) fn label_description<'a>(
    prefs: &'a Prefs,
    key: &str,
) -> Option<&'a str> {
    fixed_description(key).or_else(|| prefs.description(key))
}

/// How much bob knows about a label, cheapest fact first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Bob writes it, with fixed text.
    Fixed,
    /// The journal has a sentence for it.
    Described,
    /// No sentence, but it is hidden, has a configured effect, or already
    /// labels a link.
    Known,
    /// Anything else.
    New,
}

/// The one standing rule. `is_linked` runs only when the journal and the
/// configured effects cannot settle the label, so a described label never
/// needs the vault scan. Whether the label has a catalog row is
/// deliberately not a fact here: described labels have one before their
/// first link.
pub(crate) fn standing<E>(
    prefs: &Prefs,
    key: &str,
    has_effect: bool,
    is_linked: impl FnOnce() -> Result<bool, E>,
) -> Result<Standing, E> {
    Ok(if fixed_description(key).is_some() {
        Standing::Fixed
    } else if prefs.description(key).is_some() {
        Standing::Described
    } else if prefs.hidden(key) || has_effect || is_linked()? {
        Standing::Known
    } else {
        Standing::New
    })
}

/// Why [`Catalog::closest`] offered a label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClosestReason {
    /// The typed text names the same link from its other end.
    Inverse,
    /// The typed text begins the label.
    Start,
    /// The typed text is a small spelling slip away.
    Near,
}

impl ClosestReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Inverse => "inverse",
            Self::Start => "start",
            Self::Near => "near",
        }
    }

    /// Swapping only the word would point the link the wrong way.
    pub(crate) fn flips_direction(self) -> bool {
        self == Self::Inverse
    }
}

/// The shortest text that can match the start of a label.
const MIN_START_CHARS: usize = 3;

impl Catalog {
    /// [`standing`] with this catalog's link counts.
    pub(crate) fn standing(
        &self,
        key: &str,
        policy: &RelationsConfig,
    ) -> Standing {
        let has_effect = policy.label_effect(key).is_some();
        let is_linked = || Ok::<_, Infallible>(self.link_count(key) > 0);
        match standing(&self.prefs, key, has_effect, is_linked) {
            Ok(standing) => standing,
            Err(never) => match never {},
        }
    }

    /// A known, visible label that still has no sentence.
    pub(crate) fn is_undescribed(
        &self,
        key: &str,
        policy: &RelationsConfig,
    ) -> bool {
        !self.is_hidden(key) && self.standing(key, policy) == Standing::Known
    }

    /// The one listed label a new label most likely meant: its inverse,
    /// then a label it begins, then a near spelling. Hidden and fixed
    /// labels are never offered. Ties go to the most-used label, then key
    /// order.
    pub(crate) fn closest(
        &self,
        typed: &str,
    ) -> Option<(&LabelRecord, ClosestReason)> {
        let typed = relation_label_key(typed);
        if typed.is_empty() {
            return None;
        }
        // Visible, without the fixed labels, most-used first, then by key.
        let mut offered = self.rank_for_query("", HiddenFilter::Exclude);
        offered.retain(|record| record.key != typed);

        // Pairs like `implements` / `implemented by` derive only one way,
        // so check from both ends.
        let inverse_key = |label: &str| {
            inverse_phrase(label).map(|inverse| relation_label_key(&inverse))
        };
        let typed_inverse = inverse_key(&typed);
        if let Some(record) = offered.iter().find(|record| {
            typed_inverse.as_ref() == Some(&record.key)
                || inverse_key(&record.name).as_ref() == Some(&typed)
        }) {
            return Some((record, ClosestReason::Inverse));
        }

        let length = typed.chars().count();
        if length >= MIN_START_CHARS
            && let Some(record) =
                offered.iter().find(|record| record.key.starts_with(&typed))
        {
            return Some((record, ClosestReason::Start));
        }

        let limit = match length {
            0..=3 => return None,
            4..=5 => 1,
            _ => 2,
        };
        offered
            .iter()
            .filter_map(|record| {
                edits_within(&typed, &record.key, limit)
                    .map(|distance| (distance, *record))
            })
            .min_by_key(|(distance, record)| (*distance, Reverse(record.count)))
            .map(|(_, record)| (record, ClosestReason::Near))
    }
}

/// Single-character inserts, deletes, and substitutions between two keys,
/// or `None` past `limit`. Counts characters, not bytes, so an accented
/// letter is one edit here and in the JavaScript mirror.
fn edits_within(left: &str, right: &str, limit: usize) -> Option<usize> {
    let left = left.chars().collect::<Vec<_>>();
    let right = right.chars().collect::<Vec<_>>();
    if left.len().abs_diff(right.len()) > limit {
        return None;
    }
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    for (row, a) in left.iter().enumerate() {
        let mut current = vec![row + 1];
        for (column, b) in right.iter().enumerate() {
            current.push(
                (previous[column + 1] + 1)
                    .min(current[column] + 1)
                    .min(previous[column] + usize::from(a != b)),
            );
        }
        previous = current;
    }
    previous.pop().filter(|distance| *distance <= limit)
}
