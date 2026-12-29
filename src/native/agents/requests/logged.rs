//! The runs that a task's Agent Log holds, read from the same notes as its
//! record (`docs/agents.md`, "Logged runs").
//!
//! A log entry is text that anybody can type, and the next run may start once
//! every logged one is settled. So a run counts only when the entry and its
//! agent note name each other. One more kind is listed: a run that is logged
//! but not settled, and whose entry is gone. It may still be stopping, and a
//! deleted line must not hide that.

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use chrono::DateTime;
use serde::Serialize;

use super::{relative_of, slash_path, NoteTask, NoteView, Notes, Vault};
use crate::native::{
    agent_log,
    agents::{
        links::parse_task_link,
        model::AgentFacts,
        note::{frontmatter_mapping, parse_note, Evidence, EvidenceItem},
    },
    capture::line_spans,
    vault_cache::{self, CacheError},
    vault_links::LinkResolution,
    walks::agents::{exact_file, is_agent_note},
};

const UNSETTLED_NAMESPACE: &str = "agent_unsettled_logs";
const UNSETTLED_SCHEMA: u32 = 1;
const UNSETTLED_INPUT: &[u8] = b"agent-unsettled-logs-v1";

/// One logged run: an entry of `logged_runs[]`. A key that an agent note has
/// too means the same here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LoggedRunRecord {
    pub(crate) stem: String,
    /// Vault-relative path of the agent note.
    pub(crate) path: String,
    pub(crate) agent: String,
    pub(crate) bead: Option<String>,
    pub(crate) project: Option<String>,
    pub(crate) visibility: Option<String>,
    /// The machine that settles the run.
    pub(crate) owner: Option<String>,
    pub(crate) logged_at: String,
    /// `None` while something of the run may be left.
    pub(crate) log_settled_at: Option<String>,
    /// The state now, which is `dropped` once the run is settled.
    pub(crate) state: &'static str,
    /// The state the run had when it was logged.
    pub(crate) logged_state: Option<String>,
    pub(crate) outcome: Option<String>,
    pub(crate) summary: Option<String>,
    pub(crate) verify: Option<String>,
    pub(crate) evidence: Vec<LoggedEvidence>,
    /// Whether the task's Agent Log still has the run's entry.
    pub(crate) entry: bool,
}

/// One evidence item, inert as the agent note has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LoggedEvidence {
    pub(crate) text: String,
    pub(crate) link: Option<LoggedEvidenceLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LoggedEvidenceLink {
    pub(crate) status: String,
    pub(crate) url: Option<String>,
    pub(crate) label: String,
    pub(crate) project: Option<String>,
}

impl From<&EvidenceItem> for LoggedEvidence {
    fn from(item: &EvidenceItem) -> Self {
        Self {
            text: item.text.clone(),
            link: item.link.as_ref().map(|link| LoggedEvidenceLink {
                status: link.status.clone(),
                url: link.url.clone(),
                label: link.label.clone(),
                project: link.project.clone(),
            }),
        }
    }
}

/// An agent note whose run is logged and not settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unsettled {
    /// The agent note without `.md`.
    note: String,
    /// Its `task:` link.
    task: String,
}

/// The agent notes in `paths`.
pub(super) fn agent_paths(
    root: &Path,
    folder: &str,
    paths: &[PathBuf],
) -> Vec<PathBuf> {
    let agents = root.join(folder);
    paths
        .iter()
        .filter(|path| path.starts_with(&agents))
        .filter(|path| {
            let note = slash_path(&relative_of(root, path));
            is_agent_note(folder, without_md(&note))
        })
        .cloned()
        .collect()
}

fn without_md(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}

impl Vault<'_> {
    /// The logged runs of `task`, newest first.
    pub(super) fn logged_runs(
        &mut self,
        relative: &Path,
        note: &NoteView<'_>,
        task: &NoteTask,
    ) -> Vec<LoggedRunRecord> {
        // An agent note names its task by the block ID.
        let Some(id) = task.block_id.as_deref() else {
            return Vec::new();
        };
        let entries = agent_log::runs_of(
            note.contents,
            &line_spans(note.contents),
            &note.scan.markdown,
            task.line_index,
            self.agents_folder,
        );
        let mut seen: Vec<String> = Vec::new();
        let mut runs = Vec::new();
        for entry in entries {
            if seen.contains(&entry.note)
                || !is_agent_note(self.agents_folder, &entry.note)
            {
                continue;
            }
            runs.extend(self.logged_run(&entry.note, relative, id, true));
            seen.push(entry.note);
        }
        for left in self.unsettled().iter() {
            if !seen.contains(&left.note)
                && self.is_link_to(&left.task, relative, id)
            {
                runs.extend(self.logged_run(&left.note, relative, id, false));
            }
        }
        // The log is in this order already, but a run without an entry is not
        // in it.
        runs.sort_by_key(|run| {
            std::cmp::Reverse(
                DateTime::parse_from_rfc3339(&run.logged_at)
                    .map(|at| at.timestamp())
                    .ok(),
            )
        });
        runs
    }

    /// The run of one agent note, if it was logged for the task with block ID
    /// `id` in the note at `relative`.
    fn logged_run(
        &mut self,
        note: &str,
        relative: &Path,
        id: &str,
        entry: bool,
    ) -> Option<LoggedRunRecord> {
        let path = format!("{note}.md");
        let Some(text) = self.notes.agent_note_text(Path::new(&path)) else {
            self.warn_once(format!(
                "{path}: this agent note cannot be read, so its logged run \
                 is not listed"
            ));
            return None;
        };
        let parsed = match parse_note(&text) {
            Ok(parsed) => parsed.note,
            Err(damage) => {
                self.warn_once(format!(
                    "{path}: this agent note is damaged ({}), so its logged \
                     run is not listed",
                    damage.reason
                ));
                return None;
            }
        };
        let AgentFacts {
            agent,
            task,
            bead,
            project,
            visibility,
            dispatch_host,
            logged_at,
            log_settled_at,
            logged_state,
            state,
            outcome,
            summary,
            verify,
            ..
        } = parsed.facts;
        let logged_at = logged_at?;
        if !self.is_link_to(&task?, relative, id) {
            return None;
        }
        Some(LoggedRunRecord {
            stem: note.rsplit('/').next().unwrap_or(note).to_owned(),
            path,
            agent,
            bead,
            project,
            visibility,
            owner: self.machine_routing.note_owner(dispatch_host.as_deref()),
            logged_at,
            log_settled_at,
            state: state.as_str(),
            logged_state,
            outcome,
            summary,
            verify,
            evidence: match &parsed.evidence {
                Evidence::Items(items) => {
                    items.iter().map(LoggedEvidence::from).collect()
                }
                Evidence::Unreported | Evidence::Waived(_) => Vec::new(),
            },
            entry,
        })
    }

    /// Whether an agent note's `task:` link names the block `id` in the note
    /// at `relative`.
    fn is_link_to(&mut self, link: &str, relative: &Path, id: &str) -> bool {
        let Some((target, block)) = parse_task_link(link) else {
            return false;
        };
        if block != id {
            return false;
        }
        if target == without_md(&slash_path(relative)) {
            return true;
        }
        // Bob writes the whole path when two notes share a name. The resolver
        // would take a live one of them for the one in `done/`.
        !self.root.join(format!("{target}.md")).is_file()
            && matches!(
                self.resolve_note(None, target),
                Ok(LinkResolution::Found(path)) if path == relative
            )
    }

    fn unsettled(&mut self) -> Rc<[Unsettled]> {
        if let Some(known) = &self.unsettled {
            return known.clone();
        }
        let (found, warnings) =
            read_unsettled(self.notes, self.agents_folder, &self.agent_paths);
        for warning in warnings {
            self.warn_once(warning);
        }
        self.unsettled.insert(found.into()).clone()
    }
}

/// Every logged run that nobody has settled, and a warning for each agent
/// note that cannot be read.
fn read_unsettled(
    notes: Notes<'_>,
    folder: &str,
    paths: &[PathBuf],
) -> (Vec<Unsettled>, Vec<String>) {
    let loaded = vault_cache::load_namespace_lenient(
        notes.root(),
        paths,
        UNSETTLED_NAMESPACE,
        UNSETTLED_SCHEMA,
        UNSETTLED_INPUT,
        |path, _relative, bytes| {
            let text = std::str::from_utf8(bytes).map_err(|error| {
                CacheError::new(
                    path,
                    std::io::Error::new(std::io::ErrorKind::InvalidData, error),
                )
            })?;
            Ok(unsettled_task(text).into_iter().collect::<Vec<String>>())
        },
    );
    let (mut tasks, errors) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => (Default::default(), vec![error]),
    };
    let warnings = errors
        .into_iter()
        .map(|error| {
            let relative = slash_path(&relative_of(notes.root(), &error.path));
            format!("{relative}: {}", error.error)
        })
        .collect();
    // The cache knows the files. What is queued never gets into it.
    for (path, text) in notes.changed() {
        if is_agent_note(folder, without_md(path)) {
            tasks.insert(
                path.to_owned(),
                unsettled_task(text).into_iter().collect(),
            );
        }
    }
    let found = tasks
        .into_iter()
        .flat_map(|(path, tasks)| {
            let note = without_md(&path).to_owned();
            tasks.into_iter().map(move |task| Unsettled {
                note: note.clone(),
                task,
            })
        })
        .collect();
    (found, warnings)
}

/// The `task:` link of an agent note whose run is logged and not settled.
fn unsettled_task(text: &str) -> Option<String> {
    if !text.contains("logged_at") {
        return None;
    }
    let facts = frontmatter_mapping(text).ok()?;
    let word = |key: &str| {
        facts
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|word| !word.is_empty())
    };
    word("logged_at")?;
    if word("log_settled_at").is_some() {
        return None;
    }
    word("task").map(str::to_owned)
}

impl Notes<'_> {
    /// The text of an agent note, never through a symlink.
    fn agent_note_text(self, note: &Path) -> Option<String> {
        let root = fs::canonicalize(self.root()).ok()?;
        self.read_at(note, &exact_file(&root, note)?).ok()
    }
}
