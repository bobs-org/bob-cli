//! `bob capture-split`: take one item off a bulk draft, read-only.
//!
//! The item and the rest come back as two standalone drafts, cut from the
//! typed bytes. Both are parsed again and must mean what they meant together,
//! or the command refuses. It never edits a word to make a split work.

mod cli;
mod layout;
mod pieces;
mod proof;
mod reach;

#[cfg(test)]
mod tests;

use std::{ops::Range, path::Path};

pub(crate) use cli::{build_cli, run};

use self::{layout::Layout, pieces::Pieces, reach::Reach};
use super::{
    capture_language::{draft_refs::short_title, preferred_eol},
    capture_parse::{DraftReading, ParseConfig},
};

/// What a one-based item is called in every reply, with its typed bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Chosen {
    index: usize,
    range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Split {
    count: usize,
    chosen: Chosen,
    /// Bytes of shared lines that lead `text`, before the item's own bytes.
    context: usize,
    text: String,
    cursor: usize,
    /// `None` when the draft holds one item, which passes through untouched.
    rest: Option<Rest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rest {
    text: String,
    cursor: usize,
    count: usize,
    #[cfg(test)]
    pieces: Pieces,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Code {
    /// The caret is not on an item.
    NoItem,
    /// Another item names this one, or this one names it.
    Linked,
    /// Sending the item first would swap two changes.
    Order,
    /// One of the two drafts would mean something else.
    NotExact,
}

impl Code {
    fn as_str(self) -> &'static str {
        match self {
            Self::NoItem => "split_no_item",
            Self::Linked => "split_linked",
            Self::Order => "split_order",
            Self::NotExact => "split_not_exact",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    count: usize,
    chosen: Option<Chosen>,
    code: Code,
    message: String,
}

/// Split the item at `caret`, a UTF-8 boundary of the nonempty `text`.
fn split(
    text: &str,
    caret: usize,
    config: &ParseConfig,
    bob_dir: &Path,
) -> Result<Split, Refusal> {
    let whole = DraftReading::new(text, config, bob_dir);
    let layout = Layout::new(text, &whole);
    let count = layout.places.len();
    if count == 1 {
        return Ok(Split {
            count,
            chosen: Chosen {
                index: 1,
                range: layout.places[0].range.clone(),
            },
            context: 0,
            text: text.to_string(),
            cursor: caret,
            rest: None,
        });
    }

    let index = layout.item_at(caret).map_err(|message| Refusal {
        count,
        chosen: None,
        code: Code::NoItem,
        message: message.to_string(),
    })?;
    let range = layout.places[index].range.clone();
    let chosen = Chosen {
        index: index + 1,
        range: range.clone(),
    };
    let refuse = |code, message| Refusal {
        count,
        chosen: Some(chosen.clone()),
        code,
        message,
    };

    if whole.items.len() != count
        || whole.wire_items.len() != count + layout.wire_offset
    {
        return Err(refuse(
            Code::NotExact,
            "These captures have no clear boundaries. Capture the whole draft."
                .to_string(),
        ));
    }
    if layout.overlaps_another(index) {
        return Err(refuse(
            Code::NotExact,
            "This capture wraps around another one. Capture the whole draft."
                .to_string(),
        ));
    }
    let reaches = whole
        .items
        .iter()
        .zip(&whole.wire_items[layout.wire_offset..])
        .map(|(item, wire)| Reach::new(item.as_ref(), wire))
        .collect::<Vec<_>>();
    let titles = whole
        .items
        .iter()
        .zip(&layout.places)
        .map(|(item, place)| {
            item.as_ref()
                .map(|item| short_title(&item.parse.body))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| short_title(&text[place.range.clone()]))
        })
        .collect::<Vec<_>>();
    if let Some(message) = reach::link(&reaches, &titles, index) {
        return Err(refuse(Code::Linked, message));
    }
    if let Some(message) = reach::order(&reaches, &titles, index) {
        return Err(refuse(Code::Order, message));
    }

    let global = whole
        .result
        .global_destination
        .as_ref()
        .map(|global| global.range.start..global.range.end);
    let (taken, context) = take_item(text, &layout, index, global.clone());
    let left = leave_rest(text, &layout, index, global);
    let not_exact = || {
        refuse(
            Code::NotExact,
            "Splitting here would change what a capture means. Capture the whole draft."
                .to_string(),
        )
    };
    let survivors = (0..count).filter(|at| *at != index).collect::<Vec<_>>();
    let taken_reading = DraftReading::new(&taken.text, config, bob_dir);
    let left_reading = DraftReading::new(&left.text, config, bob_dir);
    if !proof::holds(
        &whole,
        &[
            proof::Part {
                pieces: &taken,
                items: &[index],
                reading: &taken_reading,
            },
            proof::Part {
                pieces: &left,
                items: &survivors,
                reading: &left_reading,
            },
        ],
        layout.wire_offset,
    ) {
        return Err(not_exact());
    }

    // The survivor that took this item's place, or the one above it.
    let next = layout.places.get(index + 1).unwrap_or_else(|| {
        // More than one item, and this is the last.
        &layout.places[index - 1]
    });
    let rest_cursor = left.offset(next.range.end).ok_or_else(not_exact)?;
    Ok(Split {
        count,
        context,
        cursor: context + caret.clamp(range.start, range.end) - range.start,
        text: taken.text,
        chosen,
        rest: Some(Rest {
            cursor: rest_cursor,
            count: count - 1,
            text: left.text.clone(),
            #[cfg(test)]
            pieces: left,
        }),
    })
}

/// The item's own bytes behind the shared lines it needs, and how many bytes
/// those lines take.
fn take_item(
    text: &str,
    layout: &Layout<'_>,
    index: usize,
    global: Option<Range<usize>>,
) -> (Pieces, usize) {
    let eol = preferred_eol(text);
    let place = &layout.places[index];
    let mut taken = Pieces::default();
    if let Some(template) = &layout.template {
        taken.keep(text, template.lead.clone());
    } else {
        if let Some(global) = global
            && !(place.range.start <= global.start
                && global.end <= place.range.end)
        {
            taken.keep(text, global);
            taken.add(eol);
        }
        if let Some(header) = &place.header {
            taken.keep(text, header.clone());
            taken.add(eol);
        }
    }
    let context = taken.text.len();
    taken.keep(text, place.range.clone());
    (taken, context)
}

/// Every byte the item does not take with it, behind the `@@route` line if
/// that left too.
fn leave_rest(
    text: &str,
    layout: &Layout<'_>,
    index: usize,
    global: Option<Range<usize>>,
) -> Pieces {
    let removed = layout.removal(index);
    let mut left = Pieces::default();
    if let Some(global) = global
        && removed
            .iter()
            .any(|gone| gone.start <= global.start && global.end <= gone.end)
    {
        left.keep(text, global);
        left.add(preferred_eol(text));
    }
    let mut at = 0;
    for gone in removed {
        left.keep(text, at..gone.start);
        at = gone.end;
    }
    left.keep(text, at..text.len());
    left
}
