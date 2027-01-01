//! The block IDs of the notes a draft writes to, from warm facts.
//!
//! `capture-parse` and `capture-complete` ask on every keystroke, so an
//! unchanged note is neither read nor scanned again.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{collect_used, UsedBlockId};
use crate::native::{
    block_ids_in_use::BlockIdsInUse,
    idea_notes::{partner_from_facts, PairFacts},
    note_tasks, vault_cache,
    vault_links::VaultLinkResolver,
};

const NAMESPACE: &str = "note-block-ids";
const SCHEMA: u32 = 2;
const INPUT: &[u8] = b"note-block-ids-v2";

/// The warm facts of one note.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoteFact {
    used: Vec<UsedBlockId>,
    pair: PairFacts,
}

/// The block IDs of one note.
#[derive(Debug, Clone, Default)]
pub(crate) struct NoteIds {
    /// Every live row that ends in a block ID.
    pub(crate) used: Vec<UsedBlockId>,
    /// The same rows as the shared in-use check reads them, and the IDs of
    /// the other note of an idea-note pair.
    pub(crate) in_use: BlockIdsInUse,
}

/// The IDs of each of `notes` that exists. `notes` are vault-relative paths.
pub(crate) fn used_in_notes(
    bob_dir: &Path,
    notes: &[String],
) -> BTreeMap<String, NoteIds> {
    let found = read_facts(bob_dir, notes);
    if found.is_empty() {
        return BTreeMap::new();
    }
    // A note outside a pair names no partner, so it costs nothing more.
    let links = VaultLinkResolver::new(bob_dir);
    found
        .iter()
        .map(|(note, fact)| {
            let partner = partner_from_facts(
                Path::new(note),
                &fact.pair,
                |from, target| links.resolve(from, target),
                |path| {
                    let path = path.to_string_lossy().replace('\\', "/");
                    let fact = match found.get(&path) {
                        Some(fact) => fact.clone(),
                        None => {
                            read_facts(bob_dir, &[path]).into_values().next()?
                        }
                    };
                    Some((fact.pair, fact.used))
                },
            );
            let mut in_use = BlockIdsInUse::default();
            for row in &fact.used {
                in_use.add_row(&row.id, row.line - 1);
            }
            if let Some((partner, used, _)) = partner {
                let ids = used.iter().map(|row| row.id.as_str());
                in_use = in_use.with_partner_ids(partner, ids);
            }
            let ids = NoteIds {
                used: fact.used.clone(),
                in_use,
            };
            (note.clone(), ids)
        })
        .collect()
}

fn read_facts(bob_dir: &Path, notes: &[String]) -> BTreeMap<String, NoteFact> {
    let paths: Vec<PathBuf> = notes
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
    // The two notes of a pair are read one after the other, so neither read
    // may drop what the other one kept.
    vault_cache::load_namespace_subset_lenient(
        bob_dir,
        &paths,
        NAMESPACE,
        SCHEMA,
        &input,
        |_path, _relative, bytes| {
            let contents = std::str::from_utf8(bytes).unwrap_or_default();
            Ok(vec![NoteFact {
                used: collect_used(contents, &settings),
                pair: PairFacts::parse(contents),
            }])
        },
    )
    .map(|(found, _errors)| found)
    .unwrap_or_default()
    .into_iter()
    .filter_map(|(note, facts)| Some((note, facts.into_iter().next()?)))
    .collect()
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
        let ids = &first["db.md"].in_use;
        assert_eq!(ids.first_row("docs").map(|row| row.line), Some(1));
        std::fs::write(&note, "- [ ] #task Ship it ^ship\n").unwrap();
        assert!(!read()["db.md"].in_use.contains("docs"));
    }

    #[test]
    fn the_other_note_of_a_pair_takes_ids_too() {
        let vault = tempfile::tempdir().unwrap();
        let write = |note: &str, text: &str| {
            std::fs::write(vault.path().join(note), text).unwrap();
        };
        write(
            "sase.md",
            "---\ntype: \"[[project]]\"\nidea_note: \"[[sase_ideas]]\"\n---\n\
             - [ ] #task Live ^live\n",
        );
        let ideas = "---\nparent: \"[[sase]]\"\ntype: \"[[idea_note]]\"\n---\n";
        write(
            "sase_ideas.md",
            &format!("{ideas}- [?] #task Idea ^Parked\n"),
        );
        let read = || {
            used_in_notes(vault.path(), &["sase.md".to_string()])
                .remove("sase.md")
                .unwrap()
        };
        for _ in 0..2 {
            let ids = read();
            assert_eq!(ids.used.len(), 1);
            assert_eq!(
                ids.in_use.partner_with("parked"),
                Some(Path::new("sase_ideas.md"))
            );
        }
        write("sase_ideas.md", ideas);
        assert!(!read().in_use.contains("parked"));
    }
}
