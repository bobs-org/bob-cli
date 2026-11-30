//! Retirement of renamed or removed Bob plugins during `bob plugins sync`.

use std::{
    collections::{BTreeSet, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use super::{
    deploy::STAMP_FILE,
    git::vault_file_is_dirty,
    model::{
        BackupOutcome, RetiredConfigAction, RetiredFolderAction,
        RetiredPluginSpec, RetiredPluginSync, SyncOptions,
        COMMUNITY_PLUGINS_FILE, RETIRED_PLUGINS_FILE, VAULT_PLUGINS_SUBDIR,
    },
    scan::read_manifest,
};

/// Load `retired-plugins.json` from the repo root. A missing file is an
/// empty list. Duplicate or empty ids are issues and dropped.
pub(super) fn load_retired_plugins(
    repo: &Path,
    issues: &mut Vec<String>,
) -> Vec<RetiredPluginSpec> {
    let path = repo.join(RETIRED_PLUGINS_FILE);
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Vec::new();
        }
        Err(error) => {
            issues.push(format!("failed to read {}: {error}", path.display()));
            return Vec::new();
        }
    };
    let specs = match serde_json::from_str::<Vec<RetiredPluginSpec>>(&contents)
    {
        Ok(specs) => specs,
        Err(error) => {
            issues.push(format!("failed to parse {}: {error}", path.display()));
            return Vec::new();
        }
    };

    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    for spec in specs {
        if spec.id.is_empty() {
            issues.push(format!(
                "{RETIRED_PLUGINS_FILE} lists a plugin with an empty id"
            ));
            continue;
        }
        if !seen.insert(spec.id.clone()) {
            issues.push(format!(
                "{RETIRED_PLUGINS_FILE} lists {} more than once",
                spec.id
            ));
            continue;
        }
        unique.push(spec);
    }
    unique
}

pub(super) fn retired_ids(specs: &[RetiredPluginSpec]) -> BTreeSet<String> {
    specs.iter().map(|spec| spec.id.clone()).collect()
}

/// Retire each listed id that is still in the vault, `plugins.sync`, or
/// community-plugins.json. Repo plugins still present are left alone.
pub(super) fn retire_plugins(
    options: &SyncOptions,
    specs: &[RetiredPluginSpec],
    present_in_repo: &BTreeSet<String>,
    backup_run_dir: &mut PathBuf,
    backup_dir_allocated: &mut bool,
    issues: &mut Vec<String>,
) -> Vec<RetiredPluginSync> {
    let mut retired = Vec::new();
    for spec in specs {
        if present_in_repo.contains(&spec.id) {
            issues.push(format!(
                "{RETIRED_PLUGINS_FILE} lists {}, but {} still has that plugin",
                spec.id,
                options
                    .repo
                    .join(super::model::REPO_PLUGINS_SUBDIR)
                    .display()
            ));
            continue;
        }

        let listed_in_sync = options.configured.contains(&spec.id);
        let folder_dir =
            options.bob_dir.join(VAULT_PLUGINS_SUBDIR).join(&spec.id);
        let (folder, backup) = retire_folder(
            options,
            &spec.id,
            &folder_dir,
            backup_run_dir,
            backup_dir_allocated,
            issues,
        );
        let community_plugins =
            retire_community_entry(options, &spec.id, issues);
        let row = RetiredPluginSync {
            id: spec.id.clone(),
            replaced_by: nonempty_replaced_by(spec.replaced_by.as_deref()),
            retired: spec.retired.clone(),
            folder,
            community_plugins,
            backup,
            listed_in_sync,
        };
        if row.is_reportable() {
            retired.push(row);
        }
    }
    retired
}

fn nonempty_replaced_by(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn retire_folder(
    options: &SyncOptions,
    id: &str,
    folder_dir: &Path,
    backup_run_dir: &mut PathBuf,
    backup_dir_allocated: &mut bool,
    issues: &mut Vec<String>,
) -> (RetiredFolderAction, Option<BackupOutcome>) {
    if !folder_dir.is_dir() {
        return (RetiredFolderAction::Absent, None);
    }
    if !folder_dir.join(STAMP_FILE).is_file() {
        return (RetiredFolderAction::LeftUnstamped, None);
    }

    let backup_path = backup_run_dir.join(id);
    if options.dry_run {
        return (
            RetiredFolderAction::WouldRemove,
            Some(BackupOutcome {
                path: backup_path,
                written: false,
            }),
        );
    }

    if let Err(message) =
        ensure_backup_dir(backup_run_dir, backup_dir_allocated)
    {
        issues.push(format!("{id}: {message}"));
        return (RetiredFolderAction::Failed, None);
    }
    let backup_path = backup_run_dir.join(id);
    if let Err(message) = copy_dir_all(folder_dir, &backup_path) {
        issues.push(format!("{id}: {message}"));
        return (
            RetiredFolderAction::Failed,
            Some(BackupOutcome {
                path: backup_path,
                written: false,
            }),
        );
    }
    if let Err(error) = fs::remove_dir_all(folder_dir) {
        issues.push(format!(
            "{id}: failed to remove retired plugin folder {}: {error}",
            folder_dir.display()
        ));
        return (
            RetiredFolderAction::Failed,
            Some(BackupOutcome {
                path: backup_path,
                written: true,
            }),
        );
    }
    (
        RetiredFolderAction::Removed,
        Some(BackupOutcome {
            path: backup_path,
            written: true,
        }),
    )
}

fn retire_community_entry(
    options: &SyncOptions,
    id: &str,
    issues: &mut Vec<String>,
) -> RetiredConfigAction {
    let path = options.bob_dir.join(COMMUNITY_PLUGINS_FILE);
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return RetiredConfigAction::Absent;
        }
        Err(error) => {
            issues.push(format!("failed to read {}: {error}", path.display()));
            return RetiredConfigAction::Failed;
        }
    };
    let mut ids = match serde_json::from_str::<Vec<String>>(&contents) {
        Ok(ids) => ids,
        Err(error) => {
            issues.push(format!("failed to parse {}: {error}", path.display()));
            return RetiredConfigAction::Failed;
        }
    };
    if !ids.iter().any(|listed| listed == id) {
        return RetiredConfigAction::Absent;
    }
    if vault_file_is_dirty(&options.bob_dir, &path) && !options.force {
        return RetiredConfigAction::SkippedDirty;
    }
    if options.dry_run {
        return RetiredConfigAction::WouldRemove;
    }
    ids.retain(|listed| listed != id);
    match write_community_plugins(&path, &ids) {
        Ok(()) => RetiredConfigAction::Removed,
        Err(message) => {
            issues.push(message);
            RetiredConfigAction::Failed
        }
    }
}

fn write_community_plugins(path: &Path, ids: &[String]) -> Result<(), String> {
    let mut encoded = serde_json::to_string_pretty(ids).map_err(|error| {
        format!("failed to encode {}: {error}", path.display())
    })?;
    if !encoded.ends_with('\n') {
        encoded.push('\n');
    }
    fs::write(path, encoded)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

fn ensure_backup_dir(
    backup_run_dir: &mut PathBuf,
    allocated: &mut bool,
) -> Result<(), String> {
    if *allocated {
        return Ok(());
    }
    *backup_run_dir = super::deploy::allocate_backup_run_dir(backup_run_dir)?;
    *allocated = true;
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|error| {
        format!(
            "failed to create backup directory {}: {error}",
            dst.display()
        )
    })?;
    let entries = fs::read_dir(src).map_err(|error| {
        format!("failed to read {}: {error}", src.display())
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!("failed to read {}: {error}", src.display())
        })?;
        let file_type = entry.file_type().map_err(|error| {
            format!("failed to inspect {}: {error}", entry.path().display())
        })?;
        let dest = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_all(&entry.path(), &dest)?;
        } else {
            fs::copy(entry.path(), &dest).map_err(|error| {
                format!(
                    "failed to back up {} to {}: {error}",
                    entry.path().display(),
                    dest.display()
                )
            })?;
        }
    }
    Ok(())
}

/// Vault leftover used by `bob plugins list` for a retired id.
pub(super) fn retired_list_entry(
    bob_dir: &Path,
    spec: &RetiredPluginSpec,
    enabled: &HashSet<String>,
    configured: Option<&BTreeSet<String>>,
) -> Option<super::model::PluginEntry> {
    let vault_plugin_dir = bob_dir.join(VAULT_PLUGINS_SUBDIR).join(&spec.id);
    let folder_present = vault_plugin_dir.is_dir();
    let enabled_here = enabled.contains(&spec.id);
    if !folder_present && !enabled_here {
        return None;
    }

    let (version, description) = match read_manifest(&vault_plugin_dir) {
        Ok(manifest) => {
            let description = if manifest.description.is_empty() {
                retired_description(spec)
            } else {
                manifest.description
            };
            (manifest.version, description)
        }
        Err(_) => (String::new(), retired_description(spec)),
    };

    Some(super::model::PluginEntry {
        sync: super::model::SyncState::Retired,
        vault: super::scan::vault_state(&spec.id, enabled, &vault_plugin_dir),
        deployment: super::deploy::scan_deployment(&vault_plugin_dir),
        vault_ignore: if folder_present {
            super::deploy::check_plugin_ignore(bob_dir, &spec.id)
        } else {
            None
        },
        version,
        description,
        id: spec.id.clone(),
        configured: configured
            .is_some_and(|allowed| allowed.contains(&spec.id)),
    })
}

fn retired_description(spec: &RetiredPluginSpec) -> String {
    match nonempty_replaced_by(spec.replaced_by.as_deref()) {
        Some(replacement) => format!("Retired; replaced by {replacement}"),
        None => "Retired".to_string(),
    }
}
