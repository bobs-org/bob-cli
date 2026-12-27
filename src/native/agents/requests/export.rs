//! Guarded, one-file reads for the two independent request indexes.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};

use super::super::{ownership::MachineRouting, waits::WaitRule};
use super::{
    attachments::Attachment, block_digest, image_target, live_request_for_task,
    note_tasks, resolve_export_image, resolve_task, task_image_candidates,
    Notes, Request, RequestError, RequestExport, TaskImageCandidate,
    DIGEST_LEN, EXIT_STALE_INTENT, MAX_REQUEST_ATTACHMENT_BYTES,
};

#[derive(Clone, Copy)]
pub(crate) enum ExportKind {
    Image,
    Attachment,
}

impl ExportKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Attachment => "attachment",
        }
    }

    fn changed(self, index: usize) -> RequestError {
        RequestError::refused(
            match self {
                Self::Image => "image_changed",
                Self::Attachment => "attachment_changed",
            },
            format!("task {} {index} changed while it was read", self.name()),
        )
    }

    pub(crate) fn read<'a>(
        self,
        notes: impl Into<Notes<'a>>,
        agents_folder: &str,
        rule: &WaitRule,
        locator: &str,
        expect: &str,
        index: usize,
    ) -> Result<(Request, Vec<String>, RequestExport), RequestError> {
        let notes = notes.into();
        let root = notes.root();
        if expect.len() != DIGEST_LEN
            || !expect.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(RequestError::refused(
                "invalid_digest",
                format!(
                    "--expect must be a {DIGEST_LEN}-hex task block digest"
                ),
            ));
        }
        let (request, warnings) =
            live_request_for_task(notes, agents_folder, rule, locator)?;
        let routing = MachineRouting::load().map_err(|error| {
            RequestError::refused(error.code, error.message)
        })?;
        routing
            .require_owner(request.machine.owner.as_deref())
            .map_err(|error| {
                RequestError::refused(error.code, error.message)
            })?;
        let current = expect.to_ascii_lowercase();
        if request.digest != current {
            return Err(stale_request(&request, &current));
        }

        let source = match self {
            Self::Image => Source::Image(select_image(
                notes,
                agents_folder,
                locator,
                &request,
                index,
            )?),
            Self::Attachment => {
                let entries = &request.snapshot.attachments;
                let Some(entry) =
                    index.checked_sub(1).and_then(|i| entries.get(i))
                else {
                    return Err(RequestError::refused(
                        "attachment_index_invalid",
                        format!(
                            "--attachment-index {index} is outside this task's 1..={} attachment range",
                            entries.len()
                        ),
                    ));
                };
                Source::Attachment(entry)
            }
        };
        let path = source.resolve(root, &request, index)?;
        let (bytes, metadata) = read_bounded(self, &path, index)?;

        // A fresh snapshot repeats resolution of every authored spelling,
        // including basename lookups and extensionless Markdown clips.
        let (after, _) =
            live_request_for_task(notes, agents_folder, rule, locator)?;
        if after.digest != current {
            return Err(stale_request(&after, &current));
        }
        let path_after = source.resolve(root, &after, index)?;
        let metadata_after = fs::metadata(&path_after).map_err(|error| {
            RequestError::io(format!(
                "stat task {} {index}: {error}",
                self.name()
            ))
        })?;
        if path_after != path || !same_file_version(&metadata, &metadata_after)
        {
            return Err(self.changed(index));
        }

        let (kind, ext, positions) = match source {
            Source::Image(candidate) => (None, None, candidate.positions),
            Source::Attachment(entry) => (
                Some(entry.kind),
                Some(entry.ext.clone()),
                request.snapshot.attachment_positions(request.line, index),
            ),
        };
        let payload = RequestExport {
            index,
            kind,
            ext,
            positions,
            note: request.residence.clone(),
            size: bytes.len() as u64,
            sha256: hex::encode(Sha256::digest(&bytes)),
            base64: STANDARD.encode(bytes),
        };
        Ok((request, warnings, payload))
    }
}

enum Source<'a> {
    Image(TaskImageCandidate),
    Attachment(&'a Attachment),
}

impl Source<'_> {
    fn resolve(
        &self,
        root: &Path,
        request: &Request,
        index: usize,
    ) -> Result<PathBuf, RequestError> {
        match self {
            Self::Attachment(entry) => {
                if request.snapshot.attachments.get(index - 1) != Some(*entry) {
                    return Err(ExportKind::Attachment.changed(index));
                }
                entry.export_path(root)
            }
            Self::Image(candidate) => {
                let mut canonical = None;
                for raw_target in &candidate.raw_targets {
                    let target = image_target(raw_target);
                    let path = resolve_export_image(root, &target)?;
                    if canonical.as_ref().is_some_and(|found| found != &path) {
                        return Err(RequestError::refused(
                            "image_changed",
                            format!(
                                "task image {index} resolved to different files"
                            ),
                        ));
                    }
                    canonical = Some(path);
                }
                canonical.ok_or_else(|| {
                    RequestError::refused(
                        "image_not_found",
                        format!("task image {index} has no local embed"),
                    )
                })
            }
        }
    }
}

fn select_image(
    notes: Notes<'_>,
    agents_folder: &str,
    locator: &str,
    request: &Request,
    index: usize,
) -> Result<TaskImageCandidate, RequestError> {
    if index == 0 || index > request.snapshot.images.len() {
        return Err(RequestError::refused(
            "image_index_invalid",
            format!(
                "--image-index {index} is outside this task's 1..={} image range",
                request.snapshot.images.len()
            ),
        ));
    }

    let resolved =
        resolve_task(notes, &note_tasks::read_settings(notes.root()), locator)?;
    if block_digest(&resolved.contents, &resolved.task, &resolved.scan)
        != request.digest
    {
        return Err(stale_request(request, &request.digest));
    }
    let candidates =
        task_image_candidates(notes, agents_folder, request, &resolved);
    let selected_path = &request.snapshot.images[index - 1];
    candidates
        .into_iter()
        .find(|candidate| candidate.snapshot_path == *selected_path)
        .ok_or_else(|| {
            RequestError::refused(
                "image_not_found",
                format!("task image {index} is no longer available"),
            )
        })
}

fn stale_request(request: &Request, expect: &str) -> RequestError {
    RequestError {
        code: "digest_mismatch",
        message: format!(
            "the task at {} changed since it was read (expected digest {expect}, now {}); read it again with `bob agents requests`",
            request.locator, request.digest
        ),
        exit_code: EXIT_STALE_INTENT,
    }
}

fn read_bounded(
    export: ExportKind,
    path: &Path,
    index: usize,
) -> Result<(Vec<u8>, fs::Metadata), RequestError> {
    let name = export.name();
    let mut file = fs::File::open(path).map_err(|error| {
        RequestError::io(format!("open task {name} {index}: {error}"))
    })?;
    let before = file.metadata().map_err(|error| {
        RequestError::io(format!("stat task {name} {index}: {error}"))
    })?;
    if !before.is_file() {
        return Err(RequestError::refused(
            match export {
                ExportKind::Image => "image_not_regular",
                ExportKind::Attachment => "attachment_not_found",
            },
            format!("task {name} {index} is not a regular file"),
        ));
    }
    if before.len() > MAX_REQUEST_ATTACHMENT_BYTES {
        return Err(RequestError::refused(
            match export {
                ExportKind::Image => "image_too_large",
                ExportKind::Attachment => "attachment_too_large",
            },
            format!("task {name} {index} exceeds the {MAX_REQUEST_ATTACHMENT_BYTES}-byte limit"),
        ));
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    file.by_ref()
        .take(MAX_REQUEST_ATTACHMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            RequestError::io(format!("read task {name} {index}: {error}"))
        })?;
    let after = file.metadata().map_err(|error| {
        RequestError::io(format!("stat task {name} {index}: {error}"))
    })?;
    if bytes.len() as u64 > MAX_REQUEST_ATTACHMENT_BYTES
        || !same_file_version(&before, &after)
    {
        return Err(export.changed(index));
    }
    Ok((bytes, after))
}

fn same_file_version(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    let same_version = left.len() == right.len()
        && left.modified().ok() == right.modified().ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        same_version && left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        same_version
    }
}
