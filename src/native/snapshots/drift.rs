//! Live drift: how the live note differs from its latest kept version,
//! overall and for each print target.
//!
//! "Changed" compares the whole source set, never the digest alone: every
//! file the latest version kept is read again, so an embed edited under an
//! unchanged note is a change, and an album's records come from its live
//! edition, so an added or removed record is one too. Drift never re-runs
//! the print projection; that is a keep's job. A track or record
//! target compares only its own content set (the album note plus the
//! records in the target's scope, from each edition's own track model), so
//! editing an unrelated record leaves "Close unchanged since v6" true.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    eligibility::route_of,
    history::{member_changes, MemberChanges, SubjectHistory, VersionRow},
    measure,
};
use crate::native::{
    env as bob_env,
    highlights_ref::note_snapshot::{
        album::{load_album_edition, load_live_album_edition, AlbumEdition},
        source_set::SavedNoteLoader,
        target_sources, ContentRole, SourceFile, SourceStore,
    },
    kept_versions::{sha256_hex, FileRole, KeptFile, SubjectKind},
    saved_note,
};

/// The live note against its latest kept version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Live {
    /// The live source set differs from the latest version's, or there is
    /// no kept version yet.
    pub(crate) changed: bool,
    /// The live measure minus the latest version's, in the same unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) measure_delta: Option<i64>,
    /// Album family: record changes since the latest version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) members: Option<MemberChanges>,
    /// Each print target by route.
    pub(crate) targets: BTreeMap<String, TargetDrift>,
}

/// One print target against the kept versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TargetDrift {
    /// The target's live content set differs from the latest version's.
    pub(crate) changed: bool,
    /// The oldest version from which every version through the latest, and
    /// the live note, hold this target's content set unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unchanged_since: Option<String>,
}

/// The live note as drift reads it: every file the latest version kept,
/// read again, and for an album its live edition.
struct LiveSet {
    /// Each file's live digest, the subject keyed by its role. A kept file
    /// that can no longer be read is absent, which is a change.
    scope: Scope,
    subject: Vec<u8>,
    /// Album family: each live record's digest by vault path.
    members: BTreeMap<String, String>,
    /// Album family: the live edition the target scopes come from.
    edition: Option<AlbumEdition>,
}

/// A content set: each file's digest by path, with the subject keyed by
/// its role so a renamed note with the same bytes compares equal.
type Scope = BTreeMap<String, String>;

const SUBJECT_KEY: &str = "\u{0}subject";

/// Drift for a subject's live note and each of `targets` (routes). `None`
/// when the subject is not in the vault or can't be read.
pub(crate) fn live(
    bob_dir: &Path,
    history: &SubjectHistory,
    targets: &BTreeSet<String>,
) -> Option<Live> {
    if !bob_dir.join(&history.subject).is_file() {
        return None;
    }
    let kept = history
        .versions
        .iter()
        .filter(|row| row.is_kept())
        .collect::<Vec<_>>();
    let Some(latest) = kept.last() else {
        return Some(Live {
            changed: true,
            measure_delta: None,
            members: None,
            targets: targets
                .iter()
                .map(|target| {
                    (
                        target.clone(),
                        TargetDrift {
                            changed: true,
                            unchanged_since: None,
                        },
                    )
                })
                .collect(),
        });
    };
    let album = history.kind == SubjectKind::Album;
    let live = read_live(bob_dir, history, latest, album)?;
    let changed = scope_of_kept(&latest.files) != live.scope;
    let now = measure::measure(history.kind, &live.subject, live.members.len());
    let measure_delta = latest
        .measure
        .filter(|kept| kept.unit == now.unit)
        .map(|kept| now.value as i64 - kept.value as i64);
    let members = album.then(|| {
        member_changes(
            &super::history::member_digests(&latest.files),
            &live.members,
        )
    });
    let mut scopes = Scopes::new(bob_dir, route_of(&history.subject), album);
    let targets = targets
        .iter()
        .map(|target| {
            let drift = target_drift(&mut scopes, &kept, &live, target);
            (target.clone(), drift)
        })
        .collect();
    Some(Live {
        changed,
        measure_delta,
        members,
        targets,
    })
}

/// The kept versions older than `version`, newest first, that hold the
/// same content for `target` (a route) as `version` does, up to the first
/// that differs. `version` itself need not be in the history yet: a
/// version about to be kept is newer than every kept one. A single note's
/// content is its whole source set; an album target's is the album note
/// plus the records in its scope, from each version's own track model.
pub(crate) fn unchanged_target_run<'h>(
    bob_dir: &Path,
    history: &'h SubjectHistory,
    version: &VersionRow,
    target: &str,
) -> Vec<&'h VersionRow> {
    let album = history.kind == SubjectKind::Album
        || version
            .files
            .iter()
            .any(|file| file.role == FileRole::Member);
    let mut scopes = Scopes::new(bob_dir, route_of(&history.subject), album);
    let Some(wanted) = scopes.files(&version.files, target) else {
        return Vec::new();
    };
    let older =
        match history.versions.iter().position(|row| row.id == version.id) {
            Some(index) => &history.versions[..index],
            None => &history.versions[..],
        };
    let mut run = Vec::new();
    for (index, row) in older.iter().enumerate().rev() {
        if !row.is_version() {
            continue;
        }
        if !row.is_kept()
            || scopes.version(index, row, target).as_ref() != Some(&wanted)
        {
            break;
        }
        run.push(row);
    }
    run
}

fn target_drift(
    scopes: &mut Scopes<'_>,
    kept: &[&VersionRow],
    live: &LiveSet,
    target: &str,
) -> TargetDrift {
    let Some(now) = scopes.live(live, target) else {
        return TargetDrift {
            changed: true,
            unchanged_since: None,
        };
    };
    let mut unchanged_since = None;
    for (index, row) in kept.iter().enumerate().rev() {
        if scopes.version(index, row, target).as_ref() != Some(&now) {
            break;
        }
        unchanged_since = Some(row.id.clone());
    }
    // The walk starts at the latest version, so the target is unchanged
    // exactly when the latest version already held its live content.
    TargetDrift {
        changed: unchanged_since.is_none(),
        unchanged_since,
    }
}

/// Content sets per target, from each version's own album edition.
struct Scopes<'a> {
    bob_dir: &'a Path,
    vault_root: PathBuf,
    album_route: &'a str,
    album: bool,
    editions: HashMap<usize, Option<AlbumEdition>>,
}

impl<'a> Scopes<'a> {
    fn new(bob_dir: &'a Path, album_route: &'a str, album: bool) -> Self {
        Self {
            bob_dir,
            vault_root: bob_dir
                .canonicalize()
                .unwrap_or_else(|_| bob_dir.to_path_buf()),
            album_route,
            album,
            editions: HashMap::new(),
        }
    }

    fn live(&self, live: &LiveSet, target: &str) -> Option<Scope> {
        if !self.album {
            return Some(live.scope.clone());
        }
        album_scope(live.edition.as_ref()?, target)
    }

    /// One set of kept files' content for `target`, uncached.
    fn files(&self, files: &[KeptFile], target: &str) -> Option<Scope> {
        if !self.album {
            return Some(scope_of_kept(files));
        }
        album_scope(&self.edition(&source_files(files)?)?, target)
    }

    fn version(
        &mut self,
        index: usize,
        row: &VersionRow,
        target: &str,
    ) -> Option<Scope> {
        if !self.album {
            return Some(scope_of_kept(&row.files));
        }
        if !self.editions.contains_key(&index) {
            let files = source_files(&row.files)?;
            let edition = self.edition(&files);
            self.editions.insert(index, edition);
        }
        album_scope(self.editions.get(&index)?.as_ref()?, target)
    }

    fn edition(&self, files: &[SourceFile]) -> Option<AlbumEdition> {
        let mut store = SourceStore::from_kept(&self.vault_root, files).ok()?;
        load_album_edition(
            &mut store,
            self.bob_dir,
            self.album_route,
            bob_env::current_datetime().date(),
            false,
            false,
        )
        .ok()
    }
}

fn album_scope(edition: &AlbumEdition, target: &str) -> Option<Scope> {
    target_sources(edition, &format!("{target}.md")).map(|sources| {
        sources
            .into_iter()
            .map(|source| (source.route, source.sha256))
            .collect()
    })
}

/// Read the live note for drift: the subject at its live path, every other
/// file the latest version kept, and an album's live edition for its
/// records. Each read waits out an editor's in-place save, as a keep's does.
fn read_live(
    bob_dir: &Path,
    history: &SubjectHistory,
    latest: &VersionRow,
    album: bool,
) -> Option<LiveSet> {
    let read = |path: &str| saved_note::read(&bob_dir.join(path)).ok();
    let subject = read(&history.subject)?;
    let mut scope =
        Scope::from([(SUBJECT_KEY.to_string(), sha256_hex(&subject))]);
    let mut members = BTreeMap::new();
    let mut edition = None;
    if album {
        let mut store =
            SourceStore::with_loader(bob_dir, SavedNoteLoader::new()).ok()?;
        let loaded = load_live_album_edition(
            &mut store,
            Path::new(&history.subject),
            bob_env::current_datetime().date(),
        )
        .ok()?;
        // The first source is the album note itself.
        members = loaded
            .sources
            .iter()
            .skip(1)
            .map(|source| {
                (format!("{}.md", source.route), source.sha256.clone())
            })
            .collect();
        scope.extend(members.clone());
        edition = Some(loaded);
    }
    for file in &latest.files {
        let membership = album && file.role == FileRole::Member;
        if file.role == FileRole::Subject || membership {
            continue;
        }
        if let Some(bytes) = read(&file.path) {
            scope.insert(file.path.clone(), sha256_hex(&bytes));
        }
    }
    Some(LiveSet {
        scope,
        subject,
        members,
        edition,
    })
}

fn scope_of_kept(files: &[KeptFile]) -> Scope {
    files
        .iter()
        .filter_map(|file| {
            let key = if file.role == FileRole::Subject {
                SUBJECT_KEY.to_string()
            } else {
                file.path.clone()
            };
            Some((key, file.sha256.clone()?))
        })
        .collect()
}

/// A kept version's files as a kept-universe store seeds them. `None`
/// when any file has no verified bytes.
pub(crate) fn source_files(files: &[KeptFile]) -> Option<Vec<SourceFile>> {
    files
        .iter()
        .map(|file| {
            let role = match file.role {
                FileRole::Subject => ContentRole::Subject,
                FileRole::Member => ContentRole::Member,
                FileRole::Story => ContentRole::Story,
                FileRole::Embed | FileRole::Unknown => ContentRole::Embed,
            };
            Some(SourceFile::new(
                file.path.clone(),
                role,
                file.bytes.clone()?,
            ))
        })
        .collect()
}
