//! The reserved agent request family: `#agent`, `#agent_plan`, and
//! `#agent_research`.
//!
//! A family tag on a task line asks Bob's dispatch loop to hand that task to
//! a SASE agent. Capture treats each exact tag as a task tag, never a type
//! marker, the way it treats clock tags (`clock_tags`). Only the exact names
//! are reserved: `#agents` and `#agenda` stay ordinary type markers, and
//! unique-prefix type expansion and one-letter accelerators for other `a…`
//! types keep working.
//!
//! Agents cannot request agents. While `agent.name_env` resolves, every
//! writer that could add a family tag refuses through
//! [`refuse_added_for_agent`]. Removing a family tag stays allowed, because
//! `bob agents bind` consumes the tag from inside a launch's macro steps.

use crate::native::agent_signature;
use crate::native::clock_tags::{
    is_tag_right_boundary, mask_code_and_markdown_links,
};

/// One reserved request tag and the request mode it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AgentRequestTag {
    /// Canonical Obsidian spelling, `#` included.
    pub(crate) tag: &'static str,
    /// The request mode `bob agents requests` reports for the tag.
    pub(crate) mode: &'static str,
}

/// The canonical tag `%a` writes.
pub(crate) const AGENT_TAG: &str = "#agent";

/// The planning-agent request tag.
pub(crate) const AGENT_PLAN_TAG: &str = "#agent_plan";

/// The research-agent request tag.
pub(crate) const AGENT_RESEARCH_TAG: &str = "#agent_research";

/// The whole reserved family, in mode order. Later phases import this.
pub(crate) const AGENT_REQUEST_TAGS: &[AgentRequestTag] = &[
    AgentRequestTag {
        tag: AGENT_TAG,
        mode: "agent",
    },
    AgentRequestTag {
        tag: AGENT_PLAN_TAG,
        mode: "agent_plan",
    },
    AgentRequestTag {
        tag: AGENT_RESEARCH_TAG,
        mode: "agent_research",
    },
];

/// Machine-readable refusal code for an agent adding a family tag.
pub(crate) const AGENT_REQUEST_REFUSED: &str = "agent_request_refused";

/// Whether a type name is exactly one of the reserved request tags. Config,
/// type rename/split, and capture all reject these names as task types.
pub(crate) fn is_reserved_type_name(name: &str) -> bool {
    let key = crate::native::plan_budget::normalize_component(name);
    AGENT_REQUEST_TAGS
        .iter()
        .any(|entry| key == entry.tag.trim_start_matches('#'))
}

/// Match a capture-edge token with the same ASCII case and right punctuation
/// boundary rules as clock tags. `start` points at the `#`. Returns the end
/// of the matched tag; `#agents`, `#agent/x`, and `#agent-plan` never match.
pub(crate) fn capture_edge_tag_end(text: &str, start: usize) -> Option<usize> {
    let tail = text.get(start..)?;
    if !tail.starts_with('#') {
        return None;
    }
    let token_end = tail.find(char::is_whitespace).unwrap_or(tail.len());
    let token = &tail[..token_end];
    let matched = tag_at_token_start(token)?;
    Some(start + matched.tag.len())
}

/// The reserved tag that opens `token`, when the token is exactly that tag
/// plus optional closing punctuation.
fn tag_at_token_start(token: &str) -> Option<&'static AgentRequestTag> {
    AGENT_REQUEST_TAGS.iter().find(|entry| {
        token
            .get(..entry.tag.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(entry.tag))
            && token
                .get(entry.tag.len()..)
                .and_then(|rest| rest.chars().next())
                .is_none_or(is_tag_right_boundary)
    })
}

/// Every live family tag on one line, in line order. Matching follows the
/// vault read for clock tags: ASCII case-insensitive, whitespace on the left,
/// whitespace or closing punctuation on the right, and code spans and
/// Markdown links ignored.
pub(crate) fn line_tags(line: &str) -> Vec<&'static AgentRequestTag> {
    line_tag_spans(line)
        .into_iter()
        .map(|(_, _, entry)| entry)
        .collect()
}

/// [`line_tags`] with each tag's byte span (`#` through the tag's last
/// character, closing punctuation excluded), in line order. `bob agents
/// bind` uses the spans to consume the family from a task line.
pub(crate) fn line_tag_spans(
    line: &str,
) -> Vec<(usize, usize, &'static AgentRequestTag)> {
    let masked = mask_code_and_markdown_links(line);
    let mut found = Vec::new();
    let mut index = 0;
    while let Some(relative) = masked[index..].find('#') {
        let start = index + relative;
        let left_ok = masked[..start]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        let token_end = masked[start..]
            .find(char::is_whitespace)
            .map_or(masked.len(), |end| start + end);
        if left_ok
            && let Some(entry) = tag_at_token_start(&masked[start..token_end])
        {
            found.push((start, start + entry.tag.len(), entry));
        }
        index = start + 1;
    }
    found
}

/// Family tag counts for one Markdown file, per tag in
/// [`AGENT_REQUEST_TAGS`] order. `lines` counts every live tag; `task_lines`
/// counts only those on list task lines, so promoting a tagged bullet into a
/// task still counts as adding a request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FamilyTagCounts {
    lines: [usize; 3],
    task_lines: [usize; 3],
}

impl FamilyTagCounts {
    /// Count live family tags in note text, skipping YAML frontmatter and
    /// fenced code blocks.
    pub(crate) fn of_text(text: &str) -> Self {
        let mut counts = Self::default();
        let mut lines = text.lines().peekable();
        if lines.peek().is_some_and(|line| line.trim_end() == "---") {
            lines.next();
            for line in lines.by_ref() {
                if matches!(line.trim_end(), "---" | "...") {
                    break;
                }
            }
        }
        let mut fence: Option<&str> = None;
        for line in lines {
            let trimmed = line.trim_start();
            if let Some(open) = fence {
                if trimmed.starts_with(open) {
                    fence = None;
                }
                continue;
            }
            if trimmed.starts_with("```") {
                fence = Some("```");
                continue;
            }
            if trimmed.starts_with("~~~") {
                fence = Some("~~~");
                continue;
            }
            let tags = line_tags(line);
            if tags.is_empty() {
                continue;
            }
            let task = is_task_line(line);
            for entry in tags {
                let slot = AGENT_REQUEST_TAGS
                    .iter()
                    .position(|candidate| candidate.tag == entry.tag)
                    .unwrap_or(0);
                counts.lines[slot] += 1;
                if task {
                    counts.task_lines[slot] += 1;
                }
            }
        }
        counts
    }

    fn add(&mut self, other: &Self) {
        for slot in 0..AGENT_REQUEST_TAGS.len() {
            self.lines[slot] += other.lines[slot];
            self.task_lines[slot] += other.task_lines[slot];
        }
    }
}

/// A list task line, after any blockquote markers.
fn is_task_line(line: &str) -> bool {
    let mut rest = line.trim_start();
    while let Some(inner) = rest.strip_prefix('>') {
        rest = inner.trim_start();
    }
    crate::native::ref_tasks::task_mark(rest).is_some()
}

/// The first family tag a set of whole-file writes adds, comparing summed
/// counts before and after. Each pair is one file's `(before, after)` text;
/// a created file's `before` is empty. Moving a tagged task between files
/// adds nothing; creating one, or promoting a tagged bullet to a task, does.
pub(crate) fn first_added_tag<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<&'static AgentRequestTag> {
    let mut before = FamilyTagCounts::default();
    let mut after = FamilyTagCounts::default();
    for (old, new) in writes {
        if old == new {
            continue;
        }
        before.add(&FamilyTagCounts::of_text(old));
        after.add(&FamilyTagCounts::of_text(new));
    }
    AGENT_REQUEST_TAGS
        .iter()
        .enumerate()
        .find(|(slot, _)| {
            after.lines[*slot] > before.lines[*slot]
                || after.task_lines[*slot] > before.task_lines[*slot]
        })
        .map(|(_, entry)| entry)
}

/// The teaching refusal an agent sees when a write would add `entry`.
pub(crate) fn refusal_message(entry: &AgentRequestTag) -> String {
    format!(
        "agents cannot request agents — ask Bryan to add `{}`",
        entry.tag
    )
}

/// Refuse when an agent runs this command and the writes add a family tag.
/// The agent check loads config only after a write adds a tag, so human
/// writes pay one text scan and no config read.
pub(crate) fn refuse_added_for_agent<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(), String> {
    refuse_added_when(writes, || {
        let (signature, warnings) =
            agent_signature::resolve_agent_for_request();
        agent_signature::agent_present(signature.as_ref(), &warnings)
    })
}

/// [`refuse_added_for_agent`] for a writer that already resolved its
/// signer: `agent_present` runs only once a write adds a family tag.
pub(crate) fn refuse_added_when<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
    agent_present: impl FnOnce() -> bool,
) -> Result<(), String> {
    match first_added_tag(writes) {
        Some(entry) if agent_present() => Err(refusal_message(entry)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserves_exact_family_names_only() {
        for name in
            ["agent", "AGENT", "Agent_Plan", "agent_research", " agent "]
        {
            assert!(is_reserved_type_name(name), "{name}");
        }
        for name in [
            "a",
            "ag",
            "agen",
            "agents",
            "agenda",
            "agent plan",
            "agent-plan",
            "agent_planning",
            "admin",
        ] {
            assert!(!is_reserved_type_name(name), "{name}");
        }
    }

    #[test]
    fn edge_tags_match_with_clock_boundaries() {
        for (text, end) in [
            ("#agent", 6),
            ("#AGENT", 6),
            ("#agent.", 6),
            ("#agent) more", 6),
            ("#agent_plan", 11),
            ("#agent_research!", 15),
        ] {
            assert_eq!(capture_edge_tag_end(text, 0), Some(end), "{text}");
        }
        for text in [
            "#agents",
            "#agent/x",
            "#agent-plan",
            "#agent_planx",
            "#agenda",
            "#a",
            "agent",
        ] {
            assert_eq!(capture_edge_tag_end(text, 0), None, "{text}");
        }
    }

    #[test]
    fn line_tags_skip_code_links_and_glued_hashes() {
        let modes = |line: &str| {
            line_tags(line)
                .into_iter()
                .map(|entry| entry.mode)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            modes("- [ ] #task Fix it #agent #agent_plan."),
            ["agent", "agent_plan"]
        );
        assert!(modes("- [ ] #task Fix it `#agent`").is_empty());
        assert!(modes("see [x #agent](https://example.com)").is_empty());
        assert!(modes("page#agent #agents #agent/x").is_empty());
        assert_eq!(modes("#AGENT_RESEARCH"), ["agent_research"]);
    }

    #[test]
    fn counts_skip_frontmatter_and_fences() {
        let text = concat!(
            "---\n",
            "title: Fix #agent\n",
            "---\n",
            "- [ ] #task One #agent\n",
            "  - note #agent\n",
            "```\n",
            "- [ ] #task Code #agent\n",
            "```\n",
            "> - [ ] #task Quoted #agent_plan\n",
        );
        let counts = FamilyTagCounts::of_text(text);
        assert_eq!(counts.lines, [2, 1, 0]);
        assert_eq!(counts.task_lines, [1, 1, 0]);
    }

    #[test]
    fn added_tag_compares_summed_writes() {
        let tagged = "- [ ] #task Fix #agent ^fix\n";
        let plain = "- [ ] #task Fix ^fix\n";
        // A new tagged task adds a request.
        assert_eq!(
            first_added_tag([(plain, tagged)]).map(|entry| entry.tag),
            Some("#agent")
        );
        // Removing a tag, or moving a tagged task between notes, adds none.
        assert_eq!(first_added_tag([(tagged, plain)]), None);
        assert_eq!(first_added_tag([(tagged, ""), ("", tagged)]), None);
        // Promoting a tagged bullet to a task adds a request.
        let bullet = "- [ ] #task Parent\n  - run #agent_plan\n";
        let promoted = "- [ ] #task Parent\n  - [ ] #task run #agent_plan\n";
        assert_eq!(
            first_added_tag([(bullet, promoted)]).map(|entry| entry.tag),
            Some("#agent_plan")
        );
        // A tagged note bullet is still an added family tag.
        assert_eq!(
            first_added_tag([("", "- note #agent_research\n")])
                .map(|entry| entry.tag),
            Some("#agent_research")
        );
    }

    #[test]
    fn refusal_names_the_added_tag() {
        assert_eq!(
            refusal_message(&AGENT_REQUEST_TAGS[0]),
            "agents cannot request agents — ask Bryan to add `#agent`"
        );
    }
}
