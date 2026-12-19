//! Google Keep pictures → vault copies under `img/`.
//!
//! A pull downloads every picture its planned writes need in one adapter
//! call, before the vault lock, into a private temp directory. Under the
//! lock it saves them through the same planner `%c` uses, so names, reuse,
//! clashes, and the sync limits have one owner.
//!
//! One rule decides what a failure does. A failure another pull could get
//! past holds the whole note in Keep: nothing is written for it. Any other
//! failure writes the task with a ⚠️ line where the picture would sit.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, Utc};
use image::ImageFormat;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::{
    adapter::{AdapterClient, Credentials},
    imports::{ImportEntry, ReceiptAttachment},
    model::{Attachment, AttachmentKind, KeepNote, MediaResult, MediaRow},
    plan::{Plan, PlanAction, PlannedNote},
    render::{display_title, AttachmentView},
    ui, GkeepError,
};
use crate::native::{
    attachments::journal,
    capture_clip::{
        attachment_reference, cleanup_created, hash_file, plan_attachment_file,
        AttachmentOutput, ClipPlanError, ClipReservations,
    },
    env as bob_env, VAULT_SYNC_LARGE_FILE_LIMIT_BYTES,
};

/// The origin journal's `via` for a picture copied from Keep.
const ORIGIN_VIA: &str = "gkeep";

/// Where every picture of this pull stands, by `(note id, attachment id)`.
///
/// The temp directory lives exactly as long as this value.
#[derive(Debug, Default)]
pub(super) struct Pictures {
    enabled: bool,
    _temp: Option<TempDir>,
    states: BTreeMap<(String, String), PictureState>,
}

#[derive(Debug)]
enum PictureState {
    /// Downloaded and checked; still in the temp directory.
    Ready(PathBuf),
    /// Saved in the vault or, in a preview, where saving would put it.
    Placed(AttachmentOutput),
    Failed(PictureFailure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PictureFailure {
    kind: String,
    message: String,
    /// Another pull could succeed, so the note waits in Keep for it.
    retryable: bool,
}

impl PictureFailure {
    fn new(kind: &str, message: &str, retryable: bool) -> Self {
        Self {
            kind: kind.to_string(),
            message: first_line(message),
            retryable,
        }
    }

    fn incomplete() -> Self {
        Self::new("incomplete", "the download came up short", true)
    }

    fn too_large() -> Self {
        Self::new(
            "too_large",
            &format!(
                "it is {} MiB or more, which vault sync refuses",
                VAULT_SYNC_LARGE_FILE_LIMIT_BYTES / (1024 * 1024)
            ),
            false,
        )
    }
}

/// Why a pull writes nothing for a note and leaves it in Keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PictureHold {
    count: usize,
    kind: String,
    message: String,
}

impl PictureHold {
    /// The report row: what failed and what happens next.
    pub(super) fn row(&self) -> String {
        format!(
            "{} ({}) · left in Keep for the next pull",
            self.headline(),
            self.kind
        )
    }

    /// One line that stands alone, naming the way out.
    pub(super) fn detail(&self) -> String {
        format!(
            "{} ({}): {} · left in Keep for the next pull; `bob gkeep pull -I` writes the task without its images",
            self.headline(),
            self.kind,
            self.message
        )
    }

    fn headline(&self) -> String {
        if self.count == 1 {
            "image download failed".to_string()
        } else {
            format!("{} image downloads failed", self.count)
        }
    }
}

impl Pictures {
    /// `--no-images`: every attachment stays in Keep, nothing is fetched.
    pub(super) fn off() -> Self {
        Self::default()
    }

    /// Download and check every picture the plan's writes need.
    ///
    /// Never fails as a whole: each picture records its own outcome, and a
    /// failed adapter call is every picture's failure.
    pub(super) fn download(
        client: &AdapterClient,
        credentials: &Credentials,
        plan: &Plan,
        show_progress: bool,
    ) -> Self {
        let mut pictures = Self {
            enabled: true,
            ..Self::default()
        };
        let wanted: Vec<(&KeepNote, &Attachment, &str)> = plan
            .notes
            .iter()
            .filter(|planned| is_write(planned))
            .flat_map(|planned| {
                copyable(&planned.note)
                    .map(|(attachment, id)| (&planned.note, attachment, id))
            })
            .collect();
        if wanted.is_empty() {
            return pictures;
        }
        let label =
            format!("Copying {} from Google Keep", count_images(wanted.len()));
        let fetched = fetch(
            client,
            credentials,
            &wanted,
            show_progress.then_some(label.as_str()),
        );
        let (temp, results) = match fetched {
            Ok((temp, results)) => (Some(temp), Ok(results)),
            Err(error) => (
                None,
                Err(PictureFailure::new(error.kind(), error.message(), true)),
            ),
        };
        for (index, (note, attachment, id)) in wanted.into_iter().enumerate() {
            let checked = match (&temp, &results) {
                (Some(temp), Ok(results)) => check_download(
                    temp.path(),
                    index,
                    results,
                    note,
                    attachment,
                ),
                (_, Err(failure)) => Err(failure.clone()),
                (None, Ok(_)) => unreachable!("results come with a temp dir"),
            };
            pictures.states.insert(
                (note.id.clone(), id.to_string()),
                match checked {
                    Ok(path) => PictureState::Ready(path),
                    Err(failure) => PictureState::Failed(failure),
                },
            );
        }
        pictures._temp = temp;
        pictures
    }

    /// Save the pictures of every write `plan` still makes. The caller holds
    /// the vault lock and keeps the returned guard until the note that links
    /// these files is in place.
    pub(super) fn save(
        &mut self,
        bob_dir: &Path,
        plan: &Plan,
    ) -> SavedPictures {
        let mut created = Vec::new();
        for planned in &plan.notes {
            if self.hold(planned).is_some() {
                continue;
            }
            // One picture at a time, each planned against what is really on
            // disk, so one bad file can't sink the others.
            let mut mine = Vec::new();
            self.place(planned, |source| {
                let output = plan_picture(
                    bob_dir,
                    source,
                    &mut ClipReservations::default(),
                )?;
                let saved = output.1.save().map_err(|message| {
                    PictureFailure::new("io", &message, true)
                })?;
                mine.extend(saved);
                Ok(output.0)
            });
            if self.hold(planned).is_some() {
                // A picture failed to save, so nothing will link the rest.
                cleanup_created(&mine);
            } else {
                created.extend(mine);
            }
        }
        sync_directories(&created);
        SavedPictures { created }
    }

    /// Work out where each picture would go, without saving any.
    pub(super) fn preview(&mut self, bob_dir: &Path, plan: &Plan) {
        // Shared reservations keep two new pictures with one name apart, as
        // saving them in turn would.
        let mut reservations = ClipReservations::default();
        for planned in &plan.notes {
            if self.hold(planned).is_none() {
                self.place(planned, |source| {
                    plan_picture(bob_dir, source, &mut reservations)
                        .map(|(output, _)| output)
                });
            }
        }
    }

    /// Run `put` on each picture of `planned` that is ready, stopping at the
    /// first failure that holds the note.
    fn place(
        &mut self,
        planned: &PlannedNote,
        mut put: impl FnMut(&Path) -> Result<AttachmentOutput, PictureFailure>,
    ) {
        if !self.enabled || !is_write(planned) {
            return;
        }
        for (_, id) in copyable(&planned.note) {
            let key = (planned.note.id.clone(), id.to_string());
            let Some(state) = self.states.get_mut(&key) else {
                continue;
            };
            let PictureState::Ready(source) = state else {
                continue;
            };
            match put(source) {
                Ok(output) => *state = PictureState::Placed(output),
                Err(failure) => {
                    let held = failure.retryable;
                    *state = PictureState::Failed(failure);
                    if held {
                        return;
                    }
                }
            }
        }
    }

    fn state(&self, note: &KeepNote, id: &str) -> Option<&PictureState> {
        self.states.get(&(note.id.clone(), id.to_string()))
    }

    /// Why this planned write must wait, if it must.
    ///
    /// A picture with no recorded outcome holds its note too: the plan
    /// changed under the vault lock, after the downloads.
    pub(super) fn hold(&self, planned: &PlannedNote) -> Option<PictureHold> {
        if !self.enabled || !is_write(planned) {
            return None;
        }
        let mut failures = copyable(&planned.note).filter_map(|(_, id)| {
            match self.state(&planned.note, id) {
                None => Some(PictureFailure::new(
                    "not_fetched",
                    "the plan changed during the pull",
                    true,
                )),
                Some(PictureState::Failed(failure)) if failure.retryable => {
                    Some(failure.clone())
                }
                Some(_) => None,
            }
        });
        let first = failures.next()?;
        Some(PictureHold {
            count: 1 + failures.count(),
            kind: first.kind,
            message: first.message,
        })
    }

    /// Whether the pull writes a task for `planned`.
    pub(super) fn writes(&self, planned: &PlannedNote) -> bool {
        is_write(planned) && self.hold(planned).is_none()
    }

    /// Whether any planned write is held back.
    pub(super) fn holds_any(&self, plan: &Plan) -> bool {
        plan.notes
            .iter()
            .any(|planned| self.hold(planned).is_some())
    }

    /// How each of the note's attachments renders, in Keep's order.
    pub(super) fn views(&self, note: &KeepNote) -> Vec<AttachmentView> {
        note.attachments
            .iter()
            .map(|attachment| {
                let state = attachment
                    .id
                    .as_deref()
                    .and_then(|id| self.state(note, id));
                match state {
                    Some(PictureState::Placed(output)) => {
                        AttachmentView::Copied(attachment_reference(output))
                    }
                    Some(PictureState::Failed(failure)) => {
                        AttachmentView::Refused {
                            kind: failure.kind.clone(),
                            message: failure.message.clone(),
                        }
                    }
                    Some(PictureState::Ready(_)) | None => {
                        AttachmentView::Stays
                    }
                }
            })
            .collect()
    }

    /// The receipt's attachment list, or `None` when Keep named no ids.
    pub(super) fn receipt(
        &self,
        note: &KeepNote,
    ) -> Option<Vec<ReceiptAttachment>> {
        let ids = note.attachment_ids()?;
        Some(
            ids.into_iter()
                .map(|id| {
                    let copy = match self.state(note, &id) {
                        Some(PictureState::Placed(output)) => Some(output),
                        _ => None,
                    };
                    ReceiptAttachment {
                        path: copy.map(|output| output.saved.clone()),
                        sha256: copy.map(|output| output.sha256.clone()),
                        id,
                    }
                })
                .collect(),
        )
    }

    /// Pictures copied for one note, and the permanent failures' kinds.
    fn tally(&self, note: &KeepNote) -> (usize, Vec<&str>) {
        let mut copied = 0;
        let mut refused = Vec::new();
        for (_, id) in copyable(note) {
            match self.state(note, id) {
                Some(PictureState::Placed(_)) => copied += 1,
                Some(PictureState::Failed(failure)) => {
                    refused.push(failure.kind.as_str());
                }
                Some(PictureState::Ready(_)) | None => {}
            }
        }
        (copied, refused)
    }

    /// The ` · 1 image` part of a written note's report row.
    pub(super) fn row_suffix(&self, note: &KeepNote) -> String {
        let (copied, refused) = self.tally(note);
        let mut suffix = self.copied_suffix(copied);
        if let Some(kind) = refused.first() {
            suffix.push_str(&format!(
                " · ⚠️ {} {} in Google Keep ({kind})",
                count_images(refused.len()),
                if refused.len() == 1 { "stays" } else { "stay" },
            ));
        }
        suffix
    }

    /// The ` · N images` part of the summary over the written notes.
    pub(super) fn summary_suffix<'a>(
        &self,
        written: impl Iterator<Item = &'a KeepNote>,
    ) -> String {
        self.copied_suffix(written.map(|note| self.tally(note).0).sum())
    }

    fn copied_suffix(&self, copied: usize) -> String {
        if copied == 0 {
            String::new()
        } else {
            format!(" · {}", count_images(copied))
        }
    }

    /// The per-note `images` list: one object per picture a pull copies or
    /// tried to. Empty for a note with none and for every skipped note.
    pub(super) fn json(&self, planned: &PlannedNote, dry_run: bool) -> Value {
        if !self.enabled || !is_write(planned) {
            return json!([]);
        }
        let held = self.hold(planned).is_some();
        let rows = copyable(&planned.note).map(|(attachment, id)| {
            let mut row = json!({ "kind": attachment.kind.as_str() });
            match self.state(&planned.note, id) {
                Some(PictureState::Failed(failure)) => {
                    row["outcome"] = json!(if failure.retryable {
                        "failed_retryable"
                    } else {
                        "failed_permanent"
                    });
                    row["error"] = json!({
                        "kind": failure.kind,
                        "message": failure.message,
                        "retryable": failure.retryable,
                    });
                }
                Some(PictureState::Placed(output)) if !held => {
                    row["outcome"] = json!(match (dry_run, output.reused) {
                        (true, _) => "would_copy",
                        (false, true) => "reused",
                        (false, false) => "copied",
                    });
                    row["path"] = json!(output.saved);
                    row["size_bytes"] = json!(output.size_bytes);
                    row["sha256"] = json!(output.sha256);
                }
                // Fine on its own, but another picture holds the note.
                _ => row["outcome"] = json!("held"),
            }
            row
        });
        Value::Array(rows.collect())
    }

    /// `summary.images`: pictures over the whole run.
    pub(super) fn summary_json<'a>(
        &self,
        plan: &Plan,
        written: impl Iterator<Item = &'a KeepNote>,
    ) -> Value {
        let mut failed = [0usize; 2];
        for planned in plan.notes.iter().filter(|planned| is_write(planned)) {
            for (_, id) in copyable(&planned.note) {
                if let Some(PictureState::Failed(failure)) =
                    self.state(&planned.note, id)
                {
                    failed[usize::from(failure.retryable)] += 1;
                }
            }
        }
        json!({
            "copied": written.map(|note| self.tally(note).0).sum::<usize>(),
            "failed_permanent": failed[0],
            "failed_retryable": failed[1],
        })
    }
}

/// Pictures this run created. Dropping the guard removes them again, so a
/// pull that stops early leaves nothing behind; [`Self::keep`] is called
/// once the note that links them is in place.
#[must_use]
#[derive(Debug)]
pub(super) struct SavedPictures {
    created: Vec<PathBuf>,
}

impl SavedPictures {
    /// The note is in place: the pictures stay.
    pub(super) fn keep(&mut self) {
        self.created.clear();
    }
}

impl Drop for SavedPictures {
    fn drop(&mut self) {
        for failure in cleanup_created(&self.created) {
            ui::warn(&format!("clean up an unused image: {failure}"));
        }
    }
}

/// How many pictures a pull of this planned note would copy.
pub(super) fn copy_count(planned: &PlannedNote) -> usize {
    if is_write(planned) {
        copyable(&planned.note).count()
    } else {
        0
    }
}

/// `1 image` / `2 images`.
pub(super) fn count_images(count: usize) -> String {
    format!("{count} image{}", if count == 1 { "" } else { "s" })
}

/// Record where verified pictures came from. The caller holds the vault
/// lock. A note without a URL has no origin to record, and a failed append
/// only warns: the picture is already safe.
pub(super) fn record_origins<'a>(
    bob_dir: &Path,
    entries: impl Iterator<Item = &'a ImportEntry>,
) {
    let rows: Vec<(String, String, String)> = entries
        .filter_map(|entry| Some((entry.url.as_deref()?, entry)))
        .flat_map(|(url, entry)| {
            entry.copies().map(move |(path, sha256)| {
                (path.to_string(), url.to_string(), sha256.to_string())
            })
        })
        .collect();
    for failure in journal::append_origin_events(bob_dir, &rows, ORIGIN_VIA) {
        ui::warn(&format!(
            "record the origin of {}: {}",
            failure.saved, failure.error
        ));
    }
}

/// Whether a pull renders this note as a task. URL clips never have
/// attachments, so their fallback tasks need no pictures.
fn is_write(planned: &PlannedNote) -> bool {
    matches!(
        planned.action,
        PlanAction::Write | PlanAction::WriteRevision
    )
}

/// The attachments bob copies: pictures it can name to the adapter.
fn copyable(note: &KeepNote) -> impl Iterator<Item = (&Attachment, &str)> {
    note.attachments.iter().filter_map(|attachment| {
        matches!(
            attachment.kind,
            AttachmentKind::Image | AttachmentKind::Drawing
        )
        .then_some(attachment)
        .zip(attachment.id.as_deref())
    })
}

/// One adapter call for the whole batch, into a fresh private directory.
fn fetch(
    client: &AdapterClient,
    credentials: &Credentials,
    wanted: &[(&KeepNote, &Attachment, &str)],
    spinner_label: Option<&str>,
) -> Result<(TempDir, Vec<MediaResult>), GkeepError> {
    let temp = tempfile::Builder::new()
        .prefix("bob-gkeep-")
        .tempdir()
        .map_err(|error| {
            GkeepError::runtime(
                "io",
                format!("create a directory for images: {error}"),
            )
        })?;
    let mut rows: Vec<MediaRow> = Vec::new();
    for (note, _, id) in wanted {
        match rows.last_mut() {
            Some(row) if row.note_id == note.id => {
                row.attachment_ids.push((*id).to_string());
            }
            _ => rows.push(MediaRow {
                note_id: note.id.clone(),
                attachment_ids: vec![(*id).to_string()],
            }),
        }
    }
    let results = client.media(
        credentials,
        rows,
        temp.path(),
        VAULT_SYNC_LARGE_FILE_LIMIT_BYTES,
        spinner_label,
    )?;
    Ok((temp, results))
}

/// Trust nothing the adapter says about a download: check its name, size,
/// and hash, then give it the name it will have in the vault.
fn check_download(
    temp: &Path,
    index: usize,
    results: &[MediaResult],
    note: &KeepNote,
    attachment: &Attachment,
) -> Result<PathBuf, PictureFailure> {
    let result = results
        .iter()
        .find(|result| {
            result.note_id == note.id
                && Some(result.attachment_id.as_str())
                    == attachment.id.as_deref()
        })
        .ok_or_else(|| {
            PictureFailure::new("adapter", "the adapter omitted it", true)
        })?;
    if let Some(error) = &result.error {
        return Err(PictureFailure::new(
            &error.kind,
            &error.message,
            error.retryable,
        ));
    }
    let path = result
        .file
        .as_deref()
        .filter(|name| Path::new(name).file_name() == Some(OsStr::new(name)))
        .map(|name| temp.join(name))
        .filter(|path| {
            fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
        })
        .ok_or_else(PictureFailure::incomplete)?;
    let (size, sha256) =
        hash_file(&path).map_err(|_| PictureFailure::incomplete())?;
    if size == 0 || size != result.bytes || sha256 != result.sha256 {
        return Err(PictureFailure::incomplete());
    }
    if size >= VAULT_SYNC_LARGE_FILE_LIMIT_BYTES {
        return Err(PictureFailure::too_large());
    }
    let (extension, served) = identify(&path).ok_or_else(|| {
        PictureFailure::new(
            "not_an_image",
            "it is not a picture bob can read",
            false,
        )
    })?;
    if let Some(original) = larger_original(served, attachment) {
        ui::warn(&format!(
            "Google Keep served a {}×{} copy of a {}×{} image in “{}”",
            served.0,
            served.1,
            original.0,
            original.1,
            display_title(note),
        ));
    }
    // Its own directory, so two pictures added in one second keep one name
    // until the vault planner tells them apart.
    let home = temp.join(format!("picture-{index}"));
    let named = home.join(vault_name(note, attachment, extension));
    fs::create_dir(&home)
        .and_then(|()| fs::rename(&path, &named))
        .map_err(|error| {
            PictureFailure::new("io", &format!("name the image: {error}"), true)
        })?;
    Ok(named)
}

/// The picture's extension and pixel size, read from its bytes.
fn identify(path: &Path) -> Option<(&'static str, (u32, u32))> {
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let extension = match reader.format()? {
        ImageFormat::Gif => "gif",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Png => "png",
        ImageFormat::WebP => "webp",
        _ => return None,
    };
    Some((extension, reader.into_dimensions().ok()?))
}

/// The original's size when Keep served something smaller. Sides compare
/// short to short and long to long, because a rotated copy is not smaller.
fn larger_original(
    served: (u32, u32),
    attachment: &Attachment,
) -> Option<(u32, u32)> {
    let original = attachment.width.zip(attachment.height)?;
    let sides = |(a, b): (u32, u32)| (a.min(b), a.max(b));
    let (served, whole) = (sides(served), sides(original));
    (served.0 < whole.0 || served.1 < whole.1).then_some(original)
}

/// `YYYYMMDD_HHMMSS_keep.<ext>` from when the picture was added to Keep,
/// in Bob's day zone. The same picture always gets the same name, which is
/// what lets a later pull reuse it.
fn vault_name(
    note: &KeepNote,
    attachment: &Attachment,
    extension: &str,
) -> String {
    name_at(
        added_at(note, attachment),
        bob_env::configured_timezone(),
        extension,
    )
}

/// When the picture was added to Keep, else when the note was created.
fn added_at(note: &KeepNote, attachment: &Attachment) -> DateTime<Utc> {
    let parse = |value: &str| value.parse::<DateTime<Utc>>().ok();
    attachment
        .created
        .as_deref()
        .and_then(parse)
        .or_else(|| parse(&note.created))
        .unwrap_or_else(Utc::now)
}

fn name_at(
    added: DateTime<Utc>,
    zone: Option<chrono_tz::Tz>,
    extension: &str,
) -> String {
    let format = "%Y%m%d_%H%M%S";
    let stamp = match zone {
        Some(tz) => added.with_timezone(&tz).format(format).to_string(),
        None => added.with_timezone(&Local).format(format).to_string(),
    };
    format!("{stamp}_keep.{extension}")
}

/// Plan one picture through the `%c` planner.
fn plan_picture(
    bob_dir: &Path,
    source: &Path,
    reservations: &mut ClipReservations,
) -> Result<
    (AttachmentOutput, crate::native::capture_clip::ClipPlan),
    PictureFailure,
> {
    let plan = plan_attachment_file(bob_dir, source, reservations).map_err(
        |error| match &error {
            ClipPlanError::TooLarge { .. } => PictureFailure::too_large(),
            ClipPlanError::NotSynced { message } => {
                PictureFailure::new("not_synced", message, false)
            }
            ClipPlanError::Other(message) => {
                PictureFailure::new("io", message, true)
            }
        },
    )?;
    for warning in &plan.warnings {
        ui::warn(&warning.message);
    }
    let output = plan.output.attachments.first().cloned().ok_or_else(|| {
        PictureFailure::new("io", "the image was not planned", true)
    })?;
    Ok((output, plan))
}

/// Make new directory entries durable before a note can link to them.
fn sync_directories(created: &[PathBuf]) {
    let parents: std::collections::BTreeSet<&Path> =
        created.iter().filter_map(|path| path.parent()).collect();
    for parent in parents {
        let _ = File::open(parent).and_then(|directory| directory.sync_all());
    }
}

fn first_line(message: &str) -> String {
    message.lines().next().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::native::gkeep::{
        model::{KeepContent, KeepNoteKind},
        plan::NoteState,
    };

    fn keep_note(attachments: Vec<Attachment>) -> KeepNote {
        KeepNote {
            id: "note-1".to_string(),
            server_id: None,
            kind: KeepNoteKind::Note,
            content: KeepContent {
                title: "Receipt".to_string(),
                text: String::new(),
                items: Vec::new(),
            },
            pinned: false,
            archived: false,
            shared: false,
            labels: Vec::new(),
            attachments,
            links: Vec::new(),
            created: "2026-12-14T09:00:00Z".to_string(),
            edited: "2026-12-14T09:00:00Z".to_string(),
            url: None,
        }
    }

    fn picture(kind: AttachmentKind, id: Option<&str>) -> Attachment {
        Attachment {
            kind,
            id: id.map(str::to_string),
            ..Attachment::default()
        }
    }

    fn planned(note: KeepNote, action: PlanAction) -> PlannedNote {
        PlannedNote {
            ref_: "abcdefg".to_string(),
            note,
            state: NoteState::New,
            action,
            skip_reason: None,
            ref_intent: None,
            ref_route: None,
            titled_video_candidate: false,
        }
    }

    fn enabled(
        states: impl IntoIterator<Item = (&'static str, PictureState)>,
    ) -> Pictures {
        Pictures {
            enabled: true,
            _temp: None,
            states: states
                .into_iter()
                .map(|(id, state)| {
                    (("note-1".to_string(), id.to_string()), state)
                })
                .collect(),
        }
    }

    #[test]
    fn names_come_from_when_the_picture_was_added_in_the_day_zone() {
        let mut image = picture(AttachmentKind::Image, Some("att-1"));
        image.created = Some("2026-12-14T16:30:12Z".to_string());
        let note = keep_note(Vec::new());
        let added = added_at(&note, &image);
        assert_eq!(
            name_at(added, Some(chrono_tz::UTC), "jpg"),
            "20261214_163012_keep.jpg"
        );
        assert_eq!(
            name_at(added, Some(chrono_tz::America::New_York), "png"),
            "20261214_113012_keep.png"
        );
        // Without its own time, the picture takes the note's.
        image.created = Some("not a time".to_string());
        assert_eq!(
            name_at(added_at(&note, &image), Some(chrono_tz::UTC), "gif"),
            "20261214_090000_keep.gif"
        );
    }

    #[test]
    fn identify_reads_the_type_from_the_bytes() {
        let dir = tempfile::tempdir().expect("temp");
        let path = dir.path().join("0.part");
        let mut bytes = Cursor::new(Vec::new());
        image::RgbImage::new(4, 3)
            .write_to(&mut bytes, ImageFormat::Jpeg)
            .expect("encode");
        fs::write(&path, bytes.into_inner()).expect("write");
        assert_eq!(identify(&path), Some(("jpg", (4, 3))));
        fs::write(&path, b"%PDF-1.7 not a picture").expect("write");
        assert_eq!(identify(&path), None);
    }

    #[test]
    fn a_smaller_copy_is_noticed_but_a_rotated_one_is_not() {
        let mut image = picture(AttachmentKind::Image, Some("att-1"));
        assert_eq!(larger_original((10, 20), &image), None);
        image.width = Some(4000);
        image.height = Some(3000);
        assert_eq!(larger_original((3000, 4000), &image), None);
        assert_eq!(larger_original((1600, 1200), &image), Some((4000, 3000)));
    }

    #[test]
    fn only_named_pictures_and_drawings_are_copied() {
        let note = keep_note(vec![
            picture(AttachmentKind::Image, Some("att-1")),
            picture(AttachmentKind::Audio, Some("att-2")),
            picture(AttachmentKind::Drawing, Some("att-3")),
            picture(AttachmentKind::Image, None),
        ]);
        let ids: Vec<&str> = copyable(&note).map(|(_, id)| id).collect();
        assert_eq!(ids, ["att-1", "att-3"]);
        assert_eq!(copy_count(&planned(note.clone(), PlanAction::Write)), 2);
        assert_eq!(copy_count(&planned(note, PlanAction::ArchiveOnly)), 0);
        assert_eq!(count_images(1), "1 image");
        assert_eq!(count_images(2), "2 images");
    }

    #[test]
    fn retryable_failures_and_unfetched_pictures_hold_the_note() {
        let note = keep_note(vec![
            picture(AttachmentKind::Image, Some("att-1")),
            picture(AttachmentKind::Image, Some("att-2")),
        ]);
        let write = planned(note.clone(), PlanAction::Write);

        let pictures = enabled([
            (
                "att-1",
                PictureState::Failed(PictureFailure::new(
                    "network",
                    "reset\nby peer",
                    true,
                )),
            ),
            (
                "att-2",
                PictureState::Failed(PictureFailure::new(
                    "timeout", "slow", true,
                )),
            ),
        ]);
        let hold = pictures.hold(&write).expect("held");
        assert_eq!(
            hold.row(),
            "2 image downloads failed (network) · left in Keep for the next pull"
        );
        assert!(
            hold.detail().contains("reset · left in Keep"),
            "{}",
            hold.detail()
        );
        assert!(hold.detail().contains("`bob gkeep pull -I`"));
        assert!(!pictures.writes(&write));
        assert!(
            pictures.json(&write, false)[0]["outcome"] == "failed_retryable"
        );

        // A plan that changed under the lock names a picture never fetched.
        let pictures = enabled([]);
        let hold = pictures.hold(&write).expect("held");
        assert_eq!(
            hold.row(),
            "2 image downloads failed (not_fetched) · left in Keep for the next pull"
        );

        // A permanent failure writes the note, with the picture refused.
        let pictures = enabled([
            ("att-1", PictureState::Failed(PictureFailure::too_large())),
            (
                "att-2",
                PictureState::Failed(PictureFailure::new("gone", "404", false)),
            ),
        ]);
        assert!(pictures.hold(&write).is_none());
        assert!(pictures.writes(&write));
        assert_eq!(
            pictures.row_suffix(&note),
            " · ⚠️ 2 images stay in Google Keep (too_large)"
        );
        assert!(matches!(
            pictures.views(&note)[1],
            AttachmentView::Refused { ref kind, .. } if kind == "gone"
        ));
        let receipt = pictures.receipt(&note).expect("ids known");
        assert!(receipt.iter().all(|attachment| attachment.copy().is_none()));
    }

    #[test]
    fn no_images_holds_nothing_and_renders_today_s_line() {
        let note =
            keep_note(vec![picture(AttachmentKind::Image, Some("att-1"))]);
        let write = planned(note.clone(), PlanAction::Write);
        let pictures = Pictures::off();
        assert!(pictures.hold(&write).is_none());
        assert!(pictures.writes(&write));
        assert_eq!(pictures.views(&note), vec![AttachmentView::Stays]);
        assert_eq!(pictures.row_suffix(&note), "");
        assert_eq!(pictures.json(&write, false), json!([]));
        // The receipt still settles the attachment, so the note is not
        // revised by the next pull.
        let receipt = pictures.receipt(&note).expect("ids known");
        assert_eq!(receipt.len(), 1);
        assert!(receipt[0].copy().is_none());
    }

    #[test]
    fn notes_without_pictures_are_never_held() {
        let note =
            keep_note(vec![picture(AttachmentKind::Audio, Some("att-1"))]);
        let write = planned(note, PlanAction::Write);
        assert!(enabled([]).hold(&write).is_none());
    }
}
