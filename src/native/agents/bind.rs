//! `bob agents bind`: name an agent on its task's own line.
//!
//! One bind is one guarded vault transaction, planned against bytes read
//! under the vault lock:
//!
//! 1. Resolve the task. A stale `--expect` digest exits 3 and a closed task
//!    exits 2; neither writes anything.
//! 2. Create the agent note (`<agents.folder>/<YYYY>/<stem>.md`, state
//!    `running`, origin `bind`). A stem already used by another run gets a
//!    numeric suffix.
//! 3. Rewrite the task line once: consume live `#agent` tags (a retired
//!    `#agent_plan` or `#agent_research` tag refuses before any write), put
//!    `[[<folder>/<YYYY>/<stem>|🤖 <name>]]` before the trailing fields and
//!    block ID (replacing a link to a different agent note), mint a block ID
//!    when the task has none, and raise Ready or Next to In Progress
//!    (`decisions:task-lanes-are-sticky`; derived Blocked is never touched,
//!    `decisions:task-status-is-derived`).
//! 4. Stamp one Work Log entry (`decisions:task-log-entries-are-stamped-at-write`).
//!
//! Rebinding the same agent and run to the same task changes nothing. Every
//! later state change goes to the agent note only (`bob agents update`).
//!
//! Claim mode (`--state claimed --origin dispatch --request ID --bead ID`)
//! is the dispatch bridge's bind: owner-checked by the CLI, it writes a
//! `claimed` note with `origin: dispatch`, the request, and the bead, with
//! `run` set to the request ID and no host (the worker's host is not known
//! yet). The note also keeps the task's `sase` block as the claim read it,
//! because the task's own may change while the run works. The same agent and
//! request replays it byte-identically; a later manual bind of that agent to
//! the same task adopts the claimed note instead of writing a `-2` note and a
//! second pickup; another request for the same task and agent refuses
//! (`request_conflict`).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use chrono::{Datelike, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::native::{
    agent_tags, capture_block_ids, capture_work_log,
    gmail::body::inert_single_line,
    idea_notes::{home_on_disk, partner_on_disk},
    note_tasks::{self, NoteTask, NoteTaskSettings},
    task_fields, task_status_hooks,
    vault_links::NoteIndex,
    vault_sync::hostname_slug,
};

use super::{
    links::{agent_link, agent_link_spans, strip_agent_links_in},
    model::{
        AgentFacts, AgentMode, AgentOrigin, AgentSize, AgentState,
        AgentVisibility,
    },
    note::{
        new_note, parse_note, render_note, set_next, NewAgentNote, PICKUP_EVENT,
    },
    requests::{self, block_digest, Lane, RequestError, ResolvedTask},
    store::{clock_at, read_note, AgentsError, AgentsVault, Located},
};

/// Exit status for a stale `--expect` digest.
pub(crate) const EXIT_STALE_DIGEST: i32 = 3;

/// Raw `bob agents bind` input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BindInput {
    pub(crate) locator: String,
    pub(crate) agent: String,
    pub(crate) run: Option<String>,
    pub(crate) expect: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) project: Option<String>,
    pub(crate) mode: Option<AgentMode>,
    /// Claim mode: the dispatch request and bead. `None` is a manual bind.
    pub(crate) claim: Option<ClaimInput>,
    /// Claim-only: replace this stem's link with the new generation.
    pub(crate) supersedes: Option<String>,
    pub(crate) size: Option<AgentSize>,
    pub(crate) visibility: Option<AgentVisibility>,
    /// Claim-only: how the Work Log told of this request when it was claimed
    /// before. Claiming it once more is not a second pickup.
    pub(crate) pickup: Option<Pickup>,
}

/// A Work Log entry that says who picked a task up, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pickup {
    pub(crate) stamp: String,
    pub(crate) entry: String,
}

impl Pickup {
    /// Whether this row of a Work Log is the entry.
    pub(crate) fn is_on(&self, line: &str) -> bool {
        line.contains(self.stamp.as_str())
            && line.trim_end().ends_with(self.entry.as_str())
    }
}

/// The dispatch identity of a claim-mode bind, raw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ClaimInput {
    pub(crate) request: String,
    pub(crate) bead: String,
}

/// What a bind changes, for the success report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BindReport {
    /// Anything was written.
    pub(crate) changed: bool,
    /// The filename-safe agent name: the link alias and the stem's base.
    pub(crate) name: String,
    pub(crate) run: String,
    pub(crate) mode: String,
    pub(crate) host: Option<String>,
    /// The bind reused a note it did not match by run: a manual bind
    /// adopting a dispatch claim on the same task.
    pub(crate) adopted: bool,
    /// A claim-mode bind (`--state claimed --origin dispatch`).
    pub(crate) claimed: bool,
    pub(crate) stem: String,
    pub(crate) note_path: String,
    pub(crate) note_created: bool,
    pub(crate) link: String,
    pub(crate) residence: String,
    pub(crate) line: usize,
    pub(crate) locator: String,
    pub(crate) block_id: String,
    pub(crate) block_id_minted: bool,
    pub(crate) task_link: String,
    pub(crate) lane_before: &'static str,
    pub(crate) lane: &'static str,
    pub(crate) lane_raised: bool,
    pub(crate) digest_before: String,
    pub(crate) digest: String,
    pub(crate) consumed_tags: Vec<&'static str>,
    /// Stems of the agent notes whose links this bind replaced.
    pub(crate) replaced: Vec<String>,
    /// The stamped Work Log entry body, when one was written.
    pub(crate) work_log: Option<String>,
    /// The same entry before it is stamped.
    pub(crate) pickup: Option<Pickup>,
}

/// A planned bind: the writes to install, in order, and the report.
#[derive(Debug, Clone)]
pub(crate) struct BindPlan {
    /// The agent note to create, when it does not exist yet.
    pub(crate) note: Option<(PathBuf, String)>,
    /// The superseded note, when `--supersedes`: its path, bytes as read, and
    /// bytes with `next:`.
    pub(crate) prior: Option<(PathBuf, String, String)>,
    /// The residence note: absolute path, bytes as read, bytes to write.
    pub(crate) residence: (PathBuf, String, String),
    pub(crate) report: BindReport,
}

/// Plan one bind against the vault as it is now. Reads only.
pub(crate) fn plan_bind(
    vault: &AgentsVault,
    settings: &NoteTaskSettings,
    input: &BindInput,
    now: NaiveDateTime,
) -> Result<BindPlan, AgentsError> {
    let name = agent_name(&input.agent)?;
    let claim = input.claim.as_ref().map(claim_ids).transpose()?;
    let run = match (input.run.as_deref().map(str::trim), &claim) {
        (Some(""), _) => {
            return Err(AgentsError::refused(
                "invalid_value",
                "--run must not be empty".to_owned(),
            ));
        }
        (Some(run), Some(claim)) if run != claim.request => {
            return Err(AgentsError::refused(
                "invalid_value",
                format!(
                    "a claim's run is its request: --run {run:?} must equal \
                     --request {:?}, or be left out",
                    claim.request
                ),
            ));
        }
        (Some(run), _) => run.to_owned(),
        (None, Some(claim)) => claim.request.clone(),
        (None, None) => name.clone(),
    };
    let host = if claim.is_some() {
        None
    } else {
        input.host.as_deref()
    };
    let expect = input.expect.as_deref().map(parse_expect).transpose()?;
    let resolved =
        requests::resolve_task(vault.notes(), settings, &input.locator)
            .map_err(request_error)?;
    let residence = slash_path(&resolved.relative);
    let digest_before =
        block_digest(&resolved.contents, &resolved.task, &resolved.scan);
    if let Some(expect) = &expect
        && *expect != digest_before
    {
        return Err(AgentsError {
            code: "digest_mismatch",
            message: format!(
                "the task block at {residence} line {} changed since it was \
                 read (expected digest {expect}, now {digest_before}); read \
                 it again with `bob agents requests -t` and bind again",
                resolved.task.line_index + 1
            ),
            exit_code: EXIT_STALE_DIGEST,
        });
    }
    let lane_before = resolved.lane();
    if lane_before.is_closed() {
        return Err(AgentsError::refused(
            "task_closed",
            format!(
                "the task at {residence} line {} is {}; only a live task can \
                 be bound",
                resolved.task.line_index + 1,
                lane_before.as_str()
            ),
        ));
    }

    let lines = logical_lines(&resolved.contents);
    let line = lines
        .get(resolved.task.line_index)
        .copied()
        .unwrap_or_default();
    let existing_links = agent_link_spans(line, &vault.folder);
    let block_id = match &resolved.task.block_id {
        Some(id) => id.clone(),
        None => mint_id(&resolved, settings, vault)?,
    };
    let block_id_minted = resolved.task.block_id.is_none();
    let target = link_target(&resolved.relative, &resolved.note_index);
    let task_link = format!("[[{target}#^{block_id}]]");
    let raw_agent = inert_single_line(input.agent.trim());
    let stored_run = inert_single_line(&run);

    let linked_notes: Vec<&str> =
        existing_links.iter().map(|span| span.note_path()).collect();
    let supersedes = match input.supersedes.as_deref().map(str::trim) {
        None => None,
        Some("") => {
            return Err(AgentsError::refused(
                "invalid_value",
                "--supersedes must not be empty".to_owned(),
            ));
        }
        Some(_) if claim.is_none() => {
            return Err(AgentsError::refused(
                "invalid_value",
                "--supersedes is only valid with a dispatch claim".to_owned(),
            ));
        }
        Some(stem) => {
            validate_supersedes_stem(stem)?;
            let _ = vault.locate(stem)?;
            Some(stem.to_owned())
        }
    };
    let stored_claim = claim.as_ref().map(|claim| StoredClaim {
        request: inert_single_line(&claim.request),
        bead: inert_single_line(&claim.bead),
    });
    let slot = find_slot(
        vault,
        &SlotQuery {
            name: &name,
            agent: &raw_agent,
            run: &stored_run,
            claim: stored_claim.as_ref(),
            task_link: &task_link,
            linked: &linked_notes,
            supersedes: supersedes.as_deref(),
        },
    )?;
    let mut stored_mode = None;
    let mut adopted = false;
    let mut report_run = stored_run.clone();
    let (stem, note_relative, existing) = match slot {
        Slot::Existing {
            located,
            facts,
            adopted: by_adoption,
        } => {
            stored_mode = facts.mode;
            adopted = by_adoption;
            report_run = facts.run;
            let linked = linked_notes.contains(&note_stem_path(&located));
            if !linked
                && facts.task.as_deref().is_some_and(|task| task != task_link)
            {
                return Err(AgentsError::refused(
                    "agent_run_bound",
                    format!(
                        "agent `{name}` run `{run}` is already bound to {} \
                         ({}); one run binds one task",
                        facts.task.unwrap_or_default(),
                        located.relative
                    ),
                ));
            }
            (located.stem.clone(), located.relative.clone(), true)
        }
        Slot::Free(stem) => {
            let relative = vault.relative_for(now.year(), &stem);
            (stem, relative, false)
        }
    };
    let note_path_no_md = note_relative
        .strip_suffix(".md")
        .unwrap_or(&note_relative)
        .to_owned();
    let link = link_for(&vault.folder, &note_path_no_md, &name);
    let already_linked = existing_links
        .iter()
        .any(|span| span.note_path() == note_path_no_md);
    if let Some(prior_stem) = &supersedes {
        let currently_linked =
            existing_links.iter().any(|span| span.stem() == prior_stem);
        // An exact retry is already linked as the new generation, so the
        // superseded stem is no longer on the line.
        if !already_linked && !currently_linked {
            return Err(AgentsError::refused(
                "invalid_value",
                format!(
                    "--supersedes `{prior_stem}` is not the agent currently \
                     linked on this task"
                ),
            ));
        }
    }

    let mode;
    let mut linked = Linked::unchanged(&resolved.contents, lane_before);
    let mut pickup = None;
    if already_linked {
        mode = input.mode.unwrap_or(AgentMode::Manual);
        if block_id_minted {
            linked.contents = add_block_id(
                &resolved.contents,
                resolved.task.line_index,
                &block_id,
            );
        }
    } else {
        if let Some(retired) = agent_tags::first_retired_tag(line) {
            return Err(AgentsError::refused(
                agent_tags::RETIRED_AGENT_TAG,
                agent_tags::retired_bind_message(retired),
            ));
        }
        mode = input.mode.unwrap_or(
            if agent_tags::line_tag_spans(line).is_empty() {
                AgentMode::Manual
            } else {
                AgentMode::Direct
            },
        );
        let picked_up = input.pickup.clone().unwrap_or_else(|| {
            let host = host.map(inert_single_line);
            let mut entry = format!("🤖 {name} picked up");
            if let Some(host) = host.as_deref().filter(|host| !host.is_empty())
            {
                entry.push_str(&format!(" on {host}"));
            }
            if let Some(previous) = existing_links.first() {
                entry.push_str(&format!(
                    " (after {})",
                    inert_single_line(previous.display_name())
                ));
            }
            Pickup {
                stamp: capture_work_log::work_log_stamp(now),
                entry,
            }
        });
        linked = link_agent(
            &resolved.contents,
            &resolved.task,
            &vault.folder,
            &link,
            block_id_minted.then_some(block_id.as_str()),
            &picked_up,
        );
        pickup = Some(picked_up);
    }
    let Linked {
        contents: after,
        lane,
        consumed,
        replaced,
        work_log,
    } = linked;

    let note = if existing {
        None
    } else {
        let event = match (host, replaced.is_empty()) {
            (Some(host), true) => format!("{PICKUP_EVENT} on {host}"),
            (Some(host), false) => {
                format!(
                    "{PICKUP_EVENT} on {host} (after {})",
                    replaced.join(", ")
                )
            }
            (None, true) => PICKUP_EVENT.to_owned(),
            (None, false) => {
                format!("{PICKUP_EVENT} (after {})", replaced.join(", "))
            }
        };
        let home =
            home_on_disk(&vault.root, &resolved.relative, &resolved.contents);
        let parent =
            format!("[[{}]]", link_target(&home, &resolved.note_index));
        let (state, origin) = if claim.is_some() {
            (AgentState::Claimed, AgentOrigin::Dispatch)
        } else {
            (AgentState::Running, AgentOrigin::Bind)
        };
        let mut fresh = new_note(
            &NewAgentNote {
                agent: input.agent.trim(),
                run: &run,
                state,
                request: claim.as_ref().map(|claim| claim.request.as_str()),
                bead: claim.as_ref().map(|claim| claim.bead.as_str()),
                parent: Some(&parent),
                task: Some(&task_link),
                project: input.project.as_deref(),
                mode,
                origin,
                model: input.model.as_deref(),
                host,
                event: Some(&event),
            },
            &clock_at(now),
        );
        if claim.is_some() {
            let hostname = hostname_slug();
            fresh.facts.dispatch_host =
                Some(vault.machines.name_of(&hostname).to_owned());
            fresh.save_recipe(
                resolved.scan.sase_block(resolved.task.line_index),
            );
        }
        if let Some(size) = input.size {
            fresh.facts.size = Some(size.as_str().to_owned());
        }
        if let Some(visibility) = input.visibility {
            fresh.facts.visibility = Some(visibility.as_str().to_owned());
        }
        Some((vault.root.join(&note_relative), render_note(&fresh)))
    };

    let prior = if let Some(prior_stem) = &supersedes {
        let located = vault.locate(prior_stem)?;
        let text = read_note(&located)?;
        match set_next(&text, &stem) {
            Ok(Some(updated)) => Some((located.absolute, text, updated)),
            Ok(None) => None,
            Err(damage) => {
                return Err(AgentsError::refused(
                    "agent_note_damaged",
                    format!(
                        "{} is damaged: {}",
                        located.relative, damage.reason
                    ),
                ));
            }
        }
    } else {
        None
    };

    if after != resolved.contents
        && let Err(message) =
            agent_tags::check_sase_block_preservation_with_anchor(
                &resolved.contents,
                &after,
                (already_linked && block_id_minted)
                    .then_some(resolved.task.line_index),
                settings,
            )
    {
        return Err(AgentsError::refused(
            agent_tags::AGENT_REQUEST_REFUSED,
            message,
        ));
    }
    let rescanned = note_tasks::scan(&after, settings);
    let digest = rescanned.task_at(resolved.task.line_index).map_or_else(
        || digest_before.clone(),
        |task| block_digest(&after, task, &rescanned),
    );
    let changed =
        note.is_some() || prior.is_some() || after != resolved.contents;
    let report = BindReport {
        changed,
        name,
        run: report_run,
        mode: stored_mode.unwrap_or_else(|| mode.as_str().to_owned()),
        host: host.map(inert_single_line),
        adopted,
        claimed: claim.is_some(),
        stem,
        note_path: note_relative,
        note_created: note.is_some(),
        link,
        locator: format!("{residence}#^{block_id}"),
        residence,
        line: resolved.task.line_index + 1,
        block_id,
        block_id_minted,
        task_link,
        lane_before: lane_before.as_str(),
        lane: lane.as_str(),
        lane_raised: lane != lane_before,
        digest_before,
        digest,
        consumed_tags: consumed,
        replaced,
        work_log,
        pickup,
    };
    Ok(BindPlan {
        note,
        prior,
        residence: (
            vault.root.join(&resolved.relative),
            resolved.contents,
            after,
        ),
        report,
    })
}

/// A note after one more agent was linked on a task's line.
pub(crate) struct Linked {
    pub(crate) contents: String,
    lane: Lane,
    consumed: Vec<&'static str>,
    /// Stems of the agent notes whose links went.
    replaced: Vec<String>,
    /// The stamped Work Log entry, when one was written.
    work_log: Option<String>,
}

impl Linked {
    fn unchanged(contents: &str, lane: Lane) -> Self {
        Self {
            contents: contents.to_owned(),
            lane,
            consumed: Vec::new(),
            replaced: Vec::new(),
            work_log: None,
        }
    }
}

/// Rewrite the line of `task` for the agent in `link` and log the pickup, as
/// step 3 and 4 of a bind say. An entry the task already has is not written
/// again. The new contents come from these arguments alone, so making the same
/// edit on another machine gives the same line.
pub(crate) fn link_agent(
    contents: &str,
    task: &NoteTask,
    folder: &str,
    link: &str,
    mint: Option<&str>,
    pickup: &Pickup,
) -> Linked {
    let lines = logical_lines(contents);
    let line = lines.get(task.line_index).copied().unwrap_or_default();
    let links = agent_link_spans(line, folder);
    let tags = agent_tags::line_tag_spans(line);
    let lane = requests::task_lane(task);
    let raise = matches!(lane, Lane::Ready | Lane::Next);
    let new_line = rewrite_line(
        line,
        &LineEdit {
            tags: tags.iter().map(|(start, end, _)| (*start, *end)).collect(),
            links: links.iter().map(|span| (span.start, span.end)).collect(),
            link,
            block_id: task.block_id.as_deref(),
            mint,
            raise,
        },
    );
    let mut linked = Linked {
        contents: replace_line(contents, task.line_index, &new_line),
        lane: if raise { Lane::InProgress } else { lane },
        consumed: tags.iter().map(|(_, _, entry)| entry.tag).collect(),
        replaced: links.iter().map(|span| span.stem().to_owned()).collect(),
        work_log: None,
    };
    let is_logged = requests::block_lines(contents, task)
        .iter()
        .any(|line| pickup.is_on(line));
    if is_logged {
        return linked;
    }
    let node = capture_work_log::WorkLogNode {
        marker: "-".to_owned(),
        body_text: pickup.entry.clone(),
        children: Vec::new(),
        source_line: None,
    };
    if let Some(write) = capture_work_log::write_work_log_group(
        &linked.contents,
        task.line_index,
        std::slice::from_ref(&node),
        &pickup.stamp,
        None,
    ) {
        linked.contents = write.contents;
        linked.work_log = write.entries.into_iter().next();
    }
    linked
}

/// `contents` with `^id` at the end of a task's line.
pub(crate) fn add_block_id(contents: &str, index: usize, id: &str) -> String {
    let line = logical_lines(contents)
        .get(index)
        .copied()
        .unwrap_or_default();
    replace_line(contents, index, &format!("{} ^{id}", line.trim_end()))
}

fn validate_supersedes_stem(stem: &str) -> Result<(), AgentsError> {
    super::store::validate_stem(stem)
}

/// The filename-safe agent name: the link alias and the note stem's base.
/// Characters outside letters, digits, `-`, `_`, and `.` become `-`.
pub(crate) fn agent_name(raw: &str) -> Result<String, AgentsError> {
    let mut name = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        let keep = ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.');
        let ch = if keep { ch } else { '-' };
        if ch == '-' && name.ends_with('-') {
            continue;
        }
        name.push(ch);
    }
    let mut name = name.trim_matches(|ch| ch == '-' || ch == '.').to_owned();
    if name.to_ascii_lowercase().ends_with(".md") {
        let cut = name.len() - 3;
        name.replace_range(cut..=cut, "-");
    }
    if name.is_empty() {
        return Err(AgentsError::refused(
            "invalid_agent",
            format!(
                "agent name {raw:?} has no letters or digits to name a note"
            ),
        ));
    }
    super::store::validate_stem(&name)?;
    Ok(name)
}

/// The trimmed claim IDs, refusing an empty one.
fn claim_ids(claim: &ClaimInput) -> Result<ClaimInput, AgentsError> {
    let id = |flag: &str, raw: &str| {
        let id = raw.trim();
        if id.is_empty() {
            Err(AgentsError::refused(
                "invalid_value",
                format!("{flag} must not be empty"),
            ))
        } else {
            Ok(id.to_owned())
        }
    };
    Ok(ClaimInput {
        request: id("--request", &claim.request)?,
        bead: id("--bead", &claim.bead)?,
    })
}

fn parse_expect(raw: &str) -> Result<String, AgentsError> {
    let digest = raw.trim().to_ascii_lowercase();
    let valid = digest.len() == requests::DIGEST_LEN
        && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
    if valid {
        Ok(digest)
    } else {
        Err(AgentsError::refused(
            "invalid_value",
            format!(
                "--expect {raw:?} is not a {}-hex block digest from `bob \
                 agents requests`",
                requests::DIGEST_LEN
            ),
        ))
    }
}

pub(crate) fn request_error(error: RequestError) -> AgentsError {
    AgentsError {
        code: error.code,
        message: error.message,
        exit_code: error.exit_code,
    }
}

/// Where the bound run's note lives.
enum Slot {
    /// A note for this run already exists, with its facts. `adopted` when a
    /// manual bind matched a dispatch claim on its task rather than by run.
    Existing {
        located: Located,
        facts: AgentFacts,
        adopted: bool,
    },
    /// The first stem no note uses yet.
    Free(String),
}

/// A claim's IDs as the note stores them (inert).
struct StoredClaim {
    request: String,
    bead: String,
}

/// What [`find_slot`] looks for.
struct SlotQuery<'a> {
    /// The filename-safe name: the stem's base.
    name: &'a str,
    /// The stored (inert) agent and run.
    agent: &'a str,
    run: &'a str,
    claim: Option<&'a StoredClaim>,
    /// The `[[note#^block-id]]` this bind stores as `task:`.
    task_link: &'a str,
    /// Agent-note paths (no `.md`) the task line links today.
    linked: &'a [&'a str],
    /// Claim-only: the stem this claim is allowed to replace.
    supersedes: Option<&'a str>,
}

/// Find the note for this bind: `name`, then `name-2`, `name-3`, … A note
/// for another run (or a damaged one) keeps its stem, so the first unused
/// stem is the new note's.
///
/// * A claim matches the note carrying its request (exact retry). A note
///   of the same agent carrying another request for the same task refuses
///   (`request_conflict`), as does the same request drafted as another
///   bead.
/// * A manual bind matches the note of its agent and run, or adopts a
///   dispatch claim of its agent on the same task.
fn find_slot(
    vault: &AgentsVault,
    query: &SlotQuery<'_>,
) -> Result<Slot, AgentsError> {
    for ordinal in 1.. {
        let stem = if ordinal == 1 {
            query.name.to_owned()
        } else {
            format!("{}-{ordinal}", query.name)
        };
        let located = match vault.locate(&stem) {
            Ok(located) => located,
            Err(error) if error.code == "agent_note_missing" => {
                return Ok(Slot::Free(stem));
            }
            Err(error) => return Err(error),
        };
        let text = read_note(&located)?;
        let Ok(parsed) = parse_note(&text) else {
            continue;
        };
        let facts = parsed.note.facts;
        if facts.agent != query.agent {
            continue;
        }
        let same_task = facts.task.as_deref() == Some(query.task_link)
            || query.linked.contains(&note_stem_path(&located));
        let existing = |facts: AgentFacts, adopted: bool| Slot::Existing {
            located: located.clone(),
            facts,
            adopted,
        };
        match query.claim {
            Some(claim) => match facts.request.as_deref() {
                Some(request) if request == claim.request => {
                    if facts.bead.as_deref() != Some(claim.bead.as_str()) {
                        return Err(request_conflict(
                            &located,
                            format!(
                                "request `{request}` is already claimed as \
                                 bead `{}`",
                                facts.bead.as_deref().unwrap_or("(none)")
                            ),
                        ));
                    }
                    return Ok(existing(facts, false));
                }
                Some(request) if same_task => {
                    if query.supersedes == Some(located.stem.as_str()) {
                        continue;
                    }
                    return Err(request_conflict(
                        &located,
                        format!(
                            "agent `{}` is already claimed for this task by \
                             request `{request}`",
                            query.agent
                        ),
                    ));
                }
                _ => {}
            },
            None => {
                if facts.run == query.run {
                    return Ok(existing(facts, false));
                }
                let claimed = facts.request.is_some()
                    && facts.origin.as_deref()
                        == Some(AgentOrigin::Dispatch.as_str());
                if claimed && same_task {
                    return Ok(existing(facts, true));
                }
            }
        }
    }
    unreachable!("stem ordinals are unbounded")
}

fn request_conflict(located: &Located, detail: String) -> AgentsError {
    AgentsError::refused(
        "request_conflict",
        format!(
            "{detail} ({}); one request claims one task for one agent",
            located.relative
        ),
    )
}

fn note_stem_path(located: &Located) -> &str {
    located
        .relative
        .strip_suffix(".md")
        .unwrap_or(&located.relative)
}

/// The agent link for the note at `note_path` (no `.md`), whose first
/// segment after the folder is the year.
fn link_for(folder: &str, note_path: &str, name: &str) -> String {
    let rest = note_path
        .strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(note_path);
    match rest.split_once('/') {
        Some((year, stem)) if year.len() == 4 => match year.parse::<i32>() {
            Ok(year) => agent_link(folder, year, stem, name),
            Err(_) => format!("[[{note_path}|🤖 {name}]]"),
        },
        _ => format!("[[{note_path}|🤖 {name}]]"),
    }
}

/// The shortest link target for the residence note: its basename when no
/// other live note shares it, else its vault-relative path.
pub(crate) fn link_target(relative: &Path, notes: &NoteIndex) -> String {
    let path = slash_path(relative);
    let without_md = path.strip_suffix(".md").unwrap_or(&path).to_owned();
    let stem = relative
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    if notes.basename_candidates(stem).len() == 1 {
        stem.to_owned()
    } else {
        without_md
    }
}

/// Mint a block ID from the task's title (agent links and family tags
/// excluded) that no anchor in the note uses yet.
pub(crate) fn mint_id(
    resolved: &ResolvedTask,
    settings: &NoteTaskSettings,
    vault: &AgentsVault,
) -> Result<String, AgentsError> {
    let folder = &vault.folder;
    let used = capture_block_ids::collect_used(&resolved.contents, settings);
    let mut queued = vault.queued_ids(&slash_path(&resolved.relative));
    if let Some(partner) =
        partner_on_disk(&vault.root, &resolved.relative, &resolved.contents)
    {
        queued.extend(vault.queued_ids(&slash_path(&partner.path)));
    }
    let used: HashSet<&str> = used
        .iter()
        .map(|entry| entry.id.as_str())
        .chain(queued.iter().map(String::as_str))
        .collect();
    let description = strip_agent_links_in(&resolved.task.description, folder);
    let without_tags = remove_spans(
        &description,
        &agent_tags::line_tag_spans(&description)
            .into_iter()
            .map(|(start, end, _)| (start, end))
            .collect::<Vec<_>>(),
    );
    let lines = logical_lines(&resolved.contents);
    capture_block_ids::mint_for_task_line(
        &task_status_hooks::title_for_mint(&without_tags),
        lines[resolved.task.line_index],
        &used,
        &resolved.relative,
        &resolved.contents,
        &mut crate::native::collect_done::BlockIdReservations::for_vault(
            &vault.root,
        ),
    )
    .map_err(|message| AgentsError::refused("block_id_unavailable", message))
}

/// One task-line rewrite.
struct LineEdit<'a> {
    /// Family-tag spans to consume.
    tags: Vec<(usize, usize)>,
    /// Spans of links to other agent notes; the new link takes the first.
    links: Vec<(usize, usize)>,
    link: &'a str,
    block_id: Option<&'a str>,
    mint: Option<&'a str>,
    raise: bool,
}

fn rewrite_line(line: &str, edit: &LineEdit<'_>) -> String {
    let raised = if edit.raise {
        raise_checkbox(line)
    } else {
        line.to_owned()
    };
    let mut spans: Vec<(usize, usize)> =
        edit.tags.iter().chain(&edit.links).copied().collect();
    spans.sort_unstable();
    let first_link = edit.links.iter().map(|(start, _)| *start).min();
    let (mut text, link_at) = remove_spans_marking(&raised, &spans, first_link);
    let at = link_at.unwrap_or_else(|| link_slot(&text, edit.block_id));
    let space = if at == 0 || text[..at].ends_with([' ', '\t']) {
        ""
    } else {
        " "
    };
    let trailing = if text[at..].starts_with([' ', '\t']) || at == text.len() {
        ""
    } else {
        " "
    };
    text.insert_str(at, &format!("{space}{}{trailing}", edit.link));
    if let Some(id) = edit.mint {
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
        text.push_str(&format!(" ^{id}"));
    }
    text
}

/// Remove each span plus one space or tab before it.
pub(super) fn remove_spans(text: &str, spans: &[(usize, usize)]) -> String {
    remove_spans_marking(text, spans, None).0
}

/// [`remove_spans`], also reporting where the span starting at `mark` was
/// (in output coordinates, before its removed leading space).
fn remove_spans_marking(
    text: &str,
    spans: &[(usize, usize)],
    mark: Option<usize>,
) -> (String, Option<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut marked = None;
    for &(start, end) in spans {
        if start < cursor {
            continue;
        }
        let mut cut = start;
        if cut > cursor && text[..cut].ends_with([' ', '\t']) {
            cut -= 1;
        }
        out.push_str(&text[cursor..cut]);
        if Some(start) == mark {
            marked = Some(out.len());
        }
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    (out, marked)
}

/// Where a new agent link goes: after the description, before the trailing
/// `[k:: v]` / `(k:: v)` fields and the block ID.
fn link_slot(text: &str, block_id: Option<&str>) -> usize {
    let mut end = text.trim_end().len();
    if let Some(id) = block_id
        && let Some(stripped) = text[..end].strip_suffix(&format!("^{id}"))
    {
        end = stripped.trim_end().len();
    }
    loop {
        let head = &text[..end];
        let last = task_fields::all_inline_fields(head)
            .into_iter()
            .rfind(|field| field.end == head.len());
        match last {
            Some(field) => end = text[..field.start].trim_end().len(),
            None => break,
        }
    }
    end
}

/// The line with a Ready or Next checkbox raised to In Progress `[/]`.
fn raise_checkbox(line: &str) -> String {
    let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[lead..];
    let marker = rest
        .find(' ')
        .filter(|&at| at > 0 && at <= 10)
        .map(|at| at + 1);
    let Some(marker) = marker else {
        return line.to_owned();
    };
    let at = lead + marker;
    let bytes = line.as_bytes();
    if bytes.get(at) == Some(&b'[')
        && matches!(bytes.get(at + 1), Some(b' ' | b'*'))
        && bytes.get(at + 2) == Some(&b']')
    {
        let mut raised = line.to_owned();
        raised.replace_range(at + 1..at + 2, "/");
        raised
    } else {
        line.to_owned()
    }
}

/// Logical lines with endings dropped, indexed like `note_tasks::scan`.
pub(super) fn logical_lines(contents: &str) -> Vec<&str> {
    contents
        .split_inclusive('\n')
        .map(|segment| {
            let text = segment.strip_suffix('\n').unwrap_or(segment);
            text.strip_suffix('\r').unwrap_or(text)
        })
        .collect()
}

/// `contents` with logical line `index` replaced, its ending kept.
pub(super) fn replace_line(
    contents: &str,
    index: usize,
    new_line: &str,
) -> String {
    let mut out = String::with_capacity(contents.len() + new_line.len());
    for (current, segment) in contents.split_inclusive('\n').enumerate() {
        if current == index {
            let ending = if segment.ends_with("\r\n") {
                "\r\n"
            } else if segment.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            out.push_str(new_line);
            out.push_str(ending);
        } else {
            out.push_str(segment);
        }
    }
    out
}

pub(super) fn slash_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}
