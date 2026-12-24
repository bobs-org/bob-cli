//! `bob snapshots diff`: compare two texts of a note's subject, the way
//! its kind reads best.
//!
//! FROM is a kept version (default: the latest), and TO is another kept
//! version or the live note (default). Each kind has one engine:
//!
//! - **prose** — the `bob prose diff` section engine, byte for byte;
//! - **words** — ordinary notes, notebooks, and records that print on
//!   their own: the same word-level section diff, with headings left as
//!   written and the frontmatter as a `Properties` section;
//! - **text** — projects and areas: a labelled line diff, because their
//!   tasks move between notes and an archived task reads as removed;
//! - **records** — the album family: a record-level summary in edition
//!   order, each edited record expanded into its word diff. A track page
//!   or record NOTE compares only its print target's content set.
//!
//! Every other kept file (an embed, an album's story note) is compared by
//! path. Kept bytes are read only from verified versions; a damaged or
//! `text not kept` row is refused, never rebuilt from live files or a PDF.
//! Nothing here writes.

mod records;
#[cfg(test)]
mod tests;
mod text;

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    io::{self, Read, Write},
    path::Path,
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
    drift::source_files,
    eligibility::{self, route_of, Eligible, Refusal},
    history::{self, SubjectHistory, VersionRow},
    CAPABILITIES,
};
use crate::native::{
    env as bob_env,
    highlights_ref::note_snapshot::{
        album::{load_album_edition, load_live_album_edition, AlbumEdition},
        source_set::SavedNoteLoader,
        ContentRole, SourceStore,
    },
    kept_versions::{sha256_hex, FileRole, SubjectKind, TextState},
    prose::diff::{self as prose_diff, SectionDiff, SectionState},
    saved_note,
    style::Styler,
};

const COMMAND_NAME: &str = "bob snapshots diff";

pub(crate) fn build_cli_diff() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Compare kept versions, or one with the live note")
        .long_about(
            "Compare two texts of NOTE's subject: FROM, a kept version (default: the latest), and TO, another kept version or the live note (default). \
             FROM and TO accept vN, latest, or a stable version id. \
             Each kind reads its own way. Prose notes use the `bob prose diff` section engine with identical output. \
             Ordinary notes, notebooks, and records that print on their own get a word diff grouped by heading, with the frontmatter as a Properties section. \
             Projects and areas get a labelled line diff (archived tasks appear as removed). \
             An album gets a record-level summary in edition order (added, edited, moved, removed, unchanged), and each edited record expands into its word diff. \
             A track page or record NOTE compares only what it prints: the album note and the records in its scope. \
             Embedded notes the version kept are compared too. \
             `--stdin` compares FROM against a buffer instead of the saved note, for single-file subjects only. \
             A damaged or `text not kept` version is refused; its text is never rebuilt from live files or a PDF. This command is read-only.",
        )
        .after_help(
            "Examples:\n  bob snapshots diff sase_blog_contents             Latest version against the live note\n  bob snapshots diff sase_blog_contents v2 v3       Two kept versions\n  bob snapshots diff sase_blog_zettel               Record-level album summary\n  bob snapshots diff sase_blog_zettel/tracks/section/close\n                                                    Only the records Close prints\n  cat draft.md | bob snapshots diff ideas v2 -s     v2 against an unsaved buffer\n  bob snapshots diff projects/ship -f json          snapshot_diff_v1 JSON\n\nExit codes:\n  0 comparison printed\n  2 unknown or refused NOTE, unknown VERSION, damaged or unkept text, --stdin on an album, or usage error\n\nSee docs/snapshots.md for each engine and the JSON contract.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("stdin")
                .short('s')
                .long("stdin")
                .action(ArgAction::SetTrue)
                .conflicts_with("to")
                .help("Compare FROM against stdin instead of the saved note (single-file subjects)"),
        )
        .arg(note_arg().required(true).help(
            "A vault note path, route, or unique stem; a track page or record compares only what it prints",
        ))
        .arg(
            Arg::new("from")
                .value_name("FROM")
                .value_parser(NonEmptyStringValueParser::new())
                .help("vN, latest, or a version id; defaults to latest"),
        )
        .arg(
            Arg::new("to")
                .value_name("TO")
                .value_parser(NonEmptyStringValueParser::new())
                .help("vN, latest, or a version id; defaults to the live note"),
        )
}

pub(crate) fn run_diff(args: Vec<OsString>) -> i32 {
    parse(build_cli_diff(), args).map_or_else(|code| code, |m| diff(&m))
}

fn diff(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let request = Request {
        note: matches.get_one::<String>("note").expect("NOTE is required"),
        from: matches.get_one::<String>("from").map(String::as_str),
        to: matches.get_one::<String>("to").map(String::as_str),
        stdin: matches.get_flag("stdin"),
    };
    let result = compare(&bob_dir, &request, || {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map(|_| text)
    });
    match result {
        Ok(report) => {
            if is_json(matches) {
                print_json(&report);
            } else {
                let mut out = io::stdout().lock();
                write_human(&mut out, &report, &Styler::detect());
            }
            0
        }
        Err(failure) => {
            if is_json(matches) {
                print_json(&ErrorReport {
                    schema_version: 1,
                    command: "snapshots.diff",
                    capabilities: CAPABILITIES,
                    error: failure,
                });
            } else {
                eprintln!("{COMMAND_NAME}: {}", failure.message);
                if let Some(hint) = &failure.hint {
                    eprintln!("hint: {hint}");
                }
            }
            2
        }
    }
}

/// What to compare.
pub(super) struct Request<'a> {
    pub(super) note: &'a str,
    pub(super) from: Option<&'a str>,
    pub(super) to: Option<&'a str>,
    pub(super) stdin: bool,
}

/// Why nothing was compared.
#[derive(Debug, Serialize)]
pub(super) struct Failure {
    pub(super) code: &'static str,
    pub(super) message: String,
    /// The refused kind, for `not-eligible`.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

pub(super) fn refuse(
    code: &'static str,
    message: impl Into<String>,
) -> Failure {
    Failure {
        code,
        message: message.into(),
        kind: None,
        hint: None,
    }
}

impl Failure {
    fn from_refusal(refusal: &Refusal) -> Self {
        Self {
            code: refusal.code(),
            message: refusal.message(),
            kind: refusal.refused_kind().map(|kind| kind.key()),
            hint: None,
        }
    }

    pub(super) fn with_hint(mut self, hint: Option<String>) -> Self {
        self.hint = hint;
        self
    }
}

#[derive(Serialize)]
struct ErrorReport {
    schema_version: u8,
    command: &'static str,
    capabilities: &'static [&'static str],
    error: Failure,
}

/// The `snapshot_diff_v1` report.
#[derive(Debug, Serialize)]
pub(super) struct Report {
    schema_version: u8,
    command: &'static str,
    capabilities: &'static [&'static str],
    /// The note that owns the history, vault-relative.
    pub(super) subject: String,
    pub(super) kind: SubjectKind,
    /// The page NOTE named, vault-relative.
    pub(super) note: String,
    /// That page's route: the print target the comparison is scoped to.
    pub(super) target: String,
    pub(super) from: Side,
    pub(super) to: Side,
    /// The compared bytes differ: the subject, an in-scope record, or
    /// another kept file.
    pub(super) changed: bool,
    #[serde(flatten)]
    pub(super) body: Body,
    /// Every other kept file (embeds, an album's story note), by path.
    /// Absent when there are none, and on a track or record comparison.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) files: Vec<FileDiff>,
}

/// One side of a comparison.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Side {
    /// `version`, `live`, or `stdin`.
    pub(super) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ordinal: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) captured: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) label: Option<String>,
}

impl Side {
    fn plain(kind: &'static str) -> Self {
        Self {
            kind,
            id: None,
            ordinal: None,
            captured: None,
            label: None,
        }
    }

    /// `v3`, `live`, or `stdin`, as the header names a side.
    fn shown(&self) -> String {
        match (self.kind, self.ordinal) {
            ("version", Some(ordinal)) => format!("v{ordinal}"),
            (kind, _) => kind.to_string(),
        }
    }
}

/// The engine's comparison, tagged by `engine`.
#[derive(Debug, Serialize)]
#[serde(tag = "engine", rename_all = "snake_case")]
pub(super) enum Body {
    Prose {
        sections: Vec<SectionDiff>,
        unchanged: Vec<String>,
    },
    Words {
        sections: Vec<SectionDiff>,
        unchanged: Vec<String>,
    },
    Text(text::LineDiff),
    Records(records::RecordsDiff),
}

/// What happened to one kept file between the sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FileState {
    Added,
    Edited,
    Removed,
    Unchanged,
}

/// Another kept file of the subject: an embed or a story note.
#[derive(Debug, Serialize)]
pub(super) struct FileDiff {
    pub(super) path: String,
    pub(super) role: FileRole,
    pub(super) state: FileState,
    /// An edited file's word diff by section.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) sections: Vec<SectionDiff>,
}

/// One kept or live file's bytes.
#[derive(Debug, Clone)]
pub(super) struct SideFile {
    pub(super) role: FileRole,
    pub(super) sha256: String,
    pub(super) bytes: Vec<u8>,
}

impl SideFile {
    fn new(role: FileRole, bytes: Vec<u8>) -> Self {
        Self {
            role,
            sha256: sha256_hex(&bytes),
            bytes,
        }
    }

    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// One side, loaded: the subject's bytes, every other file by vault
/// path, and for the album family the edition its files assemble.
pub(super) struct Loaded {
    pub(super) side: Side,
    pub(super) subject_path: String,
    pub(super) subject: SideFile,
    /// Embeds, the story note, and an album's records, by vault path.
    pub(super) others: BTreeMap<String, SideFile>,
    pub(super) edition: Option<AlbumEdition>,
}

/// Compare per [`Request`]. `stdin` is read only for `--stdin`.
pub(super) fn compare(
    bob_dir: &Path,
    request: &Request<'_>,
    stdin: impl FnOnce() -> io::Result<String>,
) -> Result<Report, Failure> {
    let eligible = eligibility::resolve(bob_dir, request.note)
        .map_err(|refusal| Failure::from_refusal(&refusal))?;
    let album = eligible.kind == SubjectKind::Album;
    if request.stdin && album {
        return Err(refuse(
            "stdin-unsupported",
            format!(
                "--stdin compares one note's text, and {} is an album whose versions keep every record; save the record and compare without --stdin",
                eligible.subject
            ),
        ));
    }
    let history = history::for_subject(bob_dir, &eligible)
        .map_err(|message| refuse("history-unreadable", message))?;
    let from_row = select(&history, request.from.unwrap_or("latest"))?;
    let from = load_version(bob_dir, from_row, album)?;
    let to = match (request.stdin, request.to) {
        (true, _) => {
            let text = stdin().map_err(|error| {
                refuse("unreadable", format!("read stdin: {error}"))
            })?;
            Loaded {
                side: Side::plain("stdin"),
                subject_path: eligible.subject.clone(),
                subject: SideFile::new(FileRole::Subject, text.into_bytes()),
                others: reread_others(bob_dir, &from),
                edition: None,
            }
        }
        (false, Some(selector)) => {
            load_version(bob_dir, select(&history, selector)?, album)?
        }
        (false, None) => load_live(bob_dir, &eligible, &from, album)?,
    };
    let scoped = album && eligible.target != eligible.subject;
    let body = match eligible.kind {
        SubjectKind::Prose => {
            let sections = prose_diff::diff_documents(
                &from.subject.text(),
                &to.subject.text(),
            );
            Body::Prose {
                unchanged: prose_diff::unchanged_titles(&sections),
                sections,
            }
        }
        SubjectKind::Project | SubjectKind::Area => {
            Body::Text(text::diff(&from.subject.text(), &to.subject.text()))
        }
        SubjectKind::Album => Body::Records(records::diff(
            &from,
            &to,
            scoped.then_some(eligible.target.as_str()),
        )?),
        SubjectKind::Notebook | SubjectKind::Note | SubjectKind::Unknown => {
            let sections = prose_diff::diff_note_documents(
                &from.subject.text(),
                &to.subject.text(),
            );
            Body::Words {
                unchanged: prose_diff::unchanged_titles(&sections),
                sections,
            }
        }
    };
    let files = if scoped {
        Vec::new()
    } else {
        file_diffs(&from, &to)
    };
    let changed =
        match &body {
            Body::Records(records) => records.changed(),
            _ => from.subject.sha256 != to.subject.sha256,
        } || files.iter().any(|file| file.state != FileState::Unchanged);
    Ok(Report {
        schema_version: 1,
        command: "snapshots.diff",
        capabilities: CAPABILITIES,
        subject: history.subject.clone(),
        kind: eligible.kind,
        note: eligible.target.clone(),
        target: eligible.target_route().to_string(),
        from: from.side,
        to: to.side,
        changed,
        body,
        files,
    })
}

/// The version VERSION names: `latest` is the newest version whose bytes
/// verified; `vN` and ids name any row, which must have verified text.
fn select<'a>(
    history: &'a SubjectHistory,
    selector: &str,
) -> Result<&'a VersionRow, Failure> {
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
    let list = format!("bob snapshots list {}", route_of(&history.subject));
    let Some(row) = row else {
        let message = if selector == "latest" {
            format!(
                "{} has no kept version to compare yet; run `{list}` for its history",
                history.subject
            )
        } else {
            format!(
                "{selector:?} is not a version of {}; run `{list}`",
                history.subject
            )
        };
        return Err(refuse("version-not-found", message));
    };
    if !row.is_kept() {
        let state = match row.text {
            TextState::Damaged => "damaged",
            _ => "text not kept",
        };
        return Err(refuse(
            "text-unavailable",
            format!(
                "v{} of {} cannot be compared ({state}); kept text is never rebuilt from live files or a PDF",
                row.ordinal, history.subject
            ),
        ));
    }
    Ok(row)
}

/// A kept version's verified files, and its album edition.
fn load_version(
    bob_dir: &Path,
    row: &VersionRow,
    album: bool,
) -> Result<Loaded, Failure> {
    let unavailable = || {
        refuse(
            "text-unavailable",
            format!("v{} has no readable kept text", row.ordinal),
        )
    };
    let subject = row.subject_file().ok_or_else(unavailable)?;
    let subject_bytes = subject.bytes.clone().ok_or_else(unavailable)?;
    let mut others = BTreeMap::new();
    for file in row
        .files
        .iter()
        .filter(|file| file.role != FileRole::Subject)
    {
        let bytes = file.bytes.clone().ok_or_else(unavailable)?;
        others.insert(file.path.clone(), SideFile::new(file.role, bytes));
    }
    let edition = if album {
        let files = source_files(&row.files).ok_or_else(unavailable)?;
        let vault_root = vault_root(bob_dir);
        let mut store =
            SourceStore::from_kept(&vault_root, &files).map_err(|error| {
                refuse("unreadable", format!("v{}: {error}", row.ordinal))
            })?;
        Some(
            load_album_edition(
                &mut store,
                bob_dir,
                route_of(&subject.path),
                bob_env::current_datetime().date(),
                false,
                false,
            )
            .map_err(|error| {
                refuse(
                    "album-invalid",
                    format!("v{}: {}", row.ordinal, error.message),
                )
                .with_hint(error.hint)
            })?,
        )
    } else {
        None
    };
    Ok(Loaded {
        side: Side {
            kind: "version",
            id: Some(row.id.clone()),
            ordinal: Some(row.ordinal),
            captured: Some(row.captured.clone()),
            label: row.label.clone(),
        },
        subject_path: subject.path.clone(),
        subject: SideFile::new(FileRole::Subject, subject_bytes),
        others,
        edition,
    })
}

/// The live note, read the way drift reads it: the subject at its live
/// path, an album's records from its live edition, and every other file
/// FROM kept read again at its path. Each read waits out an editor's
/// in-place save.
fn load_live(
    bob_dir: &Path,
    eligible: &Eligible,
    from: &Loaded,
    album: bool,
) -> Result<Loaded, Failure> {
    let unreadable = |error: io::Error| {
        refuse("unreadable", format!("read {}: {error}", eligible.subject))
    };
    let mut others = reread_others(bob_dir, from);
    if !album {
        let bytes = saved_note::read(&bob_dir.join(&eligible.subject))
            .map_err(unreadable)?;
        return Ok(Loaded {
            side: Side::plain("live"),
            subject_path: eligible.subject.clone(),
            subject: SideFile::new(FileRole::Subject, bytes),
            others,
            edition: None,
        });
    }
    let mut store = SourceStore::with_loader(bob_dir, SavedNoteLoader::new())
        .map_err(unreadable)?;
    let edition = load_live_album_edition(
        &mut store,
        Path::new(&eligible.subject),
        bob_env::current_datetime().date(),
        true,
    )
    .map_err(|error| {
        refuse("album-invalid", error.message).with_hint(error.hint)
    })?;
    let mut subject = None;
    for file in store.content_sources() {
        match file.role {
            ContentRole::Subject => {
                subject =
                    Some(SideFile::new(FileRole::Subject, file.bytes.to_vec()));
            }
            ContentRole::Member => {
                others.insert(
                    file.path.clone(),
                    SideFile::new(FileRole::Member, file.bytes.to_vec()),
                );
            }
            ContentRole::Story | ContentRole::Embed => {}
        }
    }
    let subject = subject.ok_or_else(|| {
        refuse(
            "unreadable",
            format!("{} printed without reading itself", eligible.subject),
        )
    })?;
    Ok(Loaded {
        side: Side::plain("live"),
        subject_path: eligible.subject.clone(),
        subject,
        others,
        edition: Some(edition),
    })
}

/// FROM's embeds and story note, read again at their live paths. A file
/// that can no longer be read is absent: removed.
fn reread_others(bob_dir: &Path, from: &Loaded) -> BTreeMap<String, SideFile> {
    from.others
        .iter()
        .filter(|(_, file)| file.role != FileRole::Member)
        .filter_map(|(path, file)| {
            let bytes = saved_note::read(&bob_dir.join(path)).ok()?;
            Some((path.clone(), SideFile::new(file.role, bytes)))
        })
        .collect()
}

fn vault_root(bob_dir: &Path) -> std::path::PathBuf {
    bob_dir
        .canonicalize()
        .unwrap_or_else(|_| bob_dir.to_path_buf())
}

/// Every kept file other than the subject and an album's records, by path.
fn file_diffs(from: &Loaded, to: &Loaded) -> Vec<FileDiff> {
    let others = |side: &Loaded| {
        side.others
            .iter()
            .filter(|(_, file)| file.role != FileRole::Member)
            .map(|(path, _)| path.clone())
            .collect::<BTreeSet<_>>()
    };
    let paths = others(from)
        .into_iter()
        .chain(others(to))
        .collect::<BTreeSet<_>>();
    paths
        .into_iter()
        .map(|path| {
            let before = from.others.get(&path);
            let after = to.others.get(&path);
            let role =
                after.or(before).map_or(FileRole::Unknown, |file| file.role);
            let (state, sections) = match (before, after) {
                (Some(before), Some(after))
                    if before.sha256 == after.sha256 =>
                {
                    (FileState::Unchanged, Vec::new())
                }
                (Some(before), Some(after)) => (
                    FileState::Edited,
                    prose_diff::diff_note_documents(
                        &before.text(),
                        &after.text(),
                    ),
                ),
                (Some(_), None) => (FileState::Removed, Vec::new()),
                (None, _) => (FileState::Added, Vec::new()),
            };
            FileDiff {
                path,
                role,
                state,
                sections,
            }
        })
        .collect()
}

/// The human report: the header `bob prose diff` prints, then the
/// engine's comparison, then any other kept file that changed.
pub(super) fn write_human(
    out: &mut dyn Write,
    report: &Report,
    styler: &Styler,
) {
    let _ = writeln!(
        out,
        "{} {} → {}",
        styler.bold(&report.subject),
        report.from.shown(),
        report.to.shown()
    );
    match &report.body {
        Body::Prose {
            sections,
            unchanged,
        } => prose_diff::write_sections(out, sections, unchanged, styler),
        Body::Words {
            sections,
            unchanged,
        } => {
            prose_diff::write_sections(out, sections, unchanged, styler);
            let words_changed = sections
                .iter()
                .any(|section| section.state != SectionState::Unchanged);
            let files_changed = report
                .files
                .iter()
                .any(|file| file.state != FileState::Unchanged);
            if report.changed && !words_changed && !files_changed {
                let _ = writeln!(
                    out,
                    "{}",
                    styler.dim("Only whitespace or line breaks changed.")
                );
            }
        }
        Body::Text(diff) => text::write_human(out, diff, styler),
        Body::Records(diff) => records::write_human(out, diff, styler),
    }
    write_files(out, &report.files, styler);
}

fn write_files(out: &mut dyn Write, files: &[FileDiff], styler: &Styler) {
    let changed = files
        .iter()
        .filter(|file| file.state != FileState::Unchanged)
        .collect::<Vec<_>>();
    if changed.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n{}", styler.bold("Other kept files"));
    for file in changed {
        let role = match file.role {
            FileRole::Embed => "embed",
            FileRole::Story => "story note",
            _ => "file",
        };
        let (mark, state) = match file.state {
            FileState::Added => (styler.green("＋"), "added"),
            FileState::Edited => (styler.yellow("✎"), "edited"),
            FileState::Removed => (styler.red("−"), "removed"),
            FileState::Unchanged => (styler.dim("="), "unchanged"),
        };
        let words = word_delta(&file.sections)
            .map(|delta| format!("  {}", styler.dim(&delta)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{mark} {}  {}{words}",
            file.path,
            styler.dim(&format!("{role} · {state}"))
        );
        write_nested_sections(out, &file.sections, styler);
    }
}

/// `+3  −1` over a word diff's sections, or `None` when no words moved.
pub(super) fn word_delta(sections: &[SectionDiff]) -> Option<String> {
    let (inserted, deleted) =
        sections
            .iter()
            .fold((0, 0), |(inserted, deleted), section| {
                (
                    inserted + section.words.inserted,
                    deleted + section.words.deleted,
                )
            });
    (inserted + deleted > 0).then(|| format!("+{inserted}  −{deleted}"))
}

/// A word diff under a record or file line: each changed section's title
/// and its marked-up runs, indented. Unlike a prose diff's top-level
/// sections, an added or deleted section shows its text: a record is short,
/// and its new paragraph is the change worth reading.
pub(super) fn write_nested_sections(
    out: &mut dyn Write,
    sections: &[SectionDiff],
    styler: &Styler,
) {
    const INDENT: &str = "    ";
    for section in sections
        .iter()
        .filter(|section| section.state != SectionState::Unchanged)
    {
        let title = if section.title.is_empty() {
            section.state_label()
        } else {
            section.title.as_str()
        };
        let delta =
            format!("+{}  −{}", section.words.inserted, section.words.deleted);
        let _ = writeln!(
            out,
            "{INDENT}{}{}  {}",
            styler.bold(title),
            section.state_note(),
            styler.dim(&delta)
        );
        let rendered = prose_diff::render_runs(&section.runs, styler);
        for line in rendered.lines() {
            if line.trim().is_empty() {
                let _ = writeln!(out);
            } else {
                let _ = writeln!(out, "{INDENT}{line}");
            }
        }
    }
}
