//! Follow the work that moved when a task closed (§24.2 and §25).
//! Agent waits and close-after share the traversal but judge its ends
//! differently. An agent returning done cannot finish a waiting task.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use super::{parse::parse_links_line, LinksLine, RelationEntry};
use crate::native::{
    agents::requests::Lane,
    config::relations::{
        merge_hold_keys, CancelLabel, DependentsPolicy, RelationsConfig,
    },
    relation_labels::relation_label_key,
};

/// One task line in the vault.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) path: PathBuf,
    /// Zero-based.
    pub(crate) line: usize,
}

impl Place {
    pub(crate) fn new(path: &Path, line: usize) -> Self {
        Self {
            path: path.to_path_buf(),
            line,
        }
    }

    /// A task that is not in any note yet, so nothing can wait for it.
    pub(crate) fn unwritten() -> Self {
        Self::new(Path::new(""), 0)
    }
}

/// One entry of a LINKS or Depends On line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    /// The label's key. A Depends On entry has none.
    pub(crate) label: Option<String>,
    pub(crate) note: String,
    pub(crate) block: String,
}

impl Link {
    /// The entries of a LINKS line. A malformed line has none.
    pub(crate) fn on_line(line: &str) -> Vec<Self> {
        let LinksLine::Accepted { entries, .. } = parse_links_line(line) else {
            return Vec::new();
        };
        entries.into_iter().map(Self::from).collect()
    }
}

impl From<RelationEntry> for Link {
    fn from(entry: RelationEntry) -> Self {
        Self {
            label: entry.label.as_deref().map(relation_label_key),
            note: entry.target,
            block: entry.block_id,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Replacements {
    /// Labels that close their source as done and name its replacement.
    replaces_done: BTreeSet<String>,
    /// The same for labels that cancel their source, merges included.
    replaces_canceled: BTreeSet<String>,
}

impl Replacements {
    pub(crate) fn new(relations: &RelationsConfig) -> Self {
        let moving = |labels: &[CancelLabel]| {
            labels
                .iter()
                .filter(|label| label.dependents == DependentsPolicy::Move)
                .map(|label| label.key.clone())
                .collect::<BTreeSet<_>>()
        };
        let mut replaces_canceled = moving(&relations.cancel_labels);
        replaces_canceled.extend(merge_hold_keys(relations));
        Self {
            replaces_done: moving(&relations.complete_labels),
            replaces_canceled,
        }
    }

    /// A label counts only if it closes a task the way this one is closed.
    pub(crate) fn links<'a>(
        &'a self,
        lane: Lane,
        links: &'a [Link],
    ) -> impl Iterator<Item = &'a Link> {
        let labels = match lane {
            Lane::Done => Some(&self.replaces_done),
            Lane::Cancelled => Some(&self.replaces_canceled),
            _ => None,
        };
        links.iter().filter(move |link| {
            labels.is_some_and(|keys| {
                link.label.as_ref().is_some_and(|key| keys.contains(key))
            })
        })
    }
}

pub(crate) struct Branch<E> {
    pub(crate) through: Vec<Place>,
    pub(crate) end: End<E>,
}

pub(crate) enum End<E> {
    Task(Place),
    Loop(Place),
    Missing(E),
}

/// Visit leaves in LINKS order. Only the current path counts for loop
/// detection: two replacements can legitimately converge on the same task.
/// The caller resolves each hop against its own snapshot.
pub(crate) fn follow<E>(
    source: &Place,
    target: Result<Place, E>,
    mut next: impl FnMut(&Place) -> Vec<Result<Place, E>>,
) -> Vec<Branch<E>> {
    let mut branches = Vec::new();
    let mut stack = vec![(target, 0)];
    let mut through = Vec::new();
    while let Some((target, depth)) = stack.pop() {
        through.truncate(depth);
        let end = match target {
            Err(problem) => End::Missing(problem),
            Ok(place) if place == *source || through.contains(&place) => {
                End::Loop(place)
            }
            Ok(place) => {
                let links = next(&place);
                if !links.is_empty() {
                    through.push(place);
                    stack.extend(
                        links.into_iter().rev().map(|link| (link, depth + 1)),
                    );
                    continue;
                }
                End::Task(place)
            }
        };
        branches.push(Branch {
            through: through.clone(),
            end,
        });
    }
    branches
}
