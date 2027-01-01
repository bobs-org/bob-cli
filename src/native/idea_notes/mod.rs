//! Idea notes: the second note of an area or project, which holds its parked
//! tasks.
//!
//! The contract lives in `docs/idea-notes.md`. This module answers three
//! questions, and `bob-plugins` answers them the same way from the shared
//! vectors in `tests/fixtures/idea_notes/vectors.json`:
//!
//! - [`owner_of`]: whose tasks does this idea note hold?
//! - [`idea_note_of`]: which idea note does this owner name?
//! - [`pairs`]: which pairs does the vault have, and is each one sound?
//!
//! [`locate`] builds on the second to find a task in either note, and
//! [`parked`] on the first to list parked tasks under their owner. The rest
//! moves tasks: [`place`] says where each one belongs, [`groups`] orders an
//! idea note, [`plan`] works out a whole run without writing, and [`run`]
//! writes it. [`sync`], [`list`], [`check`] and [`switch`], which turns a pair
//! on and off, are the commands of `bob ideas` ([`cli`]). [`setting`] reports
//! a pair to the `=` settings editor.
//!
//! Two rules keep a half-broken pair harmless. Reading follows the idea
//! note's own `type` and `parent:`, so its tasks stay the owner's even when
//! the owner's key is gone. Moving a task needs a sound pair, where both
//! links agree.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{
    done_archive::is_archive_path,
    projects::{
        frontmatter_is_area, frontmatter_is_idea_note, frontmatter_is_project,
        frontmatter_scalar, frontmatter_value, parse_frontmatter,
        wikilink_path_target, FrontmatterScalar,
    },
    vault_links::{LinkResolution, NoteIndex, VaultLinkResolver},
};

mod check;
mod cli;
mod groups;
mod list;
mod locate;
mod look;
mod machine;
mod parked;
mod partner;
mod place;
mod plan;
mod run;
mod setting;
mod switch;
mod sync;

#[cfg(test)]
mod mover_tests;
#[cfg(test)]
mod tests;

pub(crate) use cli::{
    build_cli_check, build_cli_disable, build_cli_enable, build_cli_list,
    build_cli_sync, run_check, run_disable, run_enable, run_list, run_sync,
};

pub(crate) use machine::{may_move, nothing_to_sync, NOT_THE_MOVING_MACHINE};
pub(crate) use setting::{setting_of, IdeaNoteSetting};

pub(crate) use locate::{
    contents_with_task, idea_note_on_disk, note_with_task, note_with_task_in,
    note_with_task_on_disk, read_note_with_task, ref_is_parked, route_of,
    InBothNotes, NoCaptures, HOLDS_NO_CAPTURES_CODE,
};
pub(crate) use parked::{listed_section, Parking};
pub(crate) use partner::{
    home_on_disk, partner_from_facts, partner_in_notes, partner_on_disk,
    partner_on_disk_with, Partner,
};

/// The owner's frontmatter key, which links to its idea note.
pub(crate) const PROPERTY: &str = "idea_note";

/// A project's own task. It never moves, so only the owner can hold it.
const PROJECT_TASK: &str = "prj";

/// What a note is to a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Side {
    /// An area or a project, open or closed.
    Owner,
    IdeaNote,
    Neither,
}

/// What an owner's `idea_note:` key says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Key {
    /// Missing, blank, or null.
    Unset,
    /// Something other than one wikilink.
    NotALink,
    Link(String),
}

/// The frontmatter a pair is judged by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PairFacts {
    side: Side,
    parent: Option<String>,
    key: Key,
}

impl PairFacts {
    pub(crate) fn is_idea_note(&self) -> bool {
        self.side == Side::IdeaNote
    }

    pub(crate) fn parse(contents: &str) -> Self {
        let Some(frontmatter) = parse_frontmatter(contents) else {
            return Self {
                side: Side::Neither,
                parent: None,
                key: Key::Unset,
            };
        };
        let side = if frontmatter_is_idea_note(&frontmatter) {
            Side::IdeaNote
        } else if frontmatter_is_area(&frontmatter)
            || frontmatter_is_project(&frontmatter)
        {
            Side::Owner
        } else {
            Side::Neither
        };
        // The home walk reads `parent:` this way too, so a task's home and
        // its owner never disagree.
        let parent = frontmatter_value(&frontmatter, "parent")
            .and_then(wikilink_path_target);
        let raw = frontmatter_value(&frontmatter, PROPERTY).unwrap_or_default();
        let key = match frontmatter_scalar(&frontmatter, PROPERTY) {
            FrontmatterScalar::Absent | FrontmatterScalar::Blank => Key::Unset,
            _ if matches!(raw, "~" | "null" | "Null" | "NULL") => Key::Unset,
            _ => wikilink_path_target(raw).map_or(Key::NotALink, Key::Link),
        };
        Self { side, parent, key }
    }

    /// Whether the note can be half of a pair.
    pub(crate) fn can_pair(&self) -> bool {
        self.side != Side::Neither
    }
}

/// Why a command that files a task by hand refuses an idea note. Follows the
/// note's name and a colon.
pub(crate) fn refusal_detail(owner: Option<&Path>) -> String {
    let reason = "it is an idea note, and only Bob moves tasks into it";
    match owner {
        Some(owner) => {
            format!("{reason}; use its owner @{}", route_of(owner))
        }
        None => format!("{reason}; choose an area or project"),
    }
}

/// Where the lookups read notes from. Paths are vault-relative.
pub(crate) trait PairSource {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution;
    fn facts(&self, path: &Path) -> Option<PairFacts>;
}

/// Notes read from disk, one at a time.
pub(crate) struct DiskPairs<'a> {
    root: &'a Path,
    links: &'a VaultLinkResolver,
}

impl<'a> DiskPairs<'a> {
    pub(crate) fn new(root: &'a Path, links: &'a VaultLinkResolver) -> Self {
        Self { root, links }
    }
}

impl PairSource for DiskPairs<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.links.resolve(current, target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        let contents = fs::read_to_string(self.root.join(path)).ok()?;
        Some(PairFacts::parse(&contents))
    }
}

/// Notes a caller already holds in memory.
struct HeldPairs<'a> {
    notes: BTreeMap<&'a Path, &'a str>,
    index: &'a NoteIndex,
}

impl PairSource for HeldPairs<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.index.resolve_detailed(Some(current), target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        self.notes.get(path).map(|text| PairFacts::parse(text))
    }
}

/// The owner of every live idea note among `notes` whose owner is there too.
/// Without an `index`, links resolve among `notes` alone.
pub(crate) fn owners_among<'a>(
    notes: impl IntoIterator<Item = (&'a Path, &'a str)>,
    index: Option<&NoteIndex>,
) -> BTreeMap<PathBuf, PathBuf> {
    let notes: BTreeMap<&Path, &str> = notes.into_iter().collect();
    // Most vaults and most batches have no idea note, and then nothing is
    // parsed and no index is built.
    let idea_notes: Vec<&Path> = notes
        .iter()
        .filter(|(note, text)| {
            mentions_idea_notes(text.as_bytes())
                && !is_archive_path(note)
                && PairFacts::parse(text).side == Side::IdeaNote
        })
        .map(|(note, _)| *note)
        .collect();
    if idea_notes.is_empty() {
        return BTreeMap::new();
    }
    let among;
    let index = match index {
        Some(index) => index,
        None => {
            among = NoteIndex::from_paths(
                notes.keys().map(|note| note.to_path_buf()),
            );
            &among
        }
    };
    let source = HeldPairs { notes, index };
    idea_notes
        .into_iter()
        .filter_map(|note| Some((note.to_path_buf(), owner_of(&source, note)?)))
        .collect()
}

/// Whether a note's bytes can belong to a pair at all: both the type and the
/// owner's key are spelled this way.
pub(crate) fn mentions_idea_notes(bytes: &[u8]) -> bool {
    memchr::memmem::find(bytes, PROPERTY.as_bytes()).is_some()
}

/// The area or project whose tasks `note` holds. `None` when `note` is not an
/// idea note, or when its `parent:` is not an area or project. The owner's own
/// key plays no part.
pub(crate) fn owner_of(
    source: &impl PairSource,
    note: &Path,
) -> Option<PathBuf> {
    owner_from(source, note, &source.facts(note)?)
}

/// [`owner_of`] for a caller that already holds the note's text.
pub(crate) fn owner_of_text(
    source: &impl PairSource,
    note: &Path,
    contents: &str,
) -> Option<PathBuf> {
    owner_from(source, note, &PairFacts::parse(contents))
}

/// The note an idea note's `parent:` reaches, from the idea note's text alone.
/// Unlike [`owner_of`], it does not read that note to check that it is an area
/// or a project.
pub(crate) fn claimed_owner(
    note: &Path,
    contents: &str,
    index: &NoteIndex,
) -> Option<PathBuf> {
    if !mentions_idea_notes(contents.as_bytes()) {
        return None;
    }
    let facts = PairFacts::parse(contents);
    let target = facts.parent.filter(|_| facts.side == Side::IdeaNote)?;
    index.resolve(Some(note), &target)
}

fn owner_from(
    source: &impl PairSource,
    note: &Path,
    facts: &PairFacts,
) -> Option<PathBuf> {
    parent_owner(source, note, facts).ok()
}

/// The idea note `owner` names, when that note says it belongs to `owner`.
/// Follows one link and never scans the vault.
pub(crate) fn idea_note_of(
    source: &impl PairSource,
    owner: &Path,
) -> Option<PathBuf> {
    let facts = source.facts(owner)?;
    let (Side::Owner, Key::Link(target)) = (facts.side, facts.key) else {
        return None;
    };
    let LinkResolution::Found(note) = source.resolve(owner, &target) else {
        return None;
    };
    (owner_of(source, &note)? == owner).then_some(note)
}

/// Why a pair is not sound. No task moves in or out of an unsound pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairProblem {
    /// The key is not one wikilink.
    LinkInvalid,
    /// The key names no note.
    NoteMissing,
    /// The key matches more than one note.
    NoteAmbiguous,
    /// The key names a note of another type.
    WrongType,
    /// More than one area or project names the idea note.
    TwoOwners,
    /// Only one of the two links is there.
    OneWay,
    /// The idea note's `parent:` is missing or names no note.
    OwnerMissing,
    /// The idea note's `parent:` matches more than one note.
    OwnerAmbiguous,
    /// The note with the key, or the idea note's parent, is neither an area
    /// nor a project.
    OwnerKind,
}

impl PairProblem {
    /// The stable reason code both repositories use.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::LinkInvalid => "link_invalid",
            Self::NoteMissing => "note_missing",
            Self::NoteAmbiguous => "note_ambiguous",
            Self::WrongType => "wrong_type",
            Self::TwoOwners => "two_owners",
            Self::OneWay => "one_way",
            Self::OwnerMissing => "owner_missing",
            Self::OwnerAmbiguous => "owner_ambiguous",
            Self::OwnerKind => "owner_kind",
        }
    }
}

/// One `idea_note:` key, or one idea note that no owner names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pair {
    /// The note with the key, else the idea note's parent.
    pub(crate) owner: Option<PathBuf>,
    /// The note the key names, whatever its type.
    pub(crate) idea_note: Option<PathBuf>,
    /// `None` when the pair is sound.
    pub(crate) problem: Option<PairProblem>,
}

/// Every pair among `notes`, sorted by owner and then idea note. Each key
/// gives one row, and so does each idea note that no owner names.
///
/// `notes` must hold every live note: two owners can only be seen from both.
pub(crate) fn pairs<'a>(
    source: &impl PairSource,
    notes: impl IntoIterator<Item = &'a Path>,
) -> Vec<Pair> {
    let facts: BTreeMap<&Path, PairFacts> = notes
        .into_iter()
        .filter_map(|note| Some((note, source.facts(note)?)))
        .collect();
    let mut rows = Vec::new();
    let mut named: BTreeMap<PathBuf, BTreeSet<&Path>> = BTreeMap::new();
    for (note, found) in &facts {
        let target = match &found.key {
            Key::Unset => continue,
            _ if found.side != Side::Owner => Err(PairProblem::OwnerKind),
            Key::NotALink => Err(PairProblem::LinkInvalid),
            Key::Link(target) => match source.resolve(note, target) {
                LinkResolution::Found(path) => Ok(path),
                LinkResolution::Missing => Err(PairProblem::NoteMissing),
                LinkResolution::Ambiguous => Err(PairProblem::NoteAmbiguous),
            },
        };
        match target {
            Ok(path) => {
                named.entry(path).or_default().insert(note);
            }
            Err(problem) => rows.push(Pair {
                owner: Some(note.to_path_buf()),
                idea_note: None,
                problem: Some(problem),
            }),
        }
    }

    for (idea_note, owners) in &named {
        let found = source.facts(idea_note);
        for owner in owners {
            let problem = match &found {
                None => Some(PairProblem::NoteMissing),
                Some(found) if found.side != Side::IdeaNote => {
                    Some(PairProblem::WrongType)
                }
                Some(_) if owners.len() > 1 => Some(PairProblem::TwoOwners),
                Some(found) => (owner_from(source, idea_note, found)
                    .as_deref()
                    != Some(*owner))
                .then_some(PairProblem::OneWay),
            };
            rows.push(Pair {
                owner: Some(owner.to_path_buf()),
                idea_note: Some(idea_note.clone()),
                problem,
            });
        }
    }

    for (note, found) in &facts {
        if found.side != Side::IdeaNote || named.contains_key(*note) {
            continue;
        }
        let (owner, problem) = match parent_owner(source, note, found) {
            Ok(owner) => (Some(owner), PairProblem::OneWay),
            Err(problem) => (None, problem),
        };
        rows.push(Pair {
            owner,
            idea_note: Some(note.to_path_buf()),
            problem: Some(problem),
        });
    }

    let text = |path: &Option<PathBuf>| path.as_deref().map(display);
    rows.sort_by_key(|row| (text(&row.owner), text(&row.idea_note)));
    rows
}

/// [`pairs`] of a whole vault held in memory. The archive has no pairs.
pub(crate) fn pairs_in(
    notes: &BTreeMap<PathBuf, String>,
    index: &NoteIndex,
) -> Vec<Pair> {
    let mentions: Vec<&Path> = notes
        .iter()
        .filter(|(path, text)| {
            mentions_idea_notes(text.as_bytes()) && !is_archive_path(path)
        })
        .map(|(path, _)| path.as_path())
        .collect();
    if mentions.is_empty() {
        return Vec::new();
    }
    let source = HeldPairs {
        notes: notes
            .iter()
            .map(|(path, text)| (path.as_path(), text.as_str()))
            .collect(),
        index,
    };
    pairs(&source, mentions)
}

/// Whether these are the two notes of a pair without a problem, in either
/// order.
pub(crate) fn is_sound_pair(
    notes: &BTreeMap<PathBuf, String>,
    index: &NoteIndex,
    one: &Path,
    other: &Path,
) -> bool {
    pairs_in(notes, index).iter().any(|pair| {
        let notes = (pair.owner.as_deref(), pair.idea_note.as_deref());
        pair.problem.is_none()
            && (notes == (Some(one), Some(other))
                || notes == (Some(other), Some(one)))
    })
}

/// The owner an idea note's `parent:` reaches, or why it reaches none.
fn parent_owner(
    source: &impl PairSource,
    note: &Path,
    facts: &PairFacts,
) -> Result<PathBuf, PairProblem> {
    if facts.side != Side::IdeaNote {
        return Err(PairProblem::WrongType);
    }
    let target = facts.parent.as_deref().ok_or(PairProblem::OwnerMissing)?;
    let owner = match source.resolve(note, target) {
        LinkResolution::Found(owner) => owner,
        LinkResolution::Missing => return Err(PairProblem::OwnerMissing),
        LinkResolution::Ambiguous => return Err(PairProblem::OwnerAmbiguous),
    };
    match source.facts(&owner) {
        Some(found) if found.side == Side::Owner => Ok(owner),
        Some(_) => Err(PairProblem::OwnerKind),
        None => Err(PairProblem::OwnerMissing),
    }
}

/// A vault-relative path as messages and JSON spell it.
pub(crate) fn display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
