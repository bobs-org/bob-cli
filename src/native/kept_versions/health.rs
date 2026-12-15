//! Store health for `bob ref doctor`: damaged versions, leftover staging
//! folders, and missing vault Git rules.

use std::{fs, path::Path};

use super::{
    forward,
    layout::{is_staging, Layout},
    read::{read_store, KeptVersion, TextState},
};

/// Kept versions that no current note claims, as the subject's history
/// decides. Only the legacy prose store resolves subjects so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unresolved {
    pub(crate) unattached: Vec<String>,
    pub(crate) ambiguous: Vec<(String, Vec<String>)>,
}

/// What `bob ref doctor` reports about one layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StoreHealth {
    /// Every version, when the store could be read at all.
    pub(super) versions: Option<Vec<KeptVersion>>,
    /// Interrupted publishes: `.tmp` folders, vault-relative.
    pub(super) staging: Vec<String>,
}

impl StoreHealth {
    pub(super) fn damaged(&self) -> Vec<&KeptVersion> {
        let mut damaged = self
            .versions
            .iter()
            .flatten()
            .filter(|version| version.text == TextState::Damaged)
            .collect::<Vec<_>>();
        damaged.sort_by(|left, right| {
            (&left.id, &left.directory).cmp(&(&right.id, &right.directory))
        });
        damaged
    }
}

pub(super) fn inspect(bob_dir: &Path, layout: Layout) -> StoreHealth {
    let mut staging = Vec::new();
    let mut stack = vec![bob_dir.join(layout.root())];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let staging_name = match layout {
                // The legacy store has always counted every `.tmp` folder.
                Layout::Prose => name.ends_with(".tmp"),
                Layout::Notes => is_staging(&name),
            };
            if kind.is_dir() && staging_name {
                let relative = path.strip_prefix(bob_dir).unwrap_or(&path);
                staging.push(forward(relative));
            } else if kind.is_dir() {
                stack.push(path);
            }
        }
    }
    staging.sort();
    StoreHealth {
        versions: read_store(bob_dir, layout).ok(),
        staging,
    }
}

/// Add `bob ref doctor` warnings for both layouts. The prose rows keep
/// their exact wording and order; the notes layout reports why each
/// damaged version is damaged, and asks for its Git rules once it exists.
pub(crate) fn append_doctor_rows(bob_dir: &Path, warnings: &mut Vec<String>) {
    let prose = inspect(bob_dir, Layout::Prose);
    let unresolved = prose
        .versions
        .as_deref()
        .map(|versions| {
            crate::native::prose::snapshots::unresolved(bob_dir, versions)
        })
        .unwrap_or_default();
    let label = Layout::Prose.doctor_label();
    let damaged = prose.damaged();
    if !damaged.is_empty() {
        warnings.push(format!(
            "{label}: {} damaged text version(s): {}",
            damaged.len(),
            damaged
                .iter()
                .map(|version| version.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !unresolved.unattached.is_empty() {
        warnings.push(format!(
            "{label}: {} unattached version(s): {}",
            unresolved.unattached.len(),
            unresolved.unattached.join(", ")
        ));
    }
    if !unresolved.ambiguous.is_empty() {
        warnings.push(format!(
            "{label}: {} ambiguous version(s): {}",
            unresolved.ambiguous.len(),
            unresolved
                .ambiguous
                .iter()
                .map(|(id, paths)| format!("{id} → {}", paths.join(" / ")))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    push_staging(label, &prose.staging, warnings);
    push_rules(bob_dir, Layout::Prose, warnings);

    let notes = inspect(bob_dir, Layout::Notes);
    let label = Layout::Notes.doctor_label();
    let damaged = notes.damaged();
    if !damaged.is_empty() {
        warnings.push(format!(
            "{label}: {} damaged version(s): {}",
            damaged.len(),
            damaged
                .iter()
                .map(|version| {
                    let folder = version
                        .directory
                        .strip_prefix(bob_dir)
                        .unwrap_or(&version.directory);
                    format!(
                        "{} ({})",
                        forward(folder),
                        version.damage.as_deref().unwrap_or("damaged")
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if notes.versions.is_none() {
        warnings.push(format!(
            "{label}: {} could not be read",
            Layout::Notes.root()
        ));
    }
    push_staging(label, &notes.staging, warnings);
    if bob_dir.join(Layout::Notes.root()).exists() {
        push_rules(bob_dir, Layout::Notes, warnings);
    }
}

fn push_staging(label: &str, staging: &[String], warnings: &mut Vec<String>) {
    if !staging.is_empty() {
        warnings.push(format!(
            "{label}: {} leftover staging folder(s): {}",
            staging.len(),
            staging.join(", ")
        ));
    }
}

fn push_rules(bob_dir: &Path, layout: Layout, warnings: &mut Vec<String>) {
    let label = layout.doctor_label();
    warnings.extend(
        missing_git_rules(bob_dir, layout)
            .into_iter()
            .map(|warning| format!("{label}: {warning}")),
    );
}

/// The vault Git rules that are missing, each naming the exact line to add.
/// Without them a version stays on this host or its text changes in Git.
pub(crate) fn missing_git_rules(bob_dir: &Path, layout: Layout) -> Vec<String> {
    let has_line = |file: &str, rule: &str| {
        fs::read_to_string(bob_dir.join(file)).is_ok_and(|contents| {
            contents.lines().any(|line| line.trim() == rule)
        })
    };
    layout
        .git_rules()
        .into_iter()
        .filter(|(file, rule)| !has_line(file, rule))
        .map(|(file, rule)| format!("missing vault {file} line `{rule}`"))
        .collect()
}
