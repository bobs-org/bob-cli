//! Store health for `bob ref doctor`: damaged versions, leftover staging
//! folders, and missing vault Git rules.

use std::{fs, path::Path};

use serde::Serialize;

use super::{
    forward,
    layout::{is_staging, Layout},
    read::{read_store, KeptVersion, TextState},
};

/// Kept versions that no current note claims, as the subject's history
/// decides.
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
    let unresolved = notes
        .versions
        .as_deref()
        .map(|versions| {
            crate::native::snapshots::history::unresolved_notes(
                bob_dir, versions,
            )
        })
        .unwrap_or_default();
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

/// One problem `bob snapshots check` reports. Nothing is ever repaired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Finding {
    pub(crate) store: Layout,
    /// `damaged`, `unattached`, `ambiguous`, `staging`, `missing-git-rule`,
    /// or `unreadable`.
    pub(crate) code: &'static str,
    /// The version or staging folder, or the rule's file, vault-relative.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
    pub(crate) message: String,
}

impl Finding {
    pub(crate) fn store_label(&self) -> &'static str {
        self.store.doctor_label()
    }
}

/// Every problem in both stores: damaged versions, versions no live note
/// claims, interrupted publishes, and missing vault Git rules. A store's
/// rules are checked once the store exists.
pub(crate) fn findings(bob_dir: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for layout in Layout::ALL {
        let health = inspect(bob_dir, layout);
        let folder = |version: &KeptVersion| {
            forward(
                version
                    .directory
                    .strip_prefix(bob_dir)
                    .unwrap_or(&version.directory),
            )
        };
        let Some(versions) = health.versions.as_deref() else {
            findings.push(Finding {
                store: layout,
                code: "unreadable",
                path: Some(layout.root().to_string()),
                message: format!("{} could not be read", layout.root()),
            });
            continue;
        };
        for version in health.damaged() {
            findings.push(Finding {
                store: layout,
                code: "damaged",
                path: Some(folder(version)),
                message: version
                    .damage
                    .clone()
                    .unwrap_or_else(|| "damaged".to_string()),
            });
        }
        let unresolved = match layout {
            Layout::Prose => {
                crate::native::prose::snapshots::unresolved(bob_dir, versions)
            }
            Layout::Notes => {
                crate::native::snapshots::history::unresolved_notes(
                    bob_dir, versions,
                )
            }
        };
        let path_of = |id: &str| {
            versions
                .iter()
                .find(|version| version.id == id)
                .map(&folder)
        };
        for id in &unresolved.unattached {
            findings.push(Finding {
                store: layout,
                code: "unattached",
                path: path_of(id),
                message: format!(
                    "version {id} belongs to no live note: its note moved or was deleted and no single note has its created stamp"
                ),
            });
        }
        for (id, paths) in &unresolved.ambiguous {
            findings.push(Finding {
                store: layout,
                code: "ambiguous",
                path: path_of(id),
                message: format!(
                    "version {id} could belong to {}; they share its created stamp",
                    paths.join(" / ")
                ),
            });
        }
        for staging in &health.staging {
            findings.push(Finding {
                store: layout,
                code: "staging",
                path: Some(staging.clone()),
                message: "an interrupted keep left this half-published folder"
                    .to_string(),
            });
        }
        if bob_dir.join(layout.root()).exists() {
            for (file, rule) in layout.git_rules() {
                let present = fs::read_to_string(bob_dir.join(file)).is_ok_and(
                    |contents| contents.lines().any(|line| line.trim() == rule),
                );
                if !present {
                    findings.push(Finding {
                        store: layout,
                        code: "missing-git-rule",
                        path: Some(file.to_string()),
                        message: format!(
                            "missing vault {file} line `{rule}`; versions stay on this host or change in Git until it is added"
                        ),
                    });
                }
            }
        }
    }
    findings
}
