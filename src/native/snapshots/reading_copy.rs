//! Reading copies of kept versions, at most one per (version, target,
//! options).
//!
//! [`print`] decides whether a reading copy still has to be made, and if so
//! prints it from the kept bytes through
//! [`create_snapshot_reading_copy`](crate::native::highlights_ref::create::create_snapshot_reading_copy).
//! A copy already exists when this version has one of the same target and
//! options (`exists`), when one is waiting in this host's intake queue
//! (`queued`), or when another host printed it and its reference hasn't
//! synced here (`elsewhere`). One made from an earlier version counts too,
//! while the target's own content is unchanged since that version: an album
//! version made by editing an unrelated record does not reprint Close.
//! `again` prints another copy anyway.
//!
//! Printing holds a per-(version, target, options) lock on this host, so a
//! second request reports `busy` instead of printing twice, and looks again
//! under the lock before printing, because another process may have filed a
//! copy in between.

use std::path::Path;

use serde::Serialize;

use super::{
    drift::{self, unchanged_target_run},
    eligibility::{route_of, Eligible},
    history::{self, SubjectHistory, VersionRow},
    readings,
};
use crate::native::{
    highlights_ref::create::{
        create_snapshot_reading_copy, KeptPrint, KeptText, NotePrintOptions,
    },
    kept_versions::{
        self, host_name, DigestScheme, Layout, LockError, SnapshotMode,
        StoreLock,
    },
};

/// One reading-copy request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadingRequest<'a> {
    pub(crate) bob_dir: &'a Path,
    /// The subject's history as the caller read it. Under the lock it is
    /// read again.
    pub(crate) history: &'a SubjectHistory,
    /// The version to print. It need not be in `history`: a preview prints
    /// a version that is about to be kept.
    pub(crate) version: &'a VersionRow,
    /// The page to print, vault-relative: the subject, or a track page or
    /// record of the subject's album.
    pub(crate) target: &'a str,
    pub(crate) options: NotePrintOptions,
    /// `-P/--parent`; the default is the newest reading's task home for
    /// this target, then `ref create`'s default parent rules.
    pub(crate) parent: Option<&'a str>,
    /// `-a/--again`: print another copy even when one exists.
    pub(crate) again: bool,
    /// Without it, nothing is written and nothing is locked.
    pub(crate) write: bool,
}

/// What a request did. `state` is `would_file`, `filed`, `queued`,
/// `exists`, `elsewhere`, `busy`, or `failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReadingOutcome {
    pub(crate) state: &'static str,
    /// The print target's route.
    pub(crate) target: String,
    /// The print options, sorted; empty is the defaults.
    pub(crate) options: Vec<String>,
    /// The reference note, or for a queued copy its PDF, vault-relative.
    #[serde(rename = "ref")]
    pub(crate) reference: Option<String>,
    /// Where the reading task is, or would go.
    pub(crate) task: Option<serde_json::Value>,
    /// An existing copy made from an earlier version whose target content
    /// is unchanged: that version's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) printed_from: Option<String>,
    pub(crate) error: Option<ReadingError>,
    /// Advisories for the caller's report (parent fallbacks, `#hide` notes
    /// that print, what a preview's PDF will miss).
    #[serde(skip)]
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReadingError {
    pub(crate) code: String,
    pub(crate) message: String,
}

impl ReadingOutcome {
    fn new(state: &'static str, request: &ReadingRequest<'_>) -> Self {
        Self {
            state,
            target: route_of(request.target).to_string(),
            options: request.options.names(),
            reference: None,
            task: None,
            printed_from: None,
            error: None,
            warnings: Vec::new(),
        }
    }

    fn stopped(
        state: &'static str,
        request: &ReadingRequest<'_>,
        code: &str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            error: Some(ReadingError {
                code: code.to_string(),
                message: message.into(),
            }),
            ..Self::new(state, request)
        }
    }

    /// Whether the request left the version without the copy it asked for.
    pub(crate) fn failed(&self) -> bool {
        matches!(self.state, "failed" | "busy")
    }
}

/// Make `request.version`'s reading copy of `request.target`, unless one
/// already exists.
pub(crate) fn print(request: &ReadingRequest<'_>) -> ReadingOutcome {
    let target = route_of(request.target).to_string();
    let names = request.options.names();
    let version = request.version;
    let Some(layout) = version.store.filter(|_| version.is_kept()) else {
        return ReadingOutcome::stopped(
            "failed",
            request,
            "not-kept",
            format!(
                "{} has no verified kept text to print",
                shown_version(version)
            ),
        );
    };
    if !request.again
        && let Some(found) =
            existing(request, request.history, version, &target, &names)
    {
        return found;
    }

    let _lock = if request.write {
        match lock(request, layout, &target, &names) {
            Ok(lock) => Some(lock),
            Err(LockError::Busy(message)) => {
                return ReadingOutcome::stopped(
                    "busy",
                    request,
                    "reading-busy",
                    message,
                );
            }
            Err(LockError::Failed(message)) => {
                return ReadingOutcome::stopped(
                    "failed",
                    request,
                    "reading-lock-failed",
                    message,
                );
            }
        }
    } else {
        None
    };
    // The look above was before the lock, so another process may have filed
    // a copy since. Only a look under the lock can rule that out, and only a
    // fresh one names the readings the parent default reads. Versions are
    // matched by id, because their numbers can shift.
    let fresh;
    let history = if request.write {
        let eligible = Eligible {
            subject: request.history.subject.clone(),
            target: request.target.to_string(),
            kind: request.history.kind,
        };
        match history::for_subject(request.bob_dir, &eligible) {
            Ok(history) => {
                fresh = history;
                &fresh
            }
            Err(message) => {
                return ReadingOutcome::stopped(
                    "failed",
                    request,
                    "history-unreadable",
                    message,
                );
            }
        }
    } else {
        request.history
    };
    if request.write && !request.again {
        let current = history
            .versions
            .iter()
            .find(|row| row.id == version.id)
            .unwrap_or(version);
        if let Some(found) =
            existing(request, history, current, &target, &names)
        {
            return found;
        }
    }

    let Some(files) = drift::source_files(&version.files) else {
        return ReadingOutcome::stopped(
            "failed",
            request,
            "not-kept",
            format!("{} has no verified kept text", shown_version(version)),
        );
    };
    let text = match layout {
        Layout::Prose => {
            let Some(bytes) = version
                .subject_file()
                .and_then(|file| file.bytes.as_deref())
            else {
                return ReadingOutcome::stopped(
                    "failed",
                    request,
                    "not-kept",
                    format!(
                        "{} has no verified kept text",
                        shown_version(version)
                    ),
                );
            };
            KeptText::Prose { bytes }
        }
        Layout::Notes => KeptText::Files {
            files: &files,
            album: version.digest_scheme == Some(DigestScheme::AlbumEditionV1),
            digest: version.digest.as_deref().unwrap_or_default(),
        },
    };
    let earlier = target_readings(history, &target);
    let result = create_snapshot_reading_copy(
        request.bob_dir,
        &KeptPrint {
            text,
            target: Path::new(request.target),
            options: request.options,
        },
        request.parent,
        &earlier,
        !request.write,
    );
    ReadingOutcome {
        reference: result.reference,
        task: result.task,
        error: result.error.map(|error| ReadingError {
            code: error.code,
            message: error.message,
        }),
        warnings: result.warnings,
        ..ReadingOutcome::new(result.state, request)
    }
}

/// The copy that already answers this request, if any: one of this version,
/// or of an earlier version whose target content is unchanged.
fn existing(
    request: &ReadingRequest<'_>,
    history: &SubjectHistory,
    version: &VersionRow,
    target: &str,
    options: &[String],
) -> Option<ReadingOutcome> {
    let found = |state, reference: Option<String>, from: &VersionRow| {
        Some(ReadingOutcome {
            reference,
            printed_from: (from.id != version.id).then(|| from.id.clone()),
            ..ReadingOutcome::new(state, request)
        })
    };
    let run = unchanged_target_run(request.bob_dir, history, version, target);
    for row in std::iter::once(version).chain(run) {
        if let Some(reading) = row.readings.iter().find(|reading| {
            reading.target == target && reading.options == options
        }) {
            return found("exists", Some(reading.path.clone()), row);
        }
        if let Some(pdf) = row.digest.as_deref().and_then(|digest| {
            readings::queued_copy(
                request.bob_dir,
                digest,
                Some((target, options)),
            )
        }) {
            let pdf = pdf
                .strip_prefix(request.bob_dir)
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .ok();
            return found("queued", pdf, row);
        }
    }
    // Another host kept this version to print it, and nothing it printed
    // has synced here yet.
    let elsewhere = version.readings.is_empty()
        && version.mode == Some(SnapshotMode::Reading)
        && version
            .host
            .as_deref()
            .is_some_and(|host| host != host_name());
    elsewhere.then(|| ReadingOutcome::new("elsewhere", request))
}

/// One render of (version, target, options) at a time on this host. The
/// subject's own default print shares the key `bob prose snapshot` uses.
fn lock(
    request: &ReadingRequest<'_>,
    layout: Layout,
    target: &str,
    options: &[String],
) -> Result<StoreLock, LockError> {
    let subject = &request.history.subject;
    let key = if target == route_of(subject) && options.is_empty() {
        request.version.id.clone()
    } else {
        format!("{}\0{target}\0{}", request.version.id, options.join(","))
    };
    kept_versions::lock_reading(request.bob_dir, layout, subject, &key)
}

/// Every reading copy of `target` in the history, oldest first.
fn target_readings(history: &SubjectHistory, target: &str) -> Vec<String> {
    history
        .versions
        .iter()
        .flat_map(|row| row.readings.iter())
        .filter(|reading| reading.target == target)
        .map(|reading| reading.path.clone())
        .collect()
}

fn shown_version(version: &VersionRow) -> String {
    if version.ordinal > 0 {
        format!("v{}", version.ordinal)
    } else {
        version.id.clone()
    }
}

#[cfg(test)]
pub(super) mod tests;
