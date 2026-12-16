//! Keep-first for `bob ref create`: before an eligible vault note prints,
//! keep the exact text the print just read as a version.
//!
//! The set is the projection's own content reads
//! ([`printed_source_set`]), never a second read, so the version and the
//! PDF agree by construction. An album, a track page, or a record keeps its
//! album's bundle. When the latest kept version already holds everything
//! this print read, nothing new is kept and that version is named. Prose
//! keeps its legacy store through its own hook, and refused kinds keep
//! nothing.

use std::path::Path;

use super::{
    captured_after, commit_message, content_key, frozen_from_set, plan,
};
use crate::native::{
    highlights_ref::note_snapshot::{
        printed_source_set, SnapshotPlan, SourceLoader, SourceStore,
    },
    kept_versions::{
        self, sha256_hex, FileRole, KeptFile, Layout, SnapshotMode,
        SourceFile as KeptSource, SubjectKind,
    },
    prose::{SyncState, VaultGit},
    snapshots::{
        eligibility::{self, Eligible, Refusal},
        history,
    },
};

/// What keeping a print's text did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrintedState {
    /// A dry run: this version would be kept.
    Planned,
    /// This run kept the version.
    Kept,
    /// The latest version already holds the text this print read.
    AlreadyKept,
}

impl PrintedState {
    /// The verb `snapshot: <verb> vN (<dir>)` prints.
    pub(crate) const fn verb(self) -> &'static str {
        match self {
            Self::Planned => "would keep",
            Self::Kept => "kept",
            Self::AlreadyKept => "already kept",
        }
    }
}

/// The version a print's text is kept as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrintedKeep {
    pub(crate) state: PrintedState,
    pub(crate) ordinal: usize,
    /// The version's folder, vault-relative, for people to read.
    pub(crate) directory: String,
    pub(crate) warnings: Vec<String>,
}

/// Keep the text `printed` was just projected from, reading nothing again.
/// `None` when the note keeps no version here: prose has its own hook, and
/// a refused kind keeps nothing. A failure is the caller's warning; the
/// print goes on.
pub(crate) fn keep_printed<L: SourceLoader>(
    bob_dir: &Path,
    store: &mut SourceStore<L>,
    printed: &SnapshotPlan,
    dry_run: bool,
) -> Option<Result<PrintedKeep, String>> {
    let relative = Path::new(&printed.note.identity.vault_relative_path);
    let eligible = match eligibility::classify(store, bob_dir, relative) {
        Ok(eligible) if eligible.kind != SubjectKind::Prose => eligible,
        Ok(_) | Err(Refusal::NotEligible { .. }) => return None,
        Err(refusal) => return Some(Err(refusal.message())),
    };
    Some(keep(bob_dir, &eligible, store, printed, dry_run))
}

fn keep<L: SourceLoader>(
    bob_dir: &Path,
    eligible: &Eligible,
    store: &mut SourceStore<L>,
    printed: &SnapshotPlan,
    dry_run: bool,
) -> Result<PrintedKeep, String> {
    let set = printed_source_set(store, printed)
        .map_err(|error| error.to_string())?;
    if set.note.identity.vault_relative_path != eligible.subject {
        return Err(format!(
            "{} printed under {}, not its subject {}",
            eligible.target,
            set.note.identity.vault_relative_path,
            eligible.subject
        ));
    }
    let frozen = frozen_from_set(eligible, &set);
    let lock = if dry_run {
        None
    } else {
        Some(
            kept_versions::lock_subject(
                bob_dir,
                frozen.layout,
                &eligible.subject,
            )
            .map_err(|error| error.to_string())?,
        )
    };
    let history = history::for_subject(bob_dir, eligible)?;
    let shown = |layout: Option<Layout>, id: &str| {
        layout
            .unwrap_or(frozen.layout)
            .shown_directory(&eligible.subject, id)
    };
    if let Some(latest) = history
        .latest_kept()
        .filter(|latest| holds_print(&latest.files, &frozen.files))
    {
        return Ok(PrintedKeep {
            state: PrintedState::AlreadyKept,
            ordinal: latest.ordinal,
            directory: shown(latest.store, &latest.id),
            warnings: Vec::new(),
        });
    }

    let captured =
        captured_after(bob_dir, frozen.layout, &history, &frozen.digest);
    let planned =
        plan(eligible, &frozen, captured, None, SnapshotMode::Reading)?;
    let row = planned.row(&history, &frozen);
    if dry_run {
        return Ok(PrintedKeep {
            state: PrintedState::Planned,
            ordinal: row.ordinal,
            directory: shown(None, &row.id),
            warnings: Vec::new(),
        });
    }
    let mut warnings = Vec::new();
    let git = VaultGit::inspect_store(bob_dir, frozen.layout, &mut warnings);
    let published = planned.publish(bob_dir)?;
    drop(lock);
    let paths = planned.paths(bob_dir, &published.directory);
    let sync = git.commit_paths(
        &commit_message(&eligible.subject, row.ordinal),
        &paths,
        &mut warnings,
    );
    if sync == SyncState::Pending {
        warnings.push("the next vault sync will commit this snapshot".into());
    }
    Ok(PrintedKeep {
        state: if published.created {
            PrintedState::Kept
        } else {
            PrintedState::AlreadyKept
        },
        ordinal: row.ordinal,
        directory: shown(None, &row.id),
        warnings,
    })
}

/// Whether a kept version already holds a print's text: every file the
/// print read is kept with the same bytes, and the print read every file a
/// reprint of the version must read (the subject, and for an album its
/// records and story note). A kept embed the print left out is fine, as the
/// post-render check allows.
fn holds_print(kept: &[KeptFile], printed: &[KeptSource]) -> bool {
    let kept_text = content_key(
        kept.iter()
            .map(|file| (file.role, file.path.as_str(), file.sha256.clone())),
    );
    let printed = content_key(printed.iter().map(|file| {
        (file.role, file.path.as_str(), Some(sha256_hex(&file.bytes)))
    }));
    let must_read = content_key(
        kept.iter()
            .filter(|file| file.role != FileRole::Embed)
            .map(|file| (file.role, file.path.as_str(), None)),
    );
    printed
        .iter()
        .all(|(path, sha256)| kept_text.get(path) == Some(sha256))
        && must_read.keys().all(|path| printed.contains_key(path))
}

#[cfg(test)]
mod tests;
