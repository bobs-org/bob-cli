//! Block anchors remain taken when their task moves to the paired archive.
//! Use the same binding rules for fresh disk reads and captured vaults.
//!
//! The two notes of an idea-note pair reserve each other's anchors too. Closed
//! tasks go home before they are archived, so the archive of an idea note's
//! tasks is its owner's.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use super::{block_ids_in_markdown, ArchivePairIndex, SourceLookup};
use crate::native::{
    block_ids_in_use::BlockIdsInUse,
    idea_notes::{partner_in_notes, partner_on_disk, Partner},
    vault_links::NoteIndex,
};

/// The IDs of the other note of a pair: as spelled for exact checks, and in
/// lower case because that is how Bob mints.
fn partner_block_ids(partner: &Partner<'_>) -> BTreeSet<String> {
    partner_ids_in(&partner.contents)
}

/// The IDs that the other note of a pair reserves, from that note's text.
pub(crate) fn partner_ids_in(contents: &str) -> BTreeSet<String> {
    block_ids_in_markdown(contents)
        .into_iter()
        .chain(
            BlockIdsInUse::in_note(contents)
                .folded_ids()
                .map(str::to_owned),
        )
        .collect()
}

/// The IDs of the other note of a pair in the vault on disk. Empty for a note
/// outside a pair.
pub(crate) fn partner_ids_on_disk(
    vault: &Path,
    relative: &Path,
    contents: &str,
) -> BTreeSet<String> {
    partner_on_disk(vault, relative, contents)
        .as_ref()
        .map(partner_block_ids)
        .unwrap_or_default()
}

/// A bound archive must still exist. Only an unoccupied canonical slot
/// may be missing when the caller reads it.
fn reservation_path(
    pairs: &ArchivePairIndex,
    relative: &Path,
) -> Result<Option<(PathBuf, bool)>, String> {
    match pairs.for_source(relative) {
        SourceLookup::Bound(pair) => Ok(Some((pair.archive, true))),
        SourceLookup::Missing { canonical_archive } => {
            Ok(canonical_archive.map(|path| (path, false)))
        }
        SourceLookup::Refused {
            reason, related, ..
        } => Err(format!(
            "refusing to reserve archive IDs for {}: {reason} ({})",
            relative.display(),
            related
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        )),
    }
}

/// Rebind on every insertion attempt: the destination can change between
/// the initial census and a guarded retry. A newly occupied canonical slot
/// also reserves IDs, even if it was missing during the census.
pub(crate) fn used_block_ids(
    vault: &Path,
    destination: &Path,
    contents: &str,
    pairs: &ArchivePairIndex,
) -> Result<BTreeSet<String>, String> {
    let mut used = block_ids_in_markdown(contents)
        .into_iter()
        .collect::<BTreeSet<_>>();
    let Ok(relative) = destination.strip_prefix(vault) else {
        return Ok(used);
    };
    let pairs = pairs.with_contents(relative, contents);
    let partner = partner_on_disk(vault, relative, contents);
    let owner = partner.as_ref().filter(|partner| partner.is_owner);
    for source in [relative]
        .into_iter()
        .chain(owner.map(|owner| owner.path.as_path()))
    {
        let Some((path, required)) = reservation_path(&pairs, source)? else {
            continue;
        };
        let archive = vault.join(path);
        match fs::read_to_string(&archive) {
            Ok(text) => used.extend(block_ids_in_markdown(&text)),
            Err(error)
                if !required && error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "read {} for archive ID reservation: {error}",
                    archive.display()
                ))
            }
        }
    }
    used.extend(partner.iter().flat_map(partner_block_ids));
    Ok(used)
}

/// The other note of a pair in a captured vault.
fn captured_partner<'a>(
    notes: &BTreeMap<&'a Path, &'a str>,
    relative: &Path,
    contents: &str,
) -> Option<Partner<'a>> {
    partner_in_notes(
        relative,
        contents,
        || NoteIndex::from_paths(notes.keys().map(|path| path.to_path_buf())),
        |path| notes.get(path).copied(),
    )
}

/// One lazy census per operation. Preview uses only the caller's staged
/// bytes. Snapshot planners never fall back to reading the live vault.
#[derive(Default)]
pub(crate) struct BlockIdReservations<'a> {
    vault: Option<PathBuf>,
    notes: BTreeMap<&'a Path, &'a str>,
    pairs: Option<ArchivePairIndex>,
    by_note: BTreeMap<PathBuf, BTreeSet<String>>,
    /// The other note of each note's pair, with the IDs it uses.
    partners: BTreeMap<PathBuf, Option<(PathBuf, BTreeSet<String>)>>,
    /// IDs minted in this operation, for the other note of a pair.
    minted: BTreeMap<PathBuf, BTreeSet<String>>,
}

impl<'a> BlockIdReservations<'a> {
    pub(crate) fn for_vault(vault: &Path) -> Self {
        Self {
            vault: Some(vault.to_owned()),
            ..Self::default()
        }
    }

    pub(crate) fn from_notes(
        notes: impl IntoIterator<Item = (&'a Path, &'a str)>,
    ) -> Self {
        Self {
            notes: notes.into_iter().collect(),
            ..Self::default()
        }
    }

    /// The IDs that the other note of an idea-note pair uses, or has had
    /// minted in this operation. Empty for a note outside a pair.
    pub(crate) fn partner_ids(
        &mut self,
        relative: &Path,
        contents: &str,
    ) -> Vec<String> {
        if !self.partners.contains_key(relative) {
            let partner = match &self.vault {
                Some(vault) => partner_on_disk(vault, relative, contents),
                None => captured_partner(&self.notes, relative, contents),
            }
            .map(|partner| {
                let ids = partner_block_ids(&partner);
                (partner.path, ids)
            });
            self.partners.insert(relative.to_owned(), partner);
        }
        let Some(Some((partner, ids))) = self.partners.get(relative) else {
            return Vec::new();
        };
        let minted = self.minted.get(partner).into_iter().flatten();
        ids.iter().chain(minted).cloned().collect()
    }

    /// Remember an ID that `relative` is about to use.
    pub(crate) fn note_minted(&mut self, relative: &Path, id: &str) {
        self.minted
            .entry(relative.to_owned())
            .or_default()
            .insert(id.to_owned());
    }

    /// Callers also reserve their current staged IDs, including earlier
    /// mints in this operation. Never share this set with ordinary mints.
    pub(crate) fn for_note(
        &mut self,
        relative: &Path,
        contents: &str,
    ) -> Result<&BTreeSet<String>, String> {
        let entry = match self.by_note.entry(relative.to_owned()) {
            std::collections::btree_map::Entry::Occupied(entry) => {
                return Ok(entry.into_mut())
            }
            std::collections::btree_map::Entry::Vacant(entry) => entry,
        };
        let used = if let Some(vault) = &self.vault {
            if self.pairs.is_none() {
                self.pairs = Some(
                    ArchivePairIndex::read_vault(vault).map_err(|error| {
                        format!("refusing to reserve archive IDs: {error}")
                    })?,
                );
            }
            used_block_ids(
                vault,
                &vault.join(relative),
                contents,
                self.pairs.as_ref().expect("initialized"),
            )?
        } else {
            let mut used = block_ids_in_markdown(contents)
                .into_iter()
                .collect::<BTreeSet<_>>();
            if !self.notes.is_empty() {
                let pairs = self.pairs.get_or_insert_with(|| {
                    ArchivePairIndex::from_notes(
                        self.notes.iter().map(|(&path, &text)| (path, text)),
                    )
                });
                let partner = captured_partner(&self.notes, relative, contents);
                let owner = partner.as_ref().filter(|partner| partner.is_owner);
                for source in [relative]
                    .into_iter()
                    .chain(owner.map(|owner| owner.path.as_path()))
                {
                    if let Some((path, _)) = reservation_path(pairs, source)?
                        && let Some(text) = self.notes.get(path.as_path())
                    {
                        used.extend(block_ids_in_markdown(text));
                    }
                }
                used.extend(partner.iter().flat_map(partner_block_ids));
            }
            used
        };
        Ok(entry.insert(used))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pair, and the archive of the owner's closed tasks.
    const PAIR: [(&str, &str); 3] = [
        (
            "sase.md",
            "---\ntype: \"[[area]]\"\nidea_note: \"[[sase_ideas]]\"\n---\n\
             - [ ] #task Live ^live\n",
        ),
        (
            "sase_ideas.md",
            "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n\
             - [?] #task Idea ^Idea\n",
        ),
        ("done/sase_done.md", "- [x] #task Old ^old\n"),
    ];

    #[test]
    fn the_notes_of_a_pair_reserve_each_others_ids_and_one_archive() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("done")).unwrap();
        for (note, text) in PAIR {
            fs::write(temp.path().join(note), text).unwrap();
        }
        let captured =
            PAIR.iter().map(|(note, text)| (Path::new(*note), *text));
        for mut reservations in [
            BlockIdReservations::for_vault(temp.path()),
            BlockIdReservations::from_notes(captured),
        ] {
            for (note, text) in &PAIR[..2] {
                let used = reservations.for_note(Path::new(note), text);
                for id in ["live", "Idea", "old"] {
                    assert!(used.as_ref().unwrap().contains(id), "{note} {id}");
                }
            }
        }
    }

    #[test]
    fn one_pass_never_mints_an_id_twice_in_a_pair() {
        let captured =
            PAIR.iter().map(|(note, text)| (Path::new(*note), *text));
        let mut reservations = BlockIdReservations::from_notes(captured);
        let minted = PAIR[..2].iter().map(|(note, text)| {
            crate::native::capture_block_ids::mint_for_task_line(
                "Fly kite",
                "- [ ] #task Fly kite",
                &Default::default(),
                Path::new(note),
                text,
                &mut reservations,
            )
            .unwrap()
        });
        assert_eq!(minted.collect::<Vec<_>>(), ["fly-kite", "fly-kite-2"]);
    }

    #[test]
    fn read_the_canonical_slot_late_but_require_a_previously_bound_archive() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path();
        let dest = vault.join("tasks.md");
        let archive = vault.join("done/tasks_done.md");
        let note = "- [ ] #task Active ^active\n";
        fs::write(&dest, note).unwrap();
        let before = ArchivePairIndex::read_vault(vault).unwrap();
        fs::create_dir(vault.join("done")).unwrap();
        fs::write(&archive, "- [x] #task Old ^old\n").unwrap();
        assert_eq!(
            used_block_ids(vault, &dest, note, &before).unwrap(),
            BTreeSet::from(["active".to_owned(), "old".to_owned()])
        );
        let bound = ArchivePairIndex::read_vault(vault).unwrap();
        fs::remove_file(&archive).unwrap();
        let error = used_block_ids(vault, &dest, note, &bound).unwrap_err();
        assert!(error.contains("tasks_done.md"), "{error}");
    }
}
