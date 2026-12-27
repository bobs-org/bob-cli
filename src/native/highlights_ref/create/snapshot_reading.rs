//! Reading copies printed from kept versions.
//!
//! [`create_snapshot_reading_copy`] prints one page of one kept version
//! through the ordinary vault-note renderer and Highlights intake. A
//! notes-layout version prints from a kept-universe store: every content
//! read is served from the kept files, the projection never walks the live
//! album, and the post-render check proves the print read exactly the kept
//! text before anything is filed. A legacy prose version keeps only the
//! note's own text, so it seeds that text and reads its embeds live, as
//! prose reading copies always have; [`create_prose_reading_copy`] is that
//! route, unchanged.
//!
//! Choosing the version, the duplicate check, and the per-copy lock belong
//! to the caller ([`crate::native::snapshots::reading_copy`] and
//! `bob prose snapshot`). This seam only accepts immutable kept bytes.

use std::{
    fs,
    path::{Component, Path},
};

use super::super::{note_snapshot, CommandError, Config};
use super::{
    create_vault_note_route_with_outcome, missing_parent_error,
    open_snapshot_store, project_vault_note, snapshot_warnings, CaptureOutcome,
    CreateOptions, NotePrintOptions, DEFAULT_STATUS,
};
use crate::native::env as bob_env;

/// What one reading-copy request did. `state` is `would_file`, `filed`,
/// `queued`, or `failed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotReadingResult {
    pub(crate) state: &'static str,
    pub(crate) reference: Option<String>,
    /// Where the reading task is, or would go: its `block_id` is null
    /// until the task exists.
    pub(crate) task: Option<serde_json::Value>,
    pub(crate) error: Option<SnapshotReadingError>,
    /// Why the task isn't going to the newest reading's home, and in a
    /// preview, what the PDF will be missing.
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapshotReadingError {
    pub(crate) code: String,
    pub(crate) message: String,
}

/// The kept text a reading copy prints from.
#[derive(Debug, Clone, Copy)]
pub(crate) enum KeptText<'a> {
    /// A legacy prose version: only the note's own bytes were kept, and
    /// anything it embeds reads live.
    Prose { bytes: &'a [u8] },
    /// A notes-layout version: every content read comes from `files`, and
    /// the print is filed only when it read exactly them.
    Files {
        files: &'a [note_snapshot::SourceFile],
        /// The album family's `bob-album-edition-v1` digest, as opposed to
        /// a single note's SHA-256.
        album: bool,
        /// The version digest every reading copy of it records.
        digest: &'a str,
    },
}

/// One reading copy to print: a kept version, the page, and its options.
#[derive(Debug, Clone, Copy)]
pub(crate) struct KeptPrint<'a> {
    pub(crate) text: KeptText<'a>,
    /// The page to print, vault-relative: the subject, or a track page or
    /// record of the subject's album.
    pub(crate) target: &'a Path,
    pub(crate) options: NotePrintOptions,
}

/// Print an archived prose version through the existing vault-note renderer
/// and Highlights intake. The caller owns version selection and the
/// per-version lock; this seam only accepts immutable archived bytes.
/// `readings` are the note's reading copies, in capture order.
pub(crate) fn create_prose_reading_copy(
    bob_dir: &Path,
    note_path: &Path,
    bytes: &[u8],
    parent_input: Option<&str>,
    readings: &[String],
    dry_run: bool,
) -> SnapshotReadingResult {
    create_snapshot_reading_copy(
        bob_dir,
        &KeptPrint {
            text: KeptText::Prose { bytes },
            target: note_path,
            options: NotePrintOptions::default(),
        },
        parent_input,
        readings,
        dry_run,
    )
}

/// Print `print.target` from a kept version and file the copy through
/// Highlights intake, or, with `dry_run`, project it and say where its task
/// would go. `readings` are the target's earlier reading copies, in capture
/// order: the newest one's task home is the default parent.
///
/// A notes-layout version is projected from its kept files alone and then
/// checked: a print that read anything the version never kept, or kept
/// bytes it then changed, fails with `outside-kept-set` or
/// `source-mismatch` and files nothing.
pub(crate) fn create_snapshot_reading_copy(
    bob_dir: &Path,
    print: &KeptPrint<'_>,
    parent_input: Option<&str>,
    readings: &[String],
    dry_run: bool,
) -> SnapshotReadingResult {
    let config = Config::for_vault(bob_dir);
    let opened = match print.text {
        KeptText::Prose { bytes } => open_prose(&config, print.target, bytes),
        KeptText::Files { files, .. } => {
            open_kept(&config, print.target, files)
        }
    };
    let (mut store, note) = match opened {
        Ok(opened) => opened,
        Err(error) => return reading_failed(error.code, error.message),
    };
    let check = match print.text {
        KeptText::Prose { .. } => None,
        KeptText::Files {
            files,
            album,
            digest,
        } => Some(KeptCheck {
            files,
            album,
            digest,
        }),
    };
    let hidden = HiddenNotes::for_print(&note, print);

    let mut parent_warning = None;
    let (resolved_parent, parent_default_reason) = if let Some(input) =
        parent_input
    {
        match crate::native::parent_notes::resolve_parent(
            &config.bob_dir,
            input,
        ) {
            Ok(parent) => (Some(parent), None),
            Err(error) => {
                return reading_failed("invalid_parent", error.message());
            }
        }
    } else {
        let latest = latest_reading_parent(&config, readings);
        let sticky = latest.as_ref().and_then(|(path, reason)| {
            crate::native::parent_notes::resolve_parent(&config.bob_dir, path)
                .ok()
                .map(|parent| (parent, Some(reason.clone())))
        });
        if let Some((parent, reason)) = sticky {
            (Some(parent), reason)
        } else {
            match note_snapshot::default_parent(&mut store, &note) {
                Some(default) => {
                    parent_warning = latest.map(|(path, _)| {
                        format!(
                            "{path} held the last reading task but can't take \
                             another; this one goes to {}.md",
                            default.resolved.route
                        )
                    });
                    (Some(default.resolved), Some(default.reason))
                }
                None => {
                    return reading_failed(
                        "missing_parent",
                        missing_parent_error().message,
                    );
                }
            }
        }
    };
    let parent = resolved_parent
        .as_ref()
        .expect("parent resolution returned a parent");
    let parent_route = parent.route.clone();
    let planned_task = serde_json::json!({
        "note": format!("{parent_route}.md"),
        "block_id": null,
    });
    let keep_intake_reason = match super::super::intake::ingest_on_create() {
        Ok((true, _)) => None,
        Ok((false, reason)) => Some(reason.to_string()),
        Err(error) => {
            return reading_failed("intake_config", error.message);
        }
    };
    let options = CreateOptions {
        audio: None,
        author: None,
        closed: print.options.closed,
        dry_run,
        show_hidden: print.options.show_hidden,
        force: Some(super::super::force::ForceMode::Reread),
        html: None,
        include_id: false,
        json: true,
        quiet: true,
        keep_intake_reason,
        listen: false,
        name: None,
        no_audio: false,
        output: None,
        plain: false,
        parent: parent_route,
        parent_default_reason,
        resolved_parent,
        published: None,
        sections: Vec::new(),
        ref_type: None,
        status: DEFAULT_STATUS.to_string(),
        explicit_status: None,
        title: None,
        capture: CaptureOutcome::Fresh,
        book_birth: None,
        keep_intake: false,
        // A reading copy files its reading task now, through the create
        // route: one clock sample per copy.
        birth_minute: Some(bob_env::current_datetime()),
        producer: None,
        relate_to: None,
    };
    let display_path = note.display_path.clone();
    if dry_run {
        // A preview reports where the task would go and whether the text
        // prints, never the copy's name, so it stops before naming one.
        let projected = project_vault_note(
            &config,
            &mut store,
            note,
            &options,
            bob_env::current_datetime().date(),
        )
        .and_then(|mut snapshot| {
            if let Some(check) = &check {
                check.verify(&store, &snapshot)?;
            }
            note_snapshot::assets::prepare(&mut snapshot)
                .map_err(CommandError::new)?;
            Ok(snapshot_warnings(&snapshot, &snapshot.projected_markdown))
        });
        let mut result = match projected {
            Ok(warnings) => SnapshotReadingResult {
                task: Some(planned_task),
                warnings,
                ..reading_planned()
            },
            Err(error) => reading_command_failed(error),
        };
        result.warnings.splice(0..0, parent_warning);
        result.warnings.extend(hidden.warning(&store));
        return result;
    }
    let mut scratch = match super::super::ScratchDir::create("prose-reading") {
        Ok(scratch) => scratch,
        Err(error) => return reading_failed("scratch_failed", error.message),
    };
    let verify = |store: &note_snapshot::SourceStore,
                  snapshot: &note_snapshot::SnapshotPlan|
     -> super::Result<()> {
        match &check {
            Some(check) => check.verify(store, snapshot),
            None => Ok(()),
        }
    };
    let mut result = match create_vault_note_route_with_outcome(
        &config,
        &mut store,
        note,
        &mut scratch,
        &options,
        None,
        &display_path,
        Some(readings),
        super::super::queued_names::QueuedNames::Reserve,
        Some(&verify),
    ) {
        Ok(Some(outcome)) => reading_result(&config, outcome),
        Ok(None) => reading_planned(),
        Err(error) => reading_command_failed(error),
    };
    if result.state == "would_file" {
        result.task = Some(planned_task);
    }
    result.warnings.extend(parent_warning);
    result.warnings.extend(hidden.warning(&store));
    result
}

/// A legacy prose version: a live store with the archived text seeded at
/// the note's canonical path.
fn open_prose(
    config: &Config,
    note_path: &Path,
    bytes: &[u8],
) -> Result<
    (note_snapshot::SourceStore, note_snapshot::ClassifiedNote),
    SnapshotReadingError,
> {
    let mut store = open_snapshot_store(config)
        .map_err(|error| refusal("source_unavailable", error.message))?;
    if !is_vault_relative(note_path) {
        return Err(refusal(
            "invalid_note_path",
            "archived prose note path must be vault-relative",
        ));
    }
    let canonical =
        fs::canonicalize(config.bob_dir.join(note_path)).map_err(|error| {
            refusal(
                "note_unavailable",
                format!("resolve prose note {}: {error}", note_path.display()),
            )
        })?;
    let Some(identity) =
        note_snapshot::source_identity(store.vault_root(), &canonical)
    else {
        return Err(refusal(
            "note_outside_vault",
            format!("{} is not a vault note", note_path.display()),
        ));
    };
    match std::str::from_utf8(bytes) {
        Ok(text) if crate::native::prose::is_prose_note(note_path, text) => {}
        Ok(_) => {
            return Err(refusal(
                "not_prose",
                format!("{} is not a prose note", note_path.display()),
            ));
        }
        Err(error) => {
            return Err(refusal(
                "archived_text_invalid",
                format!("archived prose text is not UTF-8: {error}"),
            ));
        }
    }
    let note = note_snapshot::ClassifiedNote {
        display_path: forward(note_path),
        canonical_path: canonical.clone(),
        identity,
        kind: note_snapshot::NoteKind::Prose,
    };
    store.seed_canonical(&canonical, bytes);
    Ok((store, note))
}

/// A notes-layout version: a kept-universe store over its files, and the
/// target classified from its kept bytes. A track page is never kept, so it
/// is classified live; its album and records still come from the kept set.
fn open_kept(
    config: &Config,
    target: &Path,
    files: &[note_snapshot::SourceFile],
) -> Result<
    (note_snapshot::SourceStore, note_snapshot::ClassifiedNote),
    SnapshotReadingError,
> {
    if !is_vault_relative(target) {
        return Err(refusal(
            "invalid_note_path",
            "a reading copy's target must be vault-relative",
        ));
    }
    let mut store = note_snapshot::SourceStore::from_kept(
        &config.bob_dir,
        files,
    )
    .map_err(|error| {
        refusal("source_unavailable", format!("open the kept text: {error}"))
    })?;
    let display = forward(target);
    let unavailable = || {
        refusal(
            "note_unavailable",
            format!(
                "{display} is neither kept in this version nor a vault note"
            ),
        )
    };
    let note = if files.iter().any(|file| file.path == display) {
        store.kept_note(&display).map_err(|_| unavailable())?
    } else {
        let canonical = store
            .vault_root()
            .join(target)
            .canonicalize()
            .map_err(|_| unavailable())?;
        note_snapshot::classify_member_note(&mut store, &canonical, &display)
            .map_err(|_| unavailable())?
    };
    Ok((store, note))
}

fn refusal(
    code: impl Into<String>,
    message: impl Into<String>,
) -> SnapshotReadingError {
    SnapshotReadingError {
        code: code.into(),
        message: message.into(),
    }
}

fn is_vault_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The post-render check of a notes-layout version.
struct KeptCheck<'a> {
    files: &'a [note_snapshot::SourceFile],
    album: bool,
    digest: &'a str,
}

impl KeptCheck<'_> {
    /// The projection read exactly the kept files, and the digest it
    /// recorded is the version's.
    fn verify(
        &self,
        store: &note_snapshot::SourceStore,
        snapshot: &note_snapshot::SnapshotPlan,
    ) -> super::Result<()> {
        let checked = if self.album {
            note_snapshot::verify_album_rendered_from(
                self.files,
                self.digest,
                store,
            )
        } else {
            note_snapshot::verify_note_rendered_from(
                self.files,
                self.digest,
                store,
            )
        };
        let checked = checked.and_then(|()| {
            if snapshot.source_digest == self.digest {
                Ok(())
            } else {
                Err(note_snapshot::RenderedFromError::DigestMismatch {
                    expected: self.digest.to_string(),
                    printed: snapshot.source_digest.clone(),
                })
            }
        });
        checked.map_err(|error| {
            CommandError::new(format!("nothing filed: {error}"))
                .with_code(error.code())
        })
    }
}

/// `#hide` notes that print anyway: until Bob hides them on ordinary,
/// notebook, area, and project prints, a print of one of those says how
/// many it shows.
struct HiddenNotes {
    label: Option<&'static str>,
}

impl HiddenNotes {
    fn for_print(
        note: &note_snapshot::ClassifiedNote,
        print: &KeptPrint<'_>,
    ) -> Self {
        use note_snapshot::NoteKind;
        let label = match (&print.text, note.kind) {
            _ if print.options.show_hidden => None,
            (KeptText::Prose { .. }, _) => None,
            (KeptText::Files { files, .. }, NoteKind::Ordinary) => {
                let notebook = files
                    .iter()
                    .find(|file| file.path == note.identity.vault_relative_path)
                    .is_some_and(|file| {
                        let text = String::from_utf8_lossy(&file.bytes);
                        crate::native::projects::parse_frontmatter(&text)
                            .as_ref()
                            .is_some_and(
                                crate::native::projects::frontmatter_is_notebook,
                            )
                    });
                Some(if notebook { "notebook" } else { "note" })
            }
            (KeptText::Files { .. }, NoteKind::Area) => Some("area"),
            (
                KeptText::Files { .. },
                NoteKind::Project | NoteKind::TerminalProject,
            ) => Some("project"),
            _ => None,
        };
        Self { label }
    }

    /// The warning, counted over every note the print read for content.
    fn warning(&self, store: &note_snapshot::SourceStore) -> Option<String> {
        let label = self.label?;
        let count = store
            .content_sources()
            .iter()
            .map(|file| {
                crate::native::markdown::hidden_notes::strip_hidden_notes(
                    &String::from_utf8_lossy(&file.bytes),
                )
                .hidden
            })
            .sum::<usize>();
        (count > 0).then(|| {
            let notes = if count == 1 { "note" } else { "notes" };
            format!(
                "{count} #hide {notes} will print: Bob doesn't hide notes \
                 on {label} prints yet"
            )
        })
    }
}

fn reading_planned() -> SnapshotReadingResult {
    SnapshotReadingResult {
        state: "would_file",
        reference: None,
        task: None,
        error: None,
        warnings: Vec::new(),
    }
}

pub(crate) fn reading_failed(
    code: impl Into<String>,
    message: impl Into<String>,
) -> SnapshotReadingResult {
    SnapshotReadingResult {
        state: "failed",
        reference: None,
        task: None,
        error: Some(SnapshotReadingError {
            code: code.into(),
            message: message.into(),
        }),
        warnings: Vec::new(),
    }
}

fn reading_command_failed(error: CommandError) -> SnapshotReadingResult {
    reading_failed(error.code.unwrap_or("reading_copy_failed"), error.message)
}

fn reading_result(
    config: &Config,
    outcome: super::super::intake::IntakeOutcome,
) -> SnapshotReadingResult {
    use super::super::intake::IntakeOutcome;
    match outcome {
        IntakeOutcome::Ingested {
            note,
            task_destination,
            task_block_id,
            task_queued,
            ..
        } => SnapshotReadingResult {
            state: "filed",
            reference: Some(path_in_vault(config, &note)),
            task: task_destination.zip(task_block_id).map(
                |(note, block_id)| {
                    let mut task = serde_json::json!({
                        "note": path_in_vault(config, &note),
                        "block_id": block_id,
                    });
                    if task_queued {
                        task["queued"] = true.into();
                    }
                    task
                },
            ),
            error: None,
            warnings: Vec::new(),
        },
        IntakeOutcome::Queued { path, .. } => SnapshotReadingResult {
            state: "queued",
            reference: Some(path_in_vault(config, &path)),
            task: None,
            error: None,
            warnings: Vec::new(),
        },
        IntakeOutcome::Kept { .. } => SnapshotReadingResult {
            state: "queued",
            reference: None,
            task: None,
            error: None,
            warnings: Vec::new(),
        },
        IntakeOutcome::WouldKeep { .. } | IntakeOutcome::WouldIngest { .. } => {
            reading_planned()
        }
        IntakeOutcome::Incomplete { error } => {
            reading_failed("intake_incomplete", error)
        }
    }
}

fn path_in_vault(config: &Config, path: &Path) -> String {
    path.strip_prefix(&config.bob_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Where the newest of `readings` keeps its task, as a path and a reason.
/// A reference's `parent:` always names the note that holds its reading
/// task, so this reads one reference, never the whole library.
///
/// A reference with its own PDF is never superseded, and bob prints every
/// reading copy with one, so a note without a PDF is an older capture that
/// says nothing about where tasks go now.
fn latest_reading_parent(
    config: &Config,
    readings: &[String],
) -> Option<(String, String)> {
    use crate::native::ref_library::{bare_parent_name, ParsedFrontmatter};
    readings.iter().rev().find_map(|reading| {
        let contents = fs::read_to_string(config.bob_dir.join(reading)).ok()?;
        let (frontmatter, _) =
            super::super::frontmatter::split_frontmatter(&contents)?;
        let front = ParsedFrontmatter::parse(&frontmatter);
        front
            .get_str("source_pdf")
            .filter(|pdf| !pdf.trim().is_empty())?;
        let parent = front
            .get_all("parent")
            .iter()
            .find_map(|value| bare_parent_name(value))?;
        let path = format!("{}.md", parent.trim_end_matches(".md"));
        Some((path.clone(), format!("newest reading's task in {path}")))
    })
}

#[cfg(test)]
mod tests;
