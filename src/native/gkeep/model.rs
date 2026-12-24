//! Google Keep → Obsidian inbox drain: protocol model.
//!
//! Rust owns all hashing. `KeepContent` serializes with
//! `serde_json::to_string` in exactly its field order; that string is the
//! canonical form, and `fingerprint` is the first 12 lowercase hex digits
//! of its SHA-256. Attachments are excluded, because OCR text can arrive
//! asynchronously and must not make a note look revised. The archive guard
//! is structural: Rust sends the `content` object back and the adapter
//! compares dicts, so no cross-language hash vector is needed.

use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{marks::Mark, status_cache::parse_utc};

/// Adapter protocol version spoken over stdin/stdout.
pub(crate) const ADAPTER_PROTOCOL_VERSION: u8 = 1;

/// Short selection id: the first 7 hex digits of `sha256(id)`.
pub(crate) fn note_ref(id: &str) -> String {
    hex_prefix(&sha256_hex(id), 7)
}

/// The canonical content of a Keep note: title, text, and list items.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeepContent {
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) items: Vec<KeepItem>,
}

impl KeepContent {
    /// The canonical JSON form: struct field order, no whitespace.
    pub(crate) fn canonical_json(&self) -> String {
        serde_json::to_string(self).expect("KeepContent serializes")
    }

    /// The first 12 lowercase hex digits of the canonical SHA-256.
    pub(crate) fn fingerprint(&self) -> String {
        hex_prefix(&sha256_hex(&self.canonical_json()), 12)
    }
}

/// One Keep list item in Keep display order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeepItem {
    pub(crate) text: String,
    pub(crate) checked: bool,
    pub(crate) indented: bool,
}

/// One Keep note from a `snapshot` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeepNote {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) server_id: Option<String>,
    pub(crate) kind: KeepNoteKind,
    pub(crate) content: KeepContent,
    #[serde(default)]
    pub(crate) pinned: bool,
    #[serde(default)]
    pub(crate) archived: bool,
    #[serde(default)]
    pub(crate) shared: bool,
    #[serde(default)]
    pub(crate) labels: Vec<String>,
    #[serde(default)]
    pub(crate) attachments: Vec<Attachment>,
    #[serde(default)]
    pub(crate) links: Vec<KeepLink>,
    pub(crate) created: String,
    /// When somebody last edited the note, as Keep counts edits.
    pub(crate) edited: String,
    /// When Keep last changed anything about the note. `None` when the
    /// adapter does not say.
    #[serde(default)]
    pub(crate) updated: Option<String>,
    #[serde(default)]
    pub(crate) url: Option<String>,
    /// Bob's own mark on the title. `content` never has it.
    #[serde(skip)]
    pub(crate) marked: Option<Marked>,
}

/// A mark that is on a note's title in Keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marked {
    mark: Mark,
    /// The whole title, exactly as Keep has it.
    title: String,
}

impl KeepNote {
    /// The note as it was before Bob marked it. Every note Bob reads comes
    /// through here, so nothing has to look for marks later.
    pub(crate) fn without_mark(mut self) -> Self {
        if let Some((mark, rest)) = Mark::split(&self.content.title) {
            let rest = rest.to_string();
            let title = std::mem::replace(&mut self.content.title, rest);
            self.marked = Some(Marked { mark, title });
        }
        self
    }

    /// Bob's mark on the title in Keep.
    pub(crate) fn mark(&self) -> Option<&Mark> {
        self.marked.as_ref().map(|marked| &marked.mark)
    }

    /// The title exactly as Keep has it, mark included.
    pub(crate) fn live_title(&self) -> &str {
        match &self.marked {
            Some(marked) => &marked.title,
            None => &self.content.title,
        }
    }

    /// Every attachment's Keep id, or `None` when any is unknown.
    pub(crate) fn attachment_ids(&self) -> Option<Vec<String>> {
        self.attachments
            .iter()
            .map(|attachment| attachment.id.clone())
            .collect()
    }

    /// When the note last changed, by the later of its two times: a new label
    /// may move only `updated`. `None` when either time makes no sense, so
    /// such a note never counts as left alone.
    pub(crate) fn last_change(&self) -> Option<DateTime<Utc>> {
        let edited = parse_utc(&self.edited)?;
        match &self.updated {
            Some(updated) => Some(edited.max(parse_utc(updated)?)),
            None => Some(edited),
        }
    }

    /// The Keep `created` timestamp rendered in local time.
    pub(crate) fn created_local(&self) -> Option<DateTime<Local>> {
        parse_keep_time(&self.created)
    }
}

fn parse_keep_time(value: &str) -> Option<DateTime<Local>> {
    value.parse::<DateTime<Utc>>().ok().map(|time| time.into())
}

/// A note holds free text, a checklist, or attachments only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KeepNoteKind {
    Note,
    List,
}

/// A shared-link preview from `note.annotations.links` (WebLink).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeepLink {
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) title: String,
}

/// A Keep attachment; its OCR text never feeds the fingerprint.
///
/// Everything past `extracted_text` is optional: without an `id` the
/// attachment can't be fetched, so it stays in Keep.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Attachment {
    pub(crate) kind: AttachmentKind,
    #[serde(default)]
    pub(crate) extracted_text: Option<String>,
    #[serde(default)]
    pub(crate) id: Option<String>,
    #[serde(default)]
    pub(crate) mimetype: Option<String>,
    /// The original's pixel size, which Keep may not serve.
    #[serde(default)]
    pub(crate) width: Option<u32>,
    #[serde(default)]
    pub(crate) height: Option<u32>,
    #[serde(default)]
    pub(crate) byte_size: Option<u64>,
    /// When the attachment was added to Keep.
    #[serde(default)]
    pub(crate) created: Option<String>,
}

/// Attachment media kinds.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttachmentKind {
    Image,
    Drawing,
    Audio,
    #[default]
    #[serde(other)]
    Other,
}

impl AttachmentKind {
    /// The wire string for JSON output.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Drawing => "drawing",
            Self::Audio => "audio",
            Self::Other => "other",
        }
    }
}

/// The Keep credentials every adapter request but `ping` carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AdapterAuth {
    pub(crate) email: String,
    pub(crate) master_token: String,
    pub(crate) device_id: String,
    pub(crate) state_path: String,
}

/// A `ping` request: no auth, no network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PingRequest {
    pub(crate) protocol: u8,
    pub(crate) op: &'static str,
}

impl PingRequest {
    pub(crate) fn new() -> Self {
        Self {
            protocol: ADAPTER_PROTOCOL_VERSION,
            op: "ping",
        }
    }
}

impl Default for PingRequest {
    fn default() -> Self {
        Self::new()
    }
}

/// A `snapshot` request: list Home notes, plus Archive when asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SnapshotRequest {
    pub(crate) protocol: u8,
    pub(crate) op: &'static str,
    #[serde(flatten)]
    pub(crate) auth: AdapterAuth,
    pub(crate) include_archived: bool,
    /// How long the adapter may wait for another run's download, or for
    /// Google's rate limit to pass.
    pub(crate) budget_secs: u64,
}

/// One note the adapter should archive, guarded by expected content
/// plus the live attachment count and, when all are known, their ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ArchiveTarget {
    pub(crate) id: String,
    pub(crate) expect: KeepContent,
    pub(crate) expect_attachments: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expect_attachment_ids: Option<Vec<String>>,
}

impl ArchiveTarget {
    /// Guard `note` with exactly what this pull saw.
    pub(crate) fn for_note(note: &KeepNote) -> Self {
        Self {
            id: note.id.clone(),
            expect: KeepContent {
                title: note.live_title().to_string(),
                ..note.content.clone()
            },
            expect_attachments: note.attachments.len(),
            expect_attachment_ids: note.attachment_ids(),
        }
    }
}

/// One title the adapter should change, if it still is `expect_title`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RetitleTarget {
    pub(crate) id: String,
    pub(crate) expect_title: String,
    pub(crate) title: String,
}

/// The pictures to download from one note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MediaRow {
    pub(crate) note_id: String,
    pub(crate) attachment_ids: Vec<String>,
}

/// A `media` request: download pictures into `out_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MediaRequest {
    pub(crate) protocol: u8,
    pub(crate) op: &'static str,
    #[serde(flatten)]
    pub(crate) auth: AdapterAuth,
    pub(crate) out_dir: String,
    /// Refuse a picture of this many bytes or more.
    pub(crate) max_bytes: u64,
    /// Start no download after this long, so a slow batch still returns
    /// what it finished instead of being killed at the adapter deadline.
    /// Until then the adapter may wait, as in a [`SnapshotRequest`].
    pub(crate) budget_secs: u64,
    pub(crate) notes: Vec<MediaRow>,
}

/// An `archive` request: archive notes whose content still matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ArchiveRequest {
    pub(crate) protocol: u8,
    pub(crate) op: &'static str,
    #[serde(flatten)]
    pub(crate) auth: AdapterAuth,
    pub(crate) notes: Vec<ArchiveTarget>,
    /// As in a [`SnapshotRequest`].
    pub(crate) budget_secs: u64,
}

/// A `retitle` request: change titles that are still as Bob read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RetitleRequest {
    pub(crate) protocol: u8,
    pub(crate) op: &'static str,
    #[serde(flatten)]
    pub(crate) auth: AdapterAuth,
    pub(crate) notes: Vec<RetitleTarget>,
    /// As in a [`SnapshotRequest`].
    pub(crate) budget_secs: u64,
}

/// An `exchange` request: trade a sign-in cookie for a master token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ExchangeRequest {
    pub(crate) protocol: u8,
    pub(crate) op: &'static str,
    pub(crate) email: String,
    pub(crate) oauth_token: String,
    pub(crate) device_id: String,
}

/// A `ping` success response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct PingResponse {
    pub(crate) ok: bool,
    pub(crate) protocol: u8,
    pub(crate) python: String,
    pub(crate) gkeepapi: String,
    pub(crate) gpsoauth: String,
}

/// A `snapshot` success response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct SnapshotResponse {
    pub(crate) ok: bool,
    pub(crate) account: String,
    #[serde(default)]
    pub(crate) notes: Vec<KeepNote>,
}

/// One per-note archive outcome.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct ArchiveResult {
    pub(crate) id: String,
    pub(crate) status: ArchiveStatus,
    #[serde(default)]
    pub(crate) detail: Option<String>,
}

/// An `archive` success response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct ArchiveResponse {
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) results: Vec<ArchiveResult>,
}

/// One per-note title edit outcome.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct RetitleResult {
    pub(crate) id: String,
    pub(crate) status: RetitleStatus,
    #[serde(default)]
    pub(crate) detail: Option<String>,
}

/// What came of one title edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RetitleStatus {
    /// The title in Keep is the new one.
    Retitled,
    /// Somebody changed the title first.
    Changed,
    /// The note is gone or in the trash.
    Missing,
    /// The note is shared, or may be.
    Shared,
    /// Keep did not take the new title.
    Error,
}

/// A `retitle` success response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct RetitleResponse {
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) results: Vec<RetitleResult>,
}

/// One attachment's download: a file in `out_dir`, or an error.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct MediaResult {
    pub(crate) note_id: String,
    pub(crate) attachment_id: String,
    #[serde(default)]
    pub(crate) file: Option<String>,
    #[serde(default)]
    pub(crate) bytes: u64,
    #[serde(default)]
    pub(crate) sha256: String,
    #[serde(default)]
    pub(crate) error: Option<MediaError>,
}

/// Why one attachment was not downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct MediaError {
    pub(crate) kind: String,
    pub(crate) message: String,
    pub(crate) retryable: bool,
}

/// A `media` success response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct MediaResponse {
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) results: Vec<MediaResult>,
}

/// An `exchange` success response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct ExchangeResponse {
    pub(crate) ok: bool,
    pub(crate) master_token: String,
}

/// Per-note archive outcomes; `archived` and `already_archived` succeed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ArchiveStatus {
    Archived,
    AlreadyArchived,
    Changed,
    Missing,
    Error,
}

impl ArchiveStatus {
    /// Whether the note counts as archived in the vault's favor.
    pub(crate) fn is_success(self) -> bool {
        matches!(self, Self::Archived | Self::AlreadyArchived)
    }

    /// The wire string for JSON and human output.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Archived => "archived",
            Self::AlreadyArchived => "already_archived",
            Self::Changed => "changed",
            Self::Missing => "missing",
            Self::Error => "error",
        }
    }
}

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

fn hex_prefix(hex: &str, len: usize) -> String {
    hex.chars().take(len).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_content() -> KeepContent {
        KeepContent {
            title: "Call dentist".to_string(),
            text: "They close at 5".to_string(),
            items: vec![KeepItem {
                text: "floss".to_string(),
                checked: false,
                indented: false,
            }],
        }
    }

    #[test]
    fn canonical_json_and_fingerprint_are_pinned() {
        let content = sample_content();
        assert_eq!(
            content.canonical_json(),
            r#"{"title":"Call dentist","text":"They close at 5","items":[{"text":"floss","checked":false,"indented":false}]}"#
        );
        assert_eq!(content.fingerprint(), "9f5cc2208fdf");
    }

    #[test]
    fn fingerprint_ignores_json_key_order_and_attachments() {
        let content = sample_content();
        let reordered: KeepContent =
            serde_json::from_str(
                r#"{"items":[{"indented":false,"checked":false,"text":"floss"}],"text":"They close at 5","title":"Call dentist"}"#,
            )
            .expect("reordered content parses");
        assert_eq!(reordered.fingerprint(), content.fingerprint());

        let note: KeepNote = serde_json::from_str(
            r#"{"id":"n1","kind":"note","content":{"title":"Call dentist","text":"They close at 5","items":[{"text":"floss","checked":false,"indented":false}]},"attachments":[{"kind":"image","extracted_text":"RECEIPT TOTAL 12.99"}],"created":"2026-09-27T21:14:03Z","edited":"2026-09-27T21:14:03Z"}"#,
        )
        .expect("note with attachment parses");
        assert_eq!(note.content.fingerprint(), content.fingerprint());
    }

    #[test]
    fn note_ref_is_pinned() {
        assert_eq!(note_ref("note-id-abc.123"), "8bd891d");
    }

    #[test]
    fn requests_serialize_with_protocol_and_op() {
        let auth = AdapterAuth {
            email: "a@b.c".to_string(),
            master_token: "aas_et/x".to_string(),
            device_id: "abc123".to_string(),
            state_path: "/state/auth.json".to_string(),
        };
        assert_eq!(
            serde_json::to_value(PingRequest::new()).expect("json"),
            serde_json::json!({"protocol": 1, "op": "ping"})
        );
        let snapshot = SnapshotRequest {
            protocol: ADAPTER_PROTOCOL_VERSION,
            op: "snapshot",
            auth: auth.clone(),
            include_archived: true,
            budget_secs: 225,
        };
        let json = serde_json::to_value(&snapshot).expect("json");
        assert_eq!(json["op"], serde_json::json!("snapshot"));
        assert_eq!(json["email"], serde_json::json!("a@b.c"));
        assert_eq!(json["include_archived"], serde_json::json!(true));

        let archive = ArchiveRequest {
            protocol: ADAPTER_PROTOCOL_VERSION,
            op: "archive",
            auth,
            notes: vec![ArchiveTarget {
                id: "n1".to_string(),
                expect: sample_content(),
                expect_attachments: 0,
                expect_attachment_ids: None,
            }],
            budget_secs: 225,
        };
        let json = serde_json::to_value(&archive).expect("json");
        assert_eq!(
            json["notes"][0]["expect"]["title"],
            serde_json::json!("Call dentist")
        );
        assert!(json["notes"][0].get("expect_attachment_ids").is_none());

        let exchange = ExchangeRequest {
            protocol: ADAPTER_PROTOCOL_VERSION,
            op: "exchange",
            email: "a@b.c".to_string(),
            oauth_token: "oauth2_4/x".to_string(),
            device_id: "abc123".to_string(),
        };
        let json = serde_json::to_value(&exchange).expect("json");
        assert_eq!(json["op"], serde_json::json!("exchange"));
    }

    #[test]
    fn responses_parse() {
        let ping: PingResponse = serde_json::from_str(
            r#"{"ok":true,"protocol":1,"python":"3.12.3","gkeepapi":"0.17.1","gpsoauth":"2.0.0"}"#,
        )
        .expect("ping parses");
        assert_eq!(ping.gkeepapi, "0.17.1");

        let snapshot: SnapshotResponse = serde_json::from_str(
            r#"{"ok":true,"account":"a@b.c","notes":[{"id":"n1","kind":"list","content":{"title":"","text":"","items":[]},"pinned":true,"archived":false,"shared":false,"labels":["errands"],"attachments":[],"created":"2026-09-27T21:14:03Z","edited":"2026-09-27T21:14:03Z","url":null}]}"#,
        )
        .expect("snapshot parses");
        let note = &snapshot.notes[0];
        assert_eq!(note.kind, KeepNoteKind::List);
        assert!(note.pinned);
        assert_eq!(note.labels, vec!["errands"]);
        assert!(note.created_local().is_some());

        let response: ArchiveResponse = serde_json::from_str(
            r#"{"ok":true,"results":[{"id":"n1","status":"already_archived"},{"id":"n2","status":"changed"}]}"#,
        )
        .expect("archive parses");
        assert!(response.results[0].status.is_success());
        assert!(!response.results[1].status.is_success());

        // `adapter::into_result` reads raw JSON on purpose; failures are
        // asserted through the client error kinds.
        let failure: serde_json::Value = serde_json::from_str(
            r#"{"ok":false,"error":{"kind":"auth","message":"bad token"}}"#,
        )
        .expect("failure parses");
        assert_eq!(failure["error"]["kind"], serde_json::json!("auth"));
    }

    #[test]
    fn archive_success_counts_archived_and_already_archived() {
        assert!(ArchiveStatus::Archived.is_success());
        assert!(ArchiveStatus::AlreadyArchived.is_success());
        assert!(!ArchiveStatus::Changed.is_success());
        assert!(!ArchiveStatus::Missing.is_success());
        assert!(!ArchiveStatus::Error.is_success());
    }

    #[test]
    fn the_last_change_is_the_later_of_two_times() {
        let changed = |edited: &str, updated: Option<&str>| {
            let mut note = serde_json::json!({
                "id": "n1",
                "kind": "note",
                "content": sample_content(),
                "created": "2026-09-27T21:14:03Z",
                "edited": edited,
            });
            if let Some(updated) = updated {
                note["updated"] = updated.into();
            }
            let note: KeepNote =
                serde_json::from_value(note).expect("note parses");
            note.last_change().map(|at| at.to_rfc3339())
        };
        let (early, late) = ("2026-09-27T21:14:03Z", "2026-12-24T09:00:00Z");
        let late_change = Some("2026-12-24T09:00:00+00:00".to_string());
        assert_eq!(changed(early, Some(late)), late_change);
        assert_eq!(changed(late, Some(early)), late_change);
        // An older adapter says nothing about `updated`.
        assert_eq!(changed(late, None), late_change);
        // A time that makes no sense never makes a note look settled.
        assert_eq!(changed("yesterday", Some(late)), None);
        assert_eq!(changed(late, Some("yesterday")), None);
    }

    #[test]
    fn unknown_attachment_kind_deserializes_to_other() {
        let note: KeepNote = serde_json::from_str(
            r#"{"id":"n1","kind":"note","content":{"title":"t","text":"","items":[]},"attachments":[{"kind":"nonetype"}],"created":"2026-09-27T21:14:03Z","edited":"2026-09-27T21:14:03Z"}"#,
        )
        .expect("note with unknown attachment kind parses");
        assert_eq!(note.attachments.len(), 1);
        assert_eq!(note.attachments[0].kind, AttachmentKind::Other);
        // An older adapter names no attachment: the guard falls back to the
        // count instead of claiming to know the ids.
        assert_eq!(note.attachment_ids(), None);
        assert_eq!(ArchiveTarget::for_note(&note).expect_attachment_ids, None);
    }

    #[test]
    fn attachment_fields_parse_and_guard_the_archive_by_id() {
        let note: KeepNote = serde_json::from_str(
            r#"{"id":"n1","kind":"note","content":{"title":"t","text":"","items":[]},"attachments":[{"kind":"image","id":"b1","mimetype":"image/jpeg","width":4032,"height":3024,"byte_size":2048,"created":"2026-12-14T21:30:12Z"},{"kind":"audio","id":"b2","width":null}],"created":"2026-09-27T21:14:03Z","edited":"2026-09-27T21:14:03Z"}"#,
        )
        .expect("note with attachments parses");
        assert_eq!(note.attachments[0].width, Some(4032));
        let target = ArchiveTarget::for_note(&note);
        assert_eq!(target.expect_attachments, 2);
        assert_eq!(
            target.expect_attachment_ids,
            Some(vec!["b1".to_string(), "b2".to_string()])
        );
    }
}
