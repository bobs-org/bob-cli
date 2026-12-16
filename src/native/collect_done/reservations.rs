//! Block anchors remain taken when their task moves to the paired archive.
//! Use the same binding rules for fresh disk reads and captured vaults.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use super::{block_ids_in_markdown, ArchivePairIndex, SourceLookup};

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
    if let Some((path, required)) = reservation_path(&pairs, relative)? {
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
    Ok(used)
}

/// One lazy census per operation. Preview uses only the caller's staged
/// bytes. Snapshot planners never fall back to reading the live vault.
#[derive(Default)]
pub(crate) struct BlockIdReservations<'a> {
    vault: Option<PathBuf>,
    notes: BTreeMap<&'a Path, &'a str>,
    pairs: Option<ArchivePairIndex>,
    by_note: BTreeMap<PathBuf, BTreeSet<String>>,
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
                if let Some((path, _)) = reservation_path(pairs, relative)?
                    && let Some(text) = self.notes.get(path.as_path())
                {
                    used.extend(block_ids_in_markdown(text));
                }
            }
            used
        };
        Ok(entry.insert(used))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
