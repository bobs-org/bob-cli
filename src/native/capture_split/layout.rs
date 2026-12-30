//! Where each source item lies in a draft, and what leaves with it.

use std::{collections::BTreeSet, ops::Range};

use crate::native::{
    capture_language::{split_capture_draft, split_physical_lines, RawLine},
    capture_parse::DraftReading,
};

const ON_DECLARATION: &str =
    "That line says where captures go. Move the caret to a capture.";
const ON_HEADER: &str =
    "That line heads a list. Move the caret to one of its bullets.";
const ON_TEMPLATE: &str =
    "That is the template. Move the caret to one of its rows.";
const NO_ITEMS: &str = "There is no capture in this draft yet.";
const NO_ROWS: &str = "This template has no rows to capture yet.";

/// One source item: a blank-line item, a list bullet, one operator of a
/// chain, one link of a URL list, or one template row.
pub(super) struct Place {
    pub(super) range: Range<usize>,
    /// Zero-based physical lines, both ends included.
    first_line: usize,
    last_line: usize,
    /// The `@file` line above a list bullet.
    pub(super) header: Option<Range<usize>>,
}

pub(super) struct Template {
    /// The definition and the blank lines between it and the first row.
    pub(super) lead: Range<usize>,
    lines: Range<usize>,
}

pub(super) struct Layout<'a> {
    text: &'a str,
    lines: Vec<RawLine<'a>>,
    pub(super) places: Vec<Place>,
    /// Lines that hold only `@@` declarations.
    declarations: BTreeSet<usize>,
    pub(super) template: Option<Template>,
    /// Entries of `wire_items` before the first source item.
    pub(super) wire_offset: usize,
}

impl<'a> Layout<'a> {
    pub(super) fn new(text: &'a str, whole: &DraftReading) -> Self {
        let lines = split_physical_lines(text);
        if let Some(template) = &whole.result.template {
            let places = template
                .rows
                .iter()
                .map(|row| Place {
                    range: row.range.start..row.range.end,
                    first_line: row.line - 1,
                    last_line: row.line - 1,
                    header: None,
                })
                .collect::<Vec<_>>();
            let first_row = places
                .first()
                .map_or(text.len(), |row| lines[row.first_line].start);
            return Self {
                text,
                places,
                declarations: BTreeSet::new(),
                template: Some(Template {
                    lead: template.range.start..first_row,
                    lines: template.line_start - 1..template.line_end,
                }),
                wire_offset: 1,
                lines,
            };
        }

        let draft = split_capture_draft(text);
        let places = draft
            .items
            .iter()
            .map(|item| Place {
                range: item.start..item.end,
                first_line: item.line_start - 1,
                last_line: item.line_end - 1,
                // A lone header is an item of its own.
                header: item
                    .list
                    .as_ref()
                    .filter(|list| list.header_start != item.start)
                    .map(|list| list.header_start..list.header_end),
            })
            .collect();
        Self {
            text,
            places,
            declarations: draft
                .declarations
                .iter()
                .map(|declaration| declaration.line_number - 1)
                .collect(),
            template: None,
            wire_offset: 0,
            lines,
        }
    }

    /// The item that a caret is on. A blank line belongs to the item above.
    pub(super) fn item_at(&self, caret: usize) -> Result<usize, &'static str> {
        if self.places.is_empty() {
            return Err(match self.template {
                Some(_) => NO_ROWS,
                None => NO_ITEMS,
            });
        }
        let below = self.lines.partition_point(|line| line.start <= caret);
        // After a final line ending the caret is on a line that no text holds.
        let line =
            if caret == self.text.len() && self.text.ends_with(['\n', '\r']) {
                self.lines.len()
            } else {
                below.saturating_sub(1)
            };
        if self.declarations.contains(&line) {
            return Err(ON_DECLARATION);
        }
        if let Some(template) = &self.template
            && template.lines.contains(&line)
        {
            return Err(ON_TEMPLATE);
        }
        if let Some(raw) = self.lines.get(line)
            && self.places.iter().any(|place| {
                place.header.as_ref().is_some_and(|header| {
                    raw.start <= header.start && header.end <= raw.end
                })
            })
        {
            return Err(ON_HEADER);
        }

        let on_line =
            |place: &Place| place.first_line <= line && line <= place.last_line;
        // Between two tokens of one line the left one owns the caret.
        let held = self
            .places
            .iter()
            .rposition(|place| on_line(place) && place.range.start <= caret)
            .or_else(|| self.places.iter().position(on_line));
        let above = || {
            (0..self.places.len())
                .filter(|index| self.places[*index].last_line < line)
                .max_by_key(|index| (self.places[*index].last_line, *index))
        };
        Ok(held.or_else(above).unwrap_or(0))
    }

    /// Whether the item's bytes also hold part of another item, as `x =` does
    /// when its Work Log bullets sit below both.
    pub(super) fn overlaps_another(&self, index: usize) -> bool {
        let range = &self.places[index].range;
        self.places.iter().enumerate().any(|(other, place)| {
            other != index
                && place.range.start < range.end
                && range.start < place.range.end
        })
    }

    /// The bytes that leave the draft with an item, in order. Beyond the item
    /// they are only spacing, or a list header that heads nothing now.
    pub(super) fn removal(&self, index: usize) -> Vec<Range<usize>> {
        let place = &self.places[index];
        let shares_line =
            self.places.iter().enumerate().any(|(other, near)| {
                other != index && near.first_line == place.first_line
            });
        if shares_line {
            return vec![self.token_removal(place)];
        }

        let mut gone =
            (place.first_line..=place.last_line).collect::<BTreeSet<usize>>();
        if let Some(header) = &place.header
            && !self.places.iter().enumerate().any(|(other, near)| {
                other != index && near.header.as_ref() == Some(header)
            })
        {
            let header_line = self
                .lines
                .partition_point(|line| line.start <= header.start)
                - 1;
            gone.insert(header_line);
            // Placeholders are authored text too. Leave them in place and
            // refuse if removing the header would change how they parse.
        }
        self.line_removal(&gone)
    }

    /// One token of a shared line, with the space that set it apart.
    fn token_removal(&self, place: &Place) -> Range<usize> {
        let line = &self.lines[place.first_line];
        let is_last = !self.places.iter().any(|near| {
            near.first_line == place.first_line
                && near.range.start > place.range.start
        });
        if is_last {
            let before = &self.text[line.start..place.range.start];
            return line.start + before.trim_end().len()..place.range.end;
        }
        let after = &self.text[place.range.end..line.end];
        let space = after.len() - after.trim_start().len();
        place.range.start..place.range.end + space
    }

    /// Turn removed lines into bytes. When a run of them sat between blank
    /// lines, one of those blank runs goes too.
    fn line_removal(&self, gone: &BTreeSet<usize>) -> Vec<Range<usize>> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for line in gone.iter().copied() {
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == line => *last = line,
                _ => runs.push((line, line)),
            }
        }
        let total = self.lines.len();
        runs.into_iter()
            .map(|(mut first, mut last)| {
                let open_above = first == 0 || self.is_blank(first - 1);
                let open_below = last + 1 == total || self.is_blank(last + 1);
                if open_above && open_below {
                    let next = (last + 1..total).find(|at| !self.is_blank(*at));
                    if let Some(next) = next {
                        last = next - 1;
                    } else {
                        while first > 0 && self.is_blank(first - 1) {
                            first -= 1;
                        }
                    }
                }
                if last + 1 < total {
                    self.lines[first].start..self.lines[last + 1].start
                } else if first > 0 {
                    self.lines[first - 1].end..self.lines[last].end
                } else {
                    self.lines[first].start..self.lines[last].end
                }
            })
            .collect()
    }

    fn is_blank(&self, line: usize) -> bool {
        self.lines[line].text.trim().is_empty()
    }
}
