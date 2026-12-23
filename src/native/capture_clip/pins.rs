//! Saved clips ("pins"): clipboard values kept outside the vault, so a draft
//! can still use them after the clipboard has moved on.
//!
//! Each pin is one JSON file in `bob_cli_state_dir()/capture/clips/`, named
//! by its kind and the first 16 hex digits of its SHA-256. The digest covers
//! the values and how they are filed, never when they were saved, so the same
//! clip always gets the same file and a damaged one is caught on read.
//! Attachments are recorded by path, size, and SHA-256; their bytes are never
//! copied here.
//!
//! A pin's file time says when it was last saved. Saving any pin removes the
//! ones older than [`RETENTION`]; nothing else deletes them.

use std::{
    fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};

use super::{
    files::{
        attachment_kind, hash_attachment, measure_attachments, AttachmentLimits,
    },
    model::{ClipHistoryEntryOutput, FileReservations},
    plan::{
        classify_clip, history_entry_error, history_output,
        with_new_reservations, ClassifiedClip, ClipShape,
    },
    sha256_hex, AgreedClipboardHistory, AttachmentKind, ClipHistoryOutput,
    ClipPlan, ClipPlanError, ClipReservations, ClipRowStyle, PinnedClipOutput,
};
use crate::native::{attachments::journal::display_for_source, env as bob_env};

#[cfg(test)]
mod tests;

const SCHEMA_VERSION: u64 = 1;
/// A pin saved longer ago than this may be removed.
const RETENTION: TimeDelta = TimeDelta::days(30);
const NAME_DIGITS: usize = 16;
const TEMP_PREFIX: &str = ".pin-";
const LOCK_FILE: &str = ".lock";
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// What a pin holds, as shown by the first half of its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinKind {
    Text,
    Image,
    Video,
    /// Any other file, or several files of different kinds.
    File,
    /// Several clipboard values.
    Clips,
}

impl PinKind {
    const ALL: [Self; 5] = [
        Self::Text,
        Self::Image,
        Self::Video,
        Self::File,
        Self::Clips,
    ];

    fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Video => "video",
            Self::File => "file",
            Self::Clips => "clips",
        }
    }
}

/// A pin's name: its kind, a dash, and 16 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ClipPinName(String);

impl ClipPinName {
    /// Read a whole name. Any other text is `None`, so a parsed name is
    /// always safe to use as a file name.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (kind, digits) = text.split_once('-')?;
        let valid = PinKind::ALL.iter().any(|known| known.as_str() == kind)
            && digits.len() == NAME_DIGITS
            && digits
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| Self(text.to_string()))
    }

    fn new(kind: PinKind, sha256: &str) -> Self {
        Self(format!("{}-{}", kind.as_str(), &sha256[..NAME_DIGITS]))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClipPinName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Why a pin could not be saved, read, or planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipPinError {
    Missing,
    /// The file does not hold the clip its name promises.
    Damaged,
    NewerSchema(u64),
    /// An attachment, or the way the text is filed, is no longer as saved.
    Changed(String),
    /// The site's `!` disagrees with the pin, which was saved with this flag.
    FileMark {
        saved_as_file: bool,
    },
    /// A different clip already has this name.
    NameTaken(ClipPinName),
    Busy(String),
    Io(String),
    /// The pin is sound, but the vault cannot take the clip.
    Plan(ClipPlanError),
}

impl fmt::Display for ClipPinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(
                formatter,
                "no saved clip has this name on this machine; Bob may remove one {} days after it was saved",
                RETENTION.num_days()
            ),
            Self::Damaged => formatter.write_str("the saved clip is damaged"),
            Self::NewerSchema(version) => write!(
                formatter,
                "the saved clip was written by a newer bob (schema_version {version})"
            ),
            Self::Changed(reason) | Self::Busy(reason) | Self::Io(reason) => {
                formatter.write_str(reason)
            }
            Self::FileMark {
                saved_as_file: true,
            } => formatter.write_str(
                "the clip was saved as a file, so its name needs a `!` after it",
            ),
            Self::FileMark {
                saved_as_file: false,
            } => formatter.write_str(
                "the clip was not saved as a file, so its name takes no `!`",
            ),
            Self::NameTaken(name) => {
                write!(formatter, "a different saved clip is already named {name}")
            }
            Self::Plan(error) => error.fmt(formatter),
        }
    }
}

/// An attachment as it was when its pin was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PinnedAttachment {
    path: PathBuf,
    size_bytes: u64,
    sha256: String,
}

impl PinnedAttachment {
    fn changed(&self, what: &str) -> ClipPinError {
        let path = display_for_source(&self.path.display().to_string());
        ClipPinError::Changed(format!("{path} {what} since the clip was saved"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PinnedValue {
    text: String,
    shape: ClipShape,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<PinnedAttachment>,
}

impl PinnedValue {
    /// Classify the text again, refusing unless it is still filed as saved.
    /// Hashes are left to the planner, which reads every source anyway.
    fn classify_as_saved(&self) -> Result<ClassifiedClip<'_>, ClipPinError> {
        for attachment in &self.attachments {
            match fs::metadata(&attachment.path) {
                Ok(metadata) if metadata.len() == attachment.size_bytes => {}
                Ok(_) => return Err(attachment.changed("changed")),
                Err(_) => {
                    return Err(attachment.changed("moved or became unreadable"))
                }
            }
        }
        classify_clip(&self.text, self.shape == ClipShape::File, "%c!")
            .ok()
            .filter(|clip| {
                clip.shape == self.shape
                    && clip.sources.iter().eq(self
                        .attachments
                        .iter()
                        .map(|attachment| &attachment.path))
            })
            .ok_or_else(|| {
                ClipPinError::Changed(
                    "Bob would file this clip differently now than when it was saved"
                        .to_string(),
                )
            })
    }

    fn kind(&self) -> PinKind {
        let mut kinds = self
            .attachments
            .iter()
            .map(|attachment| attachment_kind(&attachment.path));
        let Some(first) = kinds.next() else {
            return PinKind::Text;
        };
        if !kinds.all(|kind| kind == first) {
            return PinKind::File;
        }
        match first {
            AttachmentKind::Image => PinKind::Image,
            AttachmentKind::Video => PinKind::Video,
            AttachmentKind::File => PinKind::File,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PinnedHistory {
    provider: String,
    entries: Vec<PinnedHistoryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PinnedHistoryEntry {
    at: Option<DateTime<Utc>>,
    app: Option<String>,
}

/// The clipboard values one `%c*` took, newest first, and how each is filed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PinContents {
    pub(crate) as_file: bool,
    values: Vec<PinnedValue>,
    /// Where a counted clip's values came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<PinnedHistory>,
}

impl PinContents {
    /// The saved clipboard texts, newest first.
    pub(crate) fn texts(&self) -> impl Iterator<Item = &str> {
        self.values.iter().map(|value| value.text.as_str())
    }

    /// Take the live clipboard value. `as_file` is the site's `!`.
    pub(crate) fn of_current(
        text: &str,
        as_file: bool,
    ) -> Result<Self, ClipPlanError> {
        Self::take(&[text], as_file, None, AttachmentLimits::default())
    }

    /// Take a counted site's agreed values.
    pub(crate) fn of_history(
        history: &AgreedClipboardHistory,
        as_file: bool,
    ) -> Result<Self, ClipPlanError> {
        let values = history
            .values
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let provenance = PinnedHistory {
            provider: history.provider.to_string(),
            entries: history
                .entries
                .iter()
                .take(values.len())
                .map(|entry| PinnedHistoryEntry {
                    at: entry.at.and_then(utc),
                    app: entry.app.clone(),
                })
                .collect(),
        };
        Self::take(
            &values,
            as_file,
            Some(provenance),
            AttachmentLimits::default(),
        )
    }

    /// Classify every value, then check every size, and only then hash, so a
    /// refusal never waits on a large file. One bad value refuses them all.
    fn take(
        values: &[&str],
        as_file: bool,
        history: Option<PinnedHistory>,
        limits: AttachmentLimits,
    ) -> Result<Self, ClipPlanError> {
        let counted = values.len() > 1;
        let file_token = if counted {
            format!("%c{}!*", values.len())
        } else {
            "%c!*".to_string()
        };
        let classified = values
            .iter()
            .enumerate()
            .map(|(index, text)| {
                classify_clip(text, as_file, &file_token).map_err(|error| {
                    if counted {
                        history_entry_error(index, error)
                    } else {
                        error
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let measured = classified
            .iter()
            .map(|clip| {
                measure_attachments(
                    clip.sources.iter().map(PathBuf::as_path),
                    limits,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let values = values
            .iter()
            .zip(&classified)
            .zip(measured)
            .map(|((text, clip), sources)| {
                let attachments = sources
                    .into_iter()
                    .map(|(path, size_bytes)| {
                        Ok(PinnedAttachment {
                            path: path.to_path_buf(),
                            size_bytes,
                            sha256: hash_attachment(path, size_bytes)?,
                        })
                    })
                    .collect::<Result<Vec<_>, ClipPlanError>>()?;
                Ok(PinnedValue {
                    text: text.to_string(),
                    shape: clip.shape,
                    attachments,
                })
            })
            .collect::<Result<Vec<_>, ClipPlanError>>()?;
        Ok(Self {
            as_file,
            values,
            history: history.filter(|_| counted),
        })
    }

    /// The name these values are saved under.
    pub(crate) fn name(&self) -> Result<ClipPinName, ClipPinError> {
        let (_, sha256) = self.identity()?;
        Ok(ClipPinName::new(self.kind(), &sha256))
    }

    /// The saved form of these values and its digest.
    fn identity(&self) -> Result<(serde_json::Value, String), ClipPinError> {
        let clip = serde_json::to_value(self).map_err(|error| {
            ClipPinError::Io(format!("write saved clip: {error}"))
        })?;
        let sha256 = digest(&clip);
        Ok((clip, sha256))
    }

    /// The clip's lines, newest value first, when each one files as a row of
    /// its own. `None` when any value becomes a link to a file.
    pub(crate) fn plain_lines(&self) -> Option<Vec<String>> {
        let mut lines = Vec::new();
        for value in &self.values {
            let clip = value.classify_as_saved().ok()?;
            lines.extend(clip.row_texts()?.iter().map(ToString::to_string));
        }
        Some(lines)
    }

    /// The rows capture plans for [`Self::plain_lines`], escapes included.
    pub(crate) fn plain_rows(
        &self,
        indent: &str,
        style: ClipRowStyle,
    ) -> Option<Vec<String>> {
        self.plain_lines()?;
        let mut rows = Vec::new();
        for value in &self.values {
            // Rows of plain text use neither the vault nor the clock.
            let output = value
                .classify_as_saved()
                .ok()?
                .plan(
                    Path::new(""),
                    NaiveDateTime::MIN,
                    indent,
                    style,
                    &mut FileReservations::default(),
                    AttachmentLimits::default(),
                )
                .ok()?;
            rows.extend(output.lines);
        }
        Some(rows)
    }

    fn kind(&self) -> PinKind {
        match self.values.as_slice() {
            [value] => value.kind(),
            _ => PinKind::Clips,
        }
    }

    fn history_output(&self) -> Option<ClipHistoryOutput> {
        let now = SystemTime::now();
        self.history.as_ref().map(|history| ClipHistoryOutput {
            provider: history.provider.clone(),
            entries: history
                .entries
                .iter()
                .map(|entry| {
                    ClipHistoryEntryOutput::new(
                        entry.at.map(SystemTime::from),
                        entry.app.clone(),
                        now,
                    )
                })
                .collect(),
        })
    }
}

/// One saved clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipPin {
    pub(crate) name: ClipPinName,
    pub(crate) contents: PinContents,
    /// When these values were first saved.
    pub(crate) created_at: DateTime<Utc>,
    /// When a draft last saved them; [`RETENTION`] counts from here.
    pub(crate) pinned_at: DateTime<Utc>,
    sha256: String,
}

impl ClipPin {
    fn output(&self) -> PinnedClipOutput {
        PinnedClipOutput {
            name: self.name.to_string(),
            at: self.pinned_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        }
    }
}

/// A pin file. `clip` stays untyped until its digest has been checked.
#[derive(Serialize, Deserialize)]
struct PinFile {
    schema_version: u64,
    sha256: String,
    created_at: DateTime<Utc>,
    clip: serde_json::Value,
}

/// `serde_json` sorts object keys, so equal clips always hash alike.
fn digest(clip: &serde_json::Value) -> String {
    let identity = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "clip": clip,
    });
    sha256_hex(identity.to_string().as_bytes())
}

fn utc(time: SystemTime) -> Option<DateTime<Utc>> {
    let elapsed = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    DateTime::from_timestamp(
        i64::try_from(elapsed.as_secs()).ok()?,
        elapsed.subsec_nanos(),
    )
}

fn io_error(action: &str) -> impl Fn(io::Error) -> ClipPinError + '_ {
    move |error| ClipPinError::Io(format!("{action} saved clip: {error}"))
}

/// The folder of saved clips.
#[derive(Debug, Clone)]
pub(crate) struct ClipPinStore {
    directory: PathBuf,
}

impl ClipPinStore {
    /// The machine's own store. Nothing is read or created yet.
    pub(crate) fn open() -> Self {
        Self::at(&bob_env::bob_cli_state_dir().join("capture").join("clips"))
    }

    fn at(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
        }
    }

    fn path(&self, name: &ClipPinName) -> PathBuf {
        self.directory.join(format!("{name}.json"))
    }

    /// Read one pin, checking it against its own digest and `name`.
    pub(crate) fn load(
        &self,
        name: &ClipPinName,
    ) -> Result<ClipPin, ClipPinError> {
        let path = self.path(name);
        let bytes = fs::read(&path).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => ClipPinError::Missing,
            _ => io_error("read")(error),
        })?;
        let modified = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .map_err(io_error("read"))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| ClipPinError::Damaged)?;
        // Read the version before anything a newer bob may have reshaped.
        match value["schema_version"].as_u64() {
            Some(SCHEMA_VERSION) => {}
            Some(version) if version > SCHEMA_VERSION => {
                return Err(ClipPinError::NewerSchema(version));
            }
            _ => return Err(ClipPinError::Damaged),
        }
        let file: PinFile =
            serde_json::from_value(value).map_err(|_| ClipPinError::Damaged)?;
        let sha256 = digest(&file.clip);
        let contents: PinContents = serde_json::from_value(file.clip)
            .map_err(|_| ClipPinError::Damaged)?;
        if contents.values.is_empty()
            || sha256 != file.sha256
            || ClipPinName::new(contents.kind(), &sha256) != *name
        {
            return Err(ClipPinError::Damaged);
        }
        Ok(ClipPin {
            name: name.clone(),
            contents,
            created_at: file.created_at,
            pinned_at: utc(modified).unwrap_or(file.created_at),
            sha256,
        })
    }

    /// Save `contents`, or renew the pin that already holds them, then remove
    /// expired pins. `draft` is the text being edited: a pin it names stays,
    /// however old. A failed save changes no pin.
    pub(crate) fn save(
        &self,
        contents: PinContents,
        now: DateTime<Utc>,
        draft: &str,
    ) -> Result<ClipPin, ClipPinError> {
        self.save_with(contents, now, draft, LOCK_TIMEOUT, || Ok(()))
    }

    fn save_with(
        &self,
        contents: PinContents,
        now: DateTime<Utc>,
        draft: &str,
        lock_timeout: Duration,
        before_install: impl FnOnce() -> io::Result<()>,
    ) -> Result<ClipPin, ClipPinError> {
        let (clip, sha256) = contents.identity()?;
        let name = ClipPinName::new(contents.kind(), &sha256);
        let _lock = self.lock(lock_timeout)?;
        let pin = match reusable(self.load(&name), &sha256)? {
            Some(existing) => self.renew(existing, now)?,
            None => {
                let file = PinFile {
                    schema_version: SCHEMA_VERSION,
                    sha256: sha256.clone(),
                    created_at: now,
                    clip,
                };
                self.write(&self.path(&name), &file, before_install)?;
                ClipPin {
                    name,
                    contents,
                    created_at: now,
                    pinned_at: now,
                    sha256,
                }
            }
        };
        self.prune(now, draft);
        Ok(pin)
    }

    fn lock(&self, timeout: Duration) -> Result<fs::File, ClipPinError> {
        let lock = bob_env::create_state_lock_file(&self.directory, LOCK_FILE)
            .map_err(io_error("write"))?;
        let start = Instant::now();
        while let Err(error) = lock.try_lock_exclusive() {
            if start.elapsed() >= timeout {
                return Err(ClipPinError::Busy(format!(
                    "saved clips are busy: {error}"
                )));
            }
            std::thread::sleep(LOCK_POLL);
        }
        Ok(lock)
    }

    /// Install one pin whole or not at all. The file is private from the
    /// start, and a failure removes it.
    fn write(
        &self,
        path: &Path,
        file: &PinFile,
        before_install: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), ClipPinError> {
        let mut bytes = serde_json::to_vec_pretty(file).map_err(|error| {
            ClipPinError::Io(format!("write saved clip: {error}"))
        })?;
        bytes.push(b'\n');
        let install = || {
            let mut temp = tempfile::Builder::new()
                .prefix(TEMP_PREFIX)
                .tempfile_in(&self.directory)?;
            temp.write_all(&bytes)?;
            temp.as_file().set_modified(file.created_at.into())?;
            temp.as_file().sync_all()?;
            before_install()?;
            temp.persist(path).map_err(|error| error.error)?;
            Ok(())
        };
        install().map_err(io_error("write"))?;
        // Make the rename itself durable where the platform allows it.
        if let Ok(directory) = fs::File::open(&self.directory) {
            let _ = directory.sync_all();
        }
        Ok(())
    }

    /// Restart a pin's retention without touching its bytes.
    fn renew(
        &self,
        pin: ClipPin,
        now: DateTime<Utc>,
    ) -> Result<ClipPin, ClipPinError> {
        if now <= pin.pinned_at {
            return Ok(pin);
        }
        fs::OpenOptions::new()
            .write(true)
            .open(self.path(&pin.name))
            .and_then(|file| file.set_modified(now.into()))
            .map_err(io_error("renew"))?;
        Ok(ClipPin {
            pinned_at: now,
            ..pin
        })
    }

    /// Remove expired pins and the leftovers of interrupted saves. The caller
    /// holds the lock, so no other save owns a temporary file. Best effort: a
    /// file that cannot be removed waits for the next save.
    fn prune(&self, now: DateTime<Utc>, draft: &str) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if file_name.starts_with(TEMP_PREFIX) {
                let _ = fs::remove_file(entry.path());
                continue;
            }
            let Some(name) =
                file_name.strip_suffix(".json").and_then(ClipPinName::parse)
            else {
                continue;
            };
            let expired = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(utc)
                .is_some_and(|pinned_at| now - pinned_at > RETENTION);
            // A newer bob may keep its pins longer, so leave those alone.
            if expired
                && !draft.contains(name.as_str())
                && !matches!(
                    self.load(&name),
                    Err(ClipPinError::NewerSchema(_))
                )
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// The pin already at a new pin's name when it holds the same clip, or `None`
/// when the file is free to write. A damaged file is replaced: the name
/// promises exactly the bytes about to be written.
fn reusable(
    existing: Result<ClipPin, ClipPinError>,
    sha256: &str,
) -> Result<Option<ClipPin>, ClipPinError> {
    match existing {
        Ok(pin) if pin.sha256 == sha256 => Ok(Some(pin)),
        Ok(pin) => Err(ClipPinError::NameTaken(pin.name)),
        Err(ClipPinError::Missing | ClipPinError::Damaged) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Plan one site from a saved clip through the planners live values use, so
/// both write the same note. `as_file` is the site's own `!`. Refuses when an
/// attachment or the clip's shape is no longer as saved; reservations made
/// before such a refusal stay, so the caller must give up the whole capture.
pub(crate) fn plan_pin_with_reservations(
    bob_dir: &Path,
    pin: &ClipPin,
    as_file: bool,
    now: NaiveDateTime,
    indent: &str,
    style: ClipRowStyle,
    reservations: &mut ClipReservations,
) -> Result<ClipPlan, ClipPinError> {
    let contents = &pin.contents;
    if contents.as_file != as_file {
        return Err(ClipPinError::FileMark {
            saved_as_file: contents.as_file,
        });
    }
    let classified = contents
        .values
        .iter()
        .map(PinnedValue::classify_as_saved)
        .collect::<Result<Vec<_>, _>>()?;
    let counted = classified.len() > 1;
    let mut plan = with_new_reservations(reservations, |files| {
        let mut entries = classified
            .iter()
            .enumerate()
            .map(|(index, clip)| {
                clip.plan(
                    bob_dir,
                    now,
                    indent,
                    style,
                    files,
                    AttachmentLimits::default(),
                )
                .map_err(|error| {
                    if counted {
                        history_entry_error(index, error)
                    } else {
                        error
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(if counted {
            history_output(entries, contents.history_output())
        } else {
            entries.remove(0)
        })
    })
    .map_err(ClipPinError::Plan)?;
    // The planner hashed every source; those bytes must be the saved ones.
    let saved = contents.values.iter().flat_map(|value| &value.attachments);
    for (saved, planned) in saved.zip(&plan.output.attachments) {
        if saved.sha256 != planned.sha256 {
            return Err(saved.changed("changed"));
        }
    }
    plan.output.pinned = Some(pin.output());
    Ok(plan)
}
