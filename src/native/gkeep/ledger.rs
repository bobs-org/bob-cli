//! Vault ledger, journal, and target-note task reader.
//!
//! The ledger scans every vault `.md` file (including `done/`) for
//! `%%gkeep:v1:…%%` markers, so re-runs stay idempotent across hosts with
//! no local state. The journal is the backstop for markers deleted during
//! triage: a `written` record counts as a lower-priority ledger entry.

use std::{
    collections::BTreeMap,
    fs, io,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::model::{note_ref, KeepNote};
use crate::native::note_tasks::NoteTaskSettings;
use crate::native::{
    is_always_excluded_note_directory_name, note_tasks, task_fields,
};

static MARKER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"%%gkeep:v1:([A-Za-z0-9._%-]+):([0-9a-f]{12})%%")
        .expect("valid gkeep marker regex")
});

/// Format a vault marker for `id` with content fingerprint `fp`.
///
/// Id bytes outside `[A-Za-z0-9._-]` are percent-encoded (uppercase hex),
/// so the raw id — dots included — never lands in a block id.
pub(super) fn format_marker(id: &str, fp: &str) -> String {
    format!("%%gkeep:v1:{}:{fp}%%", percent_encode_id(id))
}

/// Every `(id, fp)` marker on `line`, in line order.
///
/// Markers whose id fails percent-decoding are skipped; `format_marker`
/// never emits a bare `%`, so those cannot come from this tool.
pub(super) fn parse_markers(line: &str) -> Vec<(String, String)> {
    MARKER_RE
        .captures_iter(line)
        .filter_map(|captures| {
            let encoded = captures.get(1)?.as_str();
            let fp = captures.get(2)?.as_str().to_string();
            percent_decode_id(encoded).map(|id| (id, fp))
        })
        .collect()
}

fn percent_encode_id(id: &str) -> String {
    let mut encoded = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn percent_decode_id(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let digits = encoded.get(index + 1..index + 3)?;
            let byte = u8::from_str_radix(digits, 16).ok()?;
            raw.push(byte);
            index += 3;
        } else {
            raw.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(raw).ok()
}

/// One marker hit: vault-relative `path` and 1-based `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LedgerEntry {
    pub(super) id: String,
    pub(super) fp: String,
    pub(super) path: String,
    pub(super) line: usize,
}

/// The vault-wide marker index, in `(path, line)` order.
#[derive(Debug, Clone, Default)]
pub(super) struct Ledger {
    pub(super) entries: Vec<LedgerEntry>,
}

impl Ledger {
    /// Scan every `.md` file under `bob_dir`, including `done/`, while
    /// skipping the always-excluded note directories.
    ///
    /// Files without the `%%gkeep:` pre-filter are never opened. Files
    /// that fail to read are skipped: a missed marker classifies a note
    /// as new and writes a duplicate, which the pull invariant prefers
    /// over data loss.
    pub(super) fn scan(bob_dir: &Path) -> io::Result<Ledger> {
        let mut entries = Vec::new();
        let _ = visit_notes(bob_dir, &mut |path| {
            scan_file(bob_dir, path, &mut entries);
            Ok(ControlFlow::Continue(()))
        })?;
        entries.sort_by(|left, right| {
            (&left.path, left.line).cmp(&(&right.path, right.line))
        });
        Ok(Ledger { entries })
    }

    /// Whether the exact `(id, fp)` pair is already in the vault.
    pub(super) fn has(&self, id: &str, fp: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.id == id && entry.fp == fp)
    }

    /// Whether any fingerprint of `id` is already in the vault.
    pub(super) fn has_id(&self, id: &str) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }

    /// Groups with more than one entry for the same `(id, fp)` pair.
    pub(super) fn duplicates(&self) -> Vec<DuplicateGroup> {
        let mut by_pair: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
        for entry in &self.entries {
            by_pair
                .entry((entry.id.as_str(), entry.fp.as_str()))
                .or_default()
                .push(format!("{}:{}", entry.path, entry.line));
        }
        by_pair
            .into_iter()
            .filter(|(_, locations)| locations.len() > 1)
            .map(|((id, fp), locations)| DuplicateGroup {
                id: id.to_string(),
                fp: fp.to_string(),
                locations,
            })
            .collect()
    }
}

/// One `(id, fp)` pair recorded at several `path:line` locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DuplicateGroup {
    pub(super) id: String,
    pub(super) fp: String,
    pub(super) locations: Vec<String>,
}

/// Whether any line of any vault note, `done/` included, is `wanted`.
///
/// A note that cannot be read is an error: the caller acts on a line that is
/// not there.
pub(super) fn any_line(
    bob_dir: &Path,
    wanted: impl Fn(&str) -> bool,
) -> io::Result<bool> {
    let flow = visit_notes(bob_dir, &mut |path| {
        let bytes = fs::read(path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("read {}: {error}", path.display()),
            )
        })?;
        Ok(if String::from_utf8_lossy(&bytes).lines().any(&wanted) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    Ok(flow.is_break())
}

/// Call `visit` with every `.md` file under `dir` until it breaks, skipping
/// the always-excluded note directories.
pub(super) fn visit_notes(
    dir: &Path,
    visit: &mut impl FnMut(&Path) -> io::Result<ControlFlow<()>>,
) -> io::Result<ControlFlow<()>> {
    let mut names: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            if is_always_excluded_note_directory_name(&entry.file_name()) {
                continue;
            }
            if visit_notes(&entry.path(), visit)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        } else if file_type.is_file() {
            names.push(entry.path());
        }
    }
    names.sort();
    for path in names {
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        if visit(&path)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}

fn scan_file(bob_dir: &Path, path: &Path, entries: &mut Vec<LedgerEntry>) {
    let Ok(contents) = fs::read_to_string(path) else {
        return;
    };
    if !contents.contains("%%gkeep:") {
        return;
    }
    let relative = path.strip_prefix(bob_dir).map_or_else(
        |_| path.to_string_lossy().replace('\\', "/"),
        |relative| relative.to_string_lossy().replace('\\', "/"),
    );
    for (index, line) in contents.lines().enumerate() {
        for (id, fp) in parse_markers(line) {
            entries.push(LedgerEntry {
                id,
                fp,
                path: relative.clone(),
                line: index + 1,
            });
        }
    }
}

/// A journal event. `written` and `ref_created` feed the planner;
/// `archived` and `archive_refused` are audit history for `pull`. An
/// older bob reading a newer journal sees `ref_created` lines as
/// corrupt and warns (they count toward the skipped-line total), and
/// `marked` lines the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum JournalEvent {
    Written,
    RefCreated,
    Archived,
    ArchiveRefused,
    /// `sync` changed Bob's mark on the note's title.
    Marked,
}

/// One journal line. It never stores note bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct JournalRecord {
    pub(super) ts: String,
    pub(super) event: JournalEvent,
    pub(super) id: String,
    #[serde(rename = "ref")]
    pub(super) ref_: String,
    pub(super) fp: String,
    pub(super) path: String,
    #[serde(default)]
    pub(super) commit: Option<String>,
    #[serde(default)]
    pub(super) status: Option<String>,
    /// The clipped URL for `ref_created` records.
    #[serde(default)]
    pub(super) url: Option<String>,
    /// The canonical parent route selected for `ref_created` records.
    /// Older journal lines carry none and still load.
    #[serde(default)]
    pub(super) parent: Option<String>,
    /// The mark a `marked` record put on; absent when it took one off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mark: Option<String>,
    /// The mark that was on the title before a `marked` record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) over: Option<String>,
}

impl JournalRecord {
    /// A record about `note`, whose task is in the vault note at `path`.
    pub(super) fn of_note(
        ts: &str,
        event: JournalEvent,
        note: &KeepNote,
        path: String,
        commit: Option<String>,
    ) -> Self {
        Self {
            ts: ts.to_string(),
            event,
            id: note.id.clone(),
            ref_: note_ref(&note.id),
            fp: note.content.fingerprint(),
            path,
            commit,
            status: None,
            url: None,
            parent: None,
            mark: None,
            over: None,
        }
    }
}

/// The append-only journal plus the corrupt-line count from the last read.
#[derive(Debug, Clone, Default)]
pub(super) struct Journal {
    pub(super) records: Vec<JournalRecord>,
    pub(super) skipped: usize,
}

impl Journal {
    /// Read the journal at `path`. A missing file gives an empty journal;
    /// corrupt lines (including non-UTF8) are skipped and counted.
    pub(super) fn read(path: &Path) -> io::Result<Journal> {
        let bytes = match fs::read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Journal::default());
            }
            Err(error) => return Err(error),
            Ok(bytes) => bytes,
        };
        let mut journal = Journal::default();
        // Split on newlines at the byte level so invalid UTF-8 lines can
        // be skipped without failing the whole read.
        let mut start = 0;
        for (i, b) in bytes.iter().enumerate().chain([(bytes.len(), &b'\n')]) {
            if *b != b'\n' && i != bytes.len() {
                continue;
            }
            let end = if i == bytes.len() { bytes.len() } else { i };
            let slice = &bytes[start..end];
            start = end + 1;
            let Ok(line) = std::str::from_utf8(slice) else {
                journal.skipped += 1;
                continue;
            };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<JournalRecord>(line) {
                Ok(record) => journal.records.push(record),
                Err(_) => journal.skipped += 1,
            }
        }
        Ok(journal)
    }

    /// Append `records` as one fsynced batch, creating the parent
    /// directory (`0700`) and the file (`0600` at open) as needed. When
    /// the existing file is non-empty and lacks a trailing newline, a
    /// leading newline is written first so a torn previous append cannot
    /// corrupt the next record.
    pub(super) fn append(
        path: &Path,
        records: &[JournalRecord],
    ) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
            }
        }
        let needs_leading_newline = match fs::read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(_) => false,
            Ok(bytes) => !bytes.is_empty() && !bytes.ends_with(b"\n"),
        };
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        #[cfg(unix)]
        {
            // Mode at open covers creation; tighten existing files too,
            // before writing any bytes.
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        let mut file = file;
        if needs_leading_newline {
            io::Write::write_all(&mut file, b"\n")?;
        }
        for record in records {
            let mut line =
                serde_json::to_string(record).map_err(io::Error::other)?;
            line.push('\n');
            io::Write::write_all(&mut file, line.as_bytes())?;
        }
        file.sync_all()
    }

    /// Whether a `written` record covers the exact `(id, fp)` pair.
    pub(super) fn has(&self, id: &str, fp: &str) -> bool {
        self.records.iter().any(|record| {
            record.event == JournalEvent::Written
                && record.id == id
                && record.fp == fp
        })
    }

    /// Whether a `written` record covers any fingerprint of `id`.
    pub(super) fn has_id(&self, id: &str) -> bool {
        self.records.iter().any(|record| {
            record.event == JournalEvent::Written && record.id == id
        })
    }

    /// Whether a `ref_created` record covers the exact `(id, fp)` pair.
    pub(super) fn has_ref(&self, id: &str, fp: &str) -> bool {
        self.records.iter().any(|record| {
            record.event == JournalEvent::RefCreated
                && record.id == id
                && record.fp == fp
        })
    }

    /// The parent recorded on a `ref_created` event for `(id, fp)`, when
    /// the journal carries one. Older lines predate the field and yield
    /// `None`; callers fall back without forcing a fresh selection.
    #[cfg(test)]
    pub(super) fn ref_parent(&self, id: &str, fp: &str) -> Option<String> {
        self.records.iter().find_map(|record| {
            (record.event == JournalEvent::RefCreated
                && record.id == id
                && record.fp == fp)
                .then(|| record.parent.clone())
                .flatten()
        })
    }
}

/// Explicit optional source identity for a vault task.
///
/// A legacy marker remains authoritative for its task. Otherwise a task's
/// generated source link is associated with the exact emitted URL
/// recorded in import history (one shared encoder/parser, including
/// percent-encoded destinations); the adapter id is stored separately.
/// An unambiguous initial block-digest match may identify a URL-less
/// task. Uncertain associations stay `None` rather than attributing
/// another note's identity. Import-history deduplication is independent
/// of this presentation lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SourceIdentity {
    pub(super) id: String,
    pub(super) fp: Option<String>,
}

/// One top-level vault task in the target note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VaultTask {
    /// 1-based line of the task.
    pub(super) line: usize,
    pub(super) status_symbol: char,
    pub(super) description: String,
    /// The `[created::…]` date on the task line, if it parses.
    pub(super) created: Option<NaiveDate>,
    /// Unchecked checkbox descendants.
    pub(super) open_items: usize,
    /// Checked checkbox descendants.
    pub(super) checked_items: usize,
    /// The first gkeep marker inside the task's block, if any (legacy,
    /// authoritative for its task).
    pub(super) marker: Option<(String, String)>,
    /// Receipt-backed identity when there is no legacy marker.
    pub(super) source: Option<SourceIdentity>,
}

/// Whether a vault task counts as open: anything but done (`x`/`X`) or
/// cancelled (`-`).
pub(super) fn is_open_status(symbol: char) -> bool {
    !matches!(symbol, 'x' | 'X' | '-')
}

impl VaultTask {
    /// The Keep id for presentation (`marker` first, else receipt).
    pub(super) fn source_id(&self) -> Option<&str> {
        self.marker
            .as_ref()
            .map(|(id, _)| id.as_str())
            .or_else(|| self.source.as_ref().map(|s| s.id.as_str()))
    }
}

static CHECKBOX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*-\s*\\?\[([^\]])\]").expect("valid checkbox regex")
});

/// Test convenience wrapper: read tasks without import history.
#[cfg(test)]
pub(super) fn read_target_tasks(
    contents: &str,
    settings: &NoteTaskSettings,
) -> Vec<VaultTask> {
    read_target_tasks_with_imports(contents, settings, &[])
}

/// Read the top-level tasks from target-note `contents`.
///
/// Done and cancelled tasks are included: `list --all` shows them.
/// Checkbox counts cover every descendant line; the marker is the first
/// gkeep marker anywhere in the task's block (legacy, authoritative).
/// Marker-free tasks gain a receipt-backed `source` via exact emitted-URL
/// match, else unambiguous URL-less block-digest match; uncertain cases stay
/// `None`.
pub(super) fn read_target_tasks_with_imports(
    contents: &str,
    settings: &NoteTaskSettings,
    imports: &[(PathBuf, super::imports::TransactionFile)],
) -> Vec<VaultTask> {
    use std::collections::{BTreeMap, BTreeSet};
    // Verified URL map: encoded emitted URL -> (id, fp). Adapter ids are
    // stored separately in receipts; never recovered from the URL.
    let mut url_map: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    // Verified URL-less block digests -> ids.
    let mut digest_map: BTreeMap<String, Vec<(String, String)>> =
        BTreeMap::new();
    for (_, file) in imports {
        for entry in &file.entries {
            if entry.state != super::imports::EntryState::Verified {
                continue;
            }
            if let Some(url) = entry.url.as_deref() {
                let encoded = super::render::encode_source_url(url);
                url_map
                    .entry(encoded)
                    .or_default()
                    .push((entry.id.clone(), entry.fp.clone()));
            } else {
                digest_map
                    .entry(entry.block_digest.clone())
                    .or_default()
                    .push((entry.id.clone(), entry.fp.clone()));
            }
        }
    }
    // Deduplicate identical (id, fp) proofs: multiple proofs of one
    // import are one history entry, not ambiguity.
    for ids in url_map.values_mut().chain(digest_map.values_mut()) {
        let mut seen = BTreeSet::new();
        ids.retain(|pair| seen.insert(pair.clone()));
    }

    let scan = note_tasks::scan(contents, settings);
    let lines: Vec<&str> = contents
        .split_terminator('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut tasks: Vec<VaultTask> = scan
        .tasks()
        .iter()
        .filter(|task| task.indentation.is_empty())
        .map(|task| {
            let block = task_block(&lines, task.line_index);
            let marker = block
                .iter()
                .find_map(|line| parse_markers(line).into_iter().next());
            let (open_items, checked_items) =
                checkbox_counts(&block[1.min(block.len())..]);
            VaultTask {
                line: task.line_index + 1,
                status_symbol: task.status_symbol,
                description: task.description.clone(),
                created: task_created(&block[0]),
                open_items,
                checked_items,
                marker,
                source: None,
            }
        })
        .collect();
    // Resolve URL-backed identity first; URL-less digest matching
    // runs in the pass below with real block extents.
    for task in tasks.iter_mut() {
        if task.marker.is_some() {
            continue;
        }
        if let Some(parsed) = super::render::parse_source_url(&task.description)
            && let Some(candidates) = url_map.get(&parsed)
            && candidates.len() == 1
        {
            task.source = Some(SourceIdentity {
                id: candidates[0].0.clone(),
                fp: Some(candidates[0].1.clone()),
            });
        }
        // Ambiguous or unknown URLs stay None: never guess.
    }
    let top_lines: Vec<usize> = scan
        .tasks()
        .iter()
        .filter(|task| task.indentation.is_empty())
        .map(|task| task.line_index)
        .collect();
    for (task, line_index) in tasks.iter_mut().zip(top_lines) {
        if task.marker.is_some() || task.source.is_some() {
            continue;
        }
        if super::render::parse_source_url(&task.description).is_some() {
            continue;
        }
        let block = task_block(&lines, line_index);
        let digest = super::imports::block_digest(&block.join("\n"));
        if let Some(candidates) = digest_map.get(&digest)
            && candidates.len() == 1
        {
            task.source = Some(SourceIdentity {
                id: candidates[0].0.clone(),
                fp: Some(candidates[0].1.clone()),
            });
        }
    }
    tasks
}

/// The task line plus its indented descendants, mirroring the block
/// extent in `note_tasks` (blank lines continue only into indentation).
fn task_block(lines: &[&str], start: usize) -> Vec<String> {
    let mut block = vec![lines[start].to_string()];
    let mut index = start + 1;
    while index < lines.len() {
        if lines[index].trim().is_empty() {
            let continues = lines[index + 1..]
                .iter()
                .find(|line| !line.trim().is_empty())
                .is_some_and(|next| indentation_len(next) > 0);
            if continues {
                block.push(lines[index].to_string());
                index += 1;
                continue;
            }
            break;
        }
        if indentation_len(lines[index]) == 0 {
            break;
        }
        block.push(lines[index].to_string());
        index += 1;
    }
    block
}

fn indentation_len(line: &str) -> usize {
    line.find(|character: char| !character.is_whitespace())
        .unwrap_or(line.len())
}

fn checkbox_counts(descendants: &[String]) -> (usize, usize) {
    let mut open = 0;
    let mut checked = 0;
    for line in descendants {
        let Some(captures) = CHECKBOX_RE.captures(line) else {
            continue;
        };
        match captures.get(1).map(|group| group.as_str()) {
            Some(" ") => open += 1,
            Some("x" | "X") => checked += 1,
            _ => {}
        }
    }
    (open, checked)
}

/// The first `[created::…]` value on the task line as a calendar date.
fn task_created(task_line: &str) -> Option<NaiveDate> {
    let field = task_fields::inline_fields(task_line, "created")
        .into_iter()
        .next()?;
    let value = field.value.trim();
    task_fields::parse_strict_calendar_date(value).or_else(|| {
        task_fields::parse_strict_calendar_date(
            value.get(..10.min(value.len()))?,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::note_tasks::read_settings;

    #[test]
    fn any_line_looks_in_every_vault_note() {
        let dir = tempfile::tempdir().expect("temp");
        for (path, contents) in [
            ("a.md", "one\n"),
            ("done/old/b.md", "two\n"),
            (".bob/c.md", "hidden\n"),
            ("d.txt", "text\n"),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, contents).expect("write");
        }
        let has = |wanted: &str| {
            any_line(dir.path(), |line| line == wanted).expect("walk")
        };
        assert!(has("one"));
        assert!(has("two"));
        assert!(!has("hidden"));
        assert!(!has("text"));
        assert!(!has("on"));
    }

    #[test]
    fn marker_round_trips_ids_with_dots_and_exotic_bytes() {
        for id in [
            "simple-id_1.2",
            "with space",
            "a/b?c=d&e",
            "100%",
            "ünïcodé",
            "x%%y",
        ] {
            let marker = format_marker(id, "0123456789ab");
            let parsed = parse_markers(&marker);
            assert_eq!(
                parsed,
                vec![(id.to_string(), "0123456789ab".to_string())]
            );
        }
    }

    #[test]
    fn marker_parsing_finds_all_hits_and_ignores_broken_ones() {
        let line = "a %%gkeep:v1:n1:0123456789ab%% mid %%gkeep:v1:n2:ffffffffffff%% end";
        assert_eq!(
            parse_markers(line),
            vec![
                ("n1".to_string(), "0123456789ab".to_string()),
                ("n2".to_string(), "ffffffffffff".to_string()),
            ],
        );
        assert!(parse_markers("no markers here").is_empty());
        // Uppercase hex is not a marker.
        assert!(parse_markers("%%gkeep:v1:n1:0123456789AB%%").is_empty());
        // A bare % never decodes.
        assert!(parse_markers("%%gkeep:v1:100%:0123456789ab%%").is_empty());
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, contents).expect("write vault file");
    }

    fn temp_vault() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        write(
            &root.join("gkeep_inbox.md"),
            "- [ ] #task Call dentist [created::2026-09-27]\n\
             \t- Source: [Google Keep](https://keep.google.com/) · 2026-09-27 21:14 %%gkeep:v1:note-1:0123456789ab%%\n",
        );
        write(&root.join("projects/plan.md"), "nothing to see here\n");
        write(
            &root.join("done/triaged.md"),
            "- [x] #task Old task [created::2026-09-20]\n\
             \t- Source: Google Keep · 2026-09-20 08:00 %%gkeep:v1:note-2:ffffffffffff%%\n",
        );
        write(
            &root.join("done/duplicate.md"),
            "- [x] #task Old task copy [created::2026-09-20]\n\
             \t- Source: Google Keep · 2026-09-20 08:00 %%gkeep:v1:note-2:ffffffffffff%%\n",
        );
        write(
            &root.join("_conflicts/clash.md"),
            "%%gkeep:v1:note-9:000000000000%%\n",
        );
        write(
            &root.join(".obsidian/config.md"),
            "%%gkeep:v1:note-9:000000000001%%\n",
        );
        write(
            &root.join(".bob/ref-sources/chat/x--0123456789ab/source.md"),
            "%%gkeep:v1:note-9:000000000002%%\n",
        );
        write(&root.join("plain.md"), "plain text, no marker\n");
        dir
    }

    #[test]
    fn scan_includes_done_and_skips_excluded_dirs() {
        let vault = temp_vault();
        let ledger = Ledger::scan(vault.path()).expect("scan");
        let locations: Vec<(&str, usize)> = ledger
            .entries
            .iter()
            .map(|entry| (entry.path.as_str(), entry.line))
            .collect();
        assert_eq!(
            locations,
            vec![
                ("done/duplicate.md", 2),
                ("done/triaged.md", 2),
                ("gkeep_inbox.md", 2),
            ],
        );
        assert!(ledger.has("note-1", "0123456789ab"));
        assert!(!ledger.has("note-1", "ffffffffffff"));
        assert!(ledger.has_id("note-2"));
        assert!(!ledger.has_id("note-9"));
    }

    #[test]
    fn duplicates_name_every_location() {
        let vault = temp_vault();
        let ledger = Ledger::scan(vault.path()).expect("scan");
        assert_eq!(
            ledger.duplicates(),
            vec![DuplicateGroup {
                id: "note-2".to_string(),
                fp: "ffffffffffff".to_string(),
                locations: vec![
                    "done/duplicate.md:2".to_string(),
                    "done/triaged.md:2".to_string(),
                ],
            }],
        );
    }

    #[test]
    fn journal_read_tolerates_missing_files_and_corrupt_lines() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = dir.path().join("sub/journal.jsonl");
        let journal = Journal::read(&missing).expect("missing reads empty");
        assert!(journal.records.is_empty());
        assert_eq!(journal.skipped, 0);

        write(
            &missing,
            "{\"ts\":\"2026-09-28T00:00:00Z\",\"event\":\"written\",\"id\":\"n1\",\"ref\":\"abc1234\",\"fp\":\"0123456789ab\",\"path\":\"gkeep_inbox.md\",\"commit\":null,\"status\":null}\n\
             not json\n\
             \n\
             {\"ts\":\"x\",\"event\":\"bogus\",\"id\":\"n2\",\"ref\":\"r\",\"fp\":\"f\",\"path\":\"p\"}\n",
        );
        let journal = Journal::read(&missing).expect("read");
        assert_eq!(journal.records.len(), 1);
        assert_eq!(journal.records[0].id, "n1");
        assert_eq!(journal.skipped, 2);
        assert!(journal.has("n1", "0123456789ab"));
        assert!(!journal.has("n1", "ffffffffffff"));
        assert!(journal.has_id("n1"));
    }

    #[test]
    fn journal_append_round_trips_with_tight_permissions() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("gkeep/journal.jsonl");
        let records = vec![
            JournalRecord {
                ts: "2026-09-28T00:00:01Z".to_string(),
                event: JournalEvent::Written,
                id: "n1".to_string(),
                ref_: "abc1234".to_string(),
                fp: "0123456789ab".to_string(),
                path: "gkeep_inbox.md".to_string(),
                commit: Some("4e1f2a9".to_string()),
                status: None,
                url: None,
                parent: None,
                mark: None,
                over: None,
            },
            JournalRecord {
                ts: "2026-09-28T00:00:02Z".to_string(),
                event: JournalEvent::Archived,
                id: "n1".to_string(),
                ref_: "abc1234".to_string(),
                fp: "0123456789ab".to_string(),
                path: "gkeep_inbox.md".to_string(),
                commit: None,
                status: Some("archived".to_string()),
                url: None,
                parent: None,
                mark: None,
                over: None,
            },
        ];
        Journal::append(&path, &records).expect("append");
        // A second batch appends without truncating.
        Journal::append(&path, &records[..1]).expect("append again");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&path).expect("stat file").permissions().mode()
                    & 0o777,
                0o600,
            );
            assert_eq!(
                fs::metadata(path.parent().expect("parent"))
                    .expect("stat dir")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700,
            );
        }

        let mut journal = Journal::read(&path).expect("read back");
        assert_eq!(journal.skipped, 0);
        assert_eq!(journal.records.len(), 3);
        assert_eq!(journal.records[0], records[0]);
        assert_eq!(journal.records[2], records[0]);
        // Only `written` and `ref_created` feed the planner.
        assert!(journal.has("n1", "0123456789ab"));
        assert!(!journal.has_ref("n1", "0123456789ab"));
        journal.records.push(JournalRecord {
            ts: "2026-09-28T00:00:03Z".to_string(),
            event: JournalEvent::RefCreated,
            id: "n1".to_string(),
            ref_: "abc1234".to_string(),
            fp: "0123456789ab".to_string(),
            path: "xlib/blogs/post.pdf".to_string(),
            commit: None,
            status: None,
            url: Some("https://example.com/post".to_string()),
            parent: None,
            mark: None,
            over: None,
        });
        assert!(journal.has_ref("n1", "0123456789ab"));
        assert!(!journal.has_ref("n1", "ffffffffffff"));
        assert!(!journal.has_ref("n2", "0123456789ab"));
        // Older `ref_created` lines predate the parent field: no recovery.
        assert_eq!(journal.ref_parent("n1", "0123456789ab"), None);
        // A parent-bearing event recovers for reports; other pairs yield
        // nothing without forcing a fresh selection.
        journal.records.last_mut().expect("ref record").parent =
            Some("sase".to_string());
        assert_eq!(
            journal.ref_parent("n1", "0123456789ab"),
            Some("sase".to_string())
        );
        assert_eq!(journal.ref_parent("n1", "ffffffffffff"), None);
        assert_eq!(journal.ref_parent("n2", "0123456789ab"), None);
        let archived_only = Journal {
            records: vec![records[1].clone()],
            skipped: 0,
        };
        assert!(!archived_only.has("n1", "0123456789ab"));
        assert!(!archived_only.has_id("n1"));
    }

    #[test]
    fn journal_read_skips_non_utf8_lines() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("journal.jsonl");
        let good = b"{\"ts\":\"2026-09-28T00:00:00Z\",\"event\":\"written\",\"id\":\"n1\",\"ref\":\"abc1234\",\"fp\":\"0123456789ab\",\"path\":\"gkeep_inbox.md\",\"commit\":null,\"status\":null}\n";
        let bad: &[u8] = &[0xff, 0xfe, b'\n'];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(good);
        bytes.extend_from_slice(bad);
        bytes.extend_from_slice(good);
        fs::write(&path, &bytes).expect("write journal");
        let journal = Journal::read(&path).expect("read");
        assert_eq!(journal.records.len(), 2);
        assert_eq!(journal.skipped, 1);
    }

    #[test]
    fn journal_append_writes_leading_newline_after_torn_record() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("journal.jsonl");
        // Torn record with no trailing newline.
        fs::write(&path, "{\"torn\": true}").expect("write torn");
        let records = vec![JournalRecord {
            ts: "2026-09-28T00:00:01Z".to_string(),
            event: JournalEvent::Written,
            id: "n1".to_string(),
            ref_: "abc1234".to_string(),
            fp: "0123456789ab".to_string(),
            path: "gkeep_inbox.md".to_string(),
            commit: None,
            status: None,
            url: None,
            parent: None,
            mark: None,
            over: None,
        }];
        Journal::append(&path, &records).expect("append");
        let journal = Journal::read(&path).expect("read back");
        assert_eq!(journal.records.len(), 1);
        assert_eq!(journal.records[0].id, "n1");
        assert_eq!(journal.skipped, 1);
    }

    #[test]
    fn read_target_tasks_covers_top_level_tasks_only() {
        let settings = read_settings(Path::new("/nonexistent-bob-dir"));
        let contents = "---\ntitle: x\n---\n\n\
             ## Tasks\n\n\
             - [ ] #task Open task [created::2026-09-27]\n\
             \t- [ ] subtask one\n\
             \t- [x] subtask two\n\
             \t- Source: Google Keep · 2026-09-27 21:14 %%gkeep:v1:note-1:0123456789ab%%\n\
             \n\
             - [x] #task Done task [created:: 2026-09-20]\n\
             \t- Source: Google Keep · 2026-09-20 08:00 %%gkeep:v1:note-2:ffffffffffff%%\n\
             \n\
             \t- [ ] indented task is not top level [created::2026-09-21]\n";
        let tasks = read_target_tasks(contents, &settings);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].line, 7);
        assert_eq!(tasks[0].status_symbol, ' ');
        assert_eq!(tasks[0].description, "Open task");
        assert_eq!(
            tasks[0].created,
            task_fields::parse_strict_calendar_date("2026-09-27"),
        );
        assert_eq!(tasks[0].open_items, 1);
        assert_eq!(tasks[0].checked_items, 1);
        assert_eq!(
            tasks[0].marker,
            Some(("note-1".to_string(), "0123456789ab".to_string())),
        );
        assert_eq!(tasks[1].line, 12);
        assert_eq!(tasks[1].status_symbol, 'x');
        assert_eq!(
            tasks[1].marker,
            Some(("note-2".to_string(), "ffffffffffff".to_string())),
        );
    }

    #[test]
    fn read_target_tasks_handles_missing_created_and_markers() {
        let settings = read_settings(Path::new("/nonexistent-bob-dir"));
        let contents = "- [ ] #task Plain task\n";
        let tasks = read_target_tasks(contents, &settings);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].created, None);
        assert_eq!(tasks[0].open_items, 0);
        assert_eq!(tasks[0].checked_items, 0);
        assert_eq!(tasks[0].marker, None);
    }

    #[test]
    fn read_target_tasks_associates_new_hidden_continuation_with_task() {
        let settings = read_settings(Path::new("/nonexistent-bob-dir"));
        let contents = "- [ ] #task Call dentist · revised [💡](https://keep.google.com/u/0/#NOTE/id \"Open in Google Keep\") [created::2026-09-27]\n  - note text\n  %%gkeep:v1:id:0123456789ab%%\n- [ ] #task Neighbor [created::2026-09-28]\n";
        let tasks = read_target_tasks(contents, &settings);
        assert_eq!(tasks.len(), 2);
        assert_eq!(
            tasks[0].created,
            task_fields::parse_strict_calendar_date("2026-09-27")
        );
        assert_eq!(
            tasks[0].marker,
            Some(("id".to_string(), "0123456789ab".to_string()))
        );
        assert!(tasks[0]
            .description
            .contains("[💡](https://keep.google.com"));
        assert_eq!(tasks[1].marker, None);
    }

    #[test]
    fn open_status_parity_fixture_counts_five() {
        let contents = "\
---
parent: \"[[inbox]]\"
---

# Keep inbox

- [ ] Call the bank #task
- [?] Blocked thing #task
- [*] Next thing #task
- [/] In progress thing #task
- [x] Done thing #task
- [x] Done uppercase #task
- [-] Cancelled thing #task
- [ ] Grocery list #task
  - [ ] milk
  - [ ] eggs
  - [ ] Hand-nested subtask #task
- [ ] Untagged top-level line

```text
- [ ] Fenced #task line
```
";
        let settings = read_settings(Path::new("/nonexistent"));
        let tasks = read_target_tasks(contents, &settings);
        let open: Vec<_> = tasks
            .iter()
            .filter(|task| is_open_status(task.status_symbol))
            .collect();
        assert_eq!(
            open.len(),
            5,
            "open tasks: {:?}",
            open.iter()
                .map(|task| task.description.as_str())
                .collect::<Vec<_>>()
        );
    }
}
