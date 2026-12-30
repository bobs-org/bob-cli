//! Prove that a draft with a copy in it means the typed draft plus one task.
use super::place::{editor_lines, Insertion};
use crate::native::capture_parse::{remap::Remap, DraftReading};

/// What a rejected place would change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    /// The copy would not be a task in the draft's `@@` home.
    Home,
    /// That home is still being typed on this one-based line.
    OpenHome(usize),
    /// A one-based line of the typed draft would mean something else.
    Line(usize),
    /// The copy itself would.
    Copy,
}

/// Three readings of one insertion, compared by [`Proof::check`].
pub(super) struct Proof<'a> {
    pub(super) typed: &'a DraftReading,
    /// The copy as a draft of its own, already proven to be a plain task.
    pub(super) copy: &'a DraftReading,
    pub(super) placed: &'a DraftReading,
    pub(super) insertion: &'a Insertion,
    /// The text that `typed` reads.
    pub(super) draft: &'a str,
}

impl Proof<'_> {
    pub(super) fn check(&self) -> Result<(), Change> {
        let Insertion { at, lead, text, .. } = self.insertion;
        let start = at + lead;
        let after = |offset| {
            Some(if offset <= *at {
                offset
            } else {
                offset + text.len()
            })
        };
        // Items above the copy keep their index.
        let index = self
            .placed
            .items
            .iter()
            .flatten()
            .take_while(|item| item.parse.start < start)
            .count();
        let shifted = |item| Some(if item < index { item } else { item + 1 });
        let typed = Remap {
            offset: &after,
            item: &shifted,
        };
        let copy = Remap {
            offset: &|offset| Some(start + offset),
            item: &|_| Some(index),
        };
        self.same_items(&typed, index)?;
        self.one_new_task(&copy, index)?;
        self.same_strict(&typed, &copy, index)?;
        self.same_marks(
            &typed,
            &copy,
            |reading| &reading.result.spans,
            |_| false,
            |span| Some(span.start),
            // A recipe that ended the draft now has a line ending.
            |moves, span| moves.span(span, *at),
        )?;
        self.same_marks(
            &typed,
            &copy,
            |reading| &reading.result.diagnostics,
            // A draft that is only a `@@` line asks for the item it now has.
            |diagnostic| diagnostic.code == "missing_capture_item",
            |diagnostic| diagnostic.range.map(|(start, _)| start),
            |moves, diagnostic| moves.diagnostic(diagnostic),
        )
    }

    fn typed_line(&self, item: usize) -> Change {
        self.typed
            .items
            .get(item)
            .and_then(Option::as_ref)
            .map_or(Change::Copy, |item| Change::Line(item.parse.line_start))
    }

    fn same_items(
        &self,
        moves: &Remap<'_>,
        index: usize,
    ) -> Result<(), Change> {
        for (at, was) in self.typed.wire_items.iter().enumerate() {
            let now = self
                .placed
                .wire_items
                .get(if at < index { at } else { at + 1 })
                .and_then(|now| Remap::IDENTITY.wire(now.clone()));
            if now.is_none() || now != moves.wire(was.clone()) {
                return Err(self.typed_line(at));
            }
        }
        let was = &self.typed.result.global_destination;
        let now = &self.placed.result.global_destination;
        let same = match (was, now) {
            (None, None) => true,
            (Some(was), Some(now)) => {
                moves.global(was.clone()) == Remap::IDENTITY.global(now.clone())
            }
            _ => false,
        };
        if !same {
            return Err(was.as_ref().map_or(Change::Copy, |home| {
                Change::Line(self.line_at(home.range.start))
            }));
        }
        Ok(())
    }

    fn one_new_task(
        &self,
        moves: &Remap<'_>,
        index: usize,
    ) -> Result<(), Change> {
        let [alone] = self.copy.wire_items.as_slice() else {
            return Err(Change::Copy);
        };
        if self.placed.result.template.is_some()
            || self.placed.wire_items.len() != self.typed.wire_items.len() + 1
        {
            return Err(Change::Copy);
        }
        let home = self.placed.result.global_destination.as_ref();
        let now = self
            .placed
            .wire_items
            .get(index)
            .cloned()
            .ok_or(Change::Copy)?;
        let now = match home {
            Some(home) => now.without_home(home),
            None => now,
        };
        if Remap::IDENTITY.wire(now) == moves.wire(alone.clone()) {
            Ok(())
        } else {
            Err(match home {
                Some(home) if home.route.is_none() => {
                    let at = self.typed_offset(home.range.start);
                    Change::OpenHome(self.line_at(at.unwrap_or_default()))
                }
                Some(_) => Change::Home,
                None => Change::Copy,
            })
        }
    }

    /// Compare what `bob capture` would run, when it accepts the typed draft.
    fn same_strict(
        &self,
        typed: &Remap<'_>,
        copy: &Remap<'_>,
        index: usize,
    ) -> Result<(), Change> {
        let was = self.typed.strict.as_ref();
        let Some(now) = &self.placed.strict else {
            return if was.is_some() {
                Err(Change::Copy)
            } else {
                Ok(())
            };
        };
        let (new, mut kept): (Vec<_>, Vec<_>) =
            now.items.iter().partition(|item| item.index == index);
        let alone = self.copy.strict.as_ref().ok_or(Change::Copy)?;
        let ([new], [alone]) = (new.as_slice(), alone.items.as_slice()) else {
            return Err(Change::Copy);
        };
        let mut new = (*new).clone();
        if let Some(home) = &now.global
            && new.parsed.route.as_ref() == Some(&home.route)
        {
            new.parsed.route = None;
        }
        if Remap::IDENTITY.strict(new) != copy.strict(alone.clone()) {
            return Err(Change::Copy);
        }
        let Some(was) = was else {
            // The copy cannot make a refused draft run by itself, unless
            // there was nothing in it to run.
            return if kept.is_empty() {
                Ok(())
            } else {
                Err(self.typed_line(0))
            };
        };
        kept.reverse();
        for item in &was.items {
            let now = kept
                .pop()
                .and_then(|now| Remap::IDENTITY.strict(now.clone()));
            if now.is_none() || now != typed.strict(item.clone()) {
                return Err(self.typed_line(item.index));
            }
        }
        if kept.is_empty() {
            Ok(())
        } else {
            Err(Change::Copy)
        }
    }

    /// Every span or diagnostic must come from the typed draft or the copy,
    /// and none of theirs may be missing.
    fn same_marks<T: Clone + Eq>(
        &self,
        typed: &Remap<'_>,
        copy: &Remap<'_>,
        of: impl Fn(&DraftReading) -> &[T],
        cured: impl Fn(&T) -> bool,
        start: impl Fn(&T) -> Option<usize>,
        remap: impl Fn(&Remap<'_>, T) -> Option<T>,
    ) -> Result<(), Change> {
        let mut now = of(self.placed)
            .iter()
            .map(|mark| remap(&Remap::IDENTITY, mark.clone()))
            .collect::<Vec<_>>();
        let mut take = |moves: &Remap<'_>, mark: &T| {
            let was = remap(moves, mark.clone());
            now.iter()
                .position(|now| now.is_some() && *now == was)
                .map(|found| now.swap_remove(found))
                .is_some()
        };
        for mark in of(self.typed).iter().filter(|mark| !cured(mark)) {
            if !take(typed, mark) {
                return Err(start(mark).map_or(self.typed_line(0), |at| {
                    Change::Line(self.line_at(at))
                }));
            }
        }
        if !of(self.copy).iter().all(|mark| take(copy, mark)) {
            return Err(Change::Copy);
        }
        // Something new, perhaps about a line that was fine before.
        match now.first() {
            None => Ok(()),
            Some(mark) => Err(mark
                .as_ref()
                .and_then(&start)
                .and_then(|at| self.typed_offset(at))
                .map_or(Change::Copy, |at| Change::Line(self.line_at(at)))),
        }
    }

    /// Where an offset of the result lies in the typed draft.
    fn typed_offset(&self, at: usize) -> Option<usize> {
        let Insertion { at: cut, text, .. } = self.insertion;
        if at <= *cut {
            Some(at)
        } else {
            at.checked_sub(text.len()).filter(|at| at > cut)
        }
    }

    /// The one-based line of the typed draft that holds an offset of it.
    fn line_at(&self, at: usize) -> usize {
        editor_lines(self.draft).partition_point(|line| line.start <= at)
    }
}
