//! `bob snapshots keep`: keep a note's exact source set as a version, then
//! print its reading copy from those kept bytes.
//!
//! One request runs in this order, and stops at the first refusal with
//! nothing written:
//!
//! 1. **Resolve** NOTE to its subject and print target, refusing ineligible
//!    kinds ([`eligibility`]). A track page or record keeps its album.
//! 2. **Freeze** the source set: a prose note is read once (the prose rule);
//!    every other subject is captured through the print projection with the
//!    two-read stability rule. `-e` checks NOTE's own bytes.
//! 3. Under the per-subject **lock**, compare the frozen files with the
//!    latest kept version's. Unchanged text keeps nothing and names that
//!    version; changed text is published write-once and read back.
//! 4. Emit `version_kept` (JSON mode), then **commit** the version through
//!    the guarded [`VaultGit`], which never reaches a repository that
//!    encloses the vault.
//! 5. Unless `-m`, print the target's **reading copy** from the kept bytes
//!    ([`reading_copy`]), at most one per (version, target, options).
//!
//! A prose subject keeps writing the legacy prose store, so a host on an
//! older bob still sees the version; its manifest and bytes are exactly the
//! ones `bob prose snapshot` writes. Every other subject writes the notes
//! store. `-s` skips the freeze and prints a version already kept, which is
//! how a failed print is retried from the text it was kept with.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

use clap::{
    builder::NonEmptyStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;

use super::{
    cli::{
        bob_dir_arg, format_arg, help_arg, is_json, note_arg, parse,
        print_json, vault_from,
    },
    eligibility::{self, route_of, Eligible, Refusal},
    history::{
        self, member_changes, member_digests, MeasureRow, MemberChanges,
        SubjectHistory, VersionRow,
    },
    measure,
    reading_copy::{self, ReadingOutcome, ReadingRequest},
    readings,
    recover::version_paths,
};
use crate::native::{
    highlights_ref::{
        create::NotePrintOptions,
        note_snapshot::{
            capture_source_set, source_set::DigestScheme as CapturedScheme,
            ContentRole, SourceSet, SourceSetError,
        },
    },
    kept_versions::{
        self, captured_now, host_name, parse_timestamp, publish_notes,
        publish_prose, sha256_hex, time_key, version_id, DigestScheme,
        FileRole, KeptFile, Layout, LockError, ManifestAttachment, Measure,
        NoteVersion, NoteVersionSpec, ProseManifest, Published, SnapshotMode,
        SourceFile as KeptSource, SubjectKind, TextState,
    },
    prose::{SyncState, VaultGit},
    saved_note,
    style::Styler,
};

mod printed;

pub(crate) use printed::keep_printed;

const COMMAND_NAME: &str = "bob snapshots keep";

/// The line a subject's first keep adds: what a version holds that its
/// PDF may not, and where it goes. Derived from "no kept version yet", so
/// nothing is stored.
pub(crate) const FIRST_KEEP: &str = "Keeps the exact text, including #hide \
     notes and closed tasks the PDF omits; kept text syncs with the vault.";

pub(crate) fn build_cli_keep() -> ClapCommand {
    ClapCommand::new("bob snapshots keep")
        .about("Keep a note's exact text as a version and print its reading copy")
        .long_about(
            "Keep the exact bytes NOTE's print reads as a write-once version, then print a Highlights reading copy from those kept bytes and file its reference and reading task. \
             The version holds the note and the notes it embeds one level deep; an album, track page, or record keeps the whole album (the album note and every record), and the reading copy prints the page NOTE named. \
             A prose note keeps writing the prose store exactly as `bob prose snapshot` does. \
             Previews by default; pass --write to keep. \
             A version counts as kept only once it has been read back, and is then committed to vault Git when vault sync isn't running and the vault is its own repository. \
             Text the latest version already holds keeps nothing and names that version. \
             A reading copy is printed at most once per (version, page, print options): an existing, queued, or another host's copy is named instead, as is an earlier version's copy of a page whose own text has not changed. --again prints another. \
             --markdown-only keeps the text with no PDF, reference note, or task. --snapshot prints a version already kept, which retries a failed print from the text it was kept with. \
             Reference, daily, period, bank, vault-root, and mail notes keep no snapshots and are refused with `not-eligible`.",
        )
        .after_help(
            "Examples:\n  bob snapshots keep sase_blog                       Preview keeping and printing\n  bob snapshots keep sase_blog -w                    Keep and print the reading copy\n  bob snapshots keep sase_blog -m -w                 Keep the text only\n  bob snapshots keep sase_blog_zettel/tracks/section/close -w\n                                                     Keep the album, print Close\n  bob snapshots keep sase_blog -C -w                 Print closed tasks too\n  bob snapshots keep sase_blog -l \"first cut\" -w     Label the version\n  bob snapshots keep sase_blog -s v3 -w              Retry printing v3\n  bob snapshots keep sase_blog -w -f json            snapshot_write_v1 JSON\n\nExit codes:\n  0 kept, printed, already complete, or previewed\n  1 the version is kept but its reading copy failed or is busy\n  2 nothing was written: a refusal, usage error, or archive failure\n\nSee docs/snapshots.md for keeping a version and its JSON.",
        )
        .disable_help_flag(true)
        .arg(
            Arg::new("again")
                .short('a')
                .long("again")
                .action(ArgAction::SetTrue)
                .help("Print another reading copy even when one already exists"),
        )
        .arg(bob_dir_arg())
        .arg(
            Arg::new("closed")
                .short('C')
                .long("closed")
                .action(ArgAction::SetTrue)
                .help("Also print closed tasks and full task logs, as `bob ref create -C`"),
        )
        .arg(
            Arg::new("expect")
                .short('e')
                .long("expect")
                .value_name("SHA256")
                .value_parser(NonEmptyStringValueParser::new())
                .help("Refuse unless NOTE's bytes on disk have this SHA-256; write nothing"),
        )
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("label")
                .short('l')
                .long("label")
                .value_name("TEXT")
                .help("One-line label for the version; it can't be changed later"),
        )
        .arg(
            Arg::new("markdown-only")
                .short('m')
                .long("markdown-only")
                .action(ArgAction::SetTrue)
                .conflicts_with_all([
                    "again",
                    "closed",
                    "parent",
                    "show-hidden",
                    "snapshot",
                ])
                .help("Keep the text only: no PDF, reference note, or task"),
        )
        .arg(
            Arg::new("parent")
                .short('P')
                .long("parent")
                .value_name("NOTE")
                .value_parser(NonEmptyStringValueParser::new())
                .help("Choose the area or project that owns the reading task"),
        )
        .arg(
            Arg::new("show-hidden")
                .short('U')
                .long("show-hidden")
                .action(ArgAction::SetTrue)
                .help("Also print notes tagged #hide, as `bob ref create -U`"),
        )
        .arg(
            Arg::new("snapshot")
                .short('s')
                .long("snapshot")
                .value_name("VERSION")
                .value_parser(NonEmptyStringValueParser::new())
                .help("Print a version already kept (vN, latest, or its id); retries a failed print"),
        )
        .arg(
            Arg::new("write")
                .short('w')
                .long("write")
                .action(ArgAction::SetTrue)
                .help("Keep the version and print; preview without this flag"),
        )
        .arg(
            note_arg()
                .required(true)
                .help("A vault note path, route, or unique stem"),
        )
}

pub(crate) fn run_keep(args: Vec<OsString>) -> i32 {
    parse(build_cli_keep(), args).map_or_else(|code| code, |m| run(&m))
}

/// One `bob snapshots keep` request.
#[derive(Debug, Clone, Copy)]
pub(super) struct Request<'a> {
    pub(super) bob_dir: &'a Path,
    pub(super) note: &'a str,
    pub(super) label: Option<&'a str>,
    pub(super) markdown_only: bool,
    pub(super) again: bool,
    pub(super) options: NotePrintOptions,
    pub(super) parent: Option<&'a str>,
    pub(super) snapshot: Option<&'a str>,
    pub(super) expect: Option<&'a str>,
    pub(super) write: bool,
    pub(super) json: bool,
}

fn run(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let text = |name: &str| matches.get_one::<String>(name).map(String::as_str);
    let request = Request {
        bob_dir: &bob_dir,
        note: text("note").expect("NOTE is required"),
        label: text("label"),
        markdown_only: matches.get_flag("markdown-only"),
        again: matches.get_flag("again"),
        options: NotePrintOptions {
            closed: matches.get_flag("closed"),
            show_hidden: matches.get_flag("show-hidden"),
        },
        parent: text("parent"),
        snapshot: text("snapshot"),
        expect: text("expect"),
        write: matches.get_flag("write"),
        json: is_json(matches),
    };
    let (report, code) = keep(&request);
    if request.json {
        print_json(&report);
    } else if let (Some(error), 2) = (&report.error, code) {
        eprintln!("{COMMAND_NAME}: {}", error.message);
    } else {
        print_human(&report, &Styler::detect());
    }
    code
}

/// The `snapshot_write_v1` report: one shape for previews, writes, and
/// refusals.
#[derive(Debug, Serialize)]
pub(super) struct Report {
    pub(super) schema_version: u8,
    pub(super) command: &'static str,
    /// Whether this run published a version.
    pub(super) written: bool,
    /// The page NOTE named, vault-relative.
    pub(super) note: Option<String>,
    /// The note that owns the history.
    pub(super) subject: Option<String>,
    /// The print target's route: the page NOTE named.
    pub(super) target: Option<String>,
    pub(super) kind: Option<SubjectKind>,
    pub(super) version: Option<VersionReport>,
    pub(super) reading: Option<ReadingReport>,
    /// The first keep of a subject says what a version holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disclosure: Option<&'static str>,
    pub(super) sync: SyncState,
    pub(super) warnings: Vec<String>,
    pub(super) error: Option<ErrorReport>,
    /// Whether -w asked to write, for the human report.
    #[serde(skip)]
    write: bool,
    /// The history the report names versions from, for the human report.
    #[serde(skip)]
    ordinals: BTreeMap<String, usize>,
}

impl Report {
    fn new(eligible: Option<&Eligible>, write: bool) -> Self {
        Self {
            schema_version: 1,
            command: "snapshots.keep",
            written: false,
            note: eligible.map(|eligible| eligible.target.clone()),
            subject: eligible.map(|eligible| eligible.subject.clone()),
            target: eligible
                .map(|eligible| eligible.target_route().to_string()),
            kind: eligible.map(|eligible| eligible.kind),
            version: None,
            reading: None,
            disclosure: None,
            sync: SyncState::None,
            warnings: Vec::new(),
            error: None,
            write,
            ordinals: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct VersionReport {
    /// `None` in a preview, until the text is kept.
    pub(super) id: Option<String>,
    pub(super) ordinal: usize,
    /// This run published the version.
    pub(super) created: bool,
    /// The latest version already holds this text, so nothing new is kept.
    pub(super) unchanged: bool,
    pub(super) captured: Option<String>,
    /// The version digest every reading copy of it records.
    pub(super) sha256: String,
    pub(super) digest_scheme: DigestScheme,
    pub(super) store: Layout,
    pub(super) mode: Option<SnapshotMode>,
    pub(super) measure: Option<MeasureRow>,
    /// Album family: record changes since the version before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) members: Option<MemberChanges>,
    pub(super) label: Option<String>,
    /// The kept version before this one.
    pub(super) previous: Option<PreviousVersion>,
}

#[derive(Debug, Serialize)]
pub(super) struct PreviousVersion {
    pub(super) id: String,
    pub(super) ordinal: usize,
    pub(super) captured: String,
}

/// What happened to the reading copy. `state` is `would_file`, `filed`,
/// `queued`, `exists`, `elsewhere`, `busy`, `failed`, or `skipped`.
#[derive(Debug, Serialize)]
pub(super) struct ReadingReport {
    pub(super) state: &'static str,
    /// The print target's route.
    pub(super) target: String,
    /// The print options, sorted; empty is the defaults.
    pub(super) options: Vec<String>,
    #[serde(rename = "ref")]
    pub(super) reference: Option<String>,
    pub(super) task: Option<serde_json::Value>,
    /// An earlier version's copy that still answers: that version's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) printed_from: Option<String>,
    pub(super) error: Option<ErrorReport>,
}

impl ReadingReport {
    fn skipped(target: &str) -> Self {
        Self {
            state: "skipped",
            target: target.to_string(),
            options: Vec::new(),
            reference: None,
            task: None,
            printed_from: None,
            error: None,
        }
    }

    fn from_outcome(outcome: ReadingOutcome) -> Self {
        Self {
            state: outcome.state,
            target: outcome.target,
            options: outcome.options,
            reference: outcome.reference,
            task: outcome.task,
            printed_from: outcome.printed_from,
            error: outcome.error.map(|error| ErrorReport {
                code: error.code,
                message: error.message,
                kind: None,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ErrorReport {
    pub(super) code: String,
    pub(super) message: String,
    /// The refused kind, for `not-eligible`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kind: Option<&'static str>,
}

/// A refusal: nothing was written.
struct Failure {
    eligible: Option<Eligible>,
    error: ErrorReport,
}

fn refuse(
    eligible: Option<&Eligible>,
    code: &str,
    message: impl Into<String>,
) -> Failure {
    Failure {
        eligible: eligible.cloned(),
        error: ErrorReport {
            code: code.to_string(),
            message: message.into(),
            kind: None,
        },
    }
}

/// How a source set is captured; tests replace it to move text mid-read.
pub(super) type Capture<'c> =
    &'c mut dyn FnMut(&Path, &Path) -> Result<SourceSet, SourceSetError>;

/// Keep NOTE, returning the report and the exit code.
pub(super) fn keep(request: &Request<'_>) -> (Report, i32) {
    keep_with(request, &mut capture_source_set)
}

pub(super) fn keep_with(
    request: &Request<'_>,
    capture: Capture<'_>,
) -> (Report, i32) {
    match keep_or_refuse(request, capture) {
        Ok(done) => done,
        Err(failure) => {
            let mut report =
                Report::new(failure.eligible.as_ref(), request.write);
            report.error = Some(failure.error);
            (report, 2)
        }
    }
}

/// A source set as it was read, once, ready to keep.
struct Frozen {
    layout: Layout,
    /// Every kept file; the subject first.
    files: Vec<KeptSource>,
    digest: String,
    scheme: DigestScheme,
    attachments: Vec<ManifestAttachment>,
    measure: Measure,
    created: Option<String>,
}

impl Frozen {
    fn subject_bytes(&self) -> &[u8] {
        &self
            .files
            .iter()
            .find(|file| file.role == FileRole::Subject)
            .expect("a frozen source set has its subject")
            .bytes
    }
}

fn keep_or_refuse(
    request: &Request<'_>,
    capture: Capture<'_>,
) -> Result<(Report, i32), Failure> {
    let label = one_line_label(request.label)?;
    // Vault resolution skips conflict copies, so name one before it would
    // read as a missing note.
    if Path::new(request.note)
        .components()
        .any(|part| part == Component::Normal("_conflicts".as_ref()))
    {
        return Err(refuse(
            None,
            "conflict-copy",
            format!(
                "{} is a sync conflict copy; snapshot the note it was copied \
                 from",
                request.note
            ),
        ));
    }
    let eligible = eligibility::resolve(request.bob_dir, request.note)
        .map_err(|r| Failure {
            eligible: None,
            error: error_from_refusal(&r),
        })?;
    if let Some(selector) = request.snapshot {
        return retry(request, &eligible, label, selector);
    }

    let frozen = freeze(request, &eligible, capture)?;
    if let Some(expected) = request.expect {
        let on_disk = frozen
            .files
            .iter()
            .find(|file| file.path == eligible.target)
            .map(|file| sha256_hex(&file.bytes))
            .map_or_else(|| live_sha256(request.bob_dir, &eligible), Ok)?;
        check_expected(&eligible, expected, &on_disk)?;
    }

    let lock = if request.write {
        Some(
            kept_versions::lock_subject(
                request.bob_dir,
                frozen.layout,
                &eligible.subject,
            )
            .map_err(|error| {
                let code = match error {
                    LockError::Busy(_) => "store-busy",
                    LockError::Failed(_) => "not-kept",
                };
                refuse(Some(&eligible), code, error.to_string())
            })?,
        )
    } else {
        None
    };
    let history =
        history::for_subject(request.bob_dir, &eligible).map_err(|error| {
            refuse(Some(&eligible), "history-unreadable", error)
        })?;
    let mut report = Report::new(Some(&eligible), request.write);
    report.ordinals = ordinals(&history);
    if !history.versions.iter().any(VersionRow::is_version) {
        report.disclosure = Some(FIRST_KEEP);
    }
    let git = VaultGit::inspect_store(
        request.bob_dir,
        frozen.layout,
        &mut report.warnings,
    );

    if let Some(latest) = history
        .latest_kept()
        .filter(|latest| same_content(&latest.files, &frozen.files))
    {
        drop(lock);
        if label.is_some() {
            report.warnings.push(format!(
                "label not applied: v{} already holds this text, and a \
                 version's label can't be changed",
                latest.ordinal
            ));
        }
        report.version = Some(VersionReport {
            unchanged: true,
            ..version_report(&history, latest)
        });
        report.disclosure = None;
        return Ok(finish(request, &eligible, report, &history, latest));
    }

    let captured = captured_after(
        request.bob_dir,
        frozen.layout,
        &history,
        &frozen.digest,
    );
    let mode = if request.markdown_only {
        SnapshotMode::MarkdownOnly
    } else {
        SnapshotMode::Reading
    };
    let planned = plan(&eligible, &frozen, captured, label, mode)
        .map_err(|message| refuse(Some(&eligible), "not-kept", message))?;
    let mut row = planned.row(&history, &frozen);
    if !request.write {
        report.version = Some(VersionReport {
            id: None,
            captured: None,
            ..version_report(&history, &row)
        });
        report.ordinals.insert(row.id.clone(), row.ordinal);
        return Ok(finish(request, &eligible, report, &history, &row));
    }

    let published = planned
        .publish(request.bob_dir)
        .map_err(|message| refuse(Some(&eligible), "not-kept", message))?;
    drop(lock);
    row.host = Some(host_name());
    report.written = published.created;
    report.ordinals.insert(row.id.clone(), row.ordinal);
    report.version = Some(VersionReport {
        created: published.created,
        ..version_report(&history, &row)
    });
    if request.json {
        // The text is verified: say so before Git or the print, so a
        // caller can too.
        let event = serde_json::json!({
            "event": "version_kept",
            "id": row.id,
            "ordinal": row.ordinal,
            "subject": eligible.subject,
            "target": eligible.target_route(),
        });
        let _ = writeln!(io::stderr(), "{event}");
    }
    let paths = planned.paths(request.bob_dir, &published.directory);
    report.sync = git.commit_paths(
        &commit_message(&eligible.subject, row.ordinal),
        &paths,
        &mut report.warnings,
    );
    Ok(finish(request, &eligible, report, &history, &row))
}

/// `-s`: print a version already kept. Nothing is frozen or published.
fn retry(
    request: &Request<'_>,
    eligible: &Eligible,
    label: Option<String>,
    selector: &str,
) -> Result<(Report, i32), Failure> {
    if let Some(expected) = request.expect {
        let on_disk = live_sha256(request.bob_dir, eligible)?;
        check_expected(eligible, expected, &on_disk)?;
    }
    let history = history::for_subject(request.bob_dir, eligible)
        .map_err(|error| refuse(Some(eligible), "history-unreadable", error))?;
    let row = if selector == "latest" {
        history.latest_kept()
    } else {
        let mut hits = history
            .versions
            .iter()
            .filter(|row| row.selected_by(selector));
        match (hits.next(), hits.next()) {
            (Some(row), None) => Some(row),
            _ => None,
        }
    };
    let Some(row) = row else {
        return Err(refuse(
            Some(eligible),
            "snapshot-not-found",
            format!(
                "{selector:?} is not a kept version of {}; run `bob snapshots list {}`",
                history.subject,
                route_of(&history.subject)
            ),
        ));
    };
    if !row.is_version() {
        return Err(refuse(
            Some(eligible),
            "not-kept",
            format!(
                "v{} of {} is a reading copy whose text was never kept; \
                 `bob snapshots recover {}` may keep it from vault Git",
                row.ordinal,
                history.subject,
                route_of(&history.subject)
            ),
        ));
    }
    if row.text != TextState::Kept {
        return Err(refuse(
            Some(eligible),
            "snapshot-damaged",
            format!(
                "v{} of {} is damaged and cannot be printed",
                row.ordinal, history.subject
            ),
        ));
    }
    let mut report = Report::new(Some(eligible), request.write);
    report.ordinals = ordinals(&history);
    if label.is_some() {
        report.warnings.push(format!(
            "label not applied: v{} is already kept, and a version's label \
             can't be changed",
            row.ordinal
        ));
    }
    report.version = Some(version_report(&history, row));
    Ok(finish(request, eligible, report, &history, row))
}

/// Print `version`'s reading copy unless `-m`, and set the exit code.
fn finish(
    request: &Request<'_>,
    eligible: &Eligible,
    mut report: Report,
    history: &SubjectHistory,
    version: &VersionRow,
) -> (Report, i32) {
    if request.markdown_only {
        report.reading = Some(ReadingReport::skipped(eligible.target_route()));
        return (report, 0);
    }
    let outcome = reading_copy::print(&ReadingRequest {
        bob_dir: request.bob_dir,
        history,
        version,
        target: &eligible.target,
        options: request.options,
        parent: request.parent,
        again: request.again,
        write: request.write,
    });
    report.warnings.extend(outcome.warnings.iter().cloned());
    let code = i32::from(outcome.failed());
    report.reading = Some(ReadingReport::from_outcome(outcome));
    (report, code)
}

/// Read NOTE's subject: once for prose, through the stability-checked
/// capture for everything else.
fn freeze(
    request: &Request<'_>,
    eligible: &Eligible,
    capture: Capture<'_>,
) -> Result<Frozen, Failure> {
    let refuse_here =
        |code: &str, message: String| refuse(Some(eligible), code, message);
    if eligible.kind == SubjectKind::Prose {
        let bytes = saved_note::read(&request.bob_dir.join(&eligible.subject))
            .map_err(|error| {
                refuse_here(
                    "unreadable",
                    format!("read {}: {error}", eligible.subject),
                )
            })?;
        let text = String::from_utf8_lossy(&bytes);
        return Ok(Frozen {
            layout: Layout::Prose,
            digest: sha256_hex(&bytes),
            scheme: DigestScheme::Sha256,
            attachments: Vec::new(),
            measure: measure::measure(SubjectKind::Prose, &bytes, 0),
            created: readings::note_created(&text),
            files: vec![KeptSource {
                path: eligible.subject.clone(),
                role: FileRole::Subject,
                bytes,
            }],
        });
    }
    let set = capture(request.bob_dir, Path::new(&eligible.subject)).map_err(
        |error| {
            let code = match &error {
                SourceSetError::Unreadable { .. }
                    if eligible.kind == SubjectKind::Album =>
                {
                    "album-invalid"
                }
                other => other.code(),
            };
            refuse_here(code, error.to_string())
        },
    )?;
    if set.note.identity.vault_relative_path != eligible.subject {
        return Err(refuse_here(
            "unreadable",
            format!(
                "{} captured as {}, not its subject {}",
                eligible.target,
                set.note.identity.vault_relative_path,
                eligible.subject
            ),
        ));
    }
    Ok(frozen_from_set(eligible, &set))
}

/// A captured source set as the notes store keeps it.
fn frozen_from_set(eligible: &Eligible, set: &SourceSet) -> Frozen {
    let files = set
        .files
        .iter()
        .map(|file| KeptSource {
            path: file.path.clone(),
            role: match file.role {
                ContentRole::Subject => FileRole::Subject,
                ContentRole::Member => FileRole::Member,
                ContentRole::Story => FileRole::Story,
                ContentRole::Embed => FileRole::Embed,
            },
            bytes: file.bytes.to_vec(),
        })
        .collect::<Vec<_>>();
    let members = files
        .iter()
        .filter(|file| file.role == FileRole::Member)
        .count();
    let subject = &set.subject().bytes;
    Frozen {
        layout: Layout::Notes,
        digest: set.digest.clone(),
        scheme: match set.scheme {
            CapturedScheme::Sha256 => DigestScheme::Sha256,
            CapturedScheme::AlbumEdition => DigestScheme::AlbumEditionV1,
        },
        attachments: set
            .attachments
            .iter()
            .map(|attachment| ManifestAttachment {
                path: attachment.path.clone(),
                sha256: attachment.sha256.clone(),
            })
            .collect(),
        measure: measure::measure(eligible.kind, subject, members),
        created: readings::note_created(&String::from_utf8_lossy(subject)),
        files,
    }
}

/// The SHA-256 of NOTE's own file on disk now.
fn live_sha256(bob_dir: &Path, eligible: &Eligible) -> Result<String, Failure> {
    saved_note::read(&bob_dir.join(&eligible.target))
        .map(|bytes| sha256_hex(&bytes))
        .map_err(|error| {
            refuse(
                Some(eligible),
                "unreadable",
                format!("read {}: {error}", eligible.target),
            )
        })
}

fn check_expected(
    eligible: &Eligible,
    expected: &str,
    on_disk: &str,
) -> Result<(), Failure> {
    if expected.trim().eq_ignore_ascii_case(on_disk) {
        return Ok(());
    }
    Err(refuse(
        Some(eligible),
        "stale-text",
        format!(
            "{} on disk isn't the expected text (it is {}, expected {}); \
             save the note and try again",
            eligible.target,
            short(on_disk),
            short(expected.trim())
        ),
    ))
}

fn short(digest: &str) -> String {
    digest.chars().take(12).collect()
}

fn one_line_label(label: Option<&str>) -> Result<Option<String>, Failure> {
    let Some(label) = label else {
        return Ok(None);
    };
    if label.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return Err(refuse(
            None,
            "label-multiline",
            "a label is one line; remove the line break",
        ));
    }
    let label = label.trim();
    Ok((!label.is_empty()).then(|| label.to_string()))
}

fn error_from_refusal(refusal: &Refusal) -> ErrorReport {
    ErrorReport {
        code: refusal.code().to_string(),
        message: refusal.message(),
        kind: refusal.refused_kind().map(|kind| kind.key()),
    }
}

/// A content set as files compare: each file's digest by path, with the
/// subject keyed by its role, so a renamed note with the same bytes is the
/// same text (as live drift reads it).
fn content_key<'f>(
    files: impl Iterator<Item = (FileRole, &'f str, Option<String>)>,
) -> BTreeMap<String, Option<String>> {
    files
        .map(|(role, path, sha256)| {
            let key = if role == FileRole::Subject {
                "\u{0}subject".to_string()
            } else {
                path.to_string()
            };
            (key, sha256)
        })
        .collect()
}

/// Whether a kept version already holds exactly these files: the whole
/// list, not just the digest.
fn same_content(kept: &[KeptFile], frozen: &[KeptSource]) -> bool {
    content_key(
        kept.iter()
            .map(|file| (file.role, file.path.as_str(), file.sha256.clone())),
    ) == content_key(frozen.iter().map(|file| {
        (file.role, file.path.as_str(), Some(sha256_hex(&file.bytes)))
    }))
}

/// Capture time for a new version: now, but after every kept version, so
/// the history orders it last, and in a minute whose version id is free.
///
/// A single note's digest is its own SHA-256, so a version made by editing
/// only an embed has the digest of the one before it. Kept in the same
/// minute, the two would share an id; the new one moves to the next minute
/// instead, so every version keeps its own folder.
fn captured_after(
    bob_dir: &Path,
    layout: Layout,
    history: &SubjectHistory,
    digest: &str,
) -> String {
    const STAMP: &str = "%Y-%m-%dT%H:%M:%S%z";
    let now = captured_now();
    let Some(mut time) = parse_timestamp(&now) else {
        return now;
    };
    let newest = history
        .versions
        .iter()
        .filter(|row| row.is_version())
        .filter_map(|row| parse_timestamp(&row.captured))
        .max();
    if let Some(newest) = newest.filter(|newest| time <= *newest) {
        time = (newest + chrono::Duration::seconds(1))
            .with_timezone(time.offset());
    }
    let store = layout.subject_store(bob_dir, &history.subject).ok();
    let taken = |captured: &str| {
        let id = version_id(captured, digest);
        history.versions.iter().any(|row| row.id == id)
            || store.as_ref().is_some_and(|store| store.join(&id).exists())
    };
    while taken(&time.format(STAMP).to_string()) {
        time += chrono::Duration::minutes(1);
    }
    time.format(STAMP).to_string()
}

/// A new version, ready to publish in its subject's store.
enum Planned {
    Prose {
        manifest: ProseManifest,
        bytes: Vec<u8>,
    },
    Notes {
        version: NoteVersion,
    },
}

fn plan(
    eligible: &Eligible,
    frozen: &Frozen,
    captured: String,
    label: Option<String>,
    mode: SnapshotMode,
) -> Result<Planned, String> {
    if frozen.layout == Layout::Prose {
        let bytes = frozen.subject_bytes().to_vec();
        return Ok(Planned::Prose {
            manifest: ProseManifest::new(
                Path::new(&eligible.subject),
                frozen.created.clone(),
                captured,
                label,
                frozen.measure.value as usize,
                host_name(),
                mode,
                &bytes,
            ),
            bytes,
        });
    }
    let version = NoteVersion::new(
        NoteVersionSpec {
            subject: eligible.subject.clone(),
            subject_kind: eligible.kind,
            subject_created: frozen.created.clone(),
            captured,
            label,
            mode,
            host: host_name(),
            digest_scheme: frozen.scheme,
            measure: frozen.measure,
            attachments: frozen.attachments.clone(),
            recovered: None,
        },
        frozen.files.clone(),
    )?;
    if version.manifest().digest != frozen.digest {
        return Err(format!(
            "the kept files of {} do not give its print digest",
            eligible.subject
        ));
    }
    Ok(Planned::Notes { version })
}

impl Planned {
    fn id(&self) -> &str {
        match self {
            Self::Prose { manifest, .. } => &manifest.id,
            Self::Notes { version } => &version.manifest().id,
        }
    }

    fn captured(&self) -> &str {
        match self {
            Self::Prose { manifest, .. } => &manifest.captured,
            Self::Notes { version } => &version.manifest().captured,
        }
    }

    fn label(&self) -> Option<String> {
        match self {
            Self::Prose { manifest, .. } => manifest.label.clone(),
            Self::Notes { version } => version.manifest().label.clone(),
        }
    }

    fn mode(&self) -> SnapshotMode {
        match self {
            Self::Prose { manifest, .. } => manifest.mode,
            Self::Notes { version } => version.manifest().mode,
        }
    }

    /// The history row this version will read back as.
    fn row(&self, history: &SubjectHistory, frozen: &Frozen) -> VersionRow {
        let files = frozen
            .files
            .iter()
            .map(|file| KeptFile {
                path: file.path.clone(),
                stored: match self {
                    Self::Prose { .. } => PathBuf::from("original.md"),
                    Self::Notes { .. } => Path::new("files").join(&file.path),
                },
                role: file.role,
                sha256: Some(sha256_hex(&file.bytes)),
                bytes: Some(file.bytes.clone()),
            })
            .collect::<Vec<_>>();
        let previous = history.latest_kept();
        let delta = previous
            .and_then(|row| row.measure)
            .filter(|before| before.unit == frozen.measure.unit)
            .map(|before| frozen.measure.value as i64 - before.value as i64);
        let members = (frozen.scheme == DigestScheme::AlbumEditionV1)
            .then_some(previous)
            .flatten()
            .map(|row| {
                member_changes(
                    &member_digests(&row.files),
                    &member_digests(&files),
                )
            });
        let id = self.id().to_string();
        let key = (time_key(self.captured()), id.clone());
        let ordinal = 1 + history
            .versions
            .iter()
            .filter(|row| (time_key(&row.captured), row.id.clone()) < key)
            .count();
        VersionRow {
            id,
            ordinal,
            captured: self.captured().to_string(),
            label: self.label(),
            mode: Some(self.mode()),
            text: TextState::Kept,
            store: Some(frozen.layout),
            measure: Some(MeasureRow {
                unit: frozen.measure.unit,
                value: frozen.measure.value,
                delta,
            }),
            members,
            readings: Vec::new(),
            pending: None,
            reference: None,
            recovered: None,
            digest: Some(frozen.digest.clone()),
            digest_scheme: Some(frozen.scheme),
            host: Some(host_name()),
            files,
        }
    }

    fn publish(&self, bob_dir: &Path) -> Result<Published, String> {
        match self {
            Self::Prose { manifest, bytes } => {
                publish_prose(bob_dir, manifest, bytes)
            }
            Self::Notes { version } => publish_notes(bob_dir, version),
        }
    }

    /// Every file of the published version, vault-relative, for one
    /// commit.
    fn paths(&self, bob_dir: &Path, directory: &Path) -> Vec<PathBuf> {
        match self {
            Self::Prose { .. } => {
                let relative =
                    directory.strip_prefix(bob_dir).unwrap_or(directory);
                vec![
                    relative.join("original.md"),
                    relative.join("snapshot.json"),
                ]
            }
            Self::Notes { version } => {
                version_paths(bob_dir, directory, version)
            }
        }
    }
}

/// Each row's place in the history, by id.
fn ordinals(history: &SubjectHistory) -> BTreeMap<String, usize> {
    history
        .versions
        .iter()
        .map(|row| (row.id.clone(), row.ordinal))
        .collect()
}

/// Describe one version row of (or about to join) `history`.
fn version_report(history: &SubjectHistory, row: &VersionRow) -> VersionReport {
    let previous = match history.versions.iter().position(|r| r.id == row.id) {
        Some(index) => history.versions[..index]
            .iter()
            .rev()
            .find(|row| row.is_version()),
        None => history.versions.iter().rev().find(|row| row.is_version()),
    };
    VersionReport {
        id: Some(row.id.clone()),
        ordinal: row.ordinal,
        created: false,
        unchanged: false,
        captured: Some(row.captured.clone()),
        sha256: row.digest.clone().unwrap_or_default(),
        digest_scheme: row.digest_scheme.unwrap_or(DigestScheme::Sha256),
        store: row.store.unwrap_or(Layout::Notes),
        mode: row.mode,
        measure: row.measure,
        members: row.members,
        label: row.label.clone(),
        previous: previous.map(|row| PreviousVersion {
            id: row.id.clone(),
            ordinal: row.ordinal,
            captured: row.captured.clone(),
        }),
    }
}

fn commit_message(subject: &str, ordinal: usize) -> String {
    let stem = Path::new(subject)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("note");
    format!("snapshots: keep {stem} v{ordinal}")
}

fn print_human(report: &Report, styler: &Styler) {
    let mut lines = Vec::new();
    let dot = format!(" {} ", styler.separator());
    let key = |name: &str| styler.bold(&format!("{name:<9}"));
    let subject = report.subject.as_deref().unwrap_or_default();
    let shown = |id: &str| {
        report
            .ordinals
            .get(id)
            .map(|ordinal| format!("v{ordinal}"))
            .unwrap_or_else(|| id.to_string())
    };
    if let Some(version) = &report.version {
        let name = format!("v{}", version.ordinal);
        let mut facts = vec![styler.bold(&name), subject.to_string()];
        if let Some(measure) = version.measure {
            facts.push(measure::shown(kept_versions::Measure {
                unit: measure.unit,
                value: measure.value,
            }));
        }
        let head = if version.unchanged {
            facts.push(styler.dim("nothing new to keep"));
            key("unchanged")
        } else {
            facts.extend(changes_since(version));
            if version.id.is_none() {
                key("keep")
            } else if version.created {
                styler.green(&format!("{:<9}", "kept"))
            } else {
                key("version")
            }
        };
        if version.mode == Some(SnapshotMode::MarkdownOnly) && !version.created
        {
            facts.push(styler.dim("md only"));
        }
        lines.push(format!("{head} {}", facts.join(&dot)));
        if let (Some(label), false) = (&version.label, version.unchanged) {
            lines.push(format!("{} {}", key("label"), styler.cyan(label)));
        }
    }
    if let Some(reading) = &report.reading {
        if reading.state != "skipped" {
            let mut prints = vec![reading.target.clone()];
            if !reading.options.is_empty() {
                prints.push(reading.options.join(", "));
            }
            lines.push(format!("{} {}", key("prints"), prints.join(&dot)));
        }
        let mut facts: Vec<String> = Vec::new();
        let state = match reading.state {
            "would_file" => styler.cyan("would file"),
            "filed" => styler.green("filed"),
            "queued" => styler.green("queued"),
            "exists" => styler.green("exists"),
            "elsewhere" => styler.yellow("elsewhere"),
            "busy" => styler.yellow("busy"),
            "failed" => styler.red("failed"),
            other => styler.dim(other),
        };
        facts.push(state);
        facts.extend(reading.reference.clone());
        match reading.state {
            "would_file" => facts.extend(
                reading
                    .task
                    .as_ref()
                    .and_then(|task| task["note"].as_str())
                    .map(|note| format!("task goes to {note}")),
            ),
            "queued" => facts.push(styler.dim("waiting to file")),
            "exists" => {
                if let Some(from) = &reading.printed_from {
                    facts.push(format!("from {}", shown(from)));
                }
                facts.push(styler.dim("-a prints another"));
            }
            "elsewhere" => facts.push(
                styler
                    .dim("another host printed it; it hasn't synced here yet"),
            ),
            "busy" => facts.push(styler.dim("already being made on this host")),
            "failed" => {
                if let Some(version) =
                    report.version.as_ref().filter(|v| v.id.is_some())
                {
                    facts.push(
                        styler.dim(&format!(
                            "retry with -s v{}",
                            version.ordinal
                        )),
                    );
                }
            }
            "skipped" => facts.push(
                styler.dim("Markdown only: no PDF, reference note, or task"),
            ),
            _ => {}
        }
        lines.push(format!("{} {}", key("reading"), facts.join(&dot)));
        if let Some(error) = &reading.error {
            lines.push(format!("{} {}", " ".repeat(9), error.message));
        }
    }
    if report.written || report.sync != SyncState::None {
        let sync = match report.sync {
            SyncState::Committed => styler.green("committed"),
            SyncState::Pending => format!(
                "{}{dot}{}",
                styler.yellow("pending"),
                styler.dim("the next vault sync commits it")
            ),
            SyncState::NotGit => format!(
                "{}{dot}{}",
                styler.dim("local"),
                styler.dim("kept locally, nothing committed")
            ),
            SyncState::None => styler.dim("nothing to commit"),
        };
        lines.push(format!("{} {sync}", key("sync")));
    }
    if let Some(disclosure) = report.disclosure {
        lines.push(styler.dim(disclosure));
    }
    if !report.write {
        let kept = report
            .version
            .as_ref()
            .is_some_and(|version| version.id.is_some());
        let printing = report
            .reading
            .as_ref()
            .is_some_and(|reading| reading.state == "would_file");
        let footer = match (kept, printing) {
            (false, true) => "Preview. Add -w to keep and print.",
            (false, false) => "Preview. Add -w to keep it.",
            (true, true) => "Preview. Add -w to print.",
            (true, false) => "Nothing to write.",
        };
        lines.push(styler.dim(footer));
    }
    let _ = writeln!(io::stdout(), "{}", lines.join("\n"));
    let warning = Styler::detect_stderr().warning_prefix();
    for message in &report.warnings {
        eprintln!("{warning}: {message}");
    }
}

/// `+12 words · 2 new · 5 edited since v6`, or nothing for a first version.
fn changes_since(version: &VersionReport) -> Vec<String> {
    let Some(previous) = &version.previous else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    if let Some(measure) = version.measure {
        match measure.delta {
            Some(0) | None => {}
            Some(delta) => {
                parts.push(measure::shown_delta(measure.unit, delta))
            }
        }
    }
    parts.extend(version.members.and_then(|members| members.shown()));
    if parts.is_empty() {
        return vec![format!("same size as v{}", previous.ordinal)];
    }
    let last = parts.len() - 1;
    parts[last] = format!("{} since v{}", parts[last], previous.ordinal);
    parts
}

#[cfg(test)]
mod tests;
