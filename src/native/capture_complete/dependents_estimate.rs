//! Note-local moving-close estimate for the `capture-complete` cancel and
//! complete cues (`docs/task-relations.md` §23 MD6–MD7).
//!
//! When the typed label is a configured cancel or complete label with
//! `dependents: move`, `relation_cancel` / `relation_complete` gain
//! `dependents_estimate`: the distinct dependents listed on the source's
//! own accepted 🧱 BLOCKS child line, minus the relation target when it is
//! listed there. The line comes from the source note bytes that source
//! resolution already read. The estimate never scans the vault, loads a
//! dependent, or runs the move planner, so it is only a cue: the capture
//! plan decides which dependents actually move.

use crate::native::{
    capture_language,
    config::{self, relations::CloseEffect},
    markdown,
    relation_labels::relation_label_key,
    task_dependencies::blocks::{blocks_children_of, BlocksLine},
    task_relations::label as relation_label,
};

/// One task identity linked from a BLOCKS line: the linked note without
/// its `.md` extension (a same-note link names the source note) and the
/// block id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DependentIdentity {
    note: String,
    block_id: String,
}

impl DependentIdentity {
    /// Identity for a typed note component or capture route plus a block
    /// id. Empty components never identify a task.
    pub(super) fn new(note: &str, block_id: &str) -> Option<Self> {
        let note = note_stem(note);
        let block_id = block_id.trim();
        (!note.is_empty() && !block_id.is_empty()).then(|| Self {
            note: note.to_string(),
            block_id: block_id.to_string(),
        })
    }

    /// Same block id, and the same note under Obsidian's basename link
    /// resolution: a bare `cash` link names `money/cash.md` too. Without
    /// a vault scan an ambiguous basename cannot be told apart, so the
    /// estimate treats it as the same task.
    fn same_task(&self, other: &Self) -> bool {
        self.block_id == other.block_id
            && (notes_match(&self.note, &other.note)
                || notes_match(&other.note, &self.note))
    }
}

fn note_stem(note: &str) -> &str {
    let note = note.trim();
    note.strip_suffix(".md").unwrap_or(note).trim()
}

/// True when link note `link` resolves to note path `path`: equal
/// case-insensitively, or `link` is a bare basename of `path`.
fn notes_match(link: &str, path: &str) -> bool {
    let link = link.to_lowercase();
    let path = path.to_lowercase();
    link == path
        || (!link.contains('/')
            && path.rsplit_once('/').is_some_and(|(_, base)| base == link))
}

/// The distinct dependents on the first accepted BLOCKS direct child of
/// the task at `task_line` (an index into `contents.lines()`). Missing,
/// empty, or malformed BLOCKS lines list nothing. `source_note` resolves
/// same-note `[[#^id]]` links.
pub(super) fn blocks_dependents(
    contents: &str,
    task_line: usize,
    source_note: &str,
) -> Vec<DependentIdentity> {
    let lines: Vec<&str> = contents.lines().collect();
    let fenced = markdown::fenced_lines(&lines, 0..lines.len());
    let Some(links) = blocks_children_of(&lines, &fenced, task_line)
        .into_iter()
        .find_map(|child| match child.parsed {
            BlocksLine::Accepted { links, .. } => Some(links),
            _ => None,
        })
    else {
        return Vec::new();
    };
    let mut dependents: Vec<DependentIdentity> = Vec::new();
    for link in links {
        let note = if link.target.is_empty() {
            source_note
        } else {
            link.target.as_str()
        };
        let Some(identity) = DependentIdentity::new(note, &link.block_id)
        else {
            continue;
        };
        if !dependents.iter().any(|kept| kept.same_task(&identity)) {
            dependents.push(identity);
        }
    }
    dependents
}

/// The relation target T for this token: the `~` token's task for `~`,
/// the item owner for `~~`. `None` for a new owner (it cannot be listed on
/// any BLOCKS line yet) or an unidentifiable token. `found_in` is the note
/// the task was read from, which a BLOCKS link names: for a parked task
/// that is not the note the person typed.
pub(super) fn target_identity(
    raw_text: &str,
    separator: usize,
    direction: capture_language::RelationDirection,
    editor_item: Option<&capture_language::EditorItemParse>,
    found_in: Option<&str>,
) -> Option<DependentIdentity> {
    match direction {
        capture_language::RelationDirection::To => {
            let (_, note, block_id) =
                super::cancel::token_target(raw_text, separator)?;
            DependentIdentity::new(found_in.unwrap_or(&note), &block_id)
        }
        capture_language::RelationDirection::From => {
            let owner = editor_item?.dependency_target.as_ref()?;
            match owner.kind {
                capture_language::DependencyTargetKind::NewTask => None,
                capture_language::DependencyTargetKind::ExistingTask => {
                    DependentIdentity::new(
                        found_in.or(owner.route.as_deref())?,
                        owner.block_id.as_deref()?,
                    )
                }
            }
        }
    }
}

/// True when the typed label normalizes to a configured `effect` label
/// whose policy is `dependents: move`. Another label moving dependents
/// never makes this one move.
pub(super) fn typed_label_moves(
    query: &str,
    policy: &config::RelationsConfig,
    effect: CloseEffect,
) -> bool {
    let Ok(typed) = relation_label::normalize_relation_label(query) else {
        return false;
    };
    let key = relation_label_key(&typed);
    policy.close_effect(&key) == Some(effect) && policy.moves_dependents(&key)
}

/// `k`: the listed dependents that are not the target itself.
pub(super) fn estimate(
    dependents: &[DependentIdentity],
    target: Option<&DependentIdentity>,
) -> usize {
    dependents
        .iter()
        .filter(|dependent| {
            target.is_none_or(|target| !dependent.same_task(target))
        })
        .count()
}

/// MD6 capture-complete verdict suffix, e.g.
/// `· ⛓ moves 2 dependents to “GraphQL API”`.
pub(super) fn estimate_suffix(count: usize, target_text: &str) -> String {
    let noun = if count == 1 {
        "dependent"
    } else {
        "dependents"
    };
    format!(" · ⛓ moves {count} {noun} to “{target_text}”")
}

/// Shared cue for both close effects: `Some(k)` only for an actionable
/// close through a moving typed label (see [`typed_label_moves`]), and
/// the suffix appended to `message` only when `k >= 1` and the target has
/// display text.
pub(super) fn apply_estimate(
    message: &mut String,
    actionable_moving_close: bool,
    dependents: &[DependentIdentity],
    target: Option<&DependentIdentity>,
    target_text: Option<&str>,
) -> Option<usize> {
    if !actionable_moving_close {
        return None;
    }
    let count = estimate(dependents, target);
    if count >= 1
        && let Some(text) = target_text.filter(|text| !text.is_empty())
    {
        message.push_str(&estimate_suffix(count, text));
    }
    Some(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(note: &str, block_id: &str) -> DependentIdentity {
        DependentIdentity::new(note, block_id).expect("identity")
    }

    #[test]
    fn suffix_matches_the_shared_copy_vectors() {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/dependent_moves/vectors.json"
        ))
        .expect("dependent move vectors");
        let mut checked = 0;
        for vector in vectors["copy"].as_array().expect("copy vectors") {
            if vector["situation"] != "capture_complete_verdict_suffix" {
                continue;
            }
            let count = vector["input"]["k"].as_u64().expect("k") as usize;
            let target = vector["input"]["T"].as_str().expect("T");
            let expected = vector["expected"]["text"].as_str().expect("text");
            assert_eq!(
                estimate_suffix(count, target).trim_start(),
                expected,
                "{}",
                vector["id"]
            );
            checked += 1;
        }
        assert!(checked >= 2, "suffix vectors present");
    }

    #[test]
    fn blocks_dependents_reads_only_the_first_accepted_line() {
        let contents = "\
- [ ] #task Ship v1 via REST ^rest
\t- 🧱 **BLOCKS:** [[#^d1]] • [[cash#^d2]] • [[#^d1]] • [[money/cash#^d2]]
\t- 🧱 **BLOCKS:** [[#^later]]
- [ ] #task Other ^other
\t- 🧱 **BLOCKS:** [[#^not-mine]]
";
        let found = blocks_dependents(contents, 0, "work/api.md");
        assert_eq!(
            found,
            vec![identity("work/api", "d1"), identity("cash", "d2")]
        );
        assert_eq!(estimate(&found, None), 2);
    }

    #[test]
    fn missing_empty_and_malformed_blocks_lines_list_nothing() {
        for contents in [
            "- [ ] #task Source ^src\n",
            "- [ ] #task Source ^src\n\t- 🧱 **BLOCKS:**\n",
            "- [ ] #task Source ^src\n\t- 🧱 **BLOCKS:** [[#^a]] stray words\n",
            "- [ ] #task Source ^src\n```\n\t- 🧱 **BLOCKS:** [[#^a]]\n```\n",
        ] {
            assert!(
                blocks_dependents(contents, 0, "src.md").is_empty(),
                "{contents:?}"
            );
        }
        // Tolerated spellings still count.
        let tolerated = "- [ ] #task Source ^src\n\t- 🚧 **BLOCKING:** ~~[[#^a]]~~ · ![[#^b]] , [[#^c|alias]]\n";
        assert_eq!(blocks_dependents(tolerated, 0, "src.md").len(), 3);
    }

    #[test]
    fn target_is_subtracted_across_same_note_and_qualified_links() {
        let dependents = blocks_dependents(
            "- [ ] #task Source ^src\n\t- 🧱 **BLOCKS:** [[#^api]] • [[plan#^d1]] • [[work/plan.md#^d2]]\n",
            0,
            "work/api.md",
        );
        assert_eq!(dependents.len(), 3);
        // A same-note link matches the qualified target path.
        assert_eq!(
            estimate(&dependents, Some(&identity("work/api.md", "api"))),
            2
        );
        // A bare typed note matches a qualified BLOCKS link.
        assert_eq!(estimate(&dependents, Some(&identity("plan", "d2"))), 2);
        assert_eq!(estimate(&dependents, Some(&identity("Plan", "d1"))), 2);
        // A bare BLOCKS link may name any folder's `plan.md`.
        assert_eq!(
            estimate(&dependents, Some(&identity("other/plan", "d1"))),
            2
        );
        // A different block id or a different folder never matches.
        assert_eq!(estimate(&dependents, Some(&identity("plan", "api"))), 3);
        assert_eq!(
            estimate(&dependents, Some(&identity("other/plan", "d2"))),
            3
        );
        assert_eq!(estimate(&dependents, None), 3);
    }
}
