//! Bob-authored rows for the `task_tag` completion context: the TAGS menu.
//!
//! `%o`, `%o:`, `%o:<partial>`, and the `%o;` colon typo open it. Rows come
//! from the task-tag catalog only (listed entries, no vault reads), so the
//! menu costs `O(|catalog|)` plus the one item parse the directive menu
//! already does. An empty query lists the catalog in order; a typed query
//! ranks claimed accelerator → exact name → name prefix → `_`/`-`/`/`
//! segment prefix → substring, catalog order within a rank. Substring rows
//! are listed but prove nothing (expansion never targets them).
//!
//! Each row's disabled reason is the shared resolver's answer for writing
//! that tag at the cursor, asked in the resolver's order: the shape step
//! (a child line, or an item that writes no new task), then a duplicate or
//! group conflict against the line's other `%o:` directives and typed tags,
//! then the agent guard. Disabled rows stay visible with their reason.

use super::model::TaskTagCandidate;
use crate::native::{
    agent_tags,
    capture_language::{self, CompletionField, EditorItemParse},
    task_tag_policy,
    task_tags::{TaskTagCatalog, TaskTagEntry},
};

/// What the TAGS menu reads about the draft, computed once per completion
/// by the directive module's item probe.
pub(super) struct TagMenuProbe {
    /// The owning item parsed with the token under the cursor removed;
    /// `None` when the remaining text is no capture item.
    pub(super) item: Option<EditorItemParse>,
    /// The token sits on a child line, which writes no task.
    pub(super) child_line: bool,
    /// Raw names of the other complete `%o:<name>` directives on the
    /// token's physical line, in typed order.
    pub(super) sibling_names: Vec<String>,
}

/// How a typed query matched one catalog entry, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TagMatch {
    /// The one-letter query is the tag's claimed accelerator.
    Accelerator,
    /// The query is the whole name.
    Exact,
    /// The name starts with the query.
    Prefix,
    /// A `_`, `-`, or `/` segment of the name starts with the query.
    Segment,
    /// The query occurs inside the name. Listed, never proof.
    Substring,
}

/// Match `query_lower` (already ASCII-lowercased, nonempty) against one
/// entry's name, ignoring ASCII case like catalog lookup.
pub(super) fn tag_match(
    entry: &TaskTagEntry,
    query_lower: &str,
) -> Option<TagMatch> {
    let name = entry.name.to_ascii_lowercase();
    let mut letters = query_lower.chars();
    if let (Some(letter), None) = (letters.next(), letters.next())
        && entry
            .accelerator
            .is_some_and(|claimed| claimed.eq_ignore_ascii_case(&letter))
    {
        return Some(TagMatch::Accelerator);
    }
    if name == query_lower {
        Some(TagMatch::Exact)
    } else if name.starts_with(query_lower) {
        Some(TagMatch::Prefix)
    } else if segment_starts(&name)
        .any(|start| name[start..].starts_with(query_lower))
    {
        Some(TagMatch::Segment)
    } else if name.contains(query_lower) {
        Some(TagMatch::Substring)
    } else {
        None
    }
}

/// Byte offsets where each `_`, `-`, or `/` segment after the first begins.
/// The name's own start is the prefix tier, not a segment.
pub(super) fn segment_starts(
    name_lower: &str,
) -> impl Iterator<Item = usize> + '_ {
    name_lower
        .char_indices()
        .filter(|(_, ch)| matches!(ch, '_' | '-' | '/'))
        .map(|(index, ch)| index + ch.len_utf8())
        .filter(|start| *start < name_lower.len())
}

/// The TAGS rows for `field`: listed catalog entries, filtered and ranked
/// by the typed query, each with the resolver's disabled reason.
/// `agent_present` runs at most once, and only when an enabled row would
/// add an agent request tag.
pub(super) fn rows(
    catalog: &TaskTagCatalog,
    field: &CompletionField,
    probe: &TagMenuProbe,
    agent_present: impl FnOnce() -> bool,
) -> Vec<TaskTagCandidate> {
    let query = field.query.to_ascii_lowercase();
    let mut ranked = catalog
        .entries()
        .iter()
        .filter(|entry| entry.listed)
        .enumerate()
        .filter_map(|(index, entry)| {
            if query.is_empty() {
                return Some((TagMatch::Exact, index, entry));
            }
            tag_match(entry, &query).map(|rank| (rank, index, entry))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, index, _)| (*rank, *index));

    let siblings = probe
        .sibling_names
        .iter()
        .filter_map(|name| catalog.lookup(name))
        .collect::<Vec<_>>();
    let mut agent_present = Some(agent_present);
    let mut agent_resolved = None;
    ranked
        .into_iter()
        .map(|(_, _, entry)| {
            let token = capture_language::task_tag_token(&entry.name);
            let disabled = resolver_refusal(entry, &token, probe, &siblings)
                .or_else(|| {
                    let request = agent_request_tag(entry)?;
                    let present = *agent_resolved.get_or_insert_with(|| {
                        agent_present.take().is_some_and(|f| f())
                    });
                    present.then(|| agent_tags::refusal_message(request))
                });
            // No trailing space: the tag ends the token, Return submits,
            // and a second tag starts after a typed space.
            let replacement = if disabled.is_some() {
                String::new()
            } else {
                token
            };
            TaskTagCandidate {
                tag: entry.tag.clone(),
                name: entry.name.clone(),
                summary: format!("Tag this task {}", entry.tag),
                description: entry.description.clone(),
                origin: entry.origin.as_str(),
                // The expansion pass sets the claimed letter or shortest
                // proving query (`auto_apply::decorate_task_tag`).
                accelerator: None,
                hue: entry.hue,
                disabled_reason: disabled,
                cursor_after: field.replacement.0 + replacement.len(),
                replacement,
            }
        })
        .collect()
}

/// The resolver's shape and conflict steps for writing `entry` with
/// `token` at the cursor: the child-line and new-task-only refusals, then
/// a duplicate or same-group conflict with a sibling `%o:` directive, then
/// a duplicate or conflict with a tag the line's text already carries.
fn resolver_refusal(
    entry: &TaskTagEntry,
    token: &str,
    probe: &TagMenuProbe,
    siblings: &[&TaskTagEntry],
) -> Option<String> {
    if probe.child_line {
        return Some(task_tag_policy::child_line_error(token));
    }
    let Some(item) = probe.item.as_ref() else {
        return Some(
            "Complete the capture item before choosing a task directive."
                .to_string(),
        );
    };
    if let Some(reason) =
        task_tag_policy::reject_editor_shape(item, token, Some(entry))
    {
        return Some(reason);
    }
    if siblings.iter().any(|sibling| sibling.name == entry.name) {
        return Some(capture_language::duplicate_task_tag_message(token));
    }
    if let Some(group) = entry.group
        && let Some(sibling) =
            siblings.iter().find(|sibling| sibling.group == Some(group))
    {
        return Some(task_tag_policy::group_conflict_error(
            token,
            &capture_language::task_tag_token(&sibling.name),
            group,
        ));
    }
    task_tag_policy::line_conflict(token, entry, &item.body)
        .map(|conflict| conflict.message)
}

/// The agent request family entry `entry` writes, if any: the tags agents
/// may not add.
fn agent_request_tag(
    entry: &TaskTagEntry,
) -> Option<&'static agent_tags::AgentRequestTag> {
    agent_tags::AGENT_REQUEST_TAGS
        .iter()
        .find(|request| request.tag.eq_ignore_ascii_case(&entry.tag))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::task_tags::{TaskTagGroup, TaskTagOrigin};

    fn entry(name: &str, accelerator: Option<char>) -> TaskTagEntry {
        TaskTagEntry {
            name: name.to_string(),
            tag: format!("#{name}"),
            description: String::new(),
            accelerator,
            origin: TaskTagOrigin::Config,
            group: None,
            hue: None,
            listed: true,
        }
    }

    #[test]
    fn matches_rank_accelerator_exact_prefix_segment_substring() {
        let agent = entry("agent", Some('a'));
        assert_eq!(tag_match(&agent, "a"), Some(TagMatch::Accelerator));
        assert_eq!(tag_match(&agent, "agent"), Some(TagMatch::Exact));
        assert_eq!(tag_match(&agent, "ag"), Some(TagMatch::Prefix));
        assert_eq!(tag_match(&agent, "gen"), Some(TagMatch::Substring));
        assert_eq!(tag_match(&agent, "x"), None);

        let plan = entry("agent_plan", None);
        assert_eq!(tag_match(&plan, "a"), Some(TagMatch::Prefix));
        assert_eq!(tag_match(&plan, "plan"), Some(TagMatch::Segment));
        assert_eq!(tag_match(&plan, "agent_p"), Some(TagMatch::Prefix));
        assert_eq!(tag_match(&plan, "lan"), Some(TagMatch::Substring));

        for name in ["work-deep", "work/deep"] {
            assert_eq!(
                tag_match(&entry(name, None), "deep"),
                Some(TagMatch::Segment),
                "{name}"
            );
        }
        // Matching ignores ASCII case on both sides.
        let mixed = entry("Waiting_On", Some('W'));
        assert_eq!(tag_match(&mixed, "w"), Some(TagMatch::Accelerator));
        assert_eq!(tag_match(&mixed, "on"), Some(TagMatch::Segment));
    }

    #[test]
    fn rows_rank_typed_queries_and_keep_catalog_order_within_a_rank() {
        let catalog = TaskTagCatalog::builtin();
        let probe = TagMenuProbe {
            item: None,
            child_line: true,
            sibling_names: Vec::new(),
        };
        let names = |query: &str| {
            let field = CompletionField {
                context: capture_language::CompletionContext::TaskTag,
                route: None,
                block_id: None,
                query: query.to_string(),
                replacement: (0, 3 + query.len()),
                bare_name: false,
            };
            rows(&catalog, &field, &probe, || false)
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(""),
            ["agent", "agent_plan", "agent_research", "off", "on", "hide"]
        );
        assert_eq!(names("a"), ["agent", "agent_plan", "agent_research"]);
        assert_eq!(names("o"), ["off", "on"]);
        assert_eq!(names("p"), ["agent_plan"]);
        assert_eq!(names("r"), ["agent_research"]);
        // An exact name drops the tags it does not match.
        assert_eq!(names("on"), ["on"]);
        // Substring rows list after every stronger rank.
        assert_eq!(
            names("e"),
            ["agent", "agent_plan", "agent_research", "hide"]
        );
        assert_eq!(names("zz"), Vec::<String>::new());
    }

    #[test]
    fn unlisted_entries_never_become_rows() {
        let mut off = entry("off", None);
        off.listed = false;
        off.group = Some(TaskTagGroup::Clock);
        let catalog =
            TaskTagCatalog::from_entries(vec![off, entry("offsite", None)]);
        let probe = TagMenuProbe {
            item: None,
            child_line: true,
            sibling_names: Vec::new(),
        };
        let field = CompletionField {
            context: capture_language::CompletionContext::TaskTag,
            route: None,
            block_id: None,
            query: "off".to_string(),
            replacement: (0, 6),
            bare_name: false,
        };
        let rows = rows(&catalog, &field, &probe, || false);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["offsite"]
        );
    }
}
