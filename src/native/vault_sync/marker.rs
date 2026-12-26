//! The file a sync touches when it brings in a change to an agent's task.
//!
//! On a machine listed in `agents.machines`, a program can watch this one
//! empty file instead of reading the vault over and over. Bob does not know
//! who does. A missed touch only makes that program slower, so nothing here
//! ever stops a sync.

use std::{
    ffi::OsStr,
    fs, io,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Local, SecondsFormat};
use serde::Serialize;

use super::{
    hostname_slug, is_markdown_path,
    merge::{changed_blobs, Blobs},
    print_log, rev_parse, warn, ChildEnv, RunOptions,
};
use crate::native::{
    agent_tags,
    agents::links::agent_link_spans,
    config::{self, agents::MachinesPin},
    done_archive, env as bob_env, is_always_excluded_note_directory_name,
    note_tasks::{self, NoteTaskSettings},
    style::Styler,
    vault_block_merge::task_texts,
};

const FILE_NAME: &str = "agent-tasks-changed";

fn path() -> PathBuf {
    bob_env::bob_cli_state_dir().join(FILE_NAME)
}

/// Looks at what a sync cycle brings in, one step at a time.
pub(super) struct Arrivals<'a> {
    vault: &'a Path,
    child_env: &'a ChildEnv,
    options: &'a RunOptions,
    styler: &'a Styler,
}

impl<'a> Arrivals<'a> {
    pub(super) fn new(
        vault: &'a Path,
        child_env: &'a ChildEnv,
        options: &'a RunOptions,
        styler: &'a Styler,
    ) -> Self {
        Self {
            vault,
            child_env,
            options,
            styler,
        }
    }

    /// Where the vault is now. None before its first commit.
    pub(super) fn head(&self) -> Option<String> {
        rev_parse(self.vault, self.child_env, "HEAD").ok().flatten()
    }

    /// Touch the marker when an agent's task is not as it was at `before`.
    /// Commits of this machine's own edits have to be in `before` already.
    pub(super) fn signal(&self, before: Option<String>) {
        let (Some(before), Some(after)) = (before, self.head()) else {
            return;
        };
        if before == after {
            return;
        }
        let touched = self.has_agent_task_change(&before, &after).and_then(
            |has_change| {
                let path = path();
                if has_change {
                    touch(&path).map_err(|error| {
                        format!("could not touch {}: {error}", path.display())
                    })?;
                }
                Ok(has_change.then_some(path))
            },
        );
        match touched {
            Ok(Some(path)) => print_log(
                self.options,
                &format!(
                    "a task of an agent changed; touched {}",
                    path.display()
                ),
            ),
            Ok(None) => {}
            Err(error) => {
                warn(self.styler, &format!("agent task marker: {error}"));
            }
        }
    }

    fn has_agent_task_change(
        &self,
        before: &str,
        after: &str,
    ) -> Result<bool, String> {
        let agents = config::load_agents_config(&config::config_path())
            .map_err(|error| error.to_string())?;
        if !is_listed(&agents.machines)? {
            return Ok(false);
        }
        let changes = changed_blobs(self.vault, self.child_env, before, after)
            .map_err(|error| error.message)?;
        let notes = changes
            .into_iter()
            .filter(|(path, _)| is_live_note(Path::new(path)))
            .map(|(_, versions)| versions)
            .collect::<Vec<_>>();
        let blobs = Blobs::new(self.vault, self.child_env);
        blobs
            .load(
                notes
                    .iter()
                    .flat_map(|(before, after)| [before, after])
                    .flatten()
                    .cloned(),
            )
            .map_err(|error| error.message)?;
        let settings = note_tasks::read_settings(self.vault);
        let tasks = |blob: &Option<String>| match blob {
            Some(blob) => blobs
                .text(blob)
                .map(|text| agent_tasks(&text, &agents.folder, &settings))
                .map_err(|error| error.message),
            None => Ok(Vec::new()),
        };
        for (before, after) in &notes {
            if tasks(before)? != tasks(after)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Whether agents' requests can run on this machine.
fn is_listed(machines: &MachinesPin) -> Result<bool, String> {
    match machines {
        MachinesPin::Unset => Ok(false),
        MachinesPin::Configured(rows) => {
            let hostname = hostname_slug();
            let name = machines.name_of(&hostname);
            Ok(rows.iter().any(|row| row.name == name))
        }
        MachinesPin::Invalid(message) => Err(message.clone()),
    }
}

/// A note whose tasks can ask for an agent. Hidden and generated folders, the
/// copies sync keeps, and the archive hold none.
fn is_live_note(path: &Path) -> bool {
    is_markdown_path(path)
        && !done_archive::is_archive_path(path)
        && path.components().all(|component| match component {
            Component::Normal(name) => {
                !is_always_excluded_note_directory_name(name)
                    && !is_hidden(name)
            }
            _ => true,
        })
}

fn is_hidden(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

/// The tasks of a note that ask for an agent or link one, each with all that
/// is under it. Their order in the note says nothing about them.
fn agent_tasks(
    text: &str,
    folder: &str,
    settings: &NoteTaskSettings,
) -> Vec<String> {
    let has_agent = |line: &str| {
        !agent_tags::line_tags(line).is_empty()
            || !agent_link_spans(line, folder).is_empty()
    };
    // Most notes have no such task, and then nothing needs parsing.
    if !text.lines().any(has_agent) {
        return Vec::new();
    }
    let mut tasks = task_texts(text, settings)
        .into_iter()
        .filter(|task| has_agent(&task.line))
        .map(|task| task.whole)
        .collect::<Vec<_>>();
    tasks.sort_unstable();
    tasks
}

/// Give the file a new time, and create it the first time.
fn touch(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?
        .set_modified(SystemTime::now())
}

/// For `bob vault-sync status`.
#[derive(Debug, Serialize)]
pub(super) struct Marker {
    path: String,
    /// Null until a sync has touched it.
    touched_at: Option<String>,
    /// Whether syncs on this machine touch it. Null when the configuration
    /// does not say.
    enabled: Option<bool>,
    #[serde(skip)]
    problem: Option<String>,
}

pub(super) fn read() -> Marker {
    let path = path();
    let touched_at = fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(|at| {
            DateTime::<Local>::from(at)
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        });
    let enabled = config::load_agents_config(&config::config_path())
        .map_err(|error| error.to_string())
        .and_then(|agents| is_listed(&agents.machines));
    let (enabled, problem) = match enabled {
        Ok(enabled) => (Some(enabled), None),
        Err(problem) => (None, Some(problem)),
    };
    Marker {
        path: path.display().to_string(),
        touched_at,
        enabled,
        problem,
    }
}

pub(super) fn print(styler: Styler, marker: &Marker) {
    println!("agent_task_marker: {}", marker.path);
    println!(
        "  touched_at: {}",
        marker.touched_at.as_deref().unwrap_or("-")
    );
    match (&marker.problem, marker.enabled) {
        (Some(problem), _) => {
            println!("  {}", styler.red(&format!("not touched: {problem}")));
        }
        (None, Some(false)) => {
            println!(
                "  not touched: agents.machines does not list this machine"
            );
        }
        (None, _) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks(note: &str) -> Vec<String> {
        let settings =
            note_tasks::read_settings(Path::new("/nonexistent-bob-vault"));
        agent_tasks(note, "agents", &settings)
    }

    #[test]
    fn only_a_task_with_an_agent_counts() {
        assert_eq!(
            tasks(
                "- [ ] #task Mend #agent ^mend\n\t- Two posts\n\
                 - [/] #task Paint [[agents/2026/k3|🤖 k3]] ^paint\n\
                 - [ ] #task Oil ^oil\n\t- Ask #agent about it\n\
                 - Not a task #agent\n"
            ),
            [
                "- [ ] #task Mend #agent ^mend\n\t- Two posts\n",
                "- [/] #task Paint [[agents/2026/k3|🤖 k3]] ^paint\n",
            ]
        );
        assert_eq!(
            tasks("```\n- [ ] #task Mend #agent ^mend\n```\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_order_of_tasks_does_not_count() {
        let [mend, paint] = [
            "- [ ] #task Mend #agent ^mend\n",
            "- [ ] #task Paint #agent ^paint\n",
        ];
        assert_eq!(
            tasks(&format!("{mend}{paint}")),
            tasks(&format!("# Later\n\n{paint}\n{mend}"))
        );
    }

    #[test]
    fn copies_archives_and_hidden_folders_are_not_live() {
        for path in ["home.md", "work/plans.MD", "2026/20261225.md"] {
            assert!(is_live_note(Path::new(path)), "{path}");
        }
        for path in [
            "_conflicts/home.md",
            "_templates/task.md",
            ".trash/home.md",
            "done/home.md",
            "board.canvas",
        ] {
            assert!(!is_live_note(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_touch_creates_the_file_and_then_only_moves_its_time() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state").join(FILE_NAME);
        touch(&path).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        touch(&path).unwrap();
        let meta = fs::metadata(&path).unwrap();
        assert!(meta.modified().unwrap() > SystemTime::UNIX_EPOCH);
        assert_eq!(meta.len(), 0);
    }
}
