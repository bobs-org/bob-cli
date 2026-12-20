//! Byte-free attachment discovery. The first occurrence establishes the
//! ordinal, and every subsequent occurrence points back to that same entry.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    file_index, percent_decode, safe_relative_export_target, slash_path,
    validate_export_target, LinkResolution, RequestError, Vault,
    IMAGE_EXTENSIONS, MAX_REQUEST_ATTACHMENT_BYTES,
};
use crate::native::capture_clip::CLIP_FOLDER;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Attachment {
    n: usize,
    pub(super) kind: &'static str,
    pub(super) ext: String,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_bytes: Option<u64>,
    owners: Vec<String>,
}

impl Attachment {
    /// Never let an unknown kind or a new discovery status grant a byte read.
    pub(super) fn export_path(
        &self,
        root: &Path,
    ) -> Result<PathBuf, RequestError> {
        let missing = || {
            RequestError::refused(
                "attachment_not_found",
                format!("task attachment {} has no unique local file", self.n),
            )
        };
        match self.status {
            "missing" | "ambiguous" => return Err(missing()),
            "too_large" => {
                return Err(RequestError::refused(
                    "attachment_too_large",
                    format!(
                        "task attachment {} exceeds the {MAX_REQUEST_ATTACHMENT_BYTES}-byte limit",
                        self.n
                    ),
                ));
            }
            "resolved"
                if matches!(
                    self.kind,
                    "image" | "video" | "audio" | "pdf" | "text"
                ) => {}
            _ => {
                return Err(RequestError::refused(
                    "attachment_unsupported",
                    format!("task attachment {} cannot be exported", self.n),
                ));
            }
        }
        let relative = self.path.as_deref().ok_or_else(missing)?;
        let (path, _) = attachment_file(root, relative).ok_or_else(missing)?;
        Ok(path)
    }
}

#[derive(Default)]
pub(super) struct Attachments {
    pub(super) entries: Vec<Attachment>,
    by_target: HashMap<String, usize>,
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn kind(path: &str, ext: &str) -> &'static str {
    match ext {
        ext if IMAGE_EXTENSIONS.contains(&ext) => "image",
        "mp4" | "mov" | "webm" | "mkv" | "m4v" => "video",
        "mp3" | "m4a" | "wav" | "ogg" | "flac" | "aac" => "audio",
        "pdf" => "pdf",
        "md" | "txt" if Path::new(path).starts_with(CLIP_FOLDER) => "text",
        "md" => "transclusion",
        _ => "file",
    }
}

impl Attachments {
    /// Plain links are attachments only inside capture-clip's folder.
    pub(super) fn register(
        &mut self,
        vault: &mut Vault<'_>,
        relative: &Path,
        raw: &str,
        embed: bool,
        owner: &str,
    ) -> Option<usize> {
        let name = raw.split('#').next().unwrap_or_default();
        let decoded = percent_decode(name);
        let remote = decoded.contains("://") || decoded.starts_with("data:");
        let (key, mut entry) = if remote {
            if !embed {
                return None;
            }
            (
                raw.to_owned(),
                Attachment {
                    n: 0,
                    kind: "remote",
                    ext: extension(
                        decoded.split('?').next().unwrap_or_default(),
                    ),
                    status: "remote",
                    path: None,
                    size_bytes: None,
                    owners: Vec::new(),
                },
            )
        } else {
            let target = if decoded.is_empty() && raw.starts_with('#') {
                slash_path(relative)
            } else {
                decoded.trim_start_matches("./").to_owned()
            };
            let resolution = vault.attachment_path(&target);
            let path = resolution.path().map(slash_path);
            let resolved = path.as_deref().unwrap_or(&target);
            if !embed && !Path::new(resolved).starts_with(CLIP_FOLDER) {
                return None;
            }
            let mut ext = extension(resolved);
            if ext.is_empty() {
                ext = "md".to_owned();
            }
            let kind = kind(resolved, &ext);
            let size_bytes = path.as_deref().and_then(|path| {
                validate_export_target(name).ok()?;
                validate_export_target(&decoded).ok()?;
                attachment_file(vault.root, path)
                    .map(|(_, metadata)| metadata.len())
            });
            let status = match (kind, resolution, size_bytes) {
                ("transclusion" | "file", _, _) => "unsupported",
                (_, LinkResolution::Ambiguous, _) => "ambiguous",
                (_, _, None) => "missing",
                (_, _, Some(size)) if size > MAX_REQUEST_ATTACHMENT_BYTES => {
                    "too_large"
                }
                _ => "resolved",
            };
            (
                resolved.to_owned(),
                Attachment {
                    n: 0,
                    kind,
                    ext,
                    status,
                    path: path.filter(|_| size_bytes.is_some()),
                    size_bytes,
                    owners: Vec::new(),
                },
            )
        };
        // Every spelling of a shared target must pass the raw and decoded
        // path checks. A valid first occurrence cannot authorize a later
        // invalid alias that collapses to the same path.
        let unavailable = entry.status == "missing";
        let index = *self.by_target.entry(key).or_insert_with(|| {
            let index = self.entries.len();
            entry.n = index + 1;
            self.entries.push(entry);
            index
        });
        let entry = &mut self.entries[index];
        if unavailable {
            entry.status = "missing";
            entry.path = None;
            entry.size_bytes = None;
        }
        if entry.owners.last().is_none_or(|last| last != owner) {
            entry.owners.push(owner.to_owned());
        }
        Some(entry.n)
    }
}

impl Vault<'_> {
    fn attachment_path(&mut self, target: &str) -> LinkResolution {
        let Ok(clean) = safe_relative_export_target(target) else {
            return LinkResolution::Missing;
        };
        // Bob writes Markdown clips as [[file/clip-…]], without the .md.
        let ext = extension(&clean);
        if ext.is_empty() || ext == "md" {
            if clean.contains('/') {
                let path = if ext.is_empty() {
                    format!("{clean}.md")
                } else {
                    clean
                };
                return LinkResolution::Found(path.into());
            }
            return self.note_index.resolve_detailed(None, &clean);
        }
        if clean.contains('/') || self.root.join(&clean).is_file() {
            return LinkResolution::Found(clean.into());
        }
        let index =
            self.file_index.get_or_insert_with(|| file_index(self.root));
        match index.get(&clean.to_lowercase()) {
            Some(Some(path)) => LinkResolution::Found(path.into()),
            Some(None) => LinkResolution::Ambiguous,
            None => LinkResolution::Missing,
        }
    }
}

/// Do not follow an attachment alias into hidden directories, outside the
/// vault, or from the clip folder into a different note.
fn attachment_file(
    root: &Path,
    relative: &str,
) -> Option<(PathBuf, fs::Metadata)> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative.components().any(|part| {
            part.as_os_str().to_string_lossy().starts_with('.')
                || crate::native::is_always_excluded_note_directory_name(
                    part.as_os_str(),
                )
        })
    {
        return None;
    }
    let path = root.canonicalize().ok()?.join(relative);
    if path.canonicalize().ok()? != path {
        return None;
    }
    let metadata = fs::metadata(&path).ok()?;
    metadata.is_file().then_some((path, metadata))
}
