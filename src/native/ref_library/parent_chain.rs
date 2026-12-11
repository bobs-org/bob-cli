//! Project and area ancestry attached to reference rows.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::row::{ParentChainEntry, RefRow};
use crate::native::pomodoro_homes::{
    DiskHomeSource, HomeResolver, NoteKind,
};
use crate::native::vault_links::LinkResolution;

pub(super) fn apply(bob_dir: &Path, rows: &mut [RefRow]) {
    let mut resolver = HomeResolver::new(DiskHomeSource::new(bob_dir));
    let mut chains: BTreeMap<PathBuf, Vec<ParentChainEntry>> = BTreeMap::new();
    let mut closed: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for row in rows {
        row.parent_chain = Vec::new();
        let Some(parent) = row.parent.as_deref() else { continue };
        let row_path = Path::new(&row.path);
        let LinkResolution::Found(parent_path) = resolver.resolve_target(row_path, parent) else { continue };
        let chain = chains.entry(parent_path.clone()).or_insert_with(|| {
            let home = resolver.resolve_note(&parent_path);
            home.residence_chain.into_iter().filter_map(|route| {
                let path = PathBuf::from(&route);
                let facts = resolver.facts(&path)?;
                let (kind, is_closed) = match facts.kind {
                    NoteKind::Area => ("area", false),
                    NoteKind::Project => {
                        let is_closed = *closed.entry(path.clone()).or_insert_with(|| project_closed(bob_dir, &path));
                        ("project", is_closed)
                    }
                    NoteKind::Other => return None,
                };
                Some(ParentChainEntry { route: route.strip_suffix(".md").unwrap_or(&route).to_string(), kind: kind.to_string(), closed: is_closed })
            }).collect()
        });
        row.parent_chain = chain.clone();
    }
}

fn project_closed(root: &Path, path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(path)) else { return false };
    let Some((front, _)) = text.strip_prefix("---").and_then(|s| s.split_once("\n---")) else { return false };
    let status = front.lines().find_map(|line| line.strip_prefix("status:").map(str::trim)).unwrap_or("").trim_matches(['\'', '"']).to_ascii_lowercase();
    matches!(status.as_str(), "done" | "canceled" | "cancelled")
}
