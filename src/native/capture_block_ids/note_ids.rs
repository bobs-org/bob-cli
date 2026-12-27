//! The block IDs of the notes a draft writes to, from warm facts.
//!
//! `capture-parse` and `capture-complete` ask on every keystroke, so an
//! unchanged note is neither read nor scanned again.

use std::{collections::BTreeMap, path::Path};

use super::{collect_used, UsedBlockId};
use crate::native::{block_ids_in_use::BlockIdsInUse, note_tasks, vault_cache};

const NAMESPACE: &str = "note-block-ids";
const SCHEMA: u32 = 1;
const INPUT: &[u8] = b"note-block-ids-v1";

/// Every live row that ends in a block ID, for each of `notes` that exists.
/// `notes` are vault-relative paths.
pub(crate) fn used_in_notes(
    bob_dir: &Path,
    notes: &[String],
) -> BTreeMap<String, Vec<UsedBlockId>> {
    let paths: Vec<_> = notes
        .iter()
        .map(|note| bob_dir.join(note))
        .filter(|path| path.is_file())
        .collect();
    if paths.is_empty() {
        return BTreeMap::new();
    }
    let settings = note_tasks::read_settings(bob_dir);
    let mut input = INPUT.to_vec();
    input.extend_from_slice(format!("{settings:?}").as_bytes());
    vault_cache::load_namespace_lenient(
        bob_dir,
        &paths,
        NAMESPACE,
        SCHEMA,
        &input,
        |_path, _relative, bytes| {
            Ok(std::str::from_utf8(bytes)
                .map(|contents| collect_used(contents, &settings))
                .unwrap_or_default())
        },
    )
    .map(|(found, _errors)| found)
    .unwrap_or_default()
}

/// The same rows as the shared in-use check reads them.
pub(crate) fn in_use(used: &[UsedBlockId]) -> BlockIdsInUse {
    let mut in_use = BlockIdsInUse::default();
    for row in used {
        in_use.add_row(&row.id, row.line - 1);
    }
    in_use
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_facts_follow_the_note_and_skip_missing_ones() {
        let vault = tempfile::tempdir().unwrap();
        let note = vault.path().join("db.md");
        let read = || {
            used_in_notes(
                vault.path(),
                &["db.md".to_string(), "missing.md".to_string()],
            )
        };
        std::fs::write(&note, "- [ ] #task Ship it ^ship\n  - why ^Docs\n")
            .unwrap();
        let first = read();
        assert_eq!(first.len(), 1);
        let ids = in_use(&first["db.md"]);
        assert_eq!(ids.first_row("docs").map(|row| row.line), Some(1));
        std::fs::write(&note, "- [ ] #task Ship it ^ship\n").unwrap();
        assert!(!in_use(&read()["db.md"]).contains("docs"));
    }
}
