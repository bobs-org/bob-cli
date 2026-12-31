//! Where agent notes live and how Bob reads and installs them.
//!
//! Agent notes sit at `<agents.folder>/<YYYY>/<stem>.md` (default folder
//! `agents`). A stem names one note across every year folder; lookups
//! refuse an ambiguous stem instead of guessing.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use chrono::{NaiveDateTime, TimeZone};

use crate::native::{
    config::{self, MachinesPin},
    env as bob_env,
    note_queue::projection::Projection,
    ob,
    vault_rewrite::{self, TxnFailure},
    vault_sync::hostname_slug,
};

use super::{note::Clock, ownership::MachineRouting, requests::Notes};

/// How long a write waits for the shared vault-maintenance lock.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// A typed command failure: JSON `error.code`, message, and exit status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentsError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) exit_code: i32,
}

impl AgentsError {
    pub(crate) fn refused(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            exit_code: 2,
        }
    }

    pub(crate) fn io(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            exit_code: 1,
        }
    }
}

/// Debug-build-only fault injection for crash-boundary tests.
///
/// When the named variable (`BOB_AGENTS_TEST_FAIL_AFTER_ANCHOR_WRITE`,
/// `BOB_AGENTS_TEST_FAIL_AFTER_NOTE_WRITE`,
/// `BOB_AGENTS_TEST_FAIL_AFTER_TASK_WRITE`, or
/// `BOB_AGENTS_TEST_FAIL_BEFORE_TASK_WRITE`) is `1`, the writer stops at
/// that point with `fault_injected` (exit 1) and skips its cleanup, as a
/// crash would. Release builds compile the check out, following gkeep's
/// `BOB_GKEEP_TEST_FAIL_AFTER_*` precedent.
pub(crate) fn fault_point(name: &'static str) -> Result<(), AgentsError> {
    if fault_injected(name) {
        Err(AgentsError::io(
            "fault_injected",
            format!("test fault {name} stopped the write here"),
        ))
    } else {
        Ok(())
    }
}

fn fault_injected(name: &str) -> bool {
    #[cfg(debug_assertions)]
    {
        bob_env::var(name).is_ok_and(|value| value.trim() == "1")
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = name;
        false
    }
}

/// One located agent note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Located {
    pub(crate) stem: String,
    pub(crate) relative: String,
    pub(crate) absolute: PathBuf,
}

/// The vault plus its configured agents folder.
#[derive(Debug, Clone)]
pub(crate) struct AgentsVault {
    pub(crate) root: PathBuf,
    pub(crate) folder: String,
    pub(crate) evidence_link_hosts: Vec<String>,
    pub(crate) machines: MachinesPin,
    pub(crate) routing: MachineRouting,
    /// `agents.run_log`: whether runs may be filed in Agent Logs.
    pub(crate) run_log: bool,
    /// What is queued for the notes, once [`AgentsVault::with_queue`] has
    /// read it.
    pub(super) queued: Option<Rc<Projection>>,
}

impl AgentsVault {
    /// Open the vault at `bob_dir`, reading `agents.folder` from config.
    pub(crate) fn open(bob_dir: PathBuf) -> Result<Self, AgentsError> {
        let settings = config::load_agents_config(&config::config_path())
            .map_err(|error| {
                AgentsError::refused("config_invalid", error.to_string())
            })?;
        let routing = MachineRouting::from_config(&settings, hostname_slug());
        Ok(Self {
            root: bob_dir,
            folder: settings.folder,
            evidence_link_hosts: settings.evidence_link_hosts,
            machines: settings.machines,
            routing,
            run_log: settings.run_log,
            queued: None,
        })
    }

    /// The same vault with everything queued already in its notes.
    pub(crate) fn with_queue(self) -> Result<Self, AgentsError> {
        let queued = Projection::read(&self.root, &ob::child_env())
            .map_err(|message| AgentsError::io("io_error", message))?;
        Ok(self.with_projection(queued))
    }

    /// Use the same queue whose streams the caller already checked.
    pub(in crate::native) fn with_projection(
        mut self,
        projection: Projection,
    ) -> Self {
        self.queued = Some(Rc::new(projection));
        self
    }

    /// The notes to read tasks from.
    pub(crate) fn notes(&self) -> Notes<'_> {
        Notes::with(&self.root, self.queued.as_deref())
    }

    /// Hold the shared vault-maintenance lock for one write. A write that a
    /// crash cut short is undone first, so nobody builds on half of it.
    pub(crate) fn lock(&self) -> Result<ob::MaintenanceLock, AgentsError> {
        self.lock_for("bob agents")
    }

    /// [`Self::lock`] for a `command` that says its own name.
    pub(crate) fn lock_for(
        &self,
        command: &str,
    ) -> Result<ob::MaintenanceLock, AgentsError> {
        let lock = lock_vault_for(command)?;
        if vault_rewrite::has_pending(&self.root).map_err(write_failed)?
            && let Some(notice) =
                vault_rewrite::recover_pending(&self.root, &ob::child_env())
                    .map_err(write_failed)?
        {
            eprintln!("{command}: {notice}");
        }
        Ok(lock)
    }

    /// See to it that a reader does not meet half of a write either. Without
    /// one under way this takes no lock.
    pub(crate) fn settle(&self) -> Result<(), AgentsError> {
        self.settle_for("bob agents")
    }

    /// [`Self::settle`] for a `command` that says its own name.
    pub(crate) fn settle_for(&self, command: &str) -> Result<(), AgentsError> {
        if vault_rewrite::has_pending(&self.root).map_err(write_failed)? {
            drop(self.lock_for(command)?);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn with_folder(root: PathBuf, folder: String) -> Self {
        Self {
            root,
            folder,
            evidence_link_hosts:
                crate::native::config::agents::DEFAULT_EVIDENCE_LINK_HOSTS
                    .iter()
                    .map(|host| (*host).to_owned())
                    .collect(),
            machines: MachinesPin::Unset,
            routing: MachineRouting::default(),
            run_log: false,
            queued: None,
        }
    }

    fn folder_dir(&self) -> PathBuf {
        self.root.join(&self.folder)
    }

    /// The vault-relative path a note with `stem` takes in `year`.
    pub(crate) fn relative_for(&self, year: i32, stem: &str) -> String {
        format!("{}/{year:04}/{stem}.md", self.folder)
    }

    /// Every `<folder>/<YYYY>/` directory name, sorted.
    fn year_dirs(&self) -> Result<Vec<String>, AgentsError> {
        let folder = self.folder_dir();
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Vec::new());
            }
            Err(error) => {
                return Err(AgentsError::io(
                    "io_error",
                    format!("read {}: {error}", folder.display()),
                ));
            }
        };
        let mut years = Vec::new();
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let is_year = name.len() == 4
                && name.bytes().all(|byte| byte.is_ascii_digit());
            let is_dir =
                entry.file_type().is_ok_and(|file_type| file_type.is_dir());
            if is_year && is_dir {
                years.push(name);
            }
        }
        years.sort();
        Ok(years)
    }

    /// Locate the note for `stem`, refusing a missing or ambiguous stem.
    pub(crate) fn locate(&self, stem: &str) -> Result<Located, AgentsError> {
        validate_stem(stem)?;
        let mut found = Vec::new();
        for year in self.year_dirs()? {
            let relative = format!("{}/{year}/{stem}.md", self.folder);
            let absolute = self.root.join(&relative);
            if fs::symlink_metadata(&absolute)
                .is_ok_and(|metadata| metadata.is_file())
            {
                found.push(Located {
                    stem: stem.to_owned(),
                    relative,
                    absolute,
                });
            }
        }
        match found.len() {
            0 => Err(AgentsError::refused(
                "agent_note_missing",
                format!(
                    "no agent note named `{stem}` under {}/<YYYY>/; \
                     binding an agent to a task creates its note",
                    self.folder
                ),
            )),
            1 => Ok(found.remove(0)),
            _ => Err(AgentsError::refused(
                "agent_note_ambiguous",
                format!(
                    "agent stem `{stem}` names several notes: {}",
                    found
                        .iter()
                        .map(|located| located.relative.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )),
        }
    }

    /// Every agent note, sorted by path.
    pub(crate) fn scan(&self) -> Result<Vec<Located>, AgentsError> {
        let mut notes = Vec::new();
        for year in self.year_dirs()? {
            let dir = self.folder_dir().join(&year);
            let entries = fs::read_dir(&dir).map_err(|error| {
                AgentsError::io(
                    "io_error",
                    format!("read {}: {error}", dir.display()),
                )
            })?;
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                let Some(stem) = name.strip_suffix(".md") else {
                    continue;
                };
                if stem.is_empty()
                    || stem.starts_with('.')
                    || !entry
                        .file_type()
                        .is_ok_and(|file_type| file_type.is_file())
                {
                    continue;
                }
                let relative = format!("{}/{year}/{name}", self.folder);
                notes.push(Located {
                    stem: stem.to_owned(),
                    absolute: self.root.join(&relative),
                    relative,
                });
            }
        }
        notes.sort_by(|left, right| left.relative.cmp(&right.relative));
        Ok(notes)
    }
}

/// A stem is one filename-safe path segment without the `.md` suffix.
pub(crate) fn validate_stem(stem: &str) -> Result<(), AgentsError> {
    let valid = !stem.trim().is_empty()
        && stem == stem.trim()
        && !stem.starts_with('.')
        && !stem.ends_with(".md")
        && !stem
            .chars()
            .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control());
    if valid {
        Ok(())
    } else {
        Err(AgentsError::refused(
            "invalid_agent",
            format!(
                "agent stem {stem:?} must be one note name without a folder \
                 or `.md` suffix"
            ),
        ))
    }
}

/// Read a located note as UTF-8.
pub(crate) fn read_note(located: &Located) -> Result<String, AgentsError> {
    fs::read_to_string(&located.absolute).map_err(|error| {
        AgentsError::io(
            "io_error",
            format!("read {}: {error}", located.absolute.display()),
        )
    })
}

/// A write of several files that failed as a whole. Trying again can help
/// with every reason there is for that.
pub(super) fn write_failed(failure: TxnFailure) -> AgentsError {
    let hint = failure.hint.map(|hint| format!("; {hint}"));
    AgentsError::io(
        failure.code,
        format!("{}{}", failure.message, hint.unwrap_or_default()),
    )
}

/// Hold the shared vault-maintenance lock for one write by `command`.
pub(crate) fn lock_vault_for(
    command: &str,
) -> Result<ob::MaintenanceLock, AgentsError> {
    ob::acquire_lock_waiting(LOCK_WAIT, || {
        eprintln!("{command}: waiting for the vault maintenance lock…");
    })
    .map_err(|error| match error {
        ob::LockWaitError::Timeout { path } => AgentsError::io(
            "lock_busy",
            format!(
                "another Bob vault maintenance run is active (waited on {})",
                path.display()
            ),
        ),
        ob::LockWaitError::Open { path, error } => AgentsError::io(
            "io_error",
            format!("could not open lock file {}: {error}", path.display()),
        ),
        ob::LockWaitError::Acquire { path, error } => AgentsError::io(
            "io_error",
            format!("could not lock {}: {error}", path.display()),
        ),
    })
}

/// Install `contents` at `target` through a synced sibling temp file and an
/// atomic rename, creating parent folders as needed.
pub(crate) fn atomic_write(target: &Path, contents: &str) -> io::Result<()> {
    use io::Write;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut temp_name = OsString::from(".");
    temp_name.push(target.file_name().unwrap_or_default());
    temp_name.push(format!(".{}.tmp", std::process::id()));
    let temp = target.with_file_name(temp_name);
    let _ = fs::remove_file(&temp);
    let mut file = fs::File::create(&temp)?;
    let written = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    fs::rename(&temp, target).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// The write clock from Bob's day clock (`BOB_NOW`, `DATE`, or live time
/// in the configured timezone).
pub(crate) fn clock_now() -> Clock {
    clock_at(bob_env::current_datetime())
}

pub(crate) fn clock_at(local: NaiveDateTime) -> Clock {
    let minute = local.format("%Y-%m-%d %H:%M").to_string();
    let format = "%Y-%m-%dT%H:%M:%S%:z";
    let instant = match bob_env::configured_timezone() {
        Some(zone) => zone
            .from_local_datetime(&local)
            .earliest()
            .map(|instant| instant.format(format).to_string()),
        None => chrono::Local
            .from_local_datetime(&local)
            .earliest()
            .map(|instant| instant.format(format).to_string()),
    }
    .unwrap_or_else(|| local.format("%Y-%m-%dT%H:%M:%S").to_string());
    Clock { instant, minute }
}
