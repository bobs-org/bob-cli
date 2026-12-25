//! Three-way merge of a Markdown note by block, for vault-sync conflicts.
//!
//! Given the base, local and remote text of one note, [`plan`] returns the
//! merged note plus one [`SetAside`] per disagreement, or refuses the note
//! when it cannot tell which block a change belongs to. A block is a task or
//! list item with everything under it, a heading, a paragraph, a code fence,
//! or one frontmatter property.
//!
//! The steps are:
//!
//! 1. [`outline`] reads each version into a tree that owns every byte.
//! 2. [`align`] pairs each side's blocks with the base, across the whole
//!    note, so a task that changed lanes is a move and not a loss.
//! 3. [`weave`] merges content and position separately. [`text`] merges one
//!    block's own words and fields.
//! 4. [`render`] writes the note, and `task_status_groups` rebuilds the
//!    generated Tasks counts and lanes.
//! 5. [`proof`] reads the result back and accounts for every authored line of
//!    both sides. A plan that fails is refused, never written.
//!
//! [`census()`] lists a note's tasks so that `vault_merge_audit` can check a
//! whole merge, across notes, against both parents. [`blocks()`] lists all of
//! a note's blocks, so that `conflicts` can find what a set-aside change is
//! about long after the merge, and [`edit`] makes that change after all.
//!
//! The module is pure: no Git, no filesystem, no clock. It decides nothing
//! about files, journals or notifications.

use serde::{Deserialize, Serialize};

use super::{
    note_tasks::NoteTaskSettings,
    task_status_groups::{self, Grouping, TaskClassification},
    task_status_hooks,
};

mod align;
mod census;
mod edit;
mod find;
mod outline;
mod proof;
mod render;
mod text;
mod weave;

#[cfg(test)]
mod tests;

pub(super) use census::{census, task_texts, Census, TaskBlock};
pub(super) use edit::{
    complete, insert, is_empty_section, is_task_home, reapply, refresh_groups,
    replace, take_out, Edit,
};
pub(super) use find::{blocks, holds, is_back, neighbors, spot, Block, Spot};
use outline::{Kind, Node, Outline, ROOT};
use weave::{Weave, OTHER, PREFERRED};

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(super) enum Side {
    Local,
    Remote,
}

impl Side {
    pub(super) fn across(self) -> Self {
        match self {
            Self::Local => Self::Remote,
            Self::Remote => Self::Local,
        }
    }
}

/// How ties are settled. The two choices are separate because today's sync
/// keeps the remote version of a conflict but puts local insertions first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MergePolicy {
    /// Whose version of a competing change stays in the note.
    pub(super) prefer: Side,
    /// Whose addition goes first when both orders work.
    pub(super) insert_first: Side,
}

impl Default for MergePolicy {
    fn default() -> Self {
        Self {
            prefer: Side::Remote,
            insert_first: Side::Local,
        }
    }
}

pub(super) struct MergeInput<'a> {
    pub(super) base: &'a str,
    pub(super) local: &'a str,
    pub(super) remote: &'a str,
    pub(super) policy: MergePolicy,
    pub(super) settings: &'a NoteTaskSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MergeOutcome {
    Merged(BlockMerge),
    /// Nothing was decided. The caller keeps one whole version and saves the
    /// other.
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BlockMerge {
    pub(super) text: String,
    /// Changes that are not in `text`, in document order. Empty when both
    /// sides' work is all there.
    pub(super) set_asides: Vec<SetAside>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SetAsideKind {
    /// Both sides changed the block's own text or state.
    Edit,
    /// Both sides moved the block, to different places.
    Move,
    /// One side deleted a block the other changed. The block was kept.
    Deletion,
    /// Both sides added different content under one name or ID.
    Addition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum BlockUnit {
    Task,
    Item,
    Heading,
    Property,
    Fence,
    Text,
}

/// One change that sync did not apply, with enough to show and restore it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetAside {
    pub(super) kind: SetAsideKind,
    /// The side whose change is not in the merged note.
    pub(super) from: Side,
    pub(super) unit: BlockUnit,
    pub(super) title: String,
    pub(super) block_id: Option<String>,
    /// The block before either change, `None` for an addition.
    pub(super) base: Option<Excerpt>,
    /// What the merged note holds, `None` when it has no such block.
    pub(super) kept: Option<Excerpt>,
    /// What `from` wanted instead, `None` when it wanted the block gone.
    pub(super) proposed: Option<Excerpt>,
    /// Where the kept block is, or where a missing addition was.
    pub(super) anchor: Anchor,
    /// Where `from` had the block. Differs from `anchor` after a move.
    pub(super) proposed_anchor: Option<Anchor>,
}

/// Exact lines of a block and everything under it, joined by `\n`. A heading
/// stands for its own line only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Excerpt {
    /// One-based first line in the version it was read from.
    pub(super) line: usize,
    pub(super) text: String,
}

/// A block's surroundings, as trimmed first lines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Anchor {
    /// Headings above the block, outermost first.
    pub(super) headings: Vec<String>,
    pub(super) parent: Option<String>,
    pub(super) after: Option<String>,
    pub(super) before: Option<String>,
}

pub(super) fn plan(input: &MergeInput<'_>) -> MergeOutcome {
    let whole = |text: &str| {
        MergeOutcome::Merged(BlockMerge {
            text: text.to_string(),
            set_asides: Vec::new(),
        })
    };
    if input.local == input.remote || input.base == input.remote {
        return whole(input.local);
    }
    if input.base == input.local {
        return whole(input.remote);
    }
    match merge_blocks(input) {
        Ok(merged) => MergeOutcome::Merged(merged),
        Err(reason) => MergeOutcome::Refused(reason),
    }
}

/// [`plan`] without the shortcuts for an unchanged side.
fn merge_blocks(input: &MergeInput<'_>) -> Result<BlockMerge, String> {
    let MergeInput {
        policy, settings, ..
    } = input;
    let (preferred, other) = match policy.prefer {
        Side::Local => (input.local, input.remote),
        Side::Remote => (input.remote, input.local),
    };
    let base_source = Source::read(input.base)?;
    let sources = [Source::read(preferred)?, Source::read(other)?];
    let base = Outline::parse(&base_source.text, settings);
    let sides =
        [0, 1].map(|side| Outline::parse(&sources[side].text, settings));
    let aligned = [
        align::align(&base, &sides[PREFERRED])?,
        align::align(&base, &sides[OTHER])?,
    ];
    let weave = Weave::plan(
        &base,
        [&sides[PREFERRED], &sides[OTHER]],
        [&aligned[PREFERRED], &aligned[OTHER]],
        settings,
        policy.insert_first != policy.prefer,
    )?;
    let rendered = render::render(&weave);
    let written = Outline::parse(&rendered.text, settings);
    let nodes = proof::check_shape(&weave, &rendered, &written)?;

    let classification = task_status_hooks::task_group_classification(settings);
    let regrouped = regroup(&weave, &sources, &rendered.text, &classification)
        .map(|text| (Outline::parse(&text, settings), text));
    let (merged, merged_text, nodes) = match regrouped {
        None => (written, rendered.text, nodes),
        Some((outline, text)) => {
            let nodes = proof::check_regrouping(&written, &outline, &nodes)?;
            (outline, text, nodes)
        }
    };

    let set_asides = weave
        .held
        .iter()
        .map(|held| describe(&weave, held, &merged, &nodes, policy.prefer))
        .collect();
    proof::check_content(&weave, &merged, &nodes)?;
    Ok(BlockMerge {
        text: Source::merge_endings(&base_source, &sources, merged_text),
        set_asides,
    })
}

/// Rebuild the generated counts and lanes of the merged note.
///
/// Grouping also moves any task that sits in the wrong lane. Between a status
/// edit and the next `bob task reconcile` a note is allowed to look like that,
/// so the rebuild runs only when both sides were grouped, or when it changes
/// nothing but the counts they disagree on.
fn regroup(
    weave: &Weave<'_>,
    sources: &[Source; 2],
    text: &str,
    classification: &TaskClassification,
) -> Option<String> {
    let badges = || {
        weave
            .blocks
            .iter()
            .filter(|block| block.kept && block.kind == Kind::Badge)
    };
    badges().next()?;
    let rebuilt = regrouping_with(text, classification)?;
    let grouped = sources
        .iter()
        .all(|source| regrouping_with(&source.text, classification).is_none());
    let counts_compete = badges().any(|block| {
        let old = block.base.map(|index| &weave.base.node(index).text);
        let new = [PREFERRED, OTHER].map(|side| {
            block.sides[side].map(|index| &weave.sides[side].node(index).text)
        });
        let deleted = old.is_some() && new.contains(&None);
        new[0] != new[1] && (deleted || (new[0] != old && new[1] != old))
    });
    (grouped || (counts_compete && rebuilt.moves_nothing))
        .then_some(rebuilt.text)
}

/// A note as Bob would group it.
struct Regrouping {
    text: String,
    /// Only the counts differ.
    moves_nothing: bool,
}

/// `None` when the note is grouped already, or has nothing to group.
///
/// A merge asks neither the config nor the agents. Every container keeps its
/// layout and every task its lane, so both machines rebuild the same note, and
/// the next reconcile files what an agent's return moved.
fn regrouping(text: &str, settings: &NoteTaskSettings) -> Option<Regrouping> {
    regrouping_with(
        text,
        &task_status_hooks::task_group_classification(settings),
    )
}

fn regrouping_with(
    text: &str,
    classification: &TaskClassification,
) -> Option<Regrouping> {
    let rebuilt =
        task_status_groups::transform(text, &Grouping::keep(classification));
    rebuilt.changed.then(|| Regrouping {
        moves_nothing: rebuilt.warnings.is_empty()
            && rebuilt
                .grouped_sections
                .iter()
                .all(|section| section.moved_blocks.is_empty()),
        text: rebuilt.contents,
    })
}

fn describe(
    weave: &Weave<'_>,
    held: &weave::Held,
    merged: &Outline,
    nodes: &[Option<usize>],
    prefer: Side,
) -> SetAside {
    let block = &weave.blocks[held.block];
    let side = weave.sides[held.side];
    let excerpt = |outline: &Outline, index: usize| {
        let (line, text) = outline.excerpt(index);
        Excerpt { line, text }
    };
    let proposed = block.sides[held.side];
    let kept = nodes[held.block];
    let in_note = kept.map(|index| merged.node(index));
    let on_side = proposed.map(|index| side.node(index));
    let in_base = block.base.map(|index| weave.base.node(index));
    // The two additions behind one ID are different blocks, so that entry is
    // named after the one the note does not have.
    let versions = if held.kind == SetAsideKind::Addition {
        [on_side, in_note, in_base]
    } else {
        [in_note, on_side, in_base]
    };
    let node = versions
        .into_iter()
        .flatten()
        .next()
        .expect("a held block comes from some version");
    let block_id = versions
        .into_iter()
        .flatten()
        .find_map(|node| node.block_id.clone());
    let proposed_anchor = proposed.map(|index| anchor(side, index));
    SetAside {
        kind: held.kind,
        from: if held.side == PREFERRED {
            prefer
        } else {
            prefer.across()
        },
        unit: unit(node),
        title: title(node),
        block_id,
        base: block.base.map(|index| excerpt(weave.base, index)),
        kept: kept.map(|index| excerpt(merged, index)),
        proposed: proposed.map(|index| excerpt(side, index)),
        anchor: kept
            .map(|index| anchor(merged, index))
            .or_else(|| proposed_anchor.clone())
            .unwrap_or_default(),
        proposed_anchor,
    }
}

fn unit(node: &Node) -> BlockUnit {
    match (&node.kind, node.is_task()) {
        (_, true) => BlockUnit::Task,
        (Kind::Item, _) => BlockUnit::Item,
        (Kind::Section(_), _) => BlockUnit::Heading,
        (Kind::Property(_) | Kind::Frontmatter, _) => BlockUnit::Property,
        (Kind::Fence, _) => BlockUnit::Fence,
        _ => BlockUnit::Text,
    }
}

fn title(node: &Node) -> String {
    match &node.kind {
        Kind::Property(key) => key.clone(),
        _ => node.title.clone(),
    }
}

fn anchor(outline: &Outline, index: usize) -> Anchor {
    let node = outline.node(index);
    let siblings = &outline.node(node.parent).children;
    let at = siblings
        .iter()
        .position(|&sibling| sibling == index)
        .unwrap_or(0);
    let line = |&&sibling: &&usize| {
        let node = outline.node(sibling);
        !node.is_blank() && !node.is_generated()
    };
    let first = |&sibling: &usize| outline.first_line(sibling).to_string();
    Anchor {
        headings: outline.headings(index),
        parent: (node.parent != ROOT
            && outline.node(node.parent).kind == Kind::Item)
            .then(|| outline.first_line(node.parent).to_string()),
        after: siblings[..at].iter().rev().find(line).map(first),
        before: siblings.iter().skip(at + 1).find(line).map(first),
    }
}

/// One version with its file-wide conventions taken off, so that converting a
/// note's line endings is one change and not a change to every line.
struct Source {
    text: String,
    crlf: bool,
    final_newline: bool,
}

impl Source {
    fn read(text: &str) -> Result<Self, String> {
        if text.contains(outline::RAW) {
            return Err("the note contains a NUL character".to_string());
        }
        let newlines = text.matches('\n').count();
        let crlf = newlines > 0 && text.matches("\r\n").count() == newlines;
        Ok(Self {
            text: if crlf {
                text.replace("\r\n", "\n")
            } else {
                text.to_string()
            },
            crlf,
            final_newline: text.is_empty() || text.ends_with('\n'),
        })
    }

    fn merge_endings(base: &Self, sides: &[Self; 2], text: String) -> String {
        let pick = |of: fn(&Self) -> bool| {
            if of(&sides[PREFERRED]) == of(base) {
                of(&sides[OTHER])
            } else {
                of(&sides[PREFERRED])
            }
        };
        let mut text = text;
        if !pick(|source| source.final_newline) && text.ends_with('\n') {
            text.pop();
        }
        if pick(|source| source.crlf) {
            text = text.replace('\n', "\r\n");
        }
        text
    }
}
