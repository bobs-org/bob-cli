use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ClipMode {
    Inline,
    Lines,
    Attachments,
    Snippet,
    History,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AttachmentKind {
    Image,
    Video,
    File,
}

impl AttachmentKind {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            AttachmentKind::Image => "image",
            AttachmentKind::Video => "video",
            AttachmentKind::File => "file",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AttachmentOutput {
    pub(crate) source: String,
    pub(crate) saved: String,
    pub(crate) kind: AttachmentKind,
    pub(crate) reused: bool,
    pub(crate) size_bytes: u64,
    /// SHA-256 of the planned bytes. Never serialized: `bob capture`'s
    /// JSON keeps its existing shape apart from the additive `size_bytes`,
    /// and the origin journal reads this field instead.
    #[serde(skip_serializing)]
    pub(crate) sha256: String,
}

/// How a site's clipboard text rows treat a leading checkbox. Bold drawer
/// headers are defused for every style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipRowStyle {
    /// The grammar-40 parent-line site keeps today's documented bytes,
    /// including a leading checkbox.
    ParentLine,
    /// A new line-owned anchor (note, requirement, drawer, nested bullet,
    /// or slot) also escapes a leading checkbox, so pasted text never
    /// becomes a requirement.
    NewAnchor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClipStatus {
    Read,
    NotRead,
}

/// The first lines of a snippet's original clipboard text, before any code
/// fence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnippetPreview {
    /// Up to [`Self::MAX_LINES`] lines; a longer line ends in `…`.
    pub(crate) lines: Vec<String>,
    /// Lines in the whole text.
    pub(crate) total_lines: usize,
}

impl SnippetPreview {
    pub(super) const MAX_LINES: usize = 4;
    /// Characters per line, including the `…` of a truncated one.
    pub(super) const MAX_LINE_CHARACTERS: usize = 120;

    pub(super) fn of(clipboard: &str) -> Self {
        Self {
            lines: clipboard
                .lines()
                .take(Self::MAX_LINES)
                .map(Self::clamp_line)
                .collect(),
            total_lines: clipboard.lines().count(),
        }
    }

    fn clamp_line(line: &str) -> String {
        if line.chars().nth(Self::MAX_LINE_CHARACTERS).is_none() {
            return line.to_string();
        }
        line.chars()
            .take(Self::MAX_LINE_CHARACTERS - 1)
            .chain(['…'])
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipOutput {
    pub(crate) status: ClipStatus,
    pub(crate) count: Option<usize>,
    pub(crate) mode: ClipMode,
    pub(crate) lines: Vec<String>,
    pub(crate) attachments: Vec<AttachmentOutput>,
    pub(crate) snippet: Option<String>,
    /// What the snippet note holds, for clients that only show `lines`.
    /// Present exactly when `snippet` is.
    pub(crate) snippet_preview: Option<SnippetPreview>,
    // bob-mac-capture decodes clip collections as required fields; omitting
    // empty entries broke every `%c` capture in the app.
    pub(crate) entries: Vec<ClipOutput>,
    /// Provenance belongs to the aggregate history result only. Ordinary
    /// `%c` output intentionally keeps its existing JSON shape.
    pub(crate) history: Option<ClipHistoryOutput>,
    /// The saved clip these values came from. Never set for a live clip, nor
    /// on one entry of a counted clip.
    pub(crate) pinned: Option<PinnedClipOutput>,
}

/// Which saved clip a site used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PinnedClipOutput {
    pub(crate) name: String,
    /// When the clip was last saved, as RFC 3339 UTC to the second.
    pub(crate) at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClipHistoryOutput {
    pub(crate) provider: String,
    pub(crate) entries: Vec<ClipHistoryEntryOutput>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ClipHistoryEntryOutput {
    pub(crate) age_seconds: Option<u64>,
    pub(crate) app: Option<String>,
}

impl ClipHistoryEntryOutput {
    pub(super) fn new(
        at: Option<SystemTime>,
        app: Option<String>,
        now: SystemTime,
    ) -> Self {
        Self {
            age_seconds: at.map(|at| {
                now.duration_since(at).unwrap_or(Duration::ZERO).as_secs()
            }),
            app,
        }
    }
}

impl ClipHistoryOutput {
    pub(crate) fn from_rows(
        provider: &str,
        rows: &[super::history::HistoryEntry],
        now: SystemTime,
    ) -> Self {
        Self {
            provider: provider.to_string(),
            entries: rows
                .iter()
                .map(|row| {
                    ClipHistoryEntryOutput::new(row.at, row.app.clone(), now)
                })
                .collect(),
        }
    }
}

impl ClipOutput {
    pub(crate) fn not_read(count: usize) -> Self {
        Self {
            status: ClipStatus::NotRead,
            count: Some(count),
            mode: ClipMode::Inline,
            lines: Vec::new(),
            attachments: Vec::new(),
            snippet: None,
            snippet_preview: None,
            entries: Vec::new(),
            history: None,
            pinned: None,
        }
    }
}

impl ClipPlan {
    pub(crate) fn not_read(count: usize) -> Self {
        Self {
            output: ClipOutput::not_read(count),
            files: Vec::new(),
            attachment_source_checks: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

impl Serialize for ClipOutput {
    fn serialize<S: Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match self.status {
            ClipStatus::NotRead => {
                let mut state = serializer.serialize_struct("ClipOutput", 2)?;
                state.serialize_field("status", &self.status)?;
                state.serialize_field("count", &self.count.unwrap_or(0))?;
                state.end()
            }
            ClipStatus::Read => {
                let mut field_count = 5;
                if self.snippet.is_some() {
                    field_count += 1;
                }
                if self.snippet_preview.is_some() {
                    field_count += 1;
                }
                if self.history.is_some() {
                    field_count += 1;
                }
                if self.pinned.is_some() {
                    field_count += 1;
                }
                let mut state =
                    serializer.serialize_struct("ClipOutput", field_count)?;
                state.serialize_field("status", &self.status)?;
                state.serialize_field("mode", &self.mode)?;
                state.serialize_field("lines", &self.lines)?;
                state.serialize_field("attachments", &self.attachments)?;
                if let Some(snippet) = &self.snippet {
                    state.serialize_field("snippet", snippet)?;
                }
                if let Some(preview) = &self.snippet_preview {
                    state.serialize_field("snippet_preview", preview)?;
                }
                state.serialize_field("entries", &self.entries)?;
                if let Some(history) = &self.history {
                    state.serialize_field("history", history)?;
                }
                if let Some(pinned) = &self.pinned {
                    state.serialize_field("pinned", pinned)?;
                }
                state.end()
            }
        }
    }
}

impl ClipOutput {
    pub(crate) fn file_confirmations(
        &self,
    ) -> Vec<(String, bool, Option<u64>)> {
        let outputs = if self.entries.is_empty() {
            std::slice::from_ref(self)
        } else {
            self.entries.as_slice()
        };
        let mut seen = HashSet::new();
        let mut confirmations = Vec::new();
        for output in outputs {
            for attachment in &output.attachments {
                if seen.insert(attachment.saved.clone()) {
                    confirmations.push((
                        attachment.saved.clone(),
                        attachment.reused,
                        Some(attachment.size_bytes),
                    ));
                }
            }
            if let Some(snippet) = &output.snippet
                && seen.insert(snippet.clone())
            {
                confirmations.push((snippet.clone(), false, None));
            }
        }
        confirmations
    }
}

#[derive(Debug, Clone)]
pub(super) struct PlannedFile {
    pub(super) destination: PathBuf,
    pub(super) source: PlannedFileSource,
    pub(super) size: u64,
    pub(super) sha256: String,
    pub(super) reused: bool,
    pub(super) kind: PlannedFileKind,
}

#[derive(Debug, Clone)]
pub(super) struct PlannedAttachmentSource {
    pub(super) path: PathBuf,
    pub(super) size: u64,
    pub(super) sha256: String,
}

#[derive(Debug, Clone)]
pub(super) enum PlannedFileSource {
    Path(PathBuf),
    Inline(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachmentWarning {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipPlanError {
    Other(String),
    TooLarge { message: String },
    NotSynced { message: String },
}

impl ClipPlanError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Other(message)
            | Self::TooLarge { message }
            | Self::NotSynced { message } => message,
        }
    }

    pub(crate) fn capture_code(&self) -> Option<&'static str> {
        match self {
            Self::TooLarge { .. } => Some("attachment_too_large"),
            Self::NotSynced { .. } => Some("attachment_not_synced"),
            Self::Other(_) => None,
        }
    }

    pub(crate) fn import_code(&self) -> &'static str {
        match self {
            Self::TooLarge { .. } => "too_large",
            Self::NotSynced { .. } => "not_synced",
            Self::Other(_) => "io",
        }
    }
}

impl std::fmt::Display for ClipPlanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl From<String> for ClipPlanError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlannedFileKind {
    Attachment,
    Snippet,
}

#[derive(Debug, Clone)]
pub(crate) struct ClipPlan {
    pub(crate) output: ClipOutput,
    pub(super) files: Vec<PlannedFile>,
    pub(super) attachment_source_checks: Vec<PlannedAttachmentSource>,
    pub(crate) warnings: Vec<AttachmentWarning>,
}

#[derive(Debug, Default)]
pub(crate) struct ClipReservations {
    pub(super) files: FileReservations,
}

#[derive(Debug, Default)]
pub(super) struct FileReservations {
    pub(super) files: Vec<PlannedFile>,
    pub(super) attachment_source_checks: Vec<PlannedAttachmentSource>,
    pub(super) warnings: Vec<AttachmentWarning>,
    by_destination: HashMap<PathBuf, usize>,
}

impl FileReservations {
    pub(super) fn contains(&self, destination: &Path) -> bool {
        self.by_destination.contains_key(destination)
    }

    pub(super) fn get(&self, destination: &Path) -> Option<&PlannedFile> {
        self.by_destination
            .get(destination)
            .map(|index| &self.files[*index])
    }

    pub(super) fn reserve(
        &mut self,
        destination: PathBuf,
        source: PlannedFileSource,
        size: u64,
        sha256: String,
        reused: bool,
        kind: PlannedFileKind,
    ) {
        let index = self.files.len();
        self.by_destination.insert(destination.clone(), index);
        self.files.push(PlannedFile {
            destination,
            source,
            size,
            sha256,
            reused,
            kind,
        });
    }

    pub(super) fn check_attachment_source(
        &mut self,
        source: &Path,
        size: u64,
        sha256: &str,
    ) {
        self.attachment_source_checks.push(PlannedAttachmentSource {
            path: source.to_path_buf(),
            size,
            sha256: sha256.to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_history_ages_are_clamped_and_unknowns_stay_null() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let rows = vec![
            super::super::history::HistoryEntry::text(
                "newest".to_string(),
                Some(SystemTime::UNIX_EPOCH + Duration::from_secs(97)),
                Some("Safari".to_string()),
            ),
            super::super::history::HistoryEntry::text(
                "older".to_string(),
                Some(SystemTime::UNIX_EPOCH + Duration::from_secs(101)),
                None,
            ),
            super::super::history::HistoryEntry::text(
                "unknown".to_string(),
                None,
                None,
            ),
        ];

        let history = ClipHistoryOutput::from_rows("alfred", &rows, now);
        assert_eq!(history.provider, "alfred");
        assert_eq!(history.entries[0].age_seconds, Some(3));
        assert_eq!(history.entries[0].app.as_deref(), Some("Safari"));
        assert_eq!(history.entries[1].age_seconds, Some(0));
        assert_eq!(history.entries[1].app, None);
        assert_eq!(history.entries[2].age_seconds, None);
        assert_eq!(history.entries[2].app, None);
        let json = serde_json::to_value(history).expect("serialize provenance");
        assert_eq!(json["entries"][1]["age_seconds"], 0);
        assert_eq!(json["entries"][2]["age_seconds"], serde_json::Value::Null);
        assert_eq!(json["entries"][2]["app"], serde_json::Value::Null);
    }
}
