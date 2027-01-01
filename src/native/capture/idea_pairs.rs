//! The other note of a project during a capture batch.
//!
//! A project's tasks live in its own note and, when it has one, its idea note
//! (`docs/idea-notes.md`). Capture reads staged text first, follows one link,
//! and never scans the vault for a partner.

use super::*;
use crate::native::{
    idea_notes::{self, PairFacts, PairSource},
    vault_links::{LinkResolution, VaultLinkResolver},
};

struct StagedPairs<'a> {
    planner: &'a CaptureBatchPlanner,
    bob_dir: &'a Path,
    links: VaultLinkResolver,
}

impl PairSource for StagedPairs<'_> {
    fn resolve(&self, current: &Path, target: &str) -> LinkResolution {
        self.links.resolve(current, target)
    }

    fn facts(&self, path: &Path) -> Option<PairFacts> {
        let absolute = self.bob_dir.join(path);
        match self.planner.staged_text(&absolute) {
            Some(text) => Some(PairFacts::parse(text)),
            None => std::fs::read_to_string(absolute)
                .ok()
                .map(|text| PairFacts::parse(&text)),
        }
    }
}

/// The note whose `^prj` governs the tasks of `note`, when that is another
/// note: the owner of an idea note.
pub(super) fn owner(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    note: &Path,
    contents: &str,
) -> Option<PathBuf> {
    if !idea_notes::mentions_idea_notes(contents.as_bytes()) {
        return None;
    }
    let source = StagedPairs {
        planner,
        bob_dir,
        links: VaultLinkResolver::new(bob_dir),
    };
    idea_notes::owner_of_text(&source, note, contents)
}

/// The note that holds the parked tasks of `note`, by the owner's key.
pub(super) fn idea_note(
    planner: &CaptureBatchPlanner,
    bob_dir: &Path,
    note: &Path,
    contents: &str,
) -> Option<PathBuf> {
    if !idea_notes::mentions_idea_notes(contents.as_bytes()) {
        return None;
    }
    let source = StagedPairs {
        planner,
        bob_dir,
        links: VaultLinkResolver::new(bob_dir),
    };
    idea_notes::idea_note_of(&source, note)
}

/// Add the other note of every pair that `texts` holds only half of, so a
/// close sees all tasks of each project it touches.
pub(super) fn add_partners(
    planner: &mut CaptureBatchPlanner,
    bob_dir: &Path,
    texts: &mut Vec<(PathBuf, String)>,
) -> Result<(), CaptureError> {
    for at in 0..texts.len() {
        let (note, contents) = &texts[at];
        let Some(partner) = owner(planner, bob_dir, note, contents)
            .or_else(|| idea_note(planner, bob_dir, note, contents))
        else {
            continue;
        };
        if texts.iter().any(|(known, _)| *known == partner) {
            continue;
        }
        if let Some(text) = planner.current_contents(&bob_dir.join(&partner))? {
            texts.push((partner, text));
        }
    }
    Ok(())
}
