//! `bob ref create -R/--relate-to`: the link a new reading task is born with,
//! to the task that asked for the reference.
//!
//! The link is written once, inside the block that adds the reading task, and
//! never again: Bryan may remove it. A task that cannot be linked does not
//! hold the reference back. It files as usual, and a warning says why.

use std::{fs, path::Path};

use clap::{Arg, ArgMatches};

use super::{
    reading_plan::{ReadingTaskAction, ReadingTaskKind},
    stamp::TargetWorkflow,
    CommandError, Config, PdfSyncPlan, Result,
};
use crate::native::{
    meetings,
    note_queue::projection::Projection,
    note_tasks, ob,
    task_dependencies::format::cross_note_link,
    task_locator::{self, TaskLocator},
    task_relations::format::format_links_line,
};

const TASK_EXISTS: &str = "the reading task already exists";
const NO_TASK: &str = "no reading task was created";
const ONLY_AUDIO: &str = "-L only attached audio to an existing capture";
const OWN_LINKS: &str = "a book project or a meeting writes its own links";
const NOT_KEPT: &str =
    "the link is not kept for the later scan; add it with `bob task relate`";

/// The link a new reading task gets, or why it gets none.
pub(super) type Relation = std::result::Result<String, String>;

pub(super) fn arg() -> Arg {
    Arg::new("relate-to")
        .long("relate-to")
        .short('R')
        .value_name("TASK")
        .help("Link the new reading task to this task, without a label")
}

/// A `-R` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RelateTo {
    requested: String,
    locator: TaskLocator,
}

impl RelateTo {
    /// Parse `-R/--relate-to` before recovery, fetch, or writes.
    pub(super) fn from_matches(matches: &ArgMatches) -> Result<Option<Self>> {
        matches
            .get_one::<String>("relate-to")
            .map(|value| Self::parse(value))
            .transpose()
    }

    fn parse(value: &str) -> Result<Self> {
        let locator = TaskLocator::parse(value).ok_or_else(|| {
            CommandError::new(format!(
                "--relate-to `{value}` is not a task\nhint: pass note:block-id or [[note#^block-id]]"
            ))
            .with_exit_code(2)
        })?;
        Ok(Self {
            requested: value.trim().to_string(),
            locator,
        })
    }

    /// The link for the reading task this plan adds. The caller holds the
    /// intake locks.
    pub(super) fn for_plan(
        &self,
        config: &Config,
        child_env: &ob::ChildEnv,
        plan: &PdfSyncPlan,
    ) -> Relation {
        let Some(reading) = plan.reading_task_plan.as_ref() else {
            return Err(NO_TASK.to_string());
        };
        match (&reading.action, &reading.kind) {
            (ReadingTaskAction::BookBirth { .. }, _) => {
                Err(OWN_LINKS.to_string())
            }
            (ReadingTaskAction::Insert { .. }, ReadingTaskKind::Birth) => {
                if plan.meeting_birth.is_some() {
                    return Err(OWN_LINKS.to_string());
                }
                self.resolve(config, child_env)
            }
            (_, ReadingTaskKind::Missing | ReadingTaskKind::Refused) => {
                Err(NO_TASK.to_string())
            }
            _ => Err(TASK_EXISTS.to_string()),
        }
    }

    /// The task as `[[note#^block-id]]`, read with everything that waits in
    /// the note queue made. Closed and archived tasks count. The link always
    /// names the note: the Mac may add the reading task to another one.
    fn resolve(&self, config: &Config, child_env: &ob::ChildEnv) -> Relation {
        let vault = &config.bob_dir;
        let index = meetings::vault_index(vault);
        let path = task_locator::resolve_note(&index, &self.locator)
            .map_err(|error| error.message)?;
        let text = note_text(vault, child_env, &path)?;
        let settings = note_tasks::read_settings(vault);
        let task =
            task_locator::find_task(&text, path, &self.locator, &settings)
                .map_err(|error| error.message)?;
        Ok(cross_note_link(&task.path, &self.locator.block_id, &index))
    }

    /// Say on stderr that the reference has no link, and why.
    pub(super) fn warn(&self, reason: &str) {
        eprintln!("warning: -R {} adds no link: {reason}", self.requested);
    }

    pub(super) fn warn_task_exists(&self) {
        self.warn(TASK_EXISTS);
    }

    pub(super) fn warn_only_audio(&self) {
        self.warn(ONLY_AUDIO);
    }

    /// The PDF has no reference yet.
    pub(super) fn warn_not_filed(&self, workflow: &TargetWorkflow) {
        self.warn(unfiled(workflow));
    }
}

fn note_text(
    vault: &Path,
    child_env: &ob::ChildEnv,
    path: &Path,
) -> std::result::Result<String, String> {
    let name = path.to_string_lossy().replace('\\', "/");
    if let Some(text) = Projection::read(vault, child_env)?.text(&name) {
        return Ok(text.to_string());
    }
    fs::read_to_string(vault.join(path))
        .map_err(|error| format!("cannot read `{name}`: {error}"))
}

/// The child line of a reading task that is born with `link`.
pub(super) fn child_line(link: &str) -> String {
    format_links_line("  ", &[(link.to_string(), None)])
}

/// Why a PDF that intake leaves alone gets no link.
fn unfiled(workflow: &TargetWorkflow) -> &'static str {
    match workflow {
        TargetWorkflow::External => NO_TASK,
        TargetWorkflow::Intake { .. } | TargetWorkflow::Library => NOT_KEPT,
    }
}

/// What a dry run says about `-R`.
pub(super) struct Preview<'a> {
    wanted: &'a RelateTo,
    relation: Relation,
}

impl<'a> Preview<'a> {
    /// The preview of a new reference.
    pub(super) fn for_create(
        config: &Config,
        wanted: Option<&'a RelateTo>,
        workflow: &TargetWorkflow,
        keep_reason: Option<&str>,
        births_project: bool,
    ) -> Option<Self> {
        let wanted = wanted?;
        let is_filed = keep_reason.is_none()
            && !matches!(workflow, TargetWorkflow::External);
        let relation = if !is_filed {
            Err(unfiled(workflow).to_string())
        } else if births_project {
            Err(OWN_LINKS.to_string())
        } else {
            wanted.resolve(config, &ob::child_env())
        };
        Some(Self { wanted, relation })
    }

    /// The preview of an overwrite, which keeps its reading task.
    pub(super) fn for_overwrite(wanted: Option<&'a RelateTo>) -> Option<Self> {
        Some(Self {
            wanted: wanted?,
            relation: Err(TASK_EXISTS.to_string()),
        })
    }

    pub(super) fn print(&self) {
        match &self.relation {
            Ok(link) => println!("relate_to: {link}"),
            Err(reason) => self.wanted.warn(reason),
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "requested": self.wanted.requested,
            "link": self.relation.as_ref().ok(),
            "problem": self.relation.as_ref().err(),
        })
    }
}

pub(super) fn print_preview(preview: Option<&Preview<'_>>) {
    if let Some(preview) = preview {
        preview.print();
    }
}

pub(super) fn insert_json(
    value: &mut serde_json::Value,
    preview: Option<&Preview<'_>>,
) {
    if let Some(preview) = preview {
        value["relate_to"] = preview.json();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_both_spellings_of_a_task_and_nothing_else() {
        for value in ["sase_bob:link-refs", "[[sase_bob#^link-refs]]"] {
            let wanted = RelateTo::parse(value).expect("a task");
            assert_eq!(wanted.requested, value);
            assert_eq!(wanted.locator.note, "sase_bob");
            assert_eq!(wanted.locator.block_id, "link-refs");
        }
        for value in ["", "sase_bob", "sase_bob:", "[[sase_bob]]", ":x"] {
            let error = RelateTo::parse(value).expect_err(value);
            assert_eq!(error.exit_code, Some(2), "{value}");
        }
    }

    #[test]
    fn writes_a_plain_child_of_the_task() {
        assert_eq!(
            child_line("[[sase_bob#^link-refs]]"),
            "  - 🪢 **LINKS:** [[sase_bob#^link-refs]]"
        );
    }
}
