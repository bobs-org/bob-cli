//! The other note of a pair, for a check that must cover both notes.
//!
//! A block ID is free only when neither note of a pair uses it, because a
//! task keeps its ID when it moves between them. Each lookup here follows one
//! link and reads one note, and a note outside a pair costs no read.

use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
};

use super::{Key, PairFacts, Side};
use crate::native::vault_links::{
    LinkResolution, NoteIndex, VaultLinkResolver,
};

/// The other note of a pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Partner<'a> {
    pub(crate) path: PathBuf,
    pub(crate) contents: Cow<'a, str>,
    /// Whether it is the owner. `false` for an idea note.
    pub(crate) is_owner: bool,
}

/// The owner of an idea note, or the idea note of an owner, by the same rules
/// as [`super::owner_of`] and [`super::idea_note_of`]. Also returns what `read`
/// gave for it, and whether it is the owner.
pub(crate) fn partner_from_facts<T>(
    note: &Path,
    facts: &PairFacts,
    resolve: impl Fn(&Path, &str) -> LinkResolution,
    read: impl FnOnce(&Path) -> Option<(PairFacts, T)>,
) -> Option<(PathBuf, T, bool)> {
    let found = |from: &Path, target: &str| match resolve(from, target) {
        LinkResolution::Found(path) => Some(path),
        LinkResolution::Missing | LinkResolution::Ambiguous => None,
    };
    match (facts.side, &facts.key, &facts.parent) {
        (Side::IdeaNote, _, Some(parent)) => {
            let path = found(note, parent)?;
            let (owner, read) = read(&path)?;
            (owner.side == Side::Owner).then_some((path, read, true))
        }
        (Side::Owner, Key::Link(target), _) => {
            let path = found(note, target)?;
            let (idea_note, read) = read(&path)?;
            let is_ours = idea_note.side == Side::IdeaNote
                && found(&path, idea_note.parent.as_deref()?)? == note;
            is_ours.then_some((path, read, false))
        }
        _ => None,
    }
}

/// [`partner_from_facts`] for a caller that reads whole notes.
fn partner<'a>(
    note: &Path,
    facts: &PairFacts,
    resolve: impl Fn(&Path, &str) -> LinkResolution,
    read: impl FnOnce(&Path) -> Option<Cow<'a, str>>,
) -> Option<Partner<'a>> {
    let (path, contents, is_owner) =
        partner_from_facts(note, facts, resolve, |path| {
            let contents = read(path)?;
            Some((PairFacts::parse(&contents), contents))
        })?;
    Some(Partner {
        path,
        contents,
        is_owner,
    })
}

impl PairFacts {
    /// Whether the note names the other note of a pair.
    pub(crate) fn names_partner(&self) -> bool {
        match self.side {
            Side::IdeaNote => self.parent.is_some(),
            Side::Owner => matches!(self.key, Key::Link(_)),
            Side::Neither => false,
        }
    }
}

fn facts_with_link(contents: &str) -> Option<PairFacts> {
    Some(PairFacts::parse(contents)).filter(PairFacts::names_partner)
}

/// The partner of `note` in the vault on disk. Paths are vault-relative.
pub(crate) fn partner_on_disk(
    vault: &Path,
    note: &Path,
    contents: &str,
) -> Option<Partner<'static>> {
    partner_on_disk_with(vault, note, contents, |path| {
        fs::read_to_string(vault.join(path)).ok()
    })
}

/// [`partner_on_disk`] for a caller that may hold newer text of the partner.
pub(crate) fn partner_on_disk_with(
    vault: &Path,
    note: &Path,
    contents: &str,
    read: impl FnOnce(&Path) -> Option<String>,
) -> Option<Partner<'static>> {
    let facts = facts_with_link(contents)?;
    let links = VaultLinkResolver::new(vault);
    partner(
        note,
        &facts,
        |from, target| links.resolve(from, target),
        |path| read(path).map(Cow::Owned),
    )
}

/// The partner of `note` among captured notes. `index` is built only when the
/// note names another one.
pub(crate) fn partner_in_notes<'a>(
    note: &Path,
    contents: &str,
    index: impl FnOnce() -> NoteIndex,
    text: impl Fn(&Path) -> Option<&'a str>,
) -> Option<Partner<'a>> {
    let facts = facts_with_link(contents)?;
    let index = index();
    partner(
        note,
        &facts,
        |from, target| index.resolve_detailed(Some(from), target),
        |path| text(path).map(Cow::Borrowed),
    )
}

/// The note that a task in `note` belongs to: the owner when `note` is an
/// idea note, else `note` itself.
pub(crate) fn home_on_disk(
    vault: &Path,
    note: &Path,
    contents: &str,
) -> PathBuf {
    partner_on_disk(vault, note, contents)
        .filter(|partner| partner.is_owner)
        .map_or_else(|| note.to_path_buf(), |owner| owner.path)
}
