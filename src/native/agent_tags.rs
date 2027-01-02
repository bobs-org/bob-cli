//! The reserved agent request family: live `#agent`, plus retired
//! `#agent_plan` and `#agent_research` spellings the v2 reader still
//! reports so the bridge can refuse them, and write protection for
//! task-owned `sase` blocks and the `agent_instructions` property.
//!
//! `#agent` on a task line asks Bob's dispatch loop to hand that task to
//! a SASE agent. The retired spellings stay recognizable with the same
//! matching rules so `bob agents requests` can surface their old `mode` as
//! a refusal signal, including when they come after `#agent`. Capture
//! treats each exact tag as a task tag, never a type marker, the way it
//! treats clock tags (`clock_tags`). Only the exact names are reserved:
//! `#agents` and `#agenda` stay ordinary type markers, and unique-prefix
//! type expansion and one-letter accelerators for other `a…` types keep
//! working.
//!
//! Agents cannot request agents or create, modify, delete, promote, demote,
//! or swap task-owned `sase` blocks (including malformed or empty direct
//! candidates, even on untagged tasks). Nor can they add, change, or remove a
//! note's `agent_instructions` ([`agent_instructions::touched_by`]): those are
//! Bryan's orders to every agent. While `agent.name_env` resolves, every
//! writer refuses through [`refuse_added_for_agent`] or
//! [`refuse_added_when_with_settings`]: capture, records, guarded task-edit
//! plans (task move, restore, merge, split, relate, ...), the shared
//! `vault_rewrite` and `host_catalog` transactions, `bob props update`, gaps,
//! Pomodoro naming, periods update and draft, and gcal and gkeep pulls.
//! Reopening a closed tagged task counts as adding a request tag. Unrelated
//! note edits, ordinary status transitions, exact whole-task relocations,
//! whole-note moves, removing a family tag, and legitimate `--origin dispatch`
//! consumption stay allowed without granting a block-edit bypass.

use std::{collections::HashMap, path::Path};

use crate::native::{
    agent_instructions, agent_signature,
    agents::links::{mask_code_spans, AGENT_LINK_GLYPH},
    clock_tags::{is_tag_right_boundary, live_hash_tokens},
    markdown::{self, split_line_ending, strictly_closed_frontmatter_end},
    note_tasks::{self, NoteTaskScan, NoteTaskSettings},
    sase_opener,
    task_close_fields::clear_close_fields,
    task_dependencies::opened_wikilink_spans,
    task_status_hooks::parse_tasks_settings,
};

/// One reserved request tag and the request mode it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AgentRequestTag {
    /// Canonical Obsidian spelling, `#` included.
    pub(crate) tag: &'static str,
    /// The request mode `bob agents requests` reports for the tag.
    pub(crate) mode: &'static str,
}

/// The canonical tag `%o:agent` writes.
pub(crate) const AGENT_TAG: &str = "#agent";

/// The planning-agent request tag.
pub(crate) const AGENT_PLAN_TAG: &str = "#agent_plan";

/// The research-agent request tag.
pub(crate) const AGENT_RESEARCH_TAG: &str = "#agent_research";

/// The whole reserved family, in mode order: the live `#agent` tag, then
/// retired spellings the v2 reader still reports. Later phases import this.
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

impl AgentRequestTag {
    /// Retired spellings kept so readers can refuse them.
    pub(crate) fn is_retired(self) -> bool {
        self.tag != AGENT_TAG
    }

    /// The recipe marker that replaces this retired tag.
    pub(crate) fn replacement_recipe(self) -> Option<&'static str> {
        match self.mode {
            "agent_plan" => Some("#plan"),
            "agent_research" => Some("#research_swarm"),
            _ => None,
        }
    }
}

/// Machine-readable refusal code for an agent adding a family tag, modifying
/// a task-owned `sase` block, or touching `agent_instructions`.
pub(crate) const AGENT_REQUEST_REFUSED: &str = "agent_request_refused";

/// Machine-readable code when bind would consume or infer a retired tag.
pub(crate) const RETIRED_AGENT_TAG: &str = "retired_agent_tag";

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
/// Markdown links ignored. Wikilinks are ignored too: a saved email's subject
/// is a link label, and a stranger's words must never start an agent.
pub(crate) fn line_tags(line: &str) -> Vec<&'static AgentRequestTag> {
    line_tag_spans(line)
        .into_iter()
        .map(|(_, _, entry)| entry)
        .collect()
}

/// [`line_tags`] with each tag's byte span (`#` through the tag's last
/// character, closing punctuation excluded), in line order. `bob agents
/// bind` uses the spans to consume live `#agent` from a task line.
pub(crate) fn line_tag_spans(
    line: &str,
) -> Vec<(usize, usize, &'static AgentRequestTag)> {
    let links = opened_wikilink_spans(line);
    live_hash_tokens(line)
        .into_iter()
        .filter(|(start, _)| {
            !links
                .iter()
                .any(|link| (link.open..link.end).contains(start))
        })
        .filter_map(|(start, end)| {
            tag_at_token_start(&line[start..end])
                .map(|entry| (start, start + entry.tag.len(), entry))
        })
        .collect()
}

/// `\#` before every tag [`line_tags`] would find in imported text, so typed
/// words never start an agent. Code, links, and wikilinks stay as typed.
///
/// A tag against a backtick or `[` counts too: the text that follows on the
/// finished line can close that span, and the reader blanks a closed one to
/// spaces. Text joined from several escaped parts needs escaping again.
pub(crate) fn escape_request_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let links = opened_wikilink_spans(line);
        let mut copied = 0;
        for (start, end) in live_hash_tokens(line) {
            let token = &line[start..end];
            let name = token.split(['`', '[']).next().unwrap_or(token);
            if tag_at_token_start(name).is_some()
                && !links
                    .iter()
                    .any(|link| (link.open..link.end).contains(&start))
            {
                out.push_str(&line[copied..start]);
                out.push('\\');
                copied = start;
            }
        }
        out.push_str(&line[copied..]);
    }
    out
}

/// The v2 `mode` for a task line: any retired family tag wins over
/// `#agent`, even when it comes second. Among retired tags, the first in
/// line order is the refusal signal.
pub(crate) fn request_mode(line: &str) -> Option<&'static str> {
    let tags = line_tags(line);
    tags.iter()
        .copied()
        .find(|entry| entry.is_retired())
        .or(tags.first().copied())
        .map(|entry| entry.mode)
}

/// The first retired family tag on `line`, in line order.
pub(crate) fn first_retired_tag(
    line: &str,
) -> Option<&'static AgentRequestTag> {
    line_tags(line).into_iter().find(|entry| entry.is_retired())
}

/// The retired request tag named without its leading `#`, if any.
pub(crate) fn retired_request_tag(
    name: &str,
) -> Option<&'static AgentRequestTag> {
    AGENT_REQUEST_TAGS.iter().find(|entry| {
        entry.is_retired() && entry.tag[1..].eq_ignore_ascii_case(name)
    })
}

/// Capture teaching for a retired request tag. The recipe payload follows
/// the active `#agent` tag and is deliberately not synthesized as an edit.
pub(crate) fn retired_capture_message(entry: &AgentRequestTag) -> String {
    match entry.replacement_recipe() {
        Some(recipe) => format!(
            "`{}` is retired — write `%o:agent %sase: {recipe}`",
            entry.tag
        ),
        None => format!("`{}` is retired", entry.tag),
    }
}

/// Teaching refusal when bind would consume or infer a retired tag.
pub(crate) fn retired_bind_message(entry: &AgentRequestTag) -> String {
    match entry.replacement_recipe() {
        Some(recipe) => format!(
            "{} is retired — bind cannot consume it. Replace it with #agent \
             and add a bare sase block containing {recipe}",
            entry.tag
        ),
        None => format!("{} is retired — bind cannot consume it", entry.tag),
    }
}

/// Family tag counts for one Markdown file, per tag in
/// [`AGENT_REQUEST_TAGS`] order. `lines` counts every live tag; `task_lines`
/// counts only those on list task lines, so promoting a tagged bullet into a
/// task still counts as adding a request; `open_task_lines` counts only
/// those on task lines that are not Done or Cancelled, so reopening a
/// closed tagged task (`task restore --reopen`, a toggle) counts too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FamilyTagCounts {
    lines: [usize; 3],
    task_lines: [usize; 3],
    open_task_lines: [usize; 3],
}

impl FamilyTagCounts {
    /// Count live family tags in note text, skipping YAML frontmatter and
    /// fenced code blocks.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn of_text(text: &str) -> Self {
        let settings = default_task_settings();
        let scan = note_tasks::scan(text, &settings);
        Self::of_scan(text, &scan)
    }

    fn of_scan(text: &str, scan: &NoteTaskScan) -> Self {
        let mut counts = Self::default();
        if text.is_empty() {
            return counts;
        }
        // This guard also protects quoted tags, and accepts the YAML
        // document terminator "..." as well as "---".
        let lines: Vec<&str> = text
            .split_inclusive('\n')
            .map(|segment| split_line_ending(segment).0)
            .collect();
        let start =
            if lines.first().is_some_and(|line| line.trim_end() == "---") {
                lines
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(_, line)| matches!(line.trim_end(), "---" | "..."))
                    .map_or(lines.len(), |(i, _)| i + 1)
            } else {
                0
            };
        let fallback_fenced = (start > 0
            && lines[start - 1].trim_end() == "..."
            && strictly_closed_frontmatter_end(&lines).is_some())
        .then(|| markdown::fenced_lines(&lines, start..lines.len()));
        for (i, &line) in lines.iter().enumerate().skip(start) {
            let is_fenced = match &fallback_fenced {
                Some(fenced) => fenced.contains(&i),
                None => scan
                    .markdown
                    .lines
                    .get(i)
                    .is_some_and(|info| info.fence.is_some()),
            };
            if is_fenced {
                continue;
            }
            let tags = line_tags(line);
            if tags.is_empty() {
                continue;
            }
            let mark = task_line_mark(line);
            for entry in tags {
                let slot = AGENT_REQUEST_TAGS
                    .iter()
                    .position(|candidate| candidate.tag == entry.tag)
                    .unwrap_or(0);
                counts.lines[slot] += 1;
                if let Some(mark) = mark {
                    counts.task_lines[slot] += 1;
                    if !is_closed_mark(mark) {
                        counts.open_task_lines[slot] += 1;
                    }
                }
            }
        }
        counts
    }

    fn add(&mut self, other: &Self) {
        for slot in 0..AGENT_REQUEST_TAGS.len() {
            self.lines[slot] += other.lines[slot];
            self.task_lines[slot] += other.task_lines[slot];
            self.open_task_lines[slot] += other.open_task_lines[slot];
        }
    }
}

/// The checkbox mark of a list task line, after any blockquote markers.
fn task_line_mark(line: &str) -> Option<char> {
    let mut rest = line.trim_start();
    while let Some(inner) = rest.strip_prefix('>') {
        rest = inner.trim_start();
    }
    crate::native::ref_tasks::task_mark(rest)
}

/// Done (`x`/`X`) and Cancelled (`-`) never list as requests. Every other
/// mark, custom ones included, may, so the scan treats it as open.
fn is_closed_mark(mark: char) -> bool {
    matches!(mark, 'x' | 'X' | '-')
}

fn default_task_settings() -> NoteTaskSettings {
    parse_tasks_settings(Path::new(""), None)
}

fn added_tag_from_counts(
    before: &FamilyTagCounts,
    after: &FamilyTagCounts,
) -> Option<&'static AgentRequestTag> {
    AGENT_REQUEST_TAGS
        .iter()
        .enumerate()
        .find(|(slot, _)| {
            after.lines[*slot] > before.lines[*slot]
                || after.task_lines[*slot] > before.task_lines[*slot]
                || after.open_task_lines[*slot] > before.open_task_lines[*slot]
        })
        .map(|(_, entry)| entry)
}

/// The first family tag a set of whole-file writes adds, comparing summed
/// counts before and after. Each pair is one file's `(before, after)` text;
/// a created file's `before` is empty. Moving a tagged task between files
/// adds nothing; creating one, promoting a tagged bullet to a task, or
/// reopening a closed tagged task does.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn first_added_tag<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<&'static AgentRequestTag> {
    let settings = default_task_settings();
    let mut before = FamilyTagCounts::default();
    let mut after = FamilyTagCounts::default();
    for (old, new) in writes {
        if old == new {
            continue;
        }
        if !old.is_empty() {
            let scan = note_tasks::scan(old, &settings);
            before.add(&FamilyTagCounts::of_scan(old, &scan));
        }
        if !new.is_empty() {
            let scan = note_tasks::scan(new, &settings);
            after.add(&FamilyTagCounts::of_scan(new, &scan));
        }
    }
    added_tag_from_counts(&before, &after)
}

/// Whether a write target is a Markdown note, the only file kind the family
/// scan reads. Shared transaction boundaries filter their writes with it.
pub(crate) fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// The teaching refusal an agent sees when a write would add `entry`.
pub(crate) fn refusal_message(entry: &AgentRequestTag) -> String {
    format!(
        "agents cannot request agents — ask Bryan to add `{}`",
        entry.tag
    )
}

/// What changed on task-owned `sase` blocks across a write set. Never carries
/// recipe text or task line text so secrets/instructions cannot leak into
/// refusal errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaseBlockViolation {
    Added,
    Modified,
    Removed,
    MovedBetweenTasks,
}

impl SaseBlockViolation {
    fn message(self) -> String {
        match self {
            Self::Added => {
                "agents cannot add a task `sase` block — ask Bryan to edit the recipe"
                    .to_owned()
            }
            Self::Modified => {
                "agents cannot modify a task `sase` block — ask Bryan to edit the recipe"
                    .to_owned()
            }
            Self::Removed => {
                "agents cannot remove a task `sase` block — ask Bryan to edit the recipe"
                    .to_owned()
            }
            Self::MovedBetweenTasks => {
                "agents cannot move a task `sase` block between tasks — ask Bryan to edit the recipe"
                    .to_owned()
            }
        }
    }
}

enum WriteViolation {
    AddedTag(&'static AgentRequestTag),
    SaseBlock(SaseBlockViolation),
    AgentInstructions,
}

impl WriteViolation {
    fn message(self) -> String {
        match self {
            Self::AddedTag(entry) => refusal_message(entry),
            Self::SaseBlock(violation) => violation.message(),
            // Never the instruction text itself: refusals end up in logs.
            Self::AgentInstructions => format!(
                "agents cannot change `{}` — ask Bryan to edit it",
                agent_instructions::PROPERTY
            ),
        }
    }
}

#[derive(Debug, Clone)]
struct OwnerRecord<'a> {
    file_idx: usize,
    line_index: usize,
    raw_line: &'a str,
    whole_block: &'a str,
    block_id: Option<String>,
    fences: Vec<&'a str>,
    status_key: String,
    dispatch_key: Option<String>,
}

fn collect_owners<'a>(
    contents: &'a str,
    scan: &NoteTaskScan,
    file_idx: usize,
    out: &mut Vec<OwnerRecord<'a>>,
) {
    if contents.is_empty() {
        return;
    }
    let segments: Vec<&'a str> = contents.split_inclusive('\n').collect();
    let mut line_starts = Vec::with_capacity(segments.len());
    let mut offset = 0;
    for segment in &segments {
        line_starts.push(offset);
        offset += segment.len();
    }
    for task in scan.tasks() {
        let raw_line = segments
            .get(task.line_index)
            .map(|segment| split_line_ending(segment).0)
            .unwrap_or("");
        let start = line_starts.get(task.line_index).copied().unwrap_or(0);
        let end = task.block_end.max(start).min(contents.len());
        let whole_block = split_line_ending(&contents[start..end]).0;
        let fences: Vec<&'a str> = scan
            .sase_fences(task.line_index)
            .map(|fence| split_line_ending(&contents[fence.bytes.clone()]).0)
            .collect();
        let block_id = task.block_id.clone();
        let status_key = status_normalized_key(raw_line);
        let dispatch_key = dispatch_consumed_key(raw_line, block_id.as_deref());
        out.push(OwnerRecord {
            file_idx,
            line_index: task.line_index,
            raw_line,
            whole_block,
            block_id,
            fences,
            status_key,
            dispatch_key,
        });
    }
}

/// Normalize a task line across ordinary checkbox transitions and close
/// metadata (`[completion::]`, `[cancelled::]`, `[closed_at::]`), keeping
/// leading indentation, `#task` filter, tags, description words, and any
/// trailing `^block_id`.
fn status_normalized_key(raw_line: &str) -> String {
    let indent_end = raw_line
        .find(|c: char| !c.is_whitespace())
        .unwrap_or(raw_line.len());
    let indent = &raw_line[..indent_end];
    let rest = &raw_line[indent_end..];
    let Some(after_open) = rest.strip_prefix("- [") else {
        return raw_line.to_owned();
    };
    let mut chars = after_open.chars();
    let Some(mark) = chars.next() else {
        return raw_line.to_owned();
    };
    let after_mark = &after_open[mark.len_utf8()..];
    let Some(body) = after_mark.strip_prefix("] ") else {
        return raw_line.to_owned();
    };
    let cleaned = clear_close_fields(body);
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    format!("{indent}- [ ] {}", words.join(" "))
}

/// Strip `#agent*` family tags and any `[[...|🤖 ...]]` agent wikilinks (plus
/// trailing `^id` if present), returning whether the line is an eligible
/// pre-dispatch (`has_family_tag && no block_id`) or post-dispatch (`no
/// family_tag && has_agent_link`) key.
fn dispatch_consumed_key(
    raw_line: &str,
    block_id: Option<&str>,
) -> Option<String> {
    let tags = line_tag_spans(raw_line);
    let (without_links, has_link) = strip_any_agent_wikilinks(raw_line);
    if block_id.is_none() && !tags.is_empty() {
        let mut without_tags = String::with_capacity(raw_line.len());
        let mut cursor = 0;
        for (start, end, _) in tags {
            let mut cut = start;
            if cut > cursor && raw_line[..cut].ends_with([' ', '\t']) {
                cut -= 1;
            }
            without_tags.push_str(&raw_line[cursor..cut]);
            cursor = end;
        }
        without_tags.push_str(&raw_line[cursor..]);
        let (cleaned, _) = strip_any_agent_wikilinks(&without_tags);
        return Some(status_normalized_key(&cleaned));
    }
    if tags.is_empty() && has_link {
        let without_id = strip_trailing_block_id(&without_links, block_id);
        return Some(status_normalized_key(&without_id));
    }
    None
}

fn strip_trailing_block_id(line: &str, block_id: Option<&str>) -> String {
    let Some(id) = block_id else {
        return line.to_owned();
    };
    let trimmed = line.trim_end();
    if let Some(before) = trimmed.strip_suffix(&format!("^{id}"))
        && (before.is_empty() || before.ends_with([' ', '\t']))
    {
        return before.trim_end().to_owned();
    }
    line.to_owned()
}

fn strip_any_agent_wikilinks(line: &str) -> (String, bool) {
    if !line.contains("[[") || !line.contains(AGENT_LINK_GLYPH) {
        return (line.to_owned(), false);
    }
    let masked = mask_code_spans(line);
    let mut spans = Vec::new();
    let mut offset = 0;
    while let Some(open) = masked[offset..].find("[[").map(|at| offset + at) {
        let Some(close) = masked[open + 2..].find("]]").map(|at| open + 2 + at)
        else {
            break;
        };
        let inner = &line[open + 2..close];
        let embed = open > 0 && line[..open].ends_with('!');
        if !embed
            && let Some((_, alias)) = inner.split_once('|')
            && alias.trim_start().starts_with(AGENT_LINK_GLYPH)
        {
            spans.push((open, close + 2));
        }
        offset = close + 2;
    }
    if spans.is_empty() {
        return (line.to_owned(), false);
    }
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    for (start, end) in spans {
        let mut cut = start;
        if cut > cursor && line[..cut].ends_with([' ', '\t']) {
            cut -= 1;
        }
        out.push_str(&line[cursor..cut]);
        cursor = end;
    }
    out.push_str(&line[cursor..]);
    (out, true)
}

fn classify_mismatch(
    before_fences: &[&str],
    after_fences: &[&str],
) -> SaseBlockViolation {
    match (before_fences.is_empty(), after_fences.is_empty()) {
        (true, false) => SaseBlockViolation::Added,
        (false, true) => SaseBlockViolation::Removed,
        _ => SaseBlockViolation::Modified,
    }
}

fn check_owners_sase_blocks(
    before_owners: &[OwnerRecord<'_>],
    after_owners: &[OwnerRecord<'_>],
) -> Result<(), SaseBlockViolation> {
    if before_owners.iter().all(|owner| owner.fences.is_empty())
        && after_owners.iter().all(|owner| owner.fences.is_empty())
    {
        return Ok(());
    }

    let mut b_matched = vec![false; before_owners.len()];
    let mut a_matched = vec![false; after_owners.len()];

    // Pass 1: Unique ^block_id identity across the whole changed set.
    let mut before_id_counts: HashMap<&str, usize> = HashMap::new();
    for owner in before_owners {
        if let Some(id) = owner.block_id.as_deref() {
            *before_id_counts.entry(id).or_default() += 1;
        }
    }
    let mut after_id_counts: HashMap<&str, usize> = HashMap::new();
    for owner in after_owners {
        if let Some(id) = owner.block_id.as_deref() {
            *after_id_counts.entry(id).or_default() += 1;
        }
    }

    let mut after_unique_by_id: HashMap<&str, usize> = HashMap::new();
    for (a_idx, owner) in after_owners.iter().enumerate() {
        if let Some(id) = owner.block_id.as_deref()
            && after_id_counts.get(id).copied() == Some(1)
        {
            after_unique_by_id.insert(id, a_idx);
        }
    }

    for (b_idx, b) in before_owners.iter().enumerate() {
        let Some(id) = b.block_id.as_deref() else {
            continue;
        };
        if before_id_counts.get(id).copied() != Some(1) {
            continue;
        }
        match after_id_counts.get(id).copied().unwrap_or(0) {
            1 => {
                let a_idx = after_unique_by_id[id];
                b_matched[b_idx] = true;
                a_matched[a_idx] = true;
                if b.fences != after_owners[a_idx].fences {
                    return Err(classify_mismatch(
                        &b.fences,
                        &after_owners[a_idx].fences,
                    ));
                }
            }
            0 => {
                if !b.fences.is_empty() {
                    return Err(SaseBlockViolation::Removed);
                }
                b_matched[b_idx] = true;
            }
            _ => {}
        }
    }

    for (a_idx, a) in after_owners.iter().enumerate() {
        if a_matched[a_idx] {
            continue;
        }
        if let Some(id) = a.block_id.as_deref()
            && after_id_counts.get(id).copied() == Some(1)
            && before_id_counts.get(id).copied().unwrap_or(0) == 0
            && a.fences.is_empty()
        {
            a_matched[a_idx] = true;
        }
    }

    // Pass 2: Same-file unique exact task line match (for id-less or ambiguous
    // owners that stayed in their file).
    let mut same_file_b: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    for (b_idx, b) in before_owners.iter().enumerate() {
        if !b_matched[b_idx] {
            same_file_b
                .entry((b.file_idx, b.raw_line))
                .or_default()
                .push(b_idx);
        }
    }
    let mut same_file_a: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    for (a_idx, a) in after_owners.iter().enumerate() {
        if !a_matched[a_idx] {
            same_file_a
                .entry((a.file_idx, a.raw_line))
                .or_default()
                .push(a_idx);
        }
    }
    for (key, b_indices) in &same_file_b {
        if b_indices.len() != 1 {
            continue;
        }
        if let Some(a_indices) = same_file_a.get(key)
            && a_indices.len() == 1
        {
            let b_idx = b_indices[0];
            let a_idx = a_indices[0];
            b_matched[b_idx] = true;
            a_matched[a_idx] = true;
            if before_owners[b_idx].fences != after_owners[a_idx].fences {
                return Err(classify_mismatch(
                    &before_owners[b_idx].fences,
                    &after_owners[a_idx].fences,
                ));
            }
        }
    }

    // Pass 3a: Same-file monotonic whole-block LCS for duplicate raw lines in
    // the same file. Catches swaps between identical id-less/ambiguous lines.
    for (key, b_indices) in &same_file_b {
        let Some(a_indices) = same_file_a.get(key) else {
            continue;
        };
        if b_indices.iter().all(|&i| b_matched[i])
            || a_indices.iter().all(|&i| a_matched[i])
        {
            continue;
        }
        let b_rem: Vec<usize> = b_indices
            .iter()
            .copied()
            .filter(|&i| !b_matched[i])
            .collect();
        let a_rem: Vec<usize> = a_indices
            .iter()
            .copied()
            .filter(|&i| !a_matched[i])
            .collect();
        let lcs = whole_block_lcs(&b_rem, &a_rem, before_owners, after_owners);
        let group_has_sase =
            b_rem.iter().any(|&i| !before_owners[i].fences.is_empty())
                || a_rem.iter().any(|&i| !after_owners[i].fences.is_empty());
        let mut b_lcs_used = vec![false; b_rem.len()];
        let mut a_lcs_used = vec![false; a_rem.len()];
        for &(bi, ai) in &lcs {
            b_lcs_used[bi] = true;
            a_lcs_used[ai] = true;
            b_matched[b_rem[bi]] = true;
            a_matched[a_rem[ai]] = true;
        }
        if group_has_sase {
            for (bi, &b_idx) in b_rem.iter().enumerate() {
                if b_lcs_used[bi] {
                    continue;
                }
                for (ai, &a_idx) in a_rem.iter().enumerate() {
                    if a_lcs_used[ai] {
                        continue;
                    }
                    if before_owners[b_idx].whole_block
                        == after_owners[a_idx].whole_block
                    {
                        return Err(SaseBlockViolation::MovedBetweenTasks);
                    }
                }
            }
        }
        let b_left: Vec<usize> = b_rem
            .iter()
            .enumerate()
            .filter_map(|(bi, &idx)| (!b_lcs_used[bi]).then_some(idx))
            .collect();
        let a_left: Vec<usize> = a_rem
            .iter()
            .enumerate()
            .filter_map(|(ai, &idx)| (!a_lcs_used[ai]).then_some(idx))
            .collect();
        if !b_left.is_empty() && b_left.len() == a_left.len() {
            for (b_idx, a_idx) in b_left.into_iter().zip(a_left) {
                b_matched[b_idx] = true;
                a_matched[a_idx] = true;
                if before_owners[b_idx].fences != after_owners[a_idx].fences {
                    return Err(classify_mismatch(
                        &before_owners[b_idx].fences,
                        &after_owners[a_idx].fences,
                    ));
                }
            }
        }
    }

    // Pass 3b: Cross-file unique unchanged raw_line, then verified whole-task
    // moves across files.
    let mut global_b_lines: HashMap<&str, Vec<usize>> = HashMap::new();
    for (b_idx, b) in before_owners.iter().enumerate() {
        if !b_matched[b_idx] {
            global_b_lines.entry(b.raw_line).or_default().push(b_idx);
        }
    }
    let mut global_a_lines: HashMap<&str, Vec<usize>> = HashMap::new();
    for (a_idx, a) in after_owners.iter().enumerate() {
        if !a_matched[a_idx] {
            global_a_lines.entry(a.raw_line).or_default().push(a_idx);
        }
    }
    for (line, b_indices) in &global_b_lines {
        if b_indices.len() == 1
            && let Some(a_indices) = global_a_lines.get(line)
            && a_indices.len() == 1
        {
            let b_idx = b_indices[0];
            let a_idx = a_indices[0];
            b_matched[b_idx] = true;
            a_matched[a_idx] = true;
            if before_owners[b_idx].fences != after_owners[a_idx].fences {
                return Err(classify_mismatch(
                    &before_owners[b_idx].fences,
                    &after_owners[a_idx].fences,
                ));
            }
        }
    }

    // Cross-file exact whole-task move when multiple identical lines moved.
    for (b_idx, b) in before_owners.iter().enumerate() {
        if b_matched[b_idx] {
            continue;
        }
        if let Some(a_idx) =
            after_owners.iter().enumerate().position(|(i, a)| {
                !a_matched[i]
                    && a.file_idx != b.file_idx
                    && a.raw_line == b.raw_line
                    && a.whole_block == b.whole_block
            })
        {
            b_matched[b_idx] = true;
            a_matched[a_idx] = true;
        }
    }

    // Pass 4a: Unambiguous status transitions (same-file first, then cross-file).
    match_by_unique_key(
        before_owners,
        after_owners,
        &mut b_matched,
        &mut a_matched,
        true,
        |owner| Some(owner.status_key.as_str()),
    )?;
    match_by_unique_key(
        before_owners,
        after_owners,
        &mut b_matched,
        &mut a_matched,
        false,
        |owner| Some(owner.status_key.as_str()),
    )?;

    // Pass 4b: Legitimate `--origin dispatch` consumption on id-less tasks
    // (same-file first, then cross-file).
    match_by_unique_key(
        before_owners,
        after_owners,
        &mut b_matched,
        &mut a_matched,
        true,
        |owner| owner.dispatch_key.as_deref(),
    )?;
    match_by_unique_key(
        before_owners,
        after_owners,
        &mut b_matched,
        &mut a_matched,
        false,
        |owner| owner.dispatch_key.as_deref(),
    )?;

    // Pass 4c: Task-move ID collision rename (`^id` -> `^id-N`) when `^id`
    // was ambiguous in `before`.
    for (b_idx, b) in before_owners.iter().enumerate() {
        if b_matched[b_idx] {
            continue;
        }
        let Some(b_id) = b.block_id.as_deref() else {
            continue;
        };
        if before_id_counts.get(b_id).copied().unwrap_or(0) <= 1 {
            continue;
        }
        let b_no_id = strip_trailing_block_id(b.raw_line, Some(b_id));
        let b_key = status_normalized_key(&b_no_id);
        let candidates: Vec<usize> = after_owners
            .iter()
            .enumerate()
            .filter(|(i, a)| {
                !a_matched[*i]
                    && a.block_id.as_deref().is_some_and(|a_id| {
                        before_id_counts.get(a_id).copied().unwrap_or(0) == 0
                            && is_collision_renamed_id(b_id, a_id)
                    })
                    && status_normalized_key(&strip_trailing_block_id(
                        a.raw_line,
                        a.block_id.as_deref(),
                    )) == b_key
            })
            .map(|(i, _)| i)
            .collect();
        if candidates.len() == 1 {
            let a_idx = candidates[0];
            b_matched[b_idx] = true;
            a_matched[a_idx] = true;
            if b.fences != after_owners[a_idx].fences {
                return Err(classify_mismatch(
                    &b.fences,
                    &after_owners[a_idx].fences,
                ));
            }
        }
    }

    // Pass 5: Any remaining unmatched task carrying a `sase` block means a
    // block was removed/demoted or created/promoted.
    for (b_idx, b) in before_owners.iter().enumerate() {
        if !b_matched[b_idx] && !b.fences.is_empty() {
            return Err(SaseBlockViolation::Removed);
        }
    }
    for (a_idx, a) in after_owners.iter().enumerate() {
        if !a_matched[a_idx] && !a.fences.is_empty() {
            return Err(SaseBlockViolation::Added);
        }
    }
    Ok(())
}

fn is_collision_renamed_id(before_id: &str, after_id: &str) -> bool {
    let Some(rest) = after_id.strip_prefix(before_id) else {
        return false;
    };
    let Some(digits) = rest.strip_prefix('-') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn match_by_unique_key<'a>(
    before_owners: &'a [OwnerRecord<'a>],
    after_owners: &'a [OwnerRecord<'a>],
    b_matched: &mut [bool],
    a_matched: &mut [bool],
    same_file_only: bool,
    key_of: impl Fn(&'a OwnerRecord<'a>) -> Option<&'a str>,
) -> Result<(), SaseBlockViolation> {
    let mut b_groups: HashMap<(usize, &'a str), Vec<usize>> = HashMap::new();
    for (b_idx, b) in before_owners.iter().enumerate() {
        if !b_matched[b_idx]
            && let Some(key) = key_of(b)
        {
            let scope = if same_file_only { b.file_idx } else { 0 };
            b_groups.entry((scope, key)).or_default().push(b_idx);
        }
    }
    let mut a_groups: HashMap<(usize, &'a str), Vec<usize>> = HashMap::new();
    for (a_idx, a) in after_owners.iter().enumerate() {
        if !a_matched[a_idx]
            && let Some(key) = key_of(a)
        {
            let scope = if same_file_only { a.file_idx } else { 0 };
            a_groups.entry((scope, key)).or_default().push(a_idx);
        }
    }
    for (key, b_indices) in b_groups {
        if b_indices.len() != 1 {
            continue;
        }
        if let Some(a_indices) = a_groups.get(&key)
            && a_indices.len() == 1
        {
            let b_idx = b_indices[0];
            let a_idx = a_indices[0];
            b_matched[b_idx] = true;
            a_matched[a_idx] = true;
            if before_owners[b_idx].fences != after_owners[a_idx].fences {
                return Err(classify_mismatch(
                    &before_owners[b_idx].fences,
                    &after_owners[a_idx].fences,
                ));
            }
        }
    }
    Ok(())
}

fn whole_block_lcs(
    b_indices: &[usize],
    a_indices: &[usize],
    before_owners: &[OwnerRecord<'_>],
    after_owners: &[OwnerRecord<'_>],
) -> Vec<(usize, usize)> {
    let m = b_indices.len();
    let n = a_indices.len();
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if before_owners[b_indices[i]].whole_block
                == after_owners[a_indices[j]].whole_block
            {
                1 + dp[i + 1][j + 1]
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < m && j < n {
        if before_owners[b_indices[i]].whole_block
            == after_owners[a_indices[j]].whole_block
        {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

fn evaluate_writes<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
    settings: &NoteTaskSettings,
) -> Option<WriteViolation> {
    let mut before_tags = FamilyTagCounts::default();
    let mut after_tags = FamilyTagCounts::default();
    let mut before_owners = Vec::new();
    let mut after_owners = Vec::new();
    let writes: Vec<(&str, &str)> = writes.into_iter().collect();

    for (file_idx, &(old, new)) in writes.iter().enumerate() {
        if old == new {
            continue;
        }
        if !old.is_empty() {
            let scan = note_tasks::scan(old, settings);
            before_tags.add(&FamilyTagCounts::of_scan(old, &scan));
            collect_owners(old, &scan, file_idx, &mut before_owners);
        }
        if !new.is_empty() {
            let scan = note_tasks::scan(new, settings);
            after_tags.add(&FamilyTagCounts::of_scan(new, &scan));
            collect_owners(new, &scan, file_idx, &mut after_owners);
        }
    }

    if let Some(entry) = added_tag_from_counts(&before_tags, &after_tags) {
        return Some(WriteViolation::AddedTag(entry));
    }
    if let Err(violation) =
        check_owners_sase_blocks(&before_owners, &after_owners)
    {
        return Some(WriteViolation::SaseBlock(violation));
    }
    agent_instructions::touched_by(writes)
        .then_some(WriteViolation::AgentInstructions)
}

/// Refuse when an agent runs this command and the writes add a family tag,
/// create, modify, delete, promote, demote, or swap a task-owned `sase`
/// block, or touch `agent_instructions`. The agent check loads config only
/// after a violation is detected, so human writes pay one text scan and no
/// config read.
pub(crate) fn refuse_added_for_agent<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(), String> {
    refuse_added_for_agent_with_settings(writes, &default_task_settings())
}

/// [`refuse_added_for_agent`] using explicit vault `NoteTaskSettings`.
pub(crate) fn refuse_added_for_agent_with_settings<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
    settings: &NoteTaskSettings,
) -> Result<(), String> {
    refuse_added_when_with_settings(writes, settings, || {
        let (signature, warnings) =
            agent_signature::resolve_agent_for_request();
        agent_signature::agent_present(signature.as_ref(), &warnings)
    })
}

/// [`refuse_added_for_agent`] for a writer that already resolved its
/// signer: `agent_present` runs only once a violation is detected.
#[cfg(test)]
pub(crate) fn refuse_added_when<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
    agent_present: impl FnOnce() -> bool,
) -> Result<(), String> {
    refuse_added_when_with_settings(
        writes,
        &default_task_settings(),
        agent_present,
    )
}

/// [`refuse_added_when`] using explicit vault `NoteTaskSettings`.
pub(crate) fn refuse_added_when_with_settings<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
    settings: &NoteTaskSettings,
    agent_present: impl FnOnce() -> bool,
) -> Result<(), String> {
    match evaluate_writes(writes, settings) {
        Some(violation) if agent_present() => Err(violation.message()),
        _ => Ok(()),
    }
}

/// Verify that a dispatch or direct writer preserved every task-owned
/// `sase` block across `writes`. Unlike [`refuse_added_for_agent`], this
/// invariant holds unconditionally regardless of `agent.name_env`.
pub(crate) fn check_sase_block_preservation<'a>(
    writes: impl IntoIterator<Item = (&'a str, &'a str)>,
    settings: &NoteTaskSettings,
) -> Result<(), String> {
    let mut before_owners = Vec::new();
    let mut after_owners = Vec::new();
    for (file_idx, (old, new)) in writes.into_iter().enumerate() {
        if old == new {
            continue;
        }
        if !old.is_empty() {
            let scan = note_tasks::scan(old, settings);
            collect_owners(old, &scan, file_idx, &mut before_owners);
        }
        if !new.is_empty() {
            let scan = note_tasks::scan(new, settings);
            collect_owners(new, &scan, file_idx, &mut after_owners);
        }
    }
    check_owners_sase_blocks(&before_owners, &after_owners)
        .map_err(SaseBlockViolation::message)
}

/// Variant of [`check_sase_block_preservation`] for direct writers (`anchor`,
/// `bind`) that may mint a trailing `^block_id` onto `anchored_line`
/// without altering any `sase` block.
pub(crate) fn check_sase_block_preservation_with_anchor(
    before: &str,
    after: &str,
    anchored_line: Option<usize>,
    settings: &NoteTaskSettings,
) -> Result<(), String> {
    if before == after {
        return Ok(());
    }
    let before_scan = note_tasks::scan(before, settings);
    let after_scan = note_tasks::scan(after, settings);
    let mut before_owners = Vec::new();
    let mut after_owners = Vec::new();
    collect_owners(before, &before_scan, 0, &mut before_owners);
    collect_owners(after, &after_scan, 0, &mut after_owners);
    if let Some(target_line) = anchored_line
        && let (Some(b), Some(a)) = (
            before_owners
                .iter_mut()
                .find(|owner| owner.line_index == target_line),
            after_owners
                .iter_mut()
                .find(|owner| owner.line_index == target_line),
        )
        && b.block_id.is_none()
        && a.block_id.is_some()
        && b.raw_line.trim_end()
            == strip_trailing_block_id(a.raw_line, a.block_id.as_deref())
                .trim_end()
    {
        if b.fences != a.fences {
            return Err(classify_mismatch(&b.fences, &a.fences).message());
        }
        a.block_id = None;
        a.raw_line = b.raw_line;
        a.whole_block = b.whole_block;
        a.fences = b.fences.clone();
        a.status_key = b.status_key.clone();
    }
    check_owners_sase_blocks(&before_owners, &after_owners)
        .map_err(SaseBlockViolation::message)
}

/// Variant of [`check_sase_block_preservation`] for the one writer that picks
/// a machine: the block of the task on `placed_line` may say `machine` where
/// it said `@auto`, and nothing else in any block may change.
pub(crate) fn check_sase_block_preservation_with_machine(
    before: &str,
    after: &str,
    placed_line: usize,
    machine: &str,
    settings: &NoteTaskSettings,
) -> Result<(), String> {
    let before_scan = note_tasks::scan(before, settings);
    let after_scan = note_tasks::scan(after, settings);
    let mut before_owners = Vec::new();
    let mut after_owners = Vec::new();
    collect_owners(before, &before_scan, 0, &mut before_owners);
    collect_owners(after, &after_scan, 0, &mut after_owners);
    let on_line =
        |owner: &&mut OwnerRecord<'_>| owner.line_index == placed_line;
    if let (Some(b), Some(a)) = (
        before_owners.iter_mut().find(on_line),
        after_owners.iter_mut().find(on_line),
    ) && let ([was], [is]) = (b.fences.as_slice(), a.fences.as_slice())
        && sase_opener::place_machine(was, machine).as_deref() == Some(*is)
    {
        a.fences = b.fences.clone();
        a.whole_block = b.whole_block;
    }
    check_owners_sase_blocks(&before_owners, &after_owners)
        .map_err(SaseBlockViolation::message)
}

#[cfg(test)]
mod tests;
