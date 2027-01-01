//! The agent-note document: render a new note, parse one, and apply an
//! update.
//!
//! Layout of `agents/<YYYY>/<stem>.md`:
//!
//! ```text
//! ---
//! <v1 frontmatter: FRONTMATTER_KEYS, Bob-owned; unknown keys kept>
//! ---
//! <!-- bob:agent:begin v1 -->
//! <return callout, saved SASE block, evidence list, contributions, stamped
//! timeline: Bob-owned>
//! <!-- bob:agent:end -->
//!
//! ## Notes
//! <user-owned; Bob never rewrites it>
//! ```
//!
//! An update rewrites only changed Bob-owned frontmatter keys and the
//! managed region; every other byte (unknown keys, a BOM, CRLF endings, the
//! `## Notes` section, anything around the region) survives exactly.
//! Damaged or duplicated markers are refused rather than overwritten.
//!
//! Agent-authored strings pass through the Gmail inert boundary exactly
//! once, at this write boundary: a stray `#task`, `[k:: v]` field,
//! `[[link]]`, `<% %>` Templater opener, `<!--` comment, or trailing `^id`
//! can never become structure. Stored values are reused verbatim. The saved
//! SASE block is not agent text: it is the task's own block, kept byte for
//! byte inside a fence.

use std::collections::BTreeMap;

use crate::native::{
    gmail::body::{inert_line_body, inert_single_line},
    markdown::{closes_fence, fence_marker, opener_info_start},
    note_tasks::sase_blocks::{payload_revision, SaseBlock},
    sase_opener::{canonical_opener_info, parse_sase_opener, SaseOpener},
    yaml_spans::{self, Line},
};

use super::contributions::{Contributions, ContributionsInput};
use super::model::{
    parse_for_bead, parse_gate_id, AgentFacts, AgentMode, AgentOrigin,
    AgentOutcome, AgentSize, AgentState, AgentVisibility, FactValue,
    ForBeadState, HostOutcome, TaskChangesReason, TaskChangesState,
    DISPATCH_KEYS, FOR_BEAD_STATE_BEAD, FRONTMATTER_KEYS, GATE_ID_NEEDS_YOU,
    LOG_SETTLED_LOGGED, RESUME_ACTIVE_STATE, RESUME_CONFLICTS_LOG_SETTLED,
    RESUME_CONFLICTS_NEXT, RESUME_DISPATCH_ONLY, RESUME_EMPTY,
    RESUME_REQUEST_REQUIRED, TASK_CHANGES_REASON_STATE,
};

pub(crate) const REGION_BEGIN: &str = "<!-- bob:agent:begin v1 -->";
pub(crate) const REGION_END: &str = "<!-- bob:agent:end -->";
const REGION_OPENER: &str = "<!-- bob:agent:";
const NOTES_HEADING: &str = "## Notes";
const RECIPE_HEADER: &str = "**SASE block**";
/// Frontmatter `recipe` value written by a claim when the task had no `sase`
/// block, so logging can tell it apart from an older note that never saved one.
pub(crate) const RECIPE_NONE: &str = "none";
const EVIDENCE_HEADER: &str = "**Evidence";
const NO_EVIDENCE_HEADER: &str = "**Evidence** — none";
const CHANGE_HEADER: &str = "**Requested changes**";
const TIMELINE_HEADER: &str = "**Timeline**";
pub(super) const ENTRY_SEPARATOR: &str = " · ";

/// How the event starts that a bind or a claim puts first on a timeline.
pub(crate) const PICKUP_EVENT: &str = "picked up";

/// How a resume event starts on a timeline:
/// `<state>[ (<reason>)] · resumed by <who>`.
const RESUMED_BY_PREFIX: &str = "resumed by ";

/// Longest `--feedback-file` body `bob agents redo` accepts, in characters.
pub(crate) const FEEDBACK_MAX_CHARS: usize = 2000;

/// One write's clock: the RFC 3339 instant stored in frontmatter and the
/// Bob-local minute used for timeline stamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clock {
    pub(crate) instant: String,
    pub(crate) minute: String,
}

/// Evidence the agent reported in its return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Evidence {
    /// Nothing reported yet (the agent is still running, or returned
    /// without an evidence field).
    Unreported,
    /// Inert evidence items: commit SHAs, PR or stitch URLs, artifact refs,
    /// or file paths. Never empty.
    Items(Vec<EvidenceItem>),
    /// An explicit `no_evidence` return, with its inert reason (possibly
    /// empty).
    Waived(String),
}

/// One inert evidence string and its optional Bob-owned renderer suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceItem {
    pub(crate) text: String,
    pub(crate) link: Option<EvidenceLink>,
}

/// Link information recovered from, or rendered into, one evidence suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceLink {
    pub(crate) status: String,
    pub(crate) url: Option<String>,
    pub(crate) label: String,
    pub(crate) project: Option<String>,
}

impl EvidenceLink {
    pub(crate) fn suffix(&self) -> String {
        if self.status == "missing" {
            return format!("{ENTRY_SEPARATOR}`not found`");
        }
        let Some(url) = &self.url else {
            return String::new();
        };
        format!("{ENTRY_SEPARATOR}[{}]({url})", self.label)
    }
}

impl Evidence {
    pub(crate) fn count(&self) -> u32 {
        match self {
            Self::Items(items) => {
                u32::try_from(items.len()).unwrap_or(u32::MAX)
            }
            Self::Unreported | Self::Waived(_) => 0,
        }
    }
}

/// One stamped timeline bullet, stored as its rendered body
/// (`*YYYY-MM-DD HH:MM* — text`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TimelineEntry {
    pub(crate) body: String,
}

impl TimelineEntry {
    fn new(clock: &Clock, text: &str) -> Self {
        Self {
            body: format!("*{}* — {text}", clock.minute),
        }
    }

    /// The `YYYY-MM-DD HH:MM` stamp, when the body carries one.
    pub(crate) fn at(&self) -> Option<&str> {
        self.split().map(|(at, _)| at)
    }

    /// The entry text after the stamp, or the whole body when unstamped.
    pub(crate) fn text(&self) -> &str {
        self.split().map_or(self.body.as_str(), |(_, text)| text)
    }

    /// Whether the agent took its task here: `<state> · picked up[ …]`.
    pub(crate) fn is_pickup(&self) -> bool {
        self.text()
            .split_once(ENTRY_SEPARATOR)
            .filter(|(state, _)| AgentState::parse(state).is_some())
            .and_then(|(_, event)| event.strip_prefix(PICKUP_EVENT))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    }

    fn split(&self) -> Option<(&str, &str)> {
        let rest = self.body.strip_prefix('*')?;
        let (at, text) = rest.split_once("* — ")?;
        Some((at, text))
    }
}

/// The pending change request `bob agents redo` wrote into the managed
/// region. `id` matches sparse frontmatter `change_request`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangeRequest {
    pub(crate) id: String,
    pub(crate) requested_at: String,
    pub(crate) feedback: String,
}

/// The `sase` block a task had when its run was claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedRecipe {
    /// The payload, byte for byte and without the task's indentation.
    pub(crate) text: String,
    /// The machine the block named, without `@`.
    pub(crate) machine: Option<String>,
}

impl SavedRecipe {
    /// The block to save; `None` for a task without a usable one.
    pub(crate) fn of(block: &SaseBlock) -> Option<Self> {
        match block {
            SaseBlock::Present { text, machine, .. } => Some(Self {
                text: text.clone(),
                machine: machine.clone(),
            }),
            SaseBlock::Absent | SaseBlock::Invalid { .. } => None,
        }
    }

    pub(crate) fn revision(&self) -> String {
        payload_revision(&self.text)
    }

    /// The fence, whose lines keep the endings they have in the payload.
    /// Like every writer of a fence, `ending` ends the last of them.
    fn lines(&self, ending: &str) -> Vec<Line> {
        // No line of the payload may close the fence, also not for a reader
        // that lets a closer be indented.
        let run = self.text.split(|ch| ch != '`').map(str::len).max();
        let ticks = "`".repeat(run.unwrap_or(0).max(2) + 1);
        let line = |text: String| Line {
            text,
            ending: ending.to_owned(),
        };
        let info = canonical_opener_info(self.machine.as_deref());
        let mut lines = vec![line(format!("{ticks}{info}"))];
        if !self.text.is_empty() {
            lines.extend(yaml_spans::split_lines(&self.text));
            if self.text.ends_with('\n') {
                lines.push(line(String::new()));
            } else if let Some(last) = lines.last_mut() {
                ending.clone_into(&mut last.ending);
            }
        }
        lines.push(line(ticks));
        lines
    }

    /// Read the fence that follows its heading, and say how many lines that
    /// took.
    fn read(lines: &[Line]) -> Option<(Self, usize)> {
        let start = lines.iter().position(|line| !line.text.is_empty())?;
        let opener = &lines[start].text;
        let fence = fence_marker(opener)?;
        let info = &opener[opener_info_start(opener, &fence)..];
        let SaseOpener::Valid { machine } = parse_sase_opener(info) else {
            return None;
        };
        let body = &lines[start + 1..];
        let close = body
            .iter()
            .position(|line| closes_fence(&line.text, fence))?;
        let mut text = yaml_spans::join_lines(&body[..close]);
        if let Some(last) = body[..close].last() {
            text.truncate(text.len() - last.ending.len());
        }
        Some((Self { text, machine }, start + close + 2))
    }
}

/// One parsed (or freshly built) agent note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentNote {
    pub(crate) facts: AgentFacts,
    /// The block as the managed region has it. Read it through
    /// [`AgentNote::saved_recipe`], which knows whether it is still the one
    /// that was saved.
    pub(crate) recipe: Option<SavedRecipe>,
    pub(crate) evidence: Evidence,
    pub(crate) contributions: Option<Contributions>,
    pub(crate) change_request: Option<ChangeRequest>,
    pub(crate) timeline: Vec<TimelineEntry>,
}

impl AgentNote {
    /// Whether the claim recorded that this run had no `sase` block.
    pub(crate) fn had_no_recipe(&self) -> bool {
        self.facts.recipe.as_deref() == Some(RECIPE_NONE)
    }

    /// The `sase` block this run was claimed with. `None` when the claim
    /// saved none, or when the region no longer has the bytes whose revision
    /// the frontmatter names.
    pub(crate) fn saved_recipe(&self) -> Option<&SavedRecipe> {
        self.recipe
            .as_ref()
            .filter(|recipe| self.facts.recipe == Some(recipe.revision()))
    }

    /// Save the block the claimed task has.
    pub(crate) fn save_recipe(&mut self, block: &SaseBlock) {
        self.recipe = SavedRecipe::of(block);
        self.facts.recipe = match block {
            SaseBlock::Absent => Some(RECIPE_NONE.to_owned()),
            SaseBlock::Present { .. } => {
                self.recipe.as_ref().map(SavedRecipe::revision)
            }
            SaseBlock::Invalid { .. } => None,
        };
    }
}

/// Why a note cannot be read or edited safely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteDamage {
    pub(crate) reason: String,
}

impl NoteDamage {
    fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

/// Facts for a note Bob is about to create.
///
/// `parent` and `task` are Bob-built wikilinks (`[[note]]`,
/// `[[note#^block-id]]`) and are stored as given; every other string is
/// neutralized here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewAgentNote<'a> {
    pub(crate) agent: &'a str,
    pub(crate) run: &'a str,
    /// `running` for a launch gesture, `claimed` for a dispatch claim.
    pub(crate) state: AgentState,
    /// The dispatch request ID and bead, for a dispatch claim.
    pub(crate) request: Option<&'a str>,
    pub(crate) bead: Option<&'a str>,
    pub(crate) parent: Option<&'a str>,
    pub(crate) task: Option<&'a str>,
    pub(crate) project: Option<&'a str>,
    pub(crate) mode: AgentMode,
    pub(crate) origin: AgentOrigin,
    pub(crate) model: Option<&'a str>,
    pub(crate) host: Option<&'a str>,
    pub(crate) event: Option<&'a str>,
}

/// Build the note Bob writes when it binds an agent: the given state
/// (`running`, or `claimed` for a dispatch claim), one stamped timeline
/// entry, an empty user-owned `## Notes` section.
///
/// Only a running bind stamps `launched_at`: a claimed run has not
/// launched yet, so its launch instant stays unknown until the host
/// reports it.
pub(crate) fn new_note(input: &NewAgentNote<'_>, clock: &Clock) -> AgentNote {
    let event = input.event.map(inert_single_line).filter(|t| !t.is_empty());
    let first = match event {
        Some(event) => {
            format!("{}{ENTRY_SEPARATOR}{event}", input.state.as_str())
        }
        None => input.state.as_str().to_owned(),
    };
    let launched = input.state == AgentState::Running;
    AgentNote {
        facts: AgentFacts {
            parent: input.parent.map(str::to_owned),
            agent: inert_single_line(input.agent),
            run: inert_single_line(input.run),
            task: input.task.map(str::to_owned),
            project: inert_optional(input.project),
            mode: Some(input.mode.as_str().to_owned()),
            origin: Some(input.origin.as_str().to_owned()),
            state: input.state,
            state_since: Some(clock.instant.clone()),
            model: inert_optional(input.model),
            host: inert_optional(input.host),
            dispatch_host: None,
            launched_at: launched.then(|| clock.instant.clone()),
            ended_at: None,
            outcome: None,
            summary: None,
            verify: None,
            evidence: 0,
            request: inert_optional(input.request),
            bead: inert_optional(input.bead),
            reason: None,
            observed_at: None,
            host_outcome: None,
            host_commits: None,
            host_artifacts: None,
            size: None,
            visibility: None,
            next: None,
            change_request: None,
            progress: None,
            report_artifact: None,
            gate_id: None,
            task_changes_sent: None,
            task_changes_at: None,
            task_changes_read_at: None,
            task_changes_state: None,
            task_changes_missed: None,
            task_changes_reason: None,
            task_block_changed: None,
            for_bead: None,
            for_bead_state: None,
            recipe: None,
            logged_at: None,
            logged_state: None,
            log_settled_at: None,
            agent_count: None,
        },
        recipe: None,
        evidence: Evidence::Unreported,
        contributions: None,
        change_request: None,
        timeline: vec![TimelineEntry::new(clock, &first)],
    }
}

/// Render a whole new agent note file.
pub(crate) fn render_note(note: &AgentNote) -> String {
    let mut out = String::from("---\n");
    for key in FRONTMATTER_KEYS {
        let value = note.facts.value(key).expect("owned key");
        if is_sparse_empty(key, &value) {
            continue;
        }
        out.push_str(&frontmatter_line(key, &value));
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(&yaml_spans::join_lines(&region_lines(note, "\n")));
    out.push('\n');
    out.push_str(NOTES_HEADING);
    out.push('\n');
    out
}

/// A parsed note plus the source layout an update splices into.
#[derive(Debug, Clone)]
pub(crate) struct ParsedNote {
    pub(crate) note: AgentNote,
    lines: Vec<Line>,
    frontmatter_close: usize,
    region: Option<(usize, usize)>,
    stored: BTreeMap<String, FactValue>,
}

/// The closing fence's line index and the parsed frontmatter mapping.
fn split_frontmatter(
    lines: &[Line],
) -> Result<(usize, serde_yaml::Mapping), NoteDamage> {
    let first = lines
        .first()
        .map(|line| line.text.trim_start_matches('\u{feff}'));
    if first != Some("---") {
        return Err(NoteDamage::new("the note has no frontmatter"));
    }
    let frontmatter_close = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, line)| line.text == "---")
        .map(|(index, _)| index)
        .ok_or_else(|| NoteDamage::new("the frontmatter is not closed"))?;
    let yaml = yaml_spans::yaml_text(&lines[1..frontmatter_close]);
    let mapping = match serde_yaml::from_str::<serde_yaml::Value>(&yaml) {
        Ok(serde_yaml::Value::Mapping(mapping)) => mapping,
        Ok(serde_yaml::Value::Null) => serde_yaml::Mapping::new(),
        Ok(_) => {
            return Err(NoteDamage::new("the frontmatter is not a mapping"));
        }
        Err(error) => {
            return Err(NoteDamage::new(format!(
                "the frontmatter does not parse: {error}"
            )));
        }
    };
    Ok((frontmatter_close, mapping))
}

/// Only the frontmatter mapping, for readers that must see exactly what
/// Obsidian's metadata cache sees and never the managed region.
pub(crate) fn frontmatter_mapping(
    text: &str,
) -> Result<serde_yaml::Mapping, NoteDamage> {
    split_frontmatter(&yaml_spans::split_lines(text))
        .map(|(_, mapping)| mapping)
}

/// Parse one agent note. Refuses a missing or unparsable frontmatter, a
/// missing `agent`/`run`/`state`, an unknown state, and damaged markers.
pub(crate) fn parse_note(text: &str) -> Result<ParsedNote, NoteDamage> {
    let lines = yaml_spans::split_lines(text);
    let (frontmatter_close, mapping) = split_frontmatter(&lines)?;
    let mut stored = BTreeMap::new();
    for key in FRONTMATTER_KEYS {
        let Some(value) =
            mapping.get(serde_yaml::Value::String((*key).to_owned()))
        else {
            continue;
        };
        stored.insert((*key).to_owned(), fact_value(key, value)?);
    }
    let facts = facts_from(&stored)?;
    let region = find_region(&lines, frontmatter_close + 1)?;
    let Region {
        recipe,
        evidence,
        contributions,
        change_request,
        timeline,
    } = match region {
        Some((begin, end)) => parse_region(&lines[begin + 1..end]),
        None => parse_region(&[]),
    };
    let mut facts = facts;
    if let Some(change) = &change_request {
        facts.change_request = Some(change.id.clone());
    }
    Ok(ParsedNote {
        note: AgentNote {
            facts,
            recipe,
            evidence,
            contributions,
            change_request,
            timeline,
        },
        lines,
        frontmatter_close,
        region,
        stored,
    })
}

fn fact_value(
    key: &str,
    value: &serde_yaml::Value,
) -> Result<FactValue, NoteDamage> {
    Ok(match value {
        serde_yaml::Value::Null => FactValue::Null,
        serde_yaml::Value::String(text) => FactValue::Text(text.clone()),
        serde_yaml::Value::Bool(flag) if key == "task_block_changed" => {
            FactValue::Flag(*flag)
        }
        serde_yaml::Value::Bool(flag) => FactValue::Text(flag.to_string()),
        serde_yaml::Value::Number(number) => number
            .as_u64()
            .and_then(|count| u32::try_from(count).ok())
            .map_or_else(
                || FactValue::Text(number.to_string()),
                FactValue::Count,
            ),
        serde_yaml::Value::Tagged(tagged) => fact_value(key, &tagged.value)?,
        serde_yaml::Value::Sequence(_) | serde_yaml::Value::Mapping(_) => {
            return Err(NoteDamage::new(format!(
                "frontmatter `{key}` must be a single value"
            )));
        }
    })
}

fn facts_from(
    stored: &BTreeMap<String, FactValue>,
) -> Result<AgentFacts, NoteDamage> {
    let text = |key: &str| -> Option<String> {
        match stored.get(key) {
            Some(FactValue::Text(text)) if !text.trim().is_empty() => {
                Some(text.clone())
            }
            Some(FactValue::Count(count)) => Some(count.to_string()),
            _ => None,
        }
    };
    let agent = text("agent")
        .ok_or_else(|| NoteDamage::new("frontmatter `agent` is missing"))?;
    let run = text("run")
        .ok_or_else(|| NoteDamage::new("frontmatter `run` is missing"))?;
    let state_word = text("state")
        .ok_or_else(|| NoteDamage::new("frontmatter `state` is missing"))?;
    let state = AgentState::parse(&state_word).ok_or_else(|| {
        NoteDamage::new(format!(
            "frontmatter `state` is not a known state: {state_word}"
        ))
    })?;
    let not_a_count =
        || NoteDamage::new("frontmatter `evidence` must be a count");
    let evidence = match stored.get("evidence") {
        None | Some(FactValue::Null) => 0,
        Some(FactValue::Count(count)) => *count,
        Some(FactValue::Text(text)) => {
            text.trim().parse().map_err(|_| not_a_count())?
        }
        Some(FactValue::Flag(_)) => return Err(not_a_count()),
    };
    // The dispatch counts are additive facts: a missing or unreadable one
    // is unknown, never damage.
    let count = |key: &str| match stored.get(key) {
        Some(FactValue::Count(count)) => Some(*count),
        Some(FactValue::Text(text)) => text.trim().parse().ok(),
        _ => None,
    };
    Ok(AgentFacts {
        parent: text("parent"),
        agent,
        run,
        task: text("task"),
        project: text("project"),
        mode: text("mode"),
        origin: text("origin"),
        state,
        state_since: text("state_since"),
        model: text("model"),
        host: text("host"),
        dispatch_host: text("dispatch_host"),
        launched_at: text("launched_at"),
        ended_at: text("ended_at"),
        outcome: text("outcome"),
        summary: text("summary"),
        verify: text("verify"),
        evidence,
        request: text("request"),
        bead: text("bead"),
        reason: text("reason"),
        observed_at: text("observed_at"),
        host_outcome: text("host_outcome"),
        host_commits: count("host_commits"),
        host_artifacts: count("host_artifacts"),
        size: text("size"),
        visibility: text("visibility"),
        next: text("next"),
        change_request: text("change_request"),
        progress: text("progress"),
        report_artifact: text("report_artifact"),
        gate_id: text("gate_id"),
        task_changes_sent: count("task_changes_sent"),
        task_changes_at: text("task_changes_at"),
        task_changes_read_at: text("task_changes_read_at"),
        task_changes_state: text("task_changes_state"),
        task_changes_missed: count("task_changes_missed"),
        task_changes_reason: text("task_changes_reason"),
        task_block_changed: match stored.get("task_block_changed") {
            Some(FactValue::Flag(flag)) => Some(*flag),
            _ => None,
        },
        for_bead: text("for_bead"),
        for_bead_state: text("for_bead_state"),
        recipe: text("recipe"),
        logged_at: text("logged_at"),
        logged_state: text("logged_state"),
        log_settled_at: text("log_settled_at"),
        agent_count: count("agent_count"),
    })
}

/// Locate the managed region after the frontmatter, ignoring fenced
/// examples. `None` when neither marker exists.
fn find_region(
    lines: &[Line],
    start: usize,
) -> Result<Option<(usize, usize)>, NoteDamage> {
    let mut begins = Vec::new();
    let mut ends = Vec::new();
    let mut fence = None;
    for (index, line) in lines.iter().enumerate().skip(start) {
        if let Some(open) = fence {
            if closes_fence(&line.text, open) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = fence_marker(&line.text) {
            fence = Some(open);
            continue;
        }
        let trimmed = line.text.trim();
        if trimmed == REGION_BEGIN {
            begins.push(index);
        } else if trimmed == REGION_END {
            ends.push(index);
        } else if trimmed.contains(REGION_OPENER) {
            return Err(NoteDamage::new(format!(
                "line {} holds an unknown agent marker",
                index + 1
            )));
        }
    }
    match (begins.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([begin], [end]) if begin < end => Ok(Some((*begin, *end))),
        _ => Err(NoteDamage::new(format!(
            "the managed region markers are missing, duplicated, or out of \
             order; restore one `{REGION_BEGIN}` line before one \
             `{REGION_END}` line"
        ))),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Callout,
    Evidence,
    Changes,
    Timeline,
}

/// What the managed region holds besides the facts.
struct Region {
    recipe: Option<SavedRecipe>,
    evidence: Evidence,
    contributions: Option<Contributions>,
    change_request: Option<ChangeRequest>,
    timeline: Vec<TimelineEntry>,
}

fn parse_region(lines: &[Line]) -> Region {
    let mut section = Section::Callout;
    let mut recipe = None;
    let mut evidence = Evidence::Unreported;
    let mut items = Vec::new();
    let mut contributions = None;
    let mut timeline = Vec::new();
    let mut change_id = None;
    let mut change_at = None;
    let mut change_feedback = None;
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        index += 1;
        let text = line.text.trim_end();
        if text == RECIPE_HEADER && recipe.is_none() {
            // Nothing in the block is a heading or an item of the region.
            if let Some((saved, taken)) = SavedRecipe::read(&lines[index..]) {
                recipe = Some(saved);
                index += taken;
            }
        } else if let Some((callout, taken)) = contributions
            .is_none()
            .then(|| Contributions::read(&lines[index - 1..]))
            .flatten()
        {
            contributions = Some(callout);
            index += taken - 1;
        } else if let Some(rest) = text.strip_prefix(NO_EVIDENCE_HEADER) {
            let reason = rest.strip_prefix(": ").unwrap_or("").trim();
            evidence = Evidence::Waived(reason.to_owned());
            section = Section::Evidence;
        } else if text.starts_with(EVIDENCE_HEADER) {
            evidence = Evidence::Items(Vec::new());
            section = Section::Evidence;
        } else if text == CHANGE_HEADER {
            section = Section::Changes;
        } else if text == TIMELINE_HEADER {
            section = Section::Timeline;
        } else if let Some(body) = text.strip_prefix("- ") {
            match section {
                Section::Callout => {}
                Section::Evidence => {
                    if matches!(evidence, Evidence::Items(_)) {
                        items.push(parse_evidence_item(body));
                    }
                }
                Section::Changes => {
                    if let Some(id) = body.strip_prefix("**id:** ") {
                        change_id = Some(id.trim().to_owned());
                    } else if let Some(at) =
                        body.strip_prefix("**requested_at:** ")
                    {
                        change_at = Some(at.trim().to_owned());
                    } else if let Some(feedback) =
                        body.strip_prefix("**feedback:** ")
                    {
                        change_feedback = Some(feedback.to_owned());
                    }
                }
                Section::Timeline => timeline.push(TimelineEntry {
                    body: body.to_owned(),
                }),
            }
        }
    }
    if matches!(evidence, Evidence::Items(_)) {
        evidence = if items.is_empty() {
            Evidence::Waived(String::new())
        } else {
            Evidence::Items(items)
        };
    }
    let change_request = match (change_id, change_at, change_feedback) {
        (Some(id), Some(requested_at), Some(feedback))
            if !id.is_empty() && !requested_at.is_empty() =>
        {
            Some(ChangeRequest {
                id,
                requested_at,
                feedback,
            })
        }
        _ => None,
    };
    Region {
        recipe,
        evidence,
        contributions,
        change_request,
        timeline,
    }
}

/// Strip one exact Bob-owned suffix. Agent text has already escaped its own
/// `[` and backticks, so only this unescaped shared grammar is recognized.
pub(super) fn parse_evidence_item(body: &str) -> EvidenceItem {
    let missing_suffix = format!("{ENTRY_SEPARATOR}`not found`");
    if let Some(text) = body.strip_suffix(&missing_suffix) {
        return EvidenceItem {
            text: text.to_owned(),
            link: Some(EvidenceLink {
                status: "missing".to_owned(),
                url: None,
                label: "not found".to_owned(),
                project: None,
            }),
        };
    }
    let Some((text, suffix)) = body.rsplit_once(&format!("{ENTRY_SEPARATOR}["))
    else {
        return EvidenceItem {
            text: body.to_owned(),
            link: None,
        };
    };
    let Some(suffix) = suffix.strip_suffix(')') else {
        return EvidenceItem {
            text: body.to_owned(),
            link: None,
        };
    };
    let Some((label, url)) = suffix.split_once("](") else {
        return EvidenceItem {
            text: body.to_owned(),
            link: None,
        };
    };
    if url.is_empty()
        || url.contains('(')
        || url.contains(')')
        || !url.starts_with("https://")
    {
        return EvidenceItem {
            text: body.to_owned(),
            link: None,
        };
    }
    let (status, project) = match label {
        "open ↗" => ("linked", None),
        "current ↗" | "unverified ↗" => ("unverified", None),
        other => match other
            .strip_prefix("open in ")
            .and_then(|project| project.strip_suffix(" ↗"))
        {
            Some(project) if valid_project_label(project) => {
                ("linked_other", Some(project.to_owned()))
            }
            _ => {
                return EvidenceItem {
                    text: body.to_owned(),
                    link: None,
                }
            }
        },
    };
    EvidenceItem {
        text: text.to_owned(),
        link: Some(EvidenceLink {
            status: status.to_owned(),
            url: Some(url.to_owned()),
            label: label.to_owned(),
            project,
        }),
    }
}

fn valid_project_label(project: &str) -> bool {
    (1..=64).contains(&project.len())
        && project.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
        })
}

/// Raw `bob agents update` input. Strings are agent-authored and raw;
/// [`apply_update`] neutralizes them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UpdateRequest {
    pub(crate) run: String,
    /// The writer is the dispatch loop (`--origin dispatch`, pinned to
    /// `agents.writer`): it may also write the reserved dispatch states.
    pub(crate) dispatch: bool,
    /// The dispatch request this update reports for. It orders
    /// generations on a note that carries a `request`.
    pub(crate) request: Option<String>,
    pub(crate) state: Option<AgentState>,
    /// Why the run is held, failed, or declined; empty clears it.
    pub(crate) reason: Option<String>,
    pub(crate) outcome: Option<AgentOutcome>,
    pub(crate) summary: Option<String>,
    pub(crate) verify: Option<String>,
    pub(crate) evidence: Option<EvidenceInput>,
    pub(crate) contributions: Option<ContributionsInput>,
    pub(crate) event: Option<String>,
    pub(crate) facts: RunFacts,
    pub(crate) size: Option<AgentSize>,
    pub(crate) visibility: Option<AgentVisibility>,
    /// Empty clears the sparse `next` key.
    pub(crate) next: Option<String>,
    /// Empty clears the sparse `progress` key.
    pub(crate) progress: Option<String>,
    /// Empty clears the sparse `report_artifact` key.
    pub(crate) report_artifact: Option<String>,
    /// Empty clears the sparse `gate_id` key.
    pub(crate) gate_id: Option<String>,
    /// Empty clears the sparse `for_bead` key.
    pub(crate) for_bead: Option<String>,
    /// `Some(None)` clears the sparse `for_bead_state` key.
    pub(crate) for_bead_state: Option<Option<ForBeadState>>,
    /// The owner confirms that nothing of a logged run is left.
    pub(crate) log_settled: bool,
    /// Resume a `failed` dispatch run back to an active state for the same
    /// request, naming the resuming agent (or retry label) in the timeline.
    pub(crate) resume: Option<String>,
    pub(crate) task_changes: TaskChanges,
}

/// What the host knows about Bryan's changes to the task during this run.
/// Instants are RFC 3339, already validated by the caller.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TaskChanges {
    /// Zero clears.
    pub(crate) sent: Option<u32>,
    /// Empty clears.
    pub(crate) at: Option<String>,
    /// Empty clears.
    pub(crate) read_at: Option<String>,
    /// `Some(None)` clears.
    pub(crate) state: Option<Option<TaskChangesState>>,
    /// Zero clears.
    pub(crate) missed: Option<u32>,
    /// `Some(None)` clears. A state that has no reason clears it too.
    pub(crate) reason: Option<Option<TaskChangesReason>>,
    /// `false` clears.
    pub(crate) block_changed: Option<bool>,
}

/// Run facts an update corrects toward what the host saw. Strings are raw;
/// instants are RFC 3339, already validated by the caller.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RunFacts {
    /// Empty clears.
    pub(crate) host: Option<String>,
    /// Empty clears.
    pub(crate) model: Option<String>,
    /// Empty clears.
    pub(crate) project: Option<String>,
    pub(crate) launched_at: Option<String>,
    pub(crate) ended_at: Option<String>,
    pub(crate) observed_at: Option<String>,
    pub(crate) host_outcome: Option<HostOutcome>,
    pub(crate) host_commits: Option<u32>,
    pub(crate) host_artifacts: Option<u32>,
}

/// Raw evidence from `--evidence-json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EvidenceInput {
    pub(crate) items: Vec<String>,
    pub(crate) links: Vec<Option<EvidenceLink>>,
    pub(crate) no_evidence: Option<String>,
    pub(crate) warnings: Vec<String>,
}

/// One guarded suffix rewrite requested by `bob agents relink`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelinkEntry {
    pub(crate) index: usize,
    pub(crate) expect: String,
    pub(crate) link: Option<EvidenceLink>,
}

/// The result of a links-only rewrite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelinkOutcome {
    pub(crate) text: String,
    pub(crate) changed: bool,
    pub(crate) skipped: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdateError {
    Damaged(NoteDamage),
    /// A reserved state this writer may not write: a dispatch state without
    /// `--origin dispatch`, or a state no writer writes yet.
    ReservedState(AgentState),
    /// A terminal state moving back to an active one within one run.
    Regression {
        from: AgentState,
        to: AgentState,
    },
    /// A dispatch fact this writer may not write, such as a non-empty
    /// `gate_id` on a note that is not `needs_you`.
    InvalidValue(&'static str),
    /// `--resume` was refused by its state, request, or lifecycle guards.
    ResumeRefused(ResumeRefusal),
}

/// Why `--resume` was refused for one agent note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResumeRefusal {
    /// Target `--state` is a terminal state, not an active one.
    TerminalTarget(AgentState),
    /// The note has no dispatch `request` (such as a manual bind).
    NoRequest,
    /// `--request` does not match the note's stored `request`.
    OtherRequest { stored: String, given: String },
    /// The note was filed in its task's Agent Log (`logged_at` is set).
    Logged { logged_at: String },
    /// The note was already superseded by another generation (`next` is set).
    Replaced { next: String },
    /// The note has a pending change request (`change_request` is set).
    RedoPending { id: String },
    /// The note is `dropped`, which never resumes.
    Dropped,
    /// The note is `declined` with an agent's `outcome`: the agent declined
    /// the task.
    DeclinedWithOutcome,
    /// The note is in a state other than `failed` or `declined` (and is not
    /// a repeat of the same resume).
    WrongState(AgentState),
}

enum ResumeAction {
    None,
    /// Transitioning from `failed`, or from `declined` without an outcome,
    /// to an active state under this inert name.
    Resume(String),
    /// Repeating the exact same resume while already in the target state.
    Repeat,
}

impl From<NoteDamage> for UpdateError {
    fn from(damage: NoteDamage) -> Self {
        Self::Damaged(damage)
    }
}

/// The result of one update. `text` equals the input when nothing changed.
#[derive(Debug, Clone)]
pub(crate) struct UpdateOutcome {
    pub(crate) text: String,
    pub(crate) changed: bool,
    pub(crate) stale_run: bool,
    pub(crate) state_before: AgentState,
    pub(crate) events_added: usize,
    pub(crate) note: AgentNote,
}

/// Apply one update to a note's bytes.
///
/// * Current generation: set the given fields; a state change restamps
///   `state_since`, replaces `reason` (clearing it unless one is given),
///   and appends one timeline entry. A terminal state never returns to an
///   active one. The first terminal state of a launched run stamps
///   `ended_at` unless the host reported it; `--launched-at` and
///   `--ended-at` correct the stamped instants.
/// * Older generation: only one timeline entry is appended; state and every
///   other fact stay. A note with a `request` orders generations by it: an
///   update naming another request is older, and the run key no longer
///   matters. A note without one (a manual bind) falls back to comparing
///   run keys.
///
/// Replaying the same request leaves the bytes identical: an unchanged
/// state adds no entry, and an event already on the timeline is not
/// repeated.
pub(crate) fn apply_update(
    text: &str,
    request: &UpdateRequest,
    clock: &Clock,
) -> Result<UpdateOutcome, UpdateError> {
    if let Some(state) = request.state {
        let allowed = if request.dispatch {
            state.is_dispatch_writable()
        } else {
            state.is_writable()
        };
        if !allowed {
            return Err(UpdateError::ReservedState(state));
        }
    }
    let parsed = parse_note(text)?;
    let mut note = parsed.note.clone();
    let state_before = note.facts.state;
    let resume = validate_resume(request, &note)?;
    let run = inert_single_line(&request.run);
    let event = request
        .event
        .as_deref()
        .map(inert_single_line)
        .filter(|event| !event.is_empty());
    let older = older_generation(&note.facts, request, &run);
    let stale_run = older.is_some();
    let mut entries = Vec::new();
    if let Some(older) = older {
        let mut parts = vec![older];
        if let Some(state) = request.state {
            parts.push(state.as_str().to_owned());
        }
        if let Some(event) = &event {
            parts.push(event.clone());
        }
        let text = parts.join(ENTRY_SEPARATOR);
        if !note.timeline.iter().any(|entry| entry.text() == text) {
            entries.push(text);
        }
    } else {
        let next = request.state.filter(|next| *next != state_before);
        if let Some(next) = next
            && state_before.is_terminal()
            && !next.is_terminal()
            && !matches!(resume, ResumeAction::Resume(_))
        {
            return Err(UpdateError::Regression {
                from: state_before,
                to: next,
            });
        }
        let effective_state = next.unwrap_or(state_before);
        let gate_id = match request.gate_id.as_deref() {
            Some(raw) => {
                Some(parse_gate_id(raw).map_err(UpdateError::InvalidValue)?)
            }
            None => None,
        };
        if matches!(&gate_id, Some(Some(_)))
            && effective_state != AgentState::NeedsYou
        {
            return Err(UpdateError::InvalidValue(GATE_ID_NEEDS_YOU));
        }
        if matches!(resume, ResumeAction::Repeat) {
            return Ok(UpdateOutcome {
                text: text.to_owned(),
                changed: false,
                stale_run: false,
                state_before,
                events_added: 0,
                note,
            });
        }
        if matches!(resume, ResumeAction::Resume(_)) {
            clear_previous_result(&mut note);
        }
        if let Some(next) = next {
            note.facts.state = next;
            note.facts.state_since = Some(clock.instant.clone());
        }
        let reason_before = note.facts.reason.clone();
        let reason = request.reason.as_deref().map(inert_single_line);
        if next.is_some() || reason.is_some() {
            note.facts.reason = reason.filter(|reason| !reason.is_empty());
        }
        apply_run_facts(&mut note.facts, &request.facts);
        if let Some(next) = next
            && next.is_terminal()
            && note.facts.ended_at.is_none()
            && note.facts.launched_at.is_some()
        {
            note.facts.ended_at = Some(clock.instant.clone());
        }
        if let Some(outcome) = request.outcome {
            note.facts.outcome = Some(outcome.as_str().to_owned());
        }
        if let Some(summary) = &request.summary {
            note.facts.summary = inert_optional(Some(summary));
        }
        if let Some(verify) = &request.verify {
            note.facts.verify = inert_optional(Some(verify));
        }
        if let Some(input) = &request.evidence {
            note.evidence = evidence_from(input);
            note.facts.evidence = note.evidence.count();
        }
        if let Some(input) = &request.contributions {
            if let Some(entries) = &input.entries {
                note.contributions = Contributions::of(entries);
            }
            note.facts.agent_count =
                (input.agent_count > 0).then_some(input.agent_count);
        }
        if let Some(size) = request.size {
            note.facts.size = Some(size.as_str().to_owned());
        }
        if let Some(visibility) = request.visibility {
            note.facts.visibility = Some(visibility.as_str().to_owned());
        }
        if let Some(next) = &request.next {
            note.facts.next = inert_optional(Some(next));
        }
        if let Some(progress) = &request.progress {
            note.facts.progress = inert_optional(Some(progress));
        }
        if let Some(report_artifact) = &request.report_artifact {
            note.facts.report_artifact = inert_optional(Some(report_artifact));
        }
        match gate_id {
            Some(value) => note.facts.gate_id = value,
            None if effective_state != AgentState::NeedsYou => {
                note.facts.gate_id = None;
            }
            None => {}
        }
        apply_task_changes(&mut note.facts, &request.task_changes)?;
        apply_for_bead(&mut note.facts, request)?;
        if request.log_settled {
            if note.facts.logged_at.is_none() {
                return Err(UpdateError::InvalidValue(LOG_SETTLED_LOGGED));
            }
            // The first time stands, so that a repeat changes nothing.
            note.facts
                .log_settled_at
                .get_or_insert_with(|| clock.instant.clone());
        }
        let reason_set =
            note.facts.reason.is_some() && note.facts.reason != reason_before;
        let head = (next.is_some() || reason_set).then(|| {
            let state = note.facts.state.as_str();
            match &note.facts.reason {
                Some(reason) => format!("{state} ({reason})"),
                None => state.to_owned(),
            }
        });
        if let ResumeAction::Resume(who) = &resume {
            let head = head.expect("resuming leaves a terminal state");
            let entry = match &event {
                Some(event) => format!(
                    "{head}{ENTRY_SEPARATOR}{RESUMED_BY_PREFIX}{who}{ENTRY_SEPARATOR}{event}"
                ),
                None => format!("{head}{ENTRY_SEPARATOR}{RESUMED_BY_PREFIX}{who}"),
            };
            entries.push(entry);
        } else {
            match (head, &event) {
                (Some(head), Some(event)) => {
                    entries.push(format!("{head}{ENTRY_SEPARATOR}{event}"));
                }
                (Some(head), None) => entries.push(head),
                (None, Some(event)) => {
                    let suffix = format!("{ENTRY_SEPARATOR}{event}");
                    let seen = note.timeline.iter().any(|entry| {
                        entry.text() == event || entry.text().ends_with(&suffix)
                    });
                    if !seen {
                        entries.push(event.clone());
                    }
                }
                (None, None) => {}
            }
        }
    }
    let events_added = entries.len();
    note.timeline
        .extend(entries.iter().map(|entry| TimelineEntry::new(clock, entry)));
    let rendered = splice(&parsed, &note)?;
    let changed = rendered != text;
    Ok(UpdateOutcome {
        text: if changed { rendered } else { text.to_owned() },
        changed,
        stale_run,
        state_before,
        events_added,
        note,
    })
}

/// Enforce every guard on `--resume` before generation ordering or writes.
fn validate_resume(
    request: &UpdateRequest,
    note: &AgentNote,
) -> Result<ResumeAction, UpdateError> {
    let Some(raw_who) = &request.resume else {
        return Ok(ResumeAction::None);
    };
    if !request.dispatch {
        return Err(UpdateError::InvalidValue(RESUME_DISPATCH_ONLY));
    }
    let who = inert_single_line(raw_who);
    if who.is_empty() {
        return Err(UpdateError::InvalidValue(RESUME_EMPTY));
    }
    let Some(target) = request.state else {
        return Err(UpdateError::InvalidValue(RESUME_ACTIVE_STATE));
    };
    if target.is_terminal() {
        return Err(UpdateError::ResumeRefused(ResumeRefusal::TerminalTarget(
            target,
        )));
    }
    if request.log_settled {
        return Err(UpdateError::InvalidValue(RESUME_CONFLICTS_LOG_SETTLED));
    }
    if request
        .next
        .as_deref()
        .map(inert_single_line)
        .is_some_and(|next| !next.is_empty())
    {
        return Err(UpdateError::InvalidValue(RESUME_CONFLICTS_NEXT));
    }
    let Some(named_request) = request
        .request
        .as_deref()
        .map(inert_single_line)
        .filter(|id| !id.is_empty())
    else {
        return Err(UpdateError::InvalidValue(RESUME_REQUEST_REQUIRED));
    };
    let Some(stored_request) = &note.facts.request else {
        return Err(UpdateError::ResumeRefused(ResumeRefusal::NoRequest));
    };
    if *stored_request != named_request {
        return Err(UpdateError::ResumeRefused(ResumeRefusal::OtherRequest {
            stored: stored_request.clone(),
            given: named_request,
        }));
    }
    if let Some(logged_at) = &note.facts.logged_at {
        return Err(UpdateError::ResumeRefused(ResumeRefusal::Logged {
            logged_at: logged_at.clone(),
        }));
    }
    if let Some(next) = &note.facts.next {
        return Err(UpdateError::ResumeRefused(ResumeRefusal::Replaced {
            next: next.clone(),
        }));
    }
    if let Some(id) = &note.facts.change_request {
        return Err(UpdateError::ResumeRefused(ResumeRefusal::RedoPending {
            id: id.clone(),
        }));
    }
    match note.facts.state {
        AgentState::Failed => Ok(ResumeAction::Resume(who)),
        // Without an outcome, no agent returned that it declined the task.
        AgentState::Declined if note.facts.outcome.is_none() => {
            Ok(ResumeAction::Resume(who))
        }
        AgentState::Declined => Err(UpdateError::ResumeRefused(
            ResumeRefusal::DeclinedWithOutcome,
        )),
        AgentState::Dropped => {
            Err(UpdateError::ResumeRefused(ResumeRefusal::Dropped))
        }
        state
            if state == target
                && is_repeated_resume(&note.timeline, target, &who) =>
        {
            Ok(ResumeAction::Repeat)
        }
        other => {
            Err(UpdateError::ResumeRefused(ResumeRefusal::WrongState(other)))
        }
    }
}

/// Clear the previous run's end time, reason, and result before applying the
/// resumed run's facts. What other agents contributed still holds.
fn clear_previous_result(note: &mut AgentNote) {
    note.facts.ended_at = None;
    note.facts.reason = None;
    note.facts.outcome = None;
    note.facts.summary = None;
    note.facts.verify = None;
    note.evidence = Evidence::Unreported;
    note.facts.evidence = 0;
    note.facts.host_outcome = None;
    note.facts.host_commits = None;
    note.facts.host_artifacts = None;
}

/// Parse the leading state word from a state-change timeline entry:
/// `<state>`, `<state> (<reason>)`, or `<state>[ (<reason>)] · <rest>`.
fn timeline_entry_state(text: &str) -> Option<(AgentState, Option<&str>)> {
    let (head, rest) = match text.split_once(ENTRY_SEPARATOR) {
        Some((head, rest)) => (head, Some(rest)),
        None => (text, None),
    };
    let word = match head.split_once(" (") {
        Some((word, tail)) if tail.ends_with(')') => word,
        Some(_) => return None,
        None => head,
    };
    Some((AgentState::parse(word)?, rest))
}

/// Whether the note's latest state transition was already a resume into
/// `target` naming `who`, so repeating the same resume changes nothing.
fn is_repeated_resume(
    timeline: &[TimelineEntry],
    target: AgentState,
    who: &str,
) -> bool {
    let Some((state, rest)) = timeline
        .iter()
        .rev()
        .find_map(|entry| timeline_entry_state(entry.text()))
    else {
        return false;
    };
    if state != target {
        return false;
    }
    let Some(after_prefix) =
        rest.and_then(|r| r.strip_prefix(RESUMED_BY_PREFIX))
    else {
        return false;
    };
    after_prefix == who
        || after_prefix
            .strip_prefix(who)
            .is_some_and(|tail| tail.starts_with(ENTRY_SEPARATOR))
}

/// The older-generation label for an update that does not report for the
/// note's own generation, or `None` when it does.
///
/// A note with a `request` (a dispatch claim) is ordered by it: an update
/// naming another request is older, and one naming none reports for the
/// note's request whatever its run key. A note without one falls back to
/// comparing run keys.
fn older_generation(
    facts: &AgentFacts,
    request: &UpdateRequest,
    run: &str,
) -> Option<String> {
    let named = request
        .request
        .as_deref()
        .map(inert_single_line)
        .filter(|named| !named.is_empty());
    match (named, &facts.request) {
        (Some(named), stored) => (stored.as_deref() != Some(named.as_str()))
            .then(|| format!("older request {named}")),
        (None, Some(_)) => None,
        (None, None) => (run != facts.run).then(|| format!("older run {run}")),
    }
}

/// Correct run facts toward what the host reported.
fn apply_run_facts(facts: &mut AgentFacts, input: &RunFacts) {
    if let Some(host) = &input.host {
        facts.host = inert_optional(Some(host));
    }
    if let Some(model) = &input.model {
        facts.model = inert_optional(Some(model));
    }
    if let Some(project) = &input.project {
        facts.project = inert_optional(Some(project));
    }
    let instant = |value: &str| Some(value.trim().to_owned());
    if let Some(at) = &input.launched_at {
        facts.launched_at = instant(at);
    }
    if let Some(at) = &input.ended_at {
        facts.ended_at = instant(at);
    }
    if let Some(at) = &input.observed_at {
        facts.observed_at = instant(at);
    }
    if let Some(outcome) = input.host_outcome {
        facts.host_outcome = Some(outcome.as_str().to_owned());
    }
    if let Some(commits) = input.host_commits {
        facts.host_commits = Some(commits);
    }
    if let Some(artifacts) = input.host_artifacts {
        facts.host_artifacts = Some(artifacts);
    }
}

/// Record how far the changes to the task got. They are facts for the chip
/// and the Agent Card, so none of them is an event on the timeline.
fn apply_task_changes(
    facts: &mut AgentFacts,
    input: &TaskChanges,
) -> Result<(), UpdateError> {
    let count = |count: u32| (count > 0).then_some(count);
    let instant = |at: &str| {
        let at = at.trim();
        (!at.is_empty()).then(|| at.to_owned())
    };
    if let Some(sent) = input.sent {
        facts.task_changes_sent = count(sent);
    }
    if let Some(at) = &input.at {
        facts.task_changes_at = instant(at);
    }
    if let Some(at) = &input.read_at {
        facts.task_changes_read_at = instant(at);
    }
    if let Some(missed) = input.missed {
        facts.task_changes_missed = count(missed);
    }
    if let Some(is_changed) = input.block_changed {
        facts.task_block_changed = is_changed.then_some(true);
    }
    if let Some(state) = input.state {
        facts.task_changes_state = state.map(|state| state.as_str().to_owned());
        if !state.is_some_and(TaskChangesState::has_reason) {
            facts.task_changes_reason = None;
        }
    }
    if let Some(reason) = input.reason {
        let has_reason = facts
            .task_changes_state
            .as_deref()
            .and_then(TaskChangesState::parse)
            .is_some_and(TaskChangesState::has_reason);
        if reason.is_some() && !has_reason {
            return Err(UpdateError::InvalidValue(TASK_CHANGES_REASON_STATE));
        }
        facts.task_changes_reason =
            reason.map(|reason| reason.as_str().to_owned());
    }
    Ok(())
}

/// Record which other bead the run works on and what became of it. Both are
/// facts for the Agent Card, so neither is an event on the timeline.
fn apply_for_bead(
    facts: &mut AgentFacts,
    request: &UpdateRequest,
) -> Result<(), UpdateError> {
    if let Some(raw) = &request.for_bead {
        let bead = parse_for_bead(raw).map_err(UpdateError::InvalidValue)?;
        if bead != facts.for_bead {
            // The stored state is about the bead that was named before.
            facts.for_bead_state = None;
        }
        facts.for_bead = bead;
    }
    if let Some(state) = request.for_bead_state {
        if state.is_some() && facts.for_bead.is_none() {
            return Err(UpdateError::InvalidValue(FOR_BEAD_STATE_BEAD));
        }
        facts.for_bead_state = state.map(|state| state.as_str().to_owned());
    }
    Ok(())
}

/// Re-point a note's Bob-built `parent` and `task` links, for a writer that
/// moved the bound task. Only those two keys change; `None` when they
/// already match. State, timeline, and every other byte stay.
pub(crate) fn retarget(
    text: &str,
    parent: &str,
    task: &str,
) -> Result<Option<String>, NoteDamage> {
    let parsed = parse_note(text)?;
    let facts = &parsed.note.facts;
    if facts.parent.as_deref() == Some(parent)
        && facts.task.as_deref() == Some(task)
    {
        return Ok(None);
    }
    let mut note = parsed.note.clone();
    note.facts.parent = Some(parent.to_owned());
    note.facts.task = Some(task.to_owned());
    let rendered = splice(&parsed, &note)?;
    Ok((rendered != text).then_some(rendered))
}

fn evidence_from(input: &EvidenceInput) -> Evidence {
    let items: Vec<EvidenceItem> = input
        .items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let text = inert_line_body(item);
            (!text.is_empty()).then(|| EvidenceItem {
                text,
                link: input.links.get(index).cloned().flatten(),
            })
        })
        .collect();
    if !items.is_empty() {
        return Evidence::Items(items);
    }
    Evidence::Waived(
        input
            .no_evidence
            .as_deref()
            .map(inert_single_line)
            .unwrap_or_default(),
    )
}

/// Rewrite only evidence suffixes whose inert text still matches `expect`.
pub(crate) fn relink_evidence(
    text: &str,
    entries: &[RelinkEntry],
) -> Result<RelinkOutcome, NoteDamage> {
    let parsed = parse_note(text)?;
    let mut note = parsed.note.clone();
    let Evidence::Items(items) = &mut note.evidence else {
        return Ok(RelinkOutcome {
            text: text.to_owned(),
            changed: false,
            skipped: entries.iter().map(|entry| entry.index).collect(),
        });
    };
    let mut skipped = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for entry in entries {
        if !seen.insert(entry.index)
            || items
                .get(entry.index)
                .is_none_or(|item| item.text != entry.expect)
        {
            skipped.push(entry.index);
            continue;
        }
        items[entry.index].link.clone_from(&entry.link);
    }
    let rendered = splice(&parsed, &note)?;
    let changed = rendered != text;
    Ok(RelinkOutcome {
        text: if changed { rendered } else { text.to_owned() },
        changed,
        skipped,
    })
}

/// Splice the new facts and region into the parsed source.
fn splice(parsed: &ParsedNote, note: &AgentNote) -> Result<String, NoteDamage> {
    let mut lines = parsed.lines.clone();
    let ending = lines
        .first()
        .map(|line| line.ending.clone())
        .filter(|ending| !ending.is_empty())
        .unwrap_or_else(|| "\n".to_owned());
    let to_lines = |texts: Vec<String>| -> Vec<Line> {
        texts
            .into_iter()
            .map(|text| Line {
                text,
                ending: ending.clone(),
            })
            .collect()
    };

    // The region lies after the frontmatter, so splicing it first keeps
    // every frontmatter index valid.
    let region = region_lines(note, &ending);
    match parsed.region {
        Some((begin, end)) => {
            let mut region = region;
            if let Some(last) = region.last_mut() {
                last.ending.clone_from(&lines[end].ending);
            }
            lines.splice(begin..=end, region);
        }
        None => {
            let at = parsed.frontmatter_close + 1;
            let mut block = region;
            block.push(Line {
                text: String::new(),
                ending: ending.clone(),
            });
            if lines[parsed.frontmatter_close].ending.is_empty() {
                lines[parsed.frontmatter_close].ending.clone_from(&ending);
            }
            lines.splice(at..at, block);
        }
    }

    let close = parsed.frontmatter_close;
    let spans = yaml_spans::collect_key_spans(&lines[1..close], 1)
        .map_err(NoteDamage::new)?;
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut appended: Vec<String> = Vec::new();
    for key in FRONTMATTER_KEYS {
        let value = note.facts.value(key).expect("owned key");
        match spans.iter().find(|span| span.name == *key) {
            Some(span) => {
                if parsed.stored.get(*key) != Some(&value) {
                    replacements.push((
                        span.start,
                        span.end,
                        frontmatter_line(key, &value),
                    ));
                }
            }
            None if is_sparse_empty(key, &value) => {}
            None => appended.push(frontmatter_line(key, &value)),
        }
    }
    if !appended.is_empty() {
        let block = to_lines(appended);
        lines.splice(close..close, block);
    }
    replacements.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    for (start, end, text) in replacements {
        let ending = lines[end].ending.clone();
        yaml_spans::apply_frontmatter_edits(
            &mut lines,
            start,
            end,
            vec![Line { text, ending }],
        );
    }
    Ok(yaml_spans::join_lines(&lines))
}

/// A sparse dispatch key with nothing to say: never written or appended.
fn is_sparse_empty(key: &str, value: &FactValue) -> bool {
    *value == FactValue::Null && DISPATCH_KEYS.contains(&key)
}

fn frontmatter_line(key: &str, value: &FactValue) -> String {
    match value {
        FactValue::Null => format!("{key}:"),
        FactValue::Text(text) => {
            format!("{key}: {}", yaml_spans::yaml_string_scalar(text))
        }
        FactValue::Count(count) => format!("{key}: {count}"),
        FactValue::Flag(flag) => format!("{key}: {flag}"),
    }
}

/// The managed region, markers included. Every line gets `ending`, except
/// those of the saved SASE block and the contributions that came with another.
fn region_lines(note: &AgentNote, ending: &str) -> Vec<Line> {
    let to_lines = |texts: Vec<String>| {
        texts.into_iter().map(|text| Line {
            text,
            ending: ending.to_owned(),
        })
    };
    let mut lines: Vec<Line> = to_lines(callout_lines(&note.facts)).collect();
    if let Some(recipe) = &note.recipe {
        // Up here, a Bob that does not know the block yet takes none of its
        // lines for evidence or an event.
        lines.extend(to_lines(vec![
            String::new(),
            RECIPE_HEADER.to_owned(),
            String::new(),
        ]));
        lines.extend(recipe.lines(ending));
    }
    lines.extend(to_lines(evidence_lines(&note.evidence)));
    if let Some(contributions) = &note.contributions {
        lines.extend(to_lines(vec![String::new()]));
        lines.extend(contributions.lines(ending));
    }
    lines.extend(to_lines(report_lines(note)));
    lines
}

/// The begin marker and the return callout.
fn callout_lines(facts: &AgentFacts) -> Vec<String> {
    let mut lines = vec![REGION_BEGIN.to_owned()];
    let (callout, headline) = callout_head(facts.state);
    let since = facts
        .state_since
        .as_deref()
        .and_then(minute_of)
        .map(|minute| format!("{ENTRY_SEPARATOR}since {minute}"))
        .unwrap_or_default();
    lines.push(format!("> [!{callout}] {headline}{since}"));
    if let Some(reason) = &facts.reason {
        lines.push(format!("> **Reason:** {reason}"));
    }
    if let Some(outcome) = &facts.outcome {
        lines.push(format!("> **Outcome:** {outcome}"));
    }
    if let Some(summary) = &facts.summary {
        lines.push(format!("> **Summary:** {summary}"));
    }
    if let Some(verify) = &facts.verify {
        lines.push(format!("> **Verify:** {verify}"));
    }
    lines
}

fn evidence_lines(evidence: &Evidence) -> Vec<String> {
    let mut lines = Vec::new();
    match evidence {
        Evidence::Unreported => {}
        Evidence::Items(items) => {
            lines.push(String::new());
            lines.push(format!("{EVIDENCE_HEADER} ({})**", items.len()));
            lines.push(String::new());
            lines.extend(items.iter().map(|item| {
                let suffix = item
                    .link
                    .as_ref()
                    .map_or_else(String::new, EvidenceLink::suffix);
                format!("- {}{suffix}", item.text)
            }));
        }
        Evidence::Waived(reason) => {
            lines.push(String::new());
            if reason.is_empty() {
                lines.push(NO_EVIDENCE_HEADER.to_owned());
            } else {
                lines.push(format!("{NO_EVIDENCE_HEADER}: {reason}"));
            }
        }
    }
    lines
}

/// Everything below the contributions, and the end marker.
fn report_lines(note: &AgentNote) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(change) = &note.change_request {
        lines.push(String::new());
        lines.push(CHANGE_HEADER.to_owned());
        lines.push(String::new());
        lines.push(format!("- **id:** {}", change.id));
        lines.push(format!("- **requested_at:** {}", change.requested_at));
        lines.push(format!("- **feedback:** {}", change.feedback));
    }
    if !note.timeline.is_empty() {
        lines.push(String::new());
        lines.push(TIMELINE_HEADER.to_owned());
        lines.push(String::new());
        lines.extend(
            note.timeline
                .iter()
                .map(|entry| format!("- {}", entry.body)),
        );
    }
    lines.push(REGION_END.to_owned());
    lines
}

/// Obsidian callout kind and headline for a state. Identity is carried by
/// the shape glyph and the state word, never by color alone.
fn callout_head(state: AgentState) -> (&'static str, &'static str) {
    match state {
        AgentState::Claimed => ("info", "◌ Claimed"),
        AgentState::Queued => ("info", "◌ Queued"),
        AgentState::Held => ("info", "◌ Held"),
        AgentState::Running => ("info", "● Running"),
        AgentState::NeedsYou => ("question", "? Needs you"),
        AgentState::Review => ("success", "✓ Review"),
        AgentState::ReviewThin => ("warning", "✓ Review · no evidence"),
        AgentState::Declined => ("note", "⊘ Declined"),
        AgentState::Failed => ("failure", "✕ Failed"),
        AgentState::Unknown => ("question", "? Unknown"),
        AgentState::Accepted => ("success", "✓ Accepted"),
        AgentState::Dropped => ("note", "– Dropped"),
    }
}

/// `YYYY-MM-DD HH:MM` from an RFC 3339 or offset-free instant.
pub(super) fn minute_of(instant: &str) -> Option<String> {
    let date = instant.get(..10)?;
    let separator = instant.get(10..11)?;
    let time = instant.get(11..16)?;
    let valid = date.len() == 10
        && matches!(separator, "T" | " ")
        && time.as_bytes().get(2) == Some(&b':');
    valid.then(|| format!("{date} {time}"))
}

fn inert_optional(value: Option<&str>) -> Option<String> {
    value.map(inert_single_line).filter(|text| !text.is_empty())
}

/// Why a human verb (`accept`, `drop`, `redo`) cannot rewrite a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SettleError {
    Damaged(NoteDamage),
    /// The note is not in a state this verb may write.
    StateConflict {
        from: AgentState,
        allowed: &'static str,
    },
    EmptyFeedback,
    FeedbackTooLong(usize),
    /// A different change request is already pending.
    RedoPending {
        id: String,
    },
}

impl From<NoteDamage> for SettleError {
    fn from(damage: NoteDamage) -> Self {
        Self::Damaged(damage)
    }
}

/// Set `state: accepted` from `review` or `review_thin`. Already accepted
/// is a no-op. `update` still refuses `accepted` as reserved.
pub(crate) fn apply_accept(
    text: &str,
    clock: &Clock,
) -> Result<UpdateOutcome, SettleError> {
    apply_human_state(
        text,
        clock,
        AgentState::Accepted,
        |state| matches!(state, AgentState::Review | AgentState::ReviewThin),
        "review or review_thin",
    )
}

/// Set `state: dropped` from every state except `running` and `accepted`.
/// Already dropped is a no-op. Never touches the bound task.
pub(crate) fn apply_drop(
    text: &str,
    clock: &Clock,
) -> Result<UpdateOutcome, SettleError> {
    apply_human_state(
        text,
        clock,
        AgentState::Dropped,
        |state| !matches!(state, AgentState::Running | AgentState::Accepted),
        "any state except running and accepted",
    )
}

/// Say on a note that its run is filed in its task's Agent Log: when, and
/// which state the run had. The state itself stays, because only the run's
/// owner can say that nothing of it is left. A logged note is a no-op, so the
/// first time stands.
pub(crate) fn apply_log(
    text: &str,
    clock: &Clock,
) -> Result<UpdateOutcome, SettleError> {
    let parsed = parse_note(text)?;
    let state_before = parsed.note.facts.state;
    if parsed.note.facts.logged_at.is_some() {
        return Ok(UpdateOutcome {
            text: text.to_owned(),
            changed: false,
            stale_run: false,
            state_before,
            events_added: 0,
            note: parsed.note,
        });
    }
    let mut note = parsed.note.clone();
    note.facts.logged_at = Some(clock.instant.clone());
    note.facts.logged_state = Some(state_before.as_str().to_owned());
    note.timeline.push(TimelineEntry::new(clock, "logged"));
    Ok(UpdateOutcome {
        text: splice(&parsed, &note)?,
        changed: true,
        stale_run: false,
        state_before,
        events_added: 1,
        note,
    })
}

fn apply_human_state(
    text: &str,
    clock: &Clock,
    next: AgentState,
    allowed: impl Fn(AgentState) -> bool,
    allowed_words: &'static str,
) -> Result<UpdateOutcome, SettleError> {
    let parsed = parse_note(text)?;
    let state_before = parsed.note.facts.state;
    if state_before == next {
        return Ok(UpdateOutcome {
            text: text.to_owned(),
            changed: false,
            stale_run: false,
            state_before,
            events_added: 0,
            note: parsed.note,
        });
    }
    if !allowed(state_before) {
        return Err(SettleError::StateConflict {
            from: state_before,
            allowed: allowed_words,
        });
    }
    let mut note = parsed.note.clone();
    note.facts.state = next;
    note.facts.state_since = Some(clock.instant.clone());
    if next.is_terminal()
        && note.facts.ended_at.is_none()
        && note.facts.launched_at.is_some()
    {
        note.facts.ended_at = Some(clock.instant.clone());
    }
    note.timeline.push(TimelineEntry::new(clock, next.as_str()));
    let rendered = splice(&parsed, &note)?;
    Ok(UpdateOutcome {
        text: rendered,
        changed: true,
        stale_run: false,
        state_before,
        events_added: 1,
        note,
    })
}

/// Write or replace the change-request block. Same feedback on a pending
/// request is a no-op and keeps the stored UUID.
pub(crate) fn apply_redo(
    text: &str,
    stem: &str,
    feedback: &str,
    replace: bool,
    clock: &Clock,
) -> Result<UpdateOutcome, SettleError> {
    let allowed = "review, review_thin, failed, or declined";
    let parsed = parse_note(text)?;
    let state_before = parsed.note.facts.state;
    if !state_before.takes_redo() {
        return Err(SettleError::StateConflict {
            from: state_before,
            allowed,
        });
    }
    let raw = feedback.trim();
    if raw.is_empty() {
        return Err(SettleError::EmptyFeedback);
    }
    let chars = raw.chars().count();
    if chars > FEEDBACK_MAX_CHARS {
        return Err(SettleError::FeedbackTooLong(chars));
    }
    let inert = inert_single_line(raw);
    if inert.is_empty() {
        return Err(SettleError::EmptyFeedback);
    }
    if let Some(pending) = &parsed.note.change_request {
        if pending.feedback == inert {
            return Ok(UpdateOutcome {
                text: text.to_owned(),
                changed: false,
                stale_run: false,
                state_before,
                events_added: 0,
                note: parsed.note,
            });
        }
        if !replace {
            return Err(SettleError::RedoPending {
                id: pending.id.clone(),
            });
        }
    }
    let id = change_request_id(stem, &inert, &clock.instant);
    let mut note = parsed.note.clone();
    let change = ChangeRequest {
        id: id.clone(),
        requested_at: clock.instant.clone(),
        feedback: inert,
    };
    note.facts.change_request = Some(id);
    note.change_request = Some(change);
    note.timeline
        .push(TimelineEntry::new(clock, "change requested"));
    let rendered = splice(&parsed, &note)?;
    Ok(UpdateOutcome {
        text: rendered,
        changed: true,
        stale_run: false,
        state_before,
        events_added: 1,
        note,
    })
}

/// Set sparse `next:` on a superseded note. `None` when it already names
/// `next`.
pub(crate) fn set_next(
    text: &str,
    next: &str,
) -> Result<Option<String>, NoteDamage> {
    let parsed = parse_note(text)?;
    if parsed.note.facts.next.as_deref() == Some(next) {
        return Ok(None);
    }
    let mut note = parsed.note.clone();
    note.facts.next = Some(next.to_owned());
    let rendered = splice(&parsed, &note)?;
    Ok((rendered != text).then_some(rendered))
}

/// A v4-shaped UUID from SHA-256 of the stem, feedback, instant, and pid.
/// Stored on the note so an exact retry reuses it instead of hashing again.
fn change_request_id(stem: &str, feedback: &str, instant: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(stem.as_bytes());
    hasher.update([0]);
    hasher.update(feedback.as_bytes());
    hasher.update([0]);
    hasher.update(instant.as_bytes());
    hasher.update([0]);
    hasher.update(std::process::id().to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-\
         {:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}
