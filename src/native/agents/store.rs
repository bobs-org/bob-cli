//! Where agent notes live and how Bob reads and installs them.
//!
//! Agent notes sit at `<agents.folder>/<YYYY>/<stem>.md` (default folder
//! `agents`). A stem names one note across every year folder; lookups
//! refuse an ambiguous stem instead of guessing.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{NaiveDateTime, TimeZone};

use crate::native::{config, env as bob_env, ob, writer_pin};

use super::note::Clock;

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

/// The config key that pins dispatch-origin writes to one host.
pub(crate) const AGENTS_WRITER_KEY: &str = "agents.writer";

/// Refuse a dispatch-origin write (`origin: dispatch`) unless
/// `agents.writer` names this host. Fail closed: an unset pin refuses with
/// exit 2 and `not_writer`. Manual binds (`origin: bind`) never call this.
/// A malformed `agents.writer` refuses with `config_invalid`.
pub(crate) fn require_dispatch_writer() -> Result<(), AgentsError> {
    let settings = config::load_agents_config(&config::config_path()).map_err(
        |error| AgentsError::refused("config_invalid", error.to_string()),
    )?;
    if let config::WriterPin::Invalid(message) = &settings.writer {
        return Err(AgentsError::refused("config_invalid", message.clone()));
    }
    if let Some(message) = settings.machines.invalid_message() {
        return Err(AgentsError::refused("config_invalid", message.to_owned()));
    }
    writer_pin::check_writer(AGENTS_WRITER_KEY, settings.writer.host()).map_err(
        |refusal| AgentsError::refused("not_writer", refusal.message()),
    )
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
}

impl AgentsVault {
    /// Open the vault at `bob_dir`, reading `agents.folder` from config.
    pub(crate) fn open(bob_dir: PathBuf) -> Result<Self, AgentsError> {
        let settings = config::load_agents_config(&config::config_path())
            .map_err(|error| {
                AgentsError::refused("config_invalid", error.to_string())
            })?;
        Ok(Self {
            root: bob_dir,
            folder: settings.folder,
            evidence_link_hosts: settings.evidence_link_hosts,
        })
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

/// Hold the shared vault-maintenance lock for one write.
pub(crate) fn lock_vault() -> Result<ob::MaintenanceLock, AgentsError> {
    ob::acquire_lock_waiting(LOCK_WAIT, || {
        eprintln!("bob agents: waiting for the vault maintenance lock…");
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
