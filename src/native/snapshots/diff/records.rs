//! The album family's record-level comparison.
//!
//! Records pair by vault path, the way history counts member changes: the
//! same path with new bytes is edited, the same bytes at a new path moved,
//! and anything else added or removed. Rows follow the TO side's edition
//! order, then removed records in FROM's. A track page or record compares
//! only its print target's content set: the album note plus the records
//! in the target's scope, read from each side's own track model.

use std::{
    collections::{HashMap, HashSet},
    io::Write,
};

use serde::Serialize;

use super::{
    refuse, word_delta, write_nested_sections, Failure, Loaded, SideFile,
};
use crate::native::{
    highlights_ref::note_snapshot::{album::AlbumEdition, target_sources},
    prose::diff::{self as prose_diff, SectionDiff},
    snapshots::eligibility::route_of,
    style::Styler,
};

/// The record-level comparison.
#[derive(Debug, Serialize)]
pub(crate) struct RecordsDiff {
    /// `album`, `track`, or `record`: what the comparison covers.
    scope: Scope,
    summary: Summary,
    album: AlbumNote,
    /// Every in-scope record, TO's edition order first, then removed
    /// records in FROM's.
    records: Vec<RecordDiff>,
}

impl RecordsDiff {
    /// The album note or an in-scope record changed.
    pub(super) fn changed(&self) -> bool {
        self.album.state == NoteState::Edited
            || self
                .records
                .iter()
                .any(|record| record.state != RecordState::Unchanged)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Album,
    Track,
    Record,
}

/// Record counts in scope, and how many records changed each way.
#[derive(Debug, Default, Serialize)]
struct Summary {
    from: usize,
    to: usize,
    added: usize,
    edited: usize,
    moved: usize,
    removed: usize,
    unchanged: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum NoteState {
    Edited,
    Unchanged,
}

/// The album note itself.
#[derive(Debug, Serialize)]
struct AlbumNote {
    path: String,
    title: String,
    state: NoteState,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sections: Vec<SectionDiff>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RecordState {
    Added,
    Edited,
    Moved,
    Removed,
    Unchanged,
}

/// One record.
#[derive(Debug, Serialize)]
struct RecordDiff {
    state: RecordState,
    /// The record's path: TO's, or FROM's for a removed record.
    path: String,
    /// A moved record's path in FROM.
    #[serde(skip_serializing_if = "Option::is_none")]
    from_path: Option<String>,
    title: String,
    /// The record's group labels, outline root first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    group: Vec<String>,
    /// An edited record's word totals.
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<Words>,
    /// An edited record's word diff by section, its frontmatter first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sections: Vec<SectionDiff>,
}

#[derive(Debug, Clone, Copy, Serialize)]
struct Words {
    inserted: usize,
    deleted: usize,
}

/// One record on one side.
struct Member<'a> {
    path: String,
    title: &'a str,
    group: &'a [String],
    file: &'a SideFile,
}

/// Compare two album sides, scoped to `target` (a track page or record,
/// vault-relative) when given.
pub(super) fn diff(
    from: &Loaded,
    to: &Loaded,
    target: Option<&str>,
) -> Result<RecordsDiff, Failure> {
    let (Some(from_edition), Some(to_edition)) = (&from.edition, &to.edition)
    else {
        return Err(refuse(
            "album-invalid",
            "an album comparison needs both sides' editions",
        ));
    };
    let (scope, wanted) = match target {
        None => (Scope::Album, None),
        Some(target) => {
            let wanted = scope_routes(&[from_edition, to_edition], target)
                .ok_or_else(|| {
                    refuse(
                        "not-a-target",
                        format!(
                            "{target} is not a page of album {} in either version",
                            from.subject_path
                        ),
                    )
                })?;
            let record = [from_edition, to_edition].iter().any(|edition| {
                edition.members.iter().any(|member| {
                    member.relative_path.to_string_lossy().replace('\\', "/")
                        == target
                })
            });
            let scope = if record { Scope::Record } else { Scope::Track };
            (scope, Some(wanted))
        }
    };
    let before = members(from_edition, from, wanted.as_ref());
    let after = members(to_edition, to, wanted.as_ref());
    let mut summary = Summary {
        from: before.len(),
        to: after.len(),
        ..Summary::default()
    };
    let before_by_path = before
        .iter()
        .map(|member| (member.path.as_str(), member))
        .collect::<HashMap<_, _>>();
    let after_paths = after
        .iter()
        .map(|member| member.path.as_str())
        .collect::<HashSet<_>>();
    // Records that left their path, still free to pair as a move.
    let mut gone = before
        .iter()
        .filter(|member| !after_paths.contains(member.path.as_str()))
        .collect::<Vec<_>>();
    let mut records = Vec::new();
    for member in &after {
        let (state, from_path, sections) =
            match before_by_path.get(member.path.as_str()) {
                Some(old) if old.file.sha256 == member.file.sha256 => {
                    (RecordState::Unchanged, None, Vec::new())
                }
                Some(old) => (
                    RecordState::Edited,
                    None,
                    prose_diff::diff_note_documents(
                        &old.file.text(),
                        &member.file.text(),
                    ),
                ),
                None => match gone
                    .iter()
                    .position(|old| old.file.sha256 == member.file.sha256)
                {
                    Some(index) => {
                        let old = gone.swap_remove(index);
                        (RecordState::Moved, Some(old.path.clone()), Vec::new())
                    }
                    None => (RecordState::Added, None, Vec::new()),
                },
            };
        records.push(record(member, state, from_path, sections));
    }
    // Whatever never paired as a move was removed, in FROM's order.
    let unpaired = gone
        .iter()
        .map(|member| member.path.as_str())
        .collect::<HashSet<_>>();
    records.extend(
        before
            .iter()
            .filter(|member| unpaired.contains(member.path.as_str()))
            .map(|member| {
                record(member, RecordState::Removed, None, Vec::new())
            }),
    );
    for record in &records {
        match record.state {
            RecordState::Added => summary.added += 1,
            RecordState::Edited => summary.edited += 1,
            RecordState::Moved => summary.moved += 1,
            RecordState::Removed => summary.removed += 1,
            RecordState::Unchanged => summary.unchanged += 1,
        }
    }
    let album_edited = from.subject.sha256 != to.subject.sha256;
    let album = AlbumNote {
        path: to.subject_path.clone(),
        title: to_edition.title.clone(),
        state: if album_edited {
            NoteState::Edited
        } else {
            NoteState::Unchanged
        },
        sections: if album_edited {
            prose_diff::diff_note_documents(
                &from.subject.text(),
                &to.subject.text(),
            )
        } else {
            Vec::new()
        },
    };
    Ok(RecordsDiff {
        scope,
        summary,
        album,
        records,
    })
}

/// The member routes a target's content set holds on either side, or
/// `None` when neither edition prints the target.
fn scope_routes(
    editions: &[&AlbumEdition],
    target: &str,
) -> Option<HashSet<String>> {
    let mut routes = HashSet::new();
    let mut known = false;
    for edition in editions {
        if let Some(sources) = target_sources(edition, target) {
            known = true;
            // The first source is the album note itself.
            routes.extend(
                sources
                    .into_iter()
                    .skip(1)
                    .map(|source| source.route.to_lowercase()),
            );
        }
    }
    known.then_some(routes)
}

/// One side's in-scope records in edition order, with their bytes.
fn members<'a>(
    edition: &'a AlbumEdition,
    side: &'a Loaded,
    wanted: Option<&HashSet<String>>,
) -> Vec<Member<'a>> {
    edition
        .members
        .iter()
        .filter(|member| {
            wanted.is_none_or(|routes| {
                routes.contains(&member.route.to_lowercase())
            })
        })
        .filter_map(|member| {
            let path =
                member.relative_path.to_string_lossy().replace('\\', "/");
            let file = side.others.get(&path)?;
            Some(Member {
                path,
                title: member.title.as_str(),
                group: member.group_path.as_slice(),
                file,
            })
        })
        .collect()
}

fn record(
    member: &Member<'_>,
    state: RecordState,
    from_path: Option<String>,
    sections: Vec<SectionDiff>,
) -> RecordDiff {
    let words = (state == RecordState::Edited).then(|| {
        sections.iter().fold(
            Words {
                inserted: 0,
                deleted: 0,
            },
            |words, section| Words {
                inserted: words.inserted + section.words.inserted,
                deleted: words.deleted + section.words.deleted,
            },
        )
    });
    RecordDiff {
        state,
        path: member.path.clone(),
        from_path,
        title: member.title.to_string(),
        group: member.group.to_vec(),
        words,
        sections,
    }
}

/// `1 new · 2 edited · 4 unchanged`, then the album note and each changed
/// record with its word diff.
pub(super) fn write_human(
    out: &mut dyn Write,
    diff: &RecordsDiff,
    styler: &Styler,
) {
    let summary = &diff.summary;
    let mut facts = [
        (summary.added, "new"),
        (summary.edited, "edited"),
        (summary.moved, "moved"),
        (summary.removed, "removed"),
        (summary.unchanged, "unchanged"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, word)| format!("{count} {word}"))
    .collect::<Vec<_>>();
    let records = |count: usize| {
        if count == 1 {
            "1 record".to_string()
        } else {
            format!("{count} records")
        }
    };
    let counts = if summary.from == summary.to {
        records(summary.to)
    } else {
        format!("{} → {}", summary.from, records(summary.to))
    };
    facts.insert(0, counts);
    let scope = match diff.scope {
        Scope::Album => String::new(),
        Scope::Track => "track · ".to_string(),
        Scope::Record => "record · ".to_string(),
    };
    let _ = writeln!(
        out,
        "{}",
        styler.dim(&format!("{scope}{}", facts.join(" · ")))
    );
    if !diff.changed() {
        let _ = writeln!(out, "No changes.");
        return;
    }
    let _ = writeln!(out);
    if diff.album.state == NoteState::Edited {
        let words = word_delta(&diff.album.sections)
            .map(|delta| format!("  {}", styler.dim(&delta)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{} {}  {}{words}",
            styler.yellow("✎"),
            styler.bold(&diff.album.title),
            styler.dim(&format!("album note · {}", route_of(&diff.album.path)))
        );
        write_nested_sections(out, &diff.album.sections, styler);
    }
    for record in &diff.records {
        let mark = match record.state {
            RecordState::Added => styler.green("＋"),
            RecordState::Edited => styler.yellow("✎"),
            RecordState::Moved => styler.cyan("⇄"),
            RecordState::Removed => styler.red("−"),
            RecordState::Unchanged => continue,
        };
        let mut about = route_of(&record.path).to_string();
        if let Some(from_path) = &record.from_path {
            about.push_str(&format!(" (was {})", route_of(from_path)));
        }
        let words = record
            .words
            .filter(|words| words.inserted + words.deleted > 0)
            .map(|words| {
                format!(
                    "  {}",
                    styler.dim(&format!(
                        "+{}  −{}",
                        words.inserted, words.deleted
                    ))
                )
            })
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{mark} {}  {}{words}",
            styler.bold(&record.title),
            styler.dim(&about)
        );
        write_nested_sections(out, &record.sections, styler);
    }
}
