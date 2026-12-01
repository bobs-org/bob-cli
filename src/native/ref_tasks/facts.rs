//! Per-source-note reading-task candidates for the shared vault cache.
//!
//! Candidate lines, follow-up links, and file-local `no_link` orphans are
//! functions of one note's bytes. Target resolution, archive residence,
//! capture-route membership, and uniqueness are rebuilt after load.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::line::{
    has_caret_ref, has_ref_token, is_embed_task_line, is_task_line,
    parse_follow_up_task, strip_blockquote_prefix, task_mark,
};
use crate::native::vault_cache;

pub(crate) const REF_TASK_NAMESPACE: &str = "ref-task-facts";
const REF_TASK_SCHEMA: u32 = 1;
const REF_TASK_INPUT: &[u8] = b"ref-task-facts-v1";

/// Unresolved `#ref` candidate extracted from one source note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct UnresolvedCandidate {
    pub(crate) line_index: usize,
    pub(crate) raw: String,
    pub(crate) mark: char,
    /// `None` when the line has no usable wikilink target (`no_link`).
    pub(crate) target_raw: Option<String>,
}

/// Unresolved `🔖` follow-up extracted from one source note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct UnresolvedFollowUp {
    pub(crate) line_index: usize,
    pub(crate) mark: char,
    pub(crate) target_part: String,
    pub(crate) frag: String,
    pub(crate) text: String,
    pub(crate) block_id: String,
}

/// File-local reading-task extracts. Empty when the note has no `#ref`,
/// `^ref`, or `🔖` marker.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct RefTaskFileFact {
    pub(crate) candidates: Vec<UnresolvedCandidate>,
    pub(crate) follow_ups: Vec<UnresolvedFollowUp>,
}

pub(crate) fn contains_ref_marker(bytes: &[u8]) -> bool {
    if memchr::memmem::find(bytes, "🔖".as_bytes()).is_some() {
        return true;
    }
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let b = bytes[i];
        if (b == b'#' || b == b'^')
            && bytes[i + 1].eq_ignore_ascii_case(&b'r')
            && bytes[i + 2].eq_ignore_ascii_case(&b'e')
            && bytes[i + 3].eq_ignore_ascii_case(&b'f')
        {
            return true;
        }
        i += 1;
    }
    false
}

pub(crate) fn parse_task_file_fact(contents: &str) -> RefTaskFileFact {
    let lines: Vec<&str> = contents.lines().collect();
    let front_end =
        crate::native::markdown::strictly_closed_frontmatter_end(&lines);
    let fenced = crate::native::markdown::fenced_lines(&lines, 0..lines.len());
    let mut candidates = Vec::new();
    let mut follow_ups = Vec::new();
    for (line_index, raw) in lines.iter().enumerate() {
        if front_end.is_some_and(|end| line_index <= end) {
            continue;
        }
        if fenced.contains(&line_index) {
            continue;
        }
        let stripped = strip_blockquote_prefix(raw);
        let Some(mark) = task_mark(stripped) else {
            continue;
        };
        for (target_part, frag) in follow_up_links(stripped) {
            if frag.is_empty() || !frag.starts_with("^h-") {
                continue;
            }
            if let Some((_, text, block_id)) = parse_follow_up_task(stripped) {
                follow_ups.push(UnresolvedFollowUp {
                    line_index,
                    mark,
                    target_part,
                    frag,
                    text,
                    block_id: if block_id.is_empty() {
                        crate::native::collect_done::trailing_block_id_in_line(
                            stripped,
                        )
                        .unwrap_or_default()
                    } else {
                        block_id
                    },
                });
            }
        }
        if !is_task_line(stripped) {
            continue;
        }
        if is_embed_task_line(stripped) {
            continue;
        }
        if stripped.trim_start().starts_with("![[") {
            continue;
        }
        if has_caret_ref(stripped) {
            continue;
        }
        if !has_ref_token(stripped) {
            continue;
        }
        let spans =
            crate::native::task_dependencies::raw_wikilink_spans(stripped);
        let target_raw = spans.first().map(|first| {
            let inside = &stripped[first.open + 2..first.end - 2];
            inside
                .split('|')
                .next()
                .unwrap_or("")
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .to_string()
        });
        candidates.push(UnresolvedCandidate {
            line_index,
            raw: raw.trim_end_matches(['\n', '\r']).to_string(),
            mark,
            target_raw,
        });
    }
    RefTaskFileFact {
        candidates,
        follow_ups,
    }
}

/// Every `[[target|🔖]]` link on the line whose alias is exactly `🔖`,
/// as `(target_part, fragment_after_#)`.
fn follow_up_links(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for span in crate::native::task_dependencies::raw_wikilink_spans(line) {
        let inside = &line[span.open + 2..span.end - 2];
        let mut parts = inside.split('|');
        let target_frag = parts.next().unwrap_or("").trim();
        let alias = parts.next().unwrap_or("").trim();
        if alias != "🔖" {
            continue;
        }
        let (target, frag) = match target_frag.find('#') {
            Some(pos) => (
                target_frag[..pos].trim().to_string(),
                target_frag[pos + 1..].trim().to_string(),
            ),
            None => (target_frag.trim().to_string(), String::new()),
        };
        if !frag.starts_with("^h-") {
            continue;
        }
        out.push((target, frag));
    }
    out
}

pub(crate) fn load_task_facts(
    bob_dir: &Path,
    relative_paths: &[PathBuf],
) -> BTreeMap<String, RefTaskFileFact> {
    let absolute: Vec<PathBuf> = relative_paths
        .iter()
        .map(|relative| bob_dir.join(relative))
        .collect();
    let (loaded, _errors) = vault_cache::load_namespace_lenient(
        bob_dir,
        &absolute,
        REF_TASK_NAMESPACE,
        REF_TASK_SCHEMA,
        REF_TASK_INPUT,
        |_path, _relative, bytes| {
            if !contains_ref_marker(bytes) {
                return Ok(Vec::new());
            }
            let Ok(contents) = std::str::from_utf8(bytes) else {
                return Ok(Vec::new());
            };
            Ok(vec![parse_task_file_fact(contents)])
        },
    )
    .unwrap_or_else(|_| (BTreeMap::new(), Vec::new()));
    let mut facts = BTreeMap::new();
    for (relative, mut fact_vec) in loaded {
        if let Some(fact) = fact_vec.pop() {
            facts.insert(relative, fact);
        }
    }
    facts
}
