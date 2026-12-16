//! `bob snapshots recover`: keep the text of `text not kept` reading copies
//! from exact vault Git matches.
//!
//! A reading copy records the digest of the text it printed. Recovery keeps
//! a version only when vault Git holds bytes that give exactly that digest:
//!
//! - **A single note** needs one blob of the note, renames followed, whose
//!   SHA-256 is the recorded digest.
//! - **The album family** needs every file the reading's preserved source
//!   (`.bob/ref-sources/…/source.md`) lists in `bob-edition.sources[]`: the
//!   album note and each record, each found by its own SHA-256. The
//!   `bob-album-edition-v1` digest recomputed from them must equal the one
//!   the reading printed.
//!
//! Any miss skips that reading and says why; nothing is guessed, rebuilt
//! from live files, or read back from a PDF. A recovered version is
//! published write-once with `recovered: <commit>` and its earliest
//! reading's capture time, then committed in one guarded vault Git commit.
//! A prose note recovers into the legacy prose store exactly as
//! `bob prose snapshot -r` does, so hosts on an older bob see it too.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    ffi::OsString,
    io::{self, Write},
    path::{Path, PathBuf},
};

use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};
use serde::Serialize;

use super::{
    cli::{
        bob_dir_arg, format_arg, help_arg, is_json, note_arg, parse,
        print_json, vault_from,
    },
    eligibility::{self, route_of, Eligible, Refusal},
    git_blobs::{self, Blobs},
    history::{self, SubjectHistory},
    measure,
    readings::{self, ReadingCopy},
};
use crate::native::{
    highlights_ref::note_snapshot::album::{edition_digest, AlbumSource},
    kept_versions::{
        self, host_name, publish_notes, time_key, DigestScheme, FileRole,
        Layout, LockError, Measure, MeasureUnit, NoteVersion, NoteVersionSpec,
        SnapshotMode, SourceFile, SubjectKind, TextState,
    },
    prose::{self, SyncState, VaultGit},
    style::Styler,
};

const COMMAND_NAME: &str = "bob snapshots recover";

pub(crate) fn build_cli_recover() -> ClapCommand {
    ClapCommand::new("bob snapshots recover")
        .about("Keep old reading copies' text from exact vault Git matches")
        .long_about(
            "Recover the text of a note's `text not kept` reading copies from vault Git history. \
             A reading copy records the digest of the text it printed, and a version is kept only when vault Git holds bytes with exactly that digest. \
             A single note's reading needs one version of the note (renames are followed) whose SHA-256 is the recorded digest. \
             An album, track, or record reading needs every file its preserved source (`.bob/ref-sources/…/source.md`) lists: the album note and each record, each found by its SHA-256, and the album digest recomputed from them must equal the recorded one. \
             Any miss skips that reading and names why; nothing is guessed, rebuilt from live files, or read from a PDF. \
             NOTE naming a track page or record recovers only that page's reading copies; naming the album recovers the whole family's. \
             A prose note recovers into the prose store, exactly as `bob prose snapshot -r`. \
             Without -w this previews and writes nothing. With -w each version is kept write-once with `recovered: <commit>` and its reading's capture time, then committed to vault Git in one commit.",
        )
        .after_help(
            "Examples:\n  bob snapshots recover sase_blog                    Preview what vault Git can recover\n  bob snapshots recover sase_blog -w                 Keep the recovered versions\n  bob snapshots recover sase_blog_zettel -w          Every album, track, and record reading\n  bob snapshots recover sase_blog_zettel/tracks/section/close\n                                                     Only Close's reading copies\n  bob snapshots recover sase_blog -f json            JSON report\n\nExit codes:\n  0 previewed, recovered, or nothing to recover; a miss is reported, not a failure\n  1 some versions were kept, then keeping another failed\n  2 nothing was written: unknown or refused NOTE, a busy store, or a failure\n\nSee docs/snapshots.md for recovery and its JSON.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(
            Arg::new("write")
                .short('w')
                .long("write")
                .action(ArgAction::SetTrue)
                .help("Keep the recovered versions; without it, only preview"),
        )
        .arg(
            note_arg()
                .required(true)
                .help("A vault note path, route, or unique stem"),
        )
}

pub(crate) fn run_recover(args: Vec<OsString>) -> i32 {
    parse(build_cli_recover(), args).map_or_else(|code| code, |m| run(&m))
}

/// One reading copy whose text vault Git held exactly.
#[derive(Debug, Clone, Serialize)]
struct Matched {
    /// The reference note, vault-relative.
    reference: String,
    /// The print target's route.
    target: String,
    /// The version digest the reading printed.
    digest: String,
    /// The vault Git commit the bytes came from; for an album, the newest
    /// commit that supplied one of its files.
    commit: String,
    /// The recovered version's id and its place in the history.
    id: String,
    ordinal: usize,
    captured: String,
    /// Whether this run published the version.
    created: bool,
    store: Layout,
    measure: Measure,
}

/// One reading copy whose text can't be recovered, and why.
#[derive(Debug, Clone, Serialize)]
struct Unmatched {
    reference: String,
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    digest: Option<String>,
    /// `no-digest`, `not-in-git`, `no-sources`, `sources-mismatch`,
    /// `members-not-found`, or `no-vault-git`.
    code: &'static str,
    reason: String,
}

#[derive(Debug, Default, Serialize)]
struct Recovered {
    matched: Vec<Matched>,
    unmatched: Vec<Unmatched>,
}

/// Why recovery stopped: a refusal before anything was written, or a
/// failure while keeping.
#[derive(Debug, Serialize)]
struct ErrorReport {
    code: String,
    message: String,
    /// The refused kind, for `not-eligible`.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
}

impl ErrorReport {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            kind: None,
        }
    }

    fn from_refusal(refusal: &Refusal) -> Self {
        Self {
            kind: refusal.refused_kind().map(|kind| kind.key()),
            ..Self::new(refusal.code(), refusal.message())
        }
    }
}

#[derive(Serialize)]
struct Report {
    schema_version: u8,
    command: &'static str,
    written: bool,
    /// The page NOTE named, vault-relative.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    /// The note that owns the history.
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    /// The route whose reading copies were recovered: the page NOTE named.
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<SubjectKind>,
    recover: Recovered,
    sync: SyncState,
    warnings: Vec<String>,
    error: Option<ErrorReport>,
    /// Whether -w asked to keep, for the human report.
    #[serde(skip)]
    write: bool,
}

impl Report {
    fn new(eligible: Option<&Eligible>) -> Self {
        Self {
            schema_version: 1,
            command: "snapshots.recover",
            written: false,
            note: eligible.map(|eligible| eligible.target.clone()),
            subject: eligible.map(|eligible| eligible.subject.clone()),
            target: eligible
                .map(|eligible| eligible.target_route().to_string()),
            kind: eligible.map(|eligible| eligible.kind),
            recover: Recovered::default(),
            sync: SyncState::None,
            warnings: Vec::new(),
            error: None,
            write: false,
        }
    }

    fn failed(eligible: Option<&Eligible>, error: ErrorReport) -> Self {
        Self {
            error: Some(error),
            ..Self::new(eligible)
        }
    }
}

fn run(matches: &ArgMatches) -> i32 {
    let bob_dir = vault_from(matches);
    let note = matches.get_one::<String>("note").expect("NOTE is required");
    let (report, code) = recover(&bob_dir, note, matches.get_flag("write"));
    if is_json(matches) {
        print_json(&report);
    } else if let (Some(error), 2) = (&report.error, code) {
        eprintln!("{COMMAND_NAME}: {}", error.message);
    } else {
        print_human(&report, &Styler::detect());
    }
    code
}

/// Recover NOTE's subject, returning the report and the exit code.
fn recover(bob_dir: &Path, note: &str, write: bool) -> (Report, i32) {
    let eligible = match eligibility::resolve(bob_dir, note) {
        Ok(eligible) => eligible,
        Err(refusal) => {
            return (
                Report::failed(None, ErrorReport::from_refusal(&refusal)),
                2,
            )
        }
    };
    if eligible.kind == SubjectKind::Prose {
        return recover_prose(bob_dir, &eligible, write);
    }
    let history = match history::for_subject(bob_dir, &eligible) {
        Ok(history) => history,
        Err(message) => {
            return (
                Report::failed(
                    Some(&eligible),
                    ErrorReport::new("history-unreadable", message),
                ),
                2,
            )
        }
    };
    let mut report = Report::new(Some(&eligible));
    report.write = write;
    let candidates = not_kept(bob_dir, &history, &eligible);
    if candidates.is_empty() {
        VaultGit::inspect_store(bob_dir, Layout::Notes, &mut report.warnings);
        return (report, 0);
    }

    let mut groups: BTreeMap<String, Vec<ReadingCopy>> = BTreeMap::new();
    for reading in candidates {
        match reading.sha256.clone() {
            Some(digest) => groups.entry(digest).or_default().push(reading),
            None => report.recover.unmatched.push(unmatched(
                &reading,
                "no-digest",
                "no recorded source digest",
            )),
        }
    }
    let live_created = history.created.as_deref();
    let planned = if eligible.kind == SubjectKind::Album {
        plan_album(bob_dir, &eligible, live_created, groups, &mut report)
    } else {
        plan_note(bob_dir, &eligible, live_created, groups, &mut report)
    };

    let mut code = 0;
    let mut created = Vec::new();
    let mut published = vec![false; planned.len()];
    if write && !planned.is_empty() {
        match kept_versions::lock_subject(
            bob_dir,
            Layout::Notes,
            &eligible.subject,
        ) {
            Ok(_lock) => {
                for (index, plan) in planned.iter().enumerate() {
                    match publish_notes(bob_dir, &plan.version) {
                        Ok(done) => {
                            published[index] = done.created;
                            if done.created {
                                created.push((done.directory, index));
                            }
                        }
                        Err(message) => {
                            report.error =
                                Some(ErrorReport::new("not-kept", message));
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                let code = match error {
                    LockError::Busy(_) => "store-busy",
                    LockError::Failed(_) => "not-kept",
                };
                report.error = Some(ErrorReport::new(code, error.to_string()));
            }
        }
        if report.error.is_some() {
            code = if created.is_empty() { 2 } else { 1 };
        }
    }

    let ordinals = ordinals(&history, &planned);
    for (index, plan) in planned.iter().enumerate() {
        let manifest = plan.version.manifest();
        for reading in &plan.readings {
            report.recover.matched.push(Matched {
                reference: reading.path.clone(),
                target: reading.target_route().unwrap_or_default(),
                digest: manifest.digest.clone(),
                commit: plan.commit.clone(),
                id: manifest.id.clone(),
                ordinal: ordinals.get(&manifest.id).copied().unwrap_or(0),
                captured: manifest.captured.clone(),
                created: published[index],
                store: Layout::Notes,
                measure: manifest.measure,
            });
        }
    }
    sort_rows(&mut report.recover);

    let git =
        VaultGit::inspect_store(bob_dir, Layout::Notes, &mut report.warnings);
    if !created.is_empty() {
        let paths = created
            .iter()
            .flat_map(|(directory, index)| {
                version_paths(bob_dir, directory, &planned[*index].version)
            })
            .collect::<Vec<_>>();
        report.sync = git.commit_paths(
            &commit_message(&eligible.subject, created.len()),
            &paths,
            &mut report.warnings,
        );
    }
    report.written = !created.is_empty();
    (report, code)
}

/// The subject's `text not kept` reading copies, as their references
/// record them. A track page or record NOTE keeps only its own prints.
fn not_kept(
    bob_dir: &Path,
    history: &SubjectHistory,
    eligible: &Eligible,
) -> Vec<ReadingCopy> {
    let focus = (eligible.target != eligible.subject)
        .then(|| eligible.target_route().to_string());
    history
        .versions
        .iter()
        .filter(|row| !row.is_version() && row.text == TextState::NotKept)
        .filter_map(|row| row.reference.as_deref())
        .filter_map(|reference| {
            readings::read_one(bob_dir, &bob_dir.join(reference))
        })
        .filter(|reading| {
            focus.is_none()
                || reading.target_route().as_deref() == focus.as_deref()
        })
        .collect()
}

fn unmatched(
    reading: &ReadingCopy,
    code: &'static str,
    reason: impl Into<String>,
) -> Unmatched {
    Unmatched {
        reference: reading.path.clone(),
        target: reading.target_route().unwrap_or_default(),
        digest: reading.sha256.clone(),
        code,
        reason: reason.into(),
    }
}

/// One version recovery will keep, with the readings it serves.
struct Planned {
    version: NoteVersion,
    commit: String,
    readings: Vec<ReadingCopy>,
}

/// A recovered version's spec: everything but its files and measure.
fn spec(
    subject: String,
    kind: SubjectKind,
    created: Option<String>,
    group: &[ReadingCopy],
    scheme: DigestScheme,
    measure: Measure,
    commit: &str,
) -> NoteVersionSpec {
    NoteVersionSpec {
        subject,
        subject_kind: kind,
        subject_created: created,
        captured: earliest_captured(group),
        label: None,
        mode: SnapshotMode::Reading,
        host: host_name(),
        digest_scheme: scheme,
        measure,
        attachments: Vec::new(),
        recovered: Some(commit.to_string()),
    }
}

/// The earliest capture among readings that printed the same text: the
/// version existed by then.
fn earliest_captured(group: &[ReadingCopy]) -> String {
    group
        .iter()
        .map(|reading| prose::recover::snapshot_captured(&reading.captured))
        .min_by_key(|captured| time_key(captured))
        .unwrap_or_else(kept_versions::captured_now)
}

/// A single note: one vault Git version of the note whose SHA-256 is the
/// digest each reading printed.
fn plan_note(
    bob_dir: &Path,
    eligible: &Eligible,
    live_created: Option<&str>,
    groups: BTreeMap<String, Vec<ReadingCopy>>,
    report: &mut Report,
) -> Vec<Planned> {
    let blobs =
        match git_blobs::note_blobs(bob_dir, Path::new(&eligible.subject)) {
            Ok(blobs) => blobs,
            Err(reason) => {
                for reading in groups.into_values().flatten() {
                    report.recover.unmatched.push(unmatched(
                        &reading,
                        "no-vault-git",
                        reason.clone(),
                    ));
                }
                return Vec::new();
            }
        };
    let mut planned = Vec::new();
    for (digest, group) in groups {
        let Some(blob) = blobs.get(&digest) else {
            for reading in &group {
                report.recover.unmatched.push(unmatched(
                    reading,
                    "not-in-git",
                    "no vault Git version of the note has its digest",
                ));
            }
            continue;
        };
        let created = live_created.map(str::to_string).or_else(|| {
            readings::note_created(&String::from_utf8_lossy(&blob.bytes))
        });
        let version = NoteVersion::new(
            spec(
                eligible.subject.clone(),
                eligible.kind,
                created,
                &group,
                DigestScheme::Sha256,
                measure::measure(eligible.kind, &blob.bytes, 0),
                &blob.commit,
            ),
            vec![SourceFile {
                path: eligible.subject.clone(),
                role: FileRole::Subject,
                bytes: blob.bytes.clone(),
            }],
        );
        match version {
            Ok(version) if version.manifest().digest == digest => {
                planned.push(Planned {
                    version,
                    commit: blob.commit.clone(),
                    readings: group,
                })
            }
            Ok(_) | Err(_) => {
                for reading in &group {
                    report.recover.unmatched.push(unmatched(
                        reading,
                        "sources-mismatch",
                        "the matching version does not give the printed digest",
                    ));
                }
            }
        }
    }
    planned
}

/// The album family: every file a reading's preserved source lists, each
/// found in vault Git by its own SHA-256, and together giving the printed
/// album digest.
fn plan_album(
    bob_dir: &Path,
    eligible: &Eligible,
    live_created: Option<&str>,
    groups: BTreeMap<String, Vec<ReadingCopy>>,
    report: &mut Report,
) -> Vec<Planned> {
    let mut editions = Vec::new();
    for (digest, group) in groups {
        let mut first_error = None;
        let sources = group.iter().find_map(|reading| {
            match recorded_sources(bob_dir, reading, &digest) {
                Ok(sources) => Some(sources),
                Err(error) => {
                    first_error.get_or_insert(error);
                    None
                }
            }
        });
        match sources {
            Some(sources) => editions.push((digest, group, sources)),
            None => {
                let (code, reason) = first_error.unwrap_or((
                    "no-sources",
                    "the reading names no preserved source".to_string(),
                ));
                for reading in &group {
                    report.recover.unmatched.push(unmatched(
                        reading,
                        code,
                        reason.clone(),
                    ));
                }
            }
        }
    }
    if editions.is_empty() {
        return Vec::new();
    }

    // The album note and its record folder, under every route the album
    // was printed from and the one it has now.
    let mut albums = editions
        .iter()
        .map(|(_, _, sources)| sources[0].route.clone())
        .collect::<BTreeSet<_>>();
    albums.insert(eligible.subject_route().to_string());
    let pathspecs = albums
        .iter()
        .flat_map(|route| [format!("{route}.md"), format!("{route}/")])
        .collect::<Vec<_>>();
    let blobs = match git_blobs::markdown_blobs(bob_dir, &pathspecs) {
        Ok(blobs) => blobs,
        Err(reason) => {
            for (_, group, _) in editions {
                for reading in &group {
                    report.recover.unmatched.push(unmatched(
                        reading,
                        "no-vault-git",
                        reason.clone(),
                    ));
                }
            }
            return Vec::new();
        }
    };

    let mut planned = Vec::new();
    for (digest, group, sources) in editions {
        match album_version(&blobs, &sources, &digest, live_created, &group) {
            Ok((version, commit)) => planned.push(Planned {
                version,
                commit,
                readings: group,
            }),
            Err((code, reason)) => {
                for reading in &group {
                    report.recover.unmatched.push(unmatched(
                        reading,
                        code,
                        reason.clone(),
                    ));
                }
            }
        }
    }
    planned
}

type Miss = (&'static str, String);

/// The album version a reading's recorded sources describe, from exact
/// vault Git bytes, and the newest commit that supplied one of them.
fn album_version(
    blobs: &Blobs,
    sources: &[AlbumSource],
    digest: &str,
    live_created: Option<&str>,
    group: &[ReadingCopy],
) -> Result<(NoteVersion, String), Miss> {
    let found = sources
        .iter()
        .map(|source| blobs.get(&source.sha256))
        .collect::<Vec<_>>();
    let missing = found.iter().filter(|blob| blob.is_none()).count();
    if missing > 0 {
        let album_missing = found[0].is_none();
        let members = missing - usize::from(album_missing);
        let mut parts = Vec::new();
        if album_missing {
            parts.push("the album note".to_string());
        }
        if members > 0 {
            parts.push(format!(
                "{members} member{}",
                if members == 1 { "" } else { "s" }
            ));
        }
        return Err((
            "members-not-found",
            format!("{} not found in vault Git", parts.join(" and ")),
        ));
    }
    let found = found.into_iter().flatten().collect::<Vec<_>>();
    let newest = found
        .iter()
        .min_by_key(|blob| blob.age)
        .expect("an album has its album note");
    let album = &sources[0].route;
    let files = sources
        .iter()
        .zip(&found)
        .enumerate()
        .map(|(index, (source, blob))| SourceFile {
            path: format!("{}.md", source.route),
            role: if index == 0 {
                FileRole::Subject
            } else {
                FileRole::Member
            },
            bytes: blob.bytes.clone(),
        })
        .collect::<Vec<_>>();
    let created = live_created.map(str::to_string).or_else(|| {
        readings::note_created(&String::from_utf8_lossy(&found[0].bytes))
    });
    let version = NoteVersion::new(
        spec(
            format!("{album}.md"),
            SubjectKind::Album,
            created,
            group,
            DigestScheme::AlbumEditionV1,
            measure::measure(
                SubjectKind::Album,
                &found[0].bytes,
                sources.len() - 1,
            ),
            &newest.commit,
        ),
        files,
    )
    .map_err(|message| ("sources-mismatch", message))?;
    if version.manifest().digest != digest {
        return Err((
            "sources-mismatch",
            "the recovered files do not give the printed digest".to_string(),
        ));
    }
    Ok((version, newest.commit.clone()))
}

/// The per-file list a reading's preserved source records under
/// `bob-edition.sources[]`, checked: the album note first, then its
/// records, adding up to the digest the reading printed.
fn recorded_sources(
    bob_dir: &Path,
    reading: &ReadingCopy,
    digest: &str,
) -> Result<Vec<AlbumSource>, Miss> {
    let no_sources = |reason: &str| ("no-sources", reason.to_string());
    let mismatch = |reason: &str| ("sources-mismatch", reason.to_string());
    let pointer = reading
        .source_markdown
        .as_deref()
        .ok_or_else(|| no_sources("the reading names no preserved source"))?;
    let front = readings::read_frontmatter_text(&bob_dir.join(pointer))
        .and_then(|body| readings::parse_frontmatter(&body))
        .ok_or_else(|| no_sources("its preserved source could not be read"))?;
    let edition = front
        .get(serde_yaml::Value::String("bob-edition".to_string()))
        .and_then(serde_yaml::Value::as_mapping)
        .ok_or_else(|| no_sources("its preserved source lists no records"))?;
    let text = |mapping: &serde_yaml::Mapping, key: &str| {
        readings::mapping_text(mapping, key)
            .map(|value| value.trim().to_string())
    };
    let sources = edition
        .get(serde_yaml::Value::String("sources".to_string()))
        .and_then(serde_yaml::Value::as_sequence)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let item = item.as_mapping()?;
                    let route = text(item, "route")?;
                    let sha256 = text(item, "sha256")?;
                    readings::valid_sha256(&sha256).then_some(AlbumSource {
                        route,
                        sha256: sha256.to_ascii_lowercase(),
                    })
                })
                .collect::<Option<Vec<_>>>()
        })
        .unwrap_or_default()
        .filter(|sources| !sources.is_empty())
        .ok_or_else(|| {
            no_sources("its preserved source lists no per-record digests")
        })?;
    if text(edition, "digest").as_deref() != Some(digest)
        || edition_digest(&sources) != digest
    {
        return Err(mismatch(
            "its recorded per-record digests do not give the printed digest",
        ));
    }
    let album = &sources[0].route;
    let target = reading.target_route().unwrap_or_default();
    let in_album = |route: &str| {
        route
            .strip_prefix(album.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    };
    if album.is_empty()
        || album.contains('/')
        || !(target == *album || in_album(&target))
        || !sources[1..].iter().all(|source| in_album(&source.route))
    {
        return Err(mismatch("its recorded sources are not one album's"));
    }
    Ok(sources)
}

/// Each version's place in the history once recovery publishes: the
/// readings it serves stop being `text not kept` rows, and rows number by
/// capture time, then id, as history numbers them.
fn ordinals(
    history: &SubjectHistory,
    planned: &[Planned],
) -> BTreeMap<String, usize> {
    let served = planned
        .iter()
        .flat_map(|plan| plan.readings.iter().map(|copy| copy.path.as_str()))
        .collect::<HashSet<_>>();
    let mut rows = history
        .versions
        .iter()
        .filter(|row| {
            row.is_version()
                || !row
                    .reference
                    .as_deref()
                    .is_some_and(|reference| served.contains(reference))
        })
        .map(|row| (time_key(&row.captured), row.id.clone()))
        .collect::<Vec<_>>();
    for plan in planned {
        let manifest = plan.version.manifest();
        if !rows.iter().any(|(_, id)| *id == manifest.id) {
            rows.push((time_key(&manifest.captured), manifest.id.clone()));
        }
    }
    rows.sort();
    rows.into_iter()
        .enumerate()
        .map(|(index, (_, id))| (id, index + 1))
        .collect()
}

fn sort_rows(recovered: &mut Recovered) {
    recovered.matched.sort_by(|left, right| {
        (left.ordinal, &left.reference).cmp(&(right.ordinal, &right.reference))
    });
    recovered
        .unmatched
        .sort_by(|left, right| left.reference.cmp(&right.reference));
}

/// Every file of a published version, vault-relative, for one commit.
pub(super) fn version_paths(
    bob_dir: &Path,
    directory: &Path,
    version: &NoteVersion,
) -> Vec<PathBuf> {
    let relative = directory.strip_prefix(bob_dir).unwrap_or(directory);
    version
        .manifest()
        .files
        .iter()
        .map(|file| relative.join("files").join(&file.path))
        .chain(std::iter::once(relative.join("snapshot.json")))
        .collect()
}

fn commit_message(subject: &str, count: usize) -> String {
    let stem = Path::new(subject)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("note");
    format!(
        "snapshots: recover {stem} ({count} version{})",
        if count == 1 { "" } else { "s" }
    )
}

/// A prose note recovers through `bob prose snapshot -r`, into the prose
/// store, and its report reads in this command's shape.
fn recover_prose(
    bob_dir: &Path,
    eligible: &Eligible,
    write: bool,
) -> (Report, i32) {
    let recovery = match prose::recover::recover_prose(
        bob_dir,
        &eligible.subject,
        write,
    ) {
        Ok(recovery) => recovery,
        Err(refusal) => {
            return (
                Report::failed(
                    Some(eligible),
                    ErrorReport::new(refusal.code, refusal.message),
                ),
                2,
            )
        }
    };
    let target = eligible.subject_route().to_string();
    let mut report = Report::new(Some(eligible));
    report.write = write;
    report.written = recovery.written;
    report.sync = recovery.sync;
    report.warnings = recovery.warnings;
    report.recover.matched = recovery
        .matched
        .into_iter()
        .map(|row| Matched {
            reference: row.reference,
            target: target.clone(),
            digest: row.sha256,
            commit: row.commit,
            id: row.id,
            ordinal: row.ordinal,
            captured: row.captured,
            created: row.created,
            store: Layout::Prose,
            measure: Measure {
                unit: MeasureUnit::Words,
                value: row.words as u64,
            },
        })
        .collect();
    report.recover.unmatched = recovery
        .unmatched
        .into_iter()
        .map(|row| Unmatched {
            reference: row.reference,
            target: target.clone(),
            digest: row.sha256,
            code: row.code,
            reason: row.reason,
        })
        .collect();
    sort_rows(&mut report.recover);
    (report, 0)
}

fn print_human(report: &Report, styler: &Styler) {
    let mut out = io::stdout().lock();
    let subject = report.subject.as_deref().unwrap_or_default();
    let focus = report
        .target
        .as_deref()
        .filter(|target| *target != route_of(subject));
    let recovered = &report.recover;
    if recovered.matched.is_empty() && recovered.unmatched.is_empty() {
        let _ = writeln!(out, "{}", styler.bold("Nothing to recover."));
        let _ = writeln!(
            out,
            "{}",
            styler.dim(&format!(
                "  Every reading copy of {} already has kept text.",
                focus.unwrap_or(subject)
            ))
        );
    }
    let write = report.write;
    if !recovered.matched.is_empty() {
        let versions = recovered
            .matched
            .iter()
            .map(|row| row.id.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        let verb = if write { "Recovered" } else { "Would recover" };
        let _ = writeln!(
            out,
            "{} {versions} version{} · {subject}",
            styler.green(verb),
            if versions == 1 { "" } else { "s" }
        );
        for row in &recovered.matched {
            let short = row.commit.chars().take(9).collect::<String>();
            let mut facts = vec![
                styler.bold(&format!("v{}", row.ordinal)),
                measure::shown(row.measure),
            ];
            if row.target != route_of(subject) {
                facts.push(row.target.clone());
            }
            facts.push(row.reference.clone());
            facts.push(styler.dim(&short));
            if write && !row.created {
                facts.push(styler.dim("already kept"));
            }
            let _ = writeln!(out, "  {}", facts.join(" · "));
        }
        let footer = match report.sync {
            SyncState::Committed => Some("Committed to vault Git."),
            SyncState::Pending => Some("The next vault sync commits it."),
            SyncState::NotGit | SyncState::None if !write => {
                Some("Preview. Add -w to keep these versions.")
            }
            SyncState::NotGit | SyncState::None => None,
        };
        if let Some(footer) = footer {
            let _ = writeln!(out, "{}", styler.dim(&format!("  {footer}")));
        }
    }
    if !recovered.unmatched.is_empty() {
        let _ = writeln!(out, "{}", styler.yellow("Not recoverable"));
        for row in &recovered.unmatched {
            let _ = writeln!(out, "  {} · {}", row.reference, row.reason);
        }
    }
    drop(out);
    let warning = Styler::detect_stderr().warning_prefix();
    for message in &report.warnings {
        eprintln!("{warning}: {message}");
    }
    if let Some(error) = &report.error {
        eprintln!("{COMMAND_NAME}: {}", error.message);
    }
}
