use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::deploy::{DeploymentInfo, DisabledWarningInfo, VaultIgnoreInfo};

pub(super) const COMMAND_NAME: &str = "bob plugins";
pub(super) const REPO_PLUGINS_SUBDIR: &str = "plugins";
pub(super) const VAULT_PLUGINS_SUBDIR: &str = ".obsidian/plugins";
pub(super) const COMMUNITY_PLUGINS_FILE: &str =
    ".obsidian/community-plugins.json";
/// Retired-plugin manifest at the bob-plugins repo root.
pub(super) const RETIRED_PLUGINS_FILE: &str = "retired-plugins.json";
/// Files the repo owns and `bob plugins sync` deploys; never `data.json`.
pub(super) const MANAGED_FILES: &[&str] =
    &["manifest.json", "main.js", "styles.css"];

/// Resolved inputs for a single `bob plugins sync` invocation.
#[derive(Debug)]
pub(super) struct SyncOptions {
    pub(super) repo: PathBuf,
    pub(super) repo_source: RepoSource,
    pub(super) bob_dir: PathBuf,
    pub(super) backup_run_dir: PathBuf,
    pub(super) only: Option<String>,
    pub(super) dry_run: bool,
    pub(super) force: bool,
    pub(super) configured: std::collections::BTreeSet<String>,
    pub(super) config_path: PathBuf,
}

/// Where the plugins repo root came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RepoSource {
    /// Explicit `-r/--repo` flag.
    Flag,
    /// Enclosing bob-plugins checkout containing the cwd.
    EnclosingCheckout,
    /// `BOB_PLUGINS_DIR` environment variable.
    Env,
    /// `~/projects/github/bobs-org/bob-plugins` default.
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SyncReport {
    pub(super) repo: PathBuf,
    pub(super) repo_source: RepoSource,
    pub(super) bob_dir: PathBuf,
    pub(super) backup_run_dir: PathBuf,
    pub(super) plugins: Vec<PluginSync>,
    pub(super) not_configured: Vec<String>,
    pub(super) retired: Vec<RetiredPluginSync>,
    pub(super) issues: Vec<String>,
}

impl SyncReport {
    fn files(&self) -> impl Iterator<Item = &FileSync> {
        self.plugins.iter().flat_map(|plugin| plugin.files.iter())
    }

    pub(super) fn copied(&self) -> usize {
        self.files().filter(|file| file.action.is_copy()).count()
    }

    pub(super) fn skipped(&self) -> usize {
        self.files()
            .filter(|file| file.action == FileAction::SkippedDirty)
            .count()
    }

    pub(super) fn unchanged(&self) -> usize {
        self.files()
            .filter(|file| file.action == FileAction::Unchanged)
            .count()
    }

    pub(super) fn has_backup_paths(&self) -> bool {
        self.files().any(|file| file.backup.is_some())
            || self.retired.iter().any(|plugin| plugin.backup.is_some())
    }

    pub(super) fn has_written_backups(&self) -> bool {
        self.files().any(|file| {
            file.backup.as_ref().is_some_and(|backup| backup.written)
        }) || self.retired.iter().any(|plugin| {
            plugin.backup.as_ref().is_some_and(|backup| backup.written)
        })
    }

    pub(super) fn result(&self, dry_run: bool) -> SyncResult {
        SyncResult {
            ok: true,
            dry_run,
            repo: self.repo.display().to_string(),
            repo_source: self.repo_source,
            bob_dir: self.bob_dir.display().to_string(),
            copied: self.copied(),
            skipped: self.skipped(),
            unchanged: self.unchanged(),
            not_configured: self.not_configured.clone(),
            plugins: self
                .plugins
                .iter()
                .map(|plugin| PluginSyncResult {
                    id: plugin.id.clone(),
                    files: plugin
                        .files
                        .iter()
                        .map(|file| FileSyncResult {
                            name: file.name.clone(),
                            action: file.action,
                            backup: file.backup.as_ref().map(|backup| {
                                backup.path.display().to_string()
                            }),
                        })
                        .collect(),
                    deployment: plugin.deployment.clone(),
                    vault_ignore: plugin.vault_ignore.clone(),
                    disabled_warning: plugin.disabled_warning.clone(),
                    proving_commit: plugin.proving_commit.clone(),
                })
                .collect(),
            retired: self
                .retired
                .iter()
                .map(|plugin| RetiredPluginResult {
                    id: plugin.id.clone(),
                    replaced_by: plugin.replaced_by.clone(),
                    retired: plugin.retired.clone(),
                    folder: plugin.folder,
                    community_plugins: plugin.community_plugins,
                    backup: plugin
                        .backup
                        .as_ref()
                        .map(|backup| backup.path.display().to_string()),
                    listed_in_sync: plugin.listed_in_sync,
                })
                .collect(),
        }
    }

    pub(super) fn issue_summary(&self) -> String {
        self.issues.join("; ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct SyncResult {
    pub(super) ok: bool,
    pub(super) dry_run: bool,
    pub(super) repo: String,
    pub(super) repo_source: RepoSource,
    pub(super) bob_dir: String,
    pub(super) copied: usize,
    pub(super) skipped: usize,
    pub(super) unchanged: usize,
    pub(super) not_configured: Vec<String>,
    pub(super) plugins: Vec<PluginSyncResult>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) retired: Vec<RetiredPluginResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PluginSyncResult {
    pub(super) id: String,
    pub(super) files: Vec<FileSyncResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deployment: Option<DeploymentInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) vault_ignore: Option<VaultIgnoreInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) disabled_warning: Option<DisabledWarningInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) proving_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FileSyncResult {
    pub(super) name: String,
    pub(super) action: FileAction,
    pub(super) backup: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RetiredPluginResult {
    pub(super) id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) replaced_by: Option<String>,
    pub(super) retired: String,
    pub(super) folder: RetiredFolderAction,
    pub(super) community_plugins: RetiredConfigAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) backup: Option<String>,
    pub(super) listed_in_sync: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RetiredPluginSync {
    pub(super) id: String,
    pub(super) replaced_by: Option<String>,
    pub(super) retired: String,
    pub(super) folder: RetiredFolderAction,
    pub(super) community_plugins: RetiredConfigAction,
    pub(super) backup: Option<BackupOutcome>,
    pub(super) listed_in_sync: bool,
}

impl RetiredPluginSync {
    pub(super) fn is_reportable(&self) -> bool {
        self.folder != RetiredFolderAction::Absent
            || self.community_plugins != RetiredConfigAction::Absent
            || self.listed_in_sync
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RetiredFolderAction {
    Removed,
    WouldRemove,
    LeftUnstamped,
    Absent,
    Failed,
}

impl RetiredFolderAction {
    pub(super) fn is_warning(self) -> bool {
        matches!(self, Self::LeftUnstamped | Self::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RetiredConfigAction {
    Removed,
    WouldRemove,
    SkippedDirty,
    Absent,
    Failed,
}

impl RetiredConfigAction {
    pub(super) fn is_warning(self) -> bool {
        matches!(self, Self::SkippedDirty | Self::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RetiredPluginSpec {
    pub(super) id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) replaced_by: Option<String>,
    pub(super) retired: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PluginSync {
    pub(super) id: String,
    pub(super) files: Vec<FileSync>,
    pub(super) deployment: Option<DeploymentInfo>,
    pub(super) vault_ignore: Option<VaultIgnoreInfo>,
    pub(super) disabled_warning: Option<DisabledWarningInfo>,
    pub(super) blocked: Option<String>,
    pub(super) proving_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FileSync {
    pub(super) name: String,
    pub(super) action: FileAction,
    pub(super) diff: Option<FileDiff>,
    pub(super) backup: Option<BackupOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FileDiff {
    Text {
        lines: Vec<DiffLine>,
        added: usize,
        removed: usize,
        hidden: usize,
    },
    Binary {
        old_len: usize,
        new_len: usize,
    },
    NewFile {
        lines: usize,
        bytes: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiffLine {
    pub(super) kind: DiffKind,
    pub(super) text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiffKind {
    Hunk,
    Context,
    Add,
    Del,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BackupOutcome {
    pub(super) path: PathBuf,
    pub(super) written: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FileAction {
    /// The vault had no copy of the file; it was created.
    Created,
    /// The vault copy differed and was clean in Git; it was overwritten.
    Updated,
    /// The vault copy was dirty in Git and was overwritten because of --force.
    Forced,
    /// The vault copy already matched the repo byte-for-byte.
    Unchanged,
    /// The vault copy was dirty in Git and was left alone without --force.
    SkippedDirty,
    /// Reading or writing the file failed; the cause is recorded as an issue.
    Failed,
}

impl FileAction {
    pub(super) fn is_copy(self) -> bool {
        matches!(self, Self::Created | Self::Updated | Self::Forced)
    }

    pub(super) fn is_warning(self) -> bool {
        matches!(self, Self::SkippedDirty | Self::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PluginsReport {
    pub(super) repo: PathBuf,
    pub(super) repo_source: RepoSource,
    pub(super) bob_dir: PathBuf,
    pub(super) plugins: Vec<PluginEntry>,
    pub(super) issues: Vec<String>,
}

impl PluginsReport {
    pub(super) fn counts(&self) -> StateCounts {
        let mut counts = StateCounts::default();
        for plugin in &self.plugins {
            match plugin.sync {
                SyncState::Synced => counts.synced += 1,
                SyncState::Drift => counts.drift += 1,
                SyncState::Missing => counts.not_installed += 1,
                SyncState::Retired => counts.retired += 1,
            }
        }
        counts
    }

    pub(super) fn result(&self) -> PluginsResult {
        let counts = self.counts();
        PluginsResult {
            ok: true,
            repo: self.repo.display().to_string(),
            repo_source: self.repo_source,
            bob_dir: self.bob_dir.display().to_string(),
            count: self.plugins.len(),
            synced: counts.synced,
            drift: counts.drift,
            not_installed: counts.not_installed,
            retired: counts.retired,
            plugins: self.plugins.clone(),
        }
    }

    pub(super) fn issue_summary(&self) -> String {
        self.issues.join("; ")
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct StateCounts {
    pub(super) synced: usize,
    pub(super) drift: usize,
    pub(super) not_installed: usize,
    pub(super) retired: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PluginsResult {
    pub(super) ok: bool,
    pub(super) repo: String,
    pub(super) repo_source: RepoSource,
    pub(super) bob_dir: String,
    pub(super) count: usize,
    pub(super) synced: usize,
    pub(super) drift: usize,
    pub(super) not_installed: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) retired: usize,
    pub(super) plugins: Vec<PluginEntry>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct PluginEntry {
    pub(super) id: String,
    pub(super) version: String,
    pub(super) description: String,
    pub(super) sync: SyncState,
    pub(super) vault: VaultState,
    pub(super) configured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deployment: Option<DeploymentInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) vault_ignore: Option<VaultIgnoreInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SyncState {
    Synced,
    Drift,
    Missing,
    Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum VaultState {
    Enabled,
    Disabled,
    NotInstalled,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct Manifest {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) version: String,
    #[serde(default)]
    pub(super) description: String,
}
