//! Prove that two drafts say together what the whole draft said.

use std::ops::Range;

use super::pieces::Pieces;
use crate::native::capture_parse::{remap::Remap, DraftReading};

pub(super) struct Part<'a> {
    pub(super) pieces: &'a Pieces,
    /// Zero-based items of the whole draft that this part holds, in order.
    pub(super) items: &'a [usize],
    pub(super) reading: &'a DraftReading,
}

/// Whether each part parses to exactly the items it holds, and nothing the
/// whole draft reported is missing from both.
pub(super) fn holds(
    whole: &DraftReading,
    parts: &[Part<'_>],
    wire_offset: usize,
) -> bool {
    parts
        .iter()
        .all(|part| same_items(whole, part, wire_offset))
        && same_marks(
            parts,
            &whole.result.spans,
            |reading| &reading.result.spans,
            |span| Some(span.start..span.end),
            |map, span, len| map.span(span, len),
        )
        && same_marks(
            parts,
            &whole.result.diagnostics,
            |reading| &reading.result.diagnostics,
            |diag| diag.range.map(|(start, end)| start..end),
            |map, diag, _| map.diagnostic(diag),
        )
}

fn same_items(
    whole: &DraftReading,
    part: &Part<'_>,
    wire_offset: usize,
) -> bool {
    let reading = part.reading;
    if reading.result.template.is_some() != whole.result.template.is_some()
        || reading.items.len() != part.items.len()
        || reading.wire_items.len() != part.items.len() + wire_offset
    {
        return false;
    }
    let offset = |at| part.pieces.offset(at);
    let item = |at| part.items.binary_search(&at).ok();
    let moves = Remap {
        offset: &offset,
        item: &item,
    };
    // A template is an entry of its own before its rows.
    let wire = (0..wire_offset)
        .chain(part.items.iter().map(|item| item + wire_offset));
    let same_wire = wire.zip(&reading.wire_items).all(|(at, now)| {
        moves.wire(whole.wire_items[at].clone())
            == Remap::IDENTITY.wire(now.clone())
    });
    let same_global = match (
        &whole.result.global_destination,
        &reading.result.global_destination,
    ) {
        (None, None) => true,
        (Some(old), Some(new)) => {
            moves.global(old.clone()) == Remap::IDENTITY.global(new.clone())
        }
        _ => false,
    };
    same_wire && same_global && same_strict(whole, part, &moves)
}

/// Compare what `bob capture` would run, when it accepts the whole draft.
/// Each expanded row and each task of a target run counts.
fn same_strict(
    whole: &DraftReading,
    part: &Part<'_>,
    moves: &Remap<'_>,
) -> bool {
    let Some(before) = &whole.strict else {
        return true;
    };
    let Some(now) = &part.reading.strict else {
        return false;
    };
    let expected = before
        .items
        .iter()
        .filter(|item| part.items.binary_search(&item.index).is_ok())
        .map(|item| moves.strict(item.clone()));
    expected.eq(now
        .items
        .iter()
        .map(|item| Remap::IDENTITY.strict(item.clone())))
}

/// Compare spans or diagnostics. A mark on kept bytes must be in that part.
/// A mark without bytes of its own, at an edge or about the whole draft,
/// must survive in at least one part.
fn same_marks<'a, T: Clone + Eq + 'a>(
    parts: &[Part<'a>],
    whole: &'a [T],
    of: impl Fn(&'a DraftReading) -> &'a [T],
    range: impl Fn(&T) -> Option<Range<usize>>,
    remap: impl Fn(&Remap<'_>, T, usize) -> Option<T>,
) -> bool {
    let mut unplaced = vec![false; whole.len()];
    let mut placed = vec![false; whole.len()];
    for part in parts {
        let offset = |at| part.pieces.offset(at);
        let moves = Remap {
            offset: &offset,
            item: &|at| Some(at),
        };
        let len = part.pieces.text.len();
        let Some(mut now) = of(part.reading)
            .iter()
            .map(|mark| remap(&Remap::IDENTITY, mark.clone(), len))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let mut loose = Vec::new();
        for (index, mark) in whole.iter().enumerate() {
            let required = match range(mark) {
                None => false,
                Some(range) if range.is_empty() => {
                    if offset(range.start).is_none() {
                        continue;
                    }
                    !part.pieces.is_edge(range.start)
                }
                Some(range) => {
                    if !part.pieces.holds_some_of(&range) {
                        continue;
                    }
                    true
                }
            };
            let Some(was) = remap(&moves, mark.clone(), len) else {
                return false;
            };
            if !required {
                loose.push((index, was));
            } else if let Some(found) = now.iter().position(|now| *now == was) {
                now.swap_remove(found);
            } else {
                return false;
            }
        }
        for (index, was) in loose {
            if let Some(found) = now.iter().position(|now| *now == was) {
                now.swap_remove(found);
                placed[index] = true;
            } else {
                unplaced[index] = true;
            }
        }
        if !now.is_empty() {
            return false;
        }
    }
    unplaced
        .iter()
        .zip(placed)
        .all(|(unplaced, placed)| placed || !unplaced)
}
