//! The `parent_chain` row field: a reference's project and area ancestry.
//!
//! The walk starts at the ref note's frontmatter `parent` (the value
//! [`super::build_index`] already reads), resolved relative to the ref
//! note through the [`HomeResolver`] link resolution, and follows that
//! note's residence chain. Only area and project notes are emitted,
//! nearest first; ref collections, notebooks, records, and the vault root are
//! walked through but never emitted. A missing, ambiguous, or unresolvable
//! parent, or a walk that reaches no home, yields `[]`. `bob ref list -P`
//! keeps matching the direct parent only.
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::row::{ParentChainEntry, ParentChainKind};
use crate::native::pomodoro_homes::{DiskHomeSource, HomeResolver, NoteKind};
use crate::native::projects::{
    frontmatter_value, parse_frontmatter, ProjectStatus,
};
use crate::native::vault_links::LinkResolution;

/// One index build's ancestry resolver. Chains are memoized per resolved
/// parent note and project status reads per project note, so a library
/// with hundreds of refs under a few dozen parents walks each parent once.
pub(super) struct ParentChains {
    bob_dir: PathBuf,
    resolver: HomeResolver<DiskHomeSource>,
    by_parent: HashMap<PathBuf, Vec<ParentChainEntry>>,
    closed: HashMap<PathBuf, bool>,
}

impl ParentChains {
    pub(super) fn new(bob_dir: &Path) -> Self {
        Self {
            bob_dir: bob_dir.to_path_buf(),
            resolver: HomeResolver::new(DiskHomeSource::new(bob_dir)),
            by_parent: HashMap::new(),
            closed: HashMap::new(),
        }
    }

    /// The ancestry for the ref note at vault-relative `ref_path` whose
    /// frontmatter parent is `parent` (bare, as
    /// [`super::bare_parent_name`] yields it). The ref note itself is
    /// never read.
    pub(super) fn chain(
        &mut self,
        ref_path: &str,
        parent: Option<&str>,
    ) -> Vec<ParentChainEntry> {
        let Some(parent) = parent else {
            return Vec::new();
        };
        let LinkResolution::Found(parent_path) =
            self.resolver.resolve_target(Path::new(ref_path), parent)
        else {
            return Vec::new();
        };
        if let Some(chain) = self.by_parent.get(&parent_path) {
            return chain.clone();
        }
        let residence = self.resolver.resolve_note(&parent_path);
        let chain = residence
            .residence_chain
            .iter()
            .filter_map(|note| self.entry(note))
            .collect::<Vec<_>>();
        self.by_parent.insert(parent_path, chain.clone());
        chain
    }

    /// The entry for one walked note, or `None` when it is not a home.
    fn entry(&mut self, note: &str) -> Option<ParentChainEntry> {
        let path = PathBuf::from(note);
        let (kind, closed) = match self.resolver.facts(&path)?.kind {
            NoteKind::Area => (ParentChainKind::Area, false),
            NoteKind::Project => {
                (ParentChainKind::Project, self.project_closed(&path))
            }
            NoteKind::Other => return None,
        };
        Some(ParentChainEntry {
            route: note.strip_suffix(".md").unwrap_or(note).to_string(),
            kind,
            closed,
        })
    }

    /// True when the project note's frontmatter `status` is terminal
    /// (done or canceled), the predicate `capture-targets` uses.
    fn project_closed(&mut self, path: &Path) -> bool {
        if let Some(closed) = self.closed.get(path) {
            return *closed;
        }
        let closed = fs::read_to_string(self.bob_dir.join(path))
            .ok()
            .and_then(|contents| {
                let frontmatter = parse_frontmatter(&contents)?;
                Some(
                    ProjectStatus::parse(frontmatter_value(
                        &frontmatter,
                        "status",
                    ))
                    .is_terminal(),
                )
            })
            .unwrap_or(false);
        self.closed.insert(path.to_path_buf(), closed);
        closed
    }
}

#[cfg(test)]
#[path = "parent_chain_tests.rs"]
mod tests;
