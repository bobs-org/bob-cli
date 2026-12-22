//! Write-once copies for local Markdown links outside the vault.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

use pulldown_cmark::{Event, Parser, Tag};
use sha2::{Digest, Sha256};

use super::{super::model::CommandError, *};

const MAX_FILES_PER_RENDER: usize = 200;
const LARGE_WARNING_BYTES: u64 =
    crate::native::VAULT_SYNC_LARGE_FILE_WARNING_BYTES;
const FILE_LIMIT_BYTES: u64 = crate::native::VAULT_SYNC_LARGE_FILE_LIMIT_BYTES;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg"];
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "ogg", "opus"];
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "webm", "mkv"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CarriedFile {
    pub(crate) source: PathBuf,
    pub(crate) staged: Option<PathBuf>,
    pub(crate) relative: PathBuf,
    pub(crate) sha256: String,
    pub(crate) bytes: u64,
    pub(crate) reused: bool,
    pub(crate) target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CarryPlan {
    pub(crate) files: Vec<CarriedFile>,
    pub(crate) linked:
        BTreeMap<String, std::result::Result<usize, UnlinkReason>>,
    pub(crate) warnings: Vec<String>,
    pub(crate) extra_files: Vec<StoredFile>,
}

impl CarryPlan {
    pub(crate) fn relative_paths(&self) -> Vec<PathBuf> {
        self.files
            .iter()
            .map(|file| file.relative.clone())
            .collect()
    }

    pub(crate) fn install(
        &self,
        vault: &Path,
    ) -> std::result::Result<Vec<PathBuf>, CommandError> {
        let mut created = Vec::new();
        for file in &self.files {
            if !destination_is_contained(vault, &file.relative) {
                rollback_created(vault, &created);
                return Err(CommandError::new(format!(
                    "carried destination leaves the vault: {}",
                    file.relative.display()
                )));
            }
            let destination = vault.join(&file.relative);
            if destination.exists() {
                let matches =
                    match same_file(&destination, &file.sha256, file.bytes) {
                        Ok(matches) => matches,
                        Err(error) => {
                            rollback_created(vault, &created);
                            return Err(CommandError::new(format!(
                                "inspect carried file {}: {error}",
                                destination.display()
                            )));
                        }
                    };
                if matches {
                    continue;
                }
                rollback_created(vault, &created);
                return Err(CommandError::new(format!(
                    "carried copy differs ({}); refusing to replace it",
                    file.relative.display()
                )));
            }
            let Some(staged) = &file.staged else {
                continue;
            };
            match install_one(
                staged,
                &destination,
                vault,
                &file.relative,
                &file.sha256,
                file.bytes,
            ) {
                Ok(true) => created.push(file.relative.clone()),
                Ok(false) => {}
                Err(error) => {
                    rollback_created(vault, &created);
                    return Err(error);
                }
            }
        }
        Ok(created)
    }

    pub(crate) fn rollback(&self, vault: &Path, created: &[PathBuf]) {
        rollback_created(vault, created);
    }
}

fn relative_has_dot_component(relative: &Path) -> bool {
    relative.components().any(|component| match component {
        Component::Normal(name) => name.to_string_lossy().starts_with('.'),
        _ => true,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    source_dir: &Path,
    boundary: &Path,
    vault_root: &Path,
    ref_type: &str,
    stem: &str,
    source_bytes: &[u8],
    targets: &[String],
    scratch: &Path,
    dry_run: bool,
) -> CarryPlan {
    let hash12 = super::super::source_store::hash12_for(source_bytes);
    let vault = canonicalize_or(vault_root);
    let mut candidates = Vec::<Candidate>::new();
    let mut linked_paths = BTreeMap::<String, usize>::new();
    let mut linked_errors = BTreeMap::<String, UnlinkReason>::new();
    let mut seen = BTreeSet::new();

    for target in targets {
        match candidate_for_target(target, source_dir, boundary, &vault) {
            Ok(Some(source)) => {
                let index = add_candidate(
                    &mut candidates,
                    &mut seen,
                    source,
                    target.clone(),
                    boundary,
                    ref_type,
                    stem,
                    &hash12,
                    vault_root,
                );
                // Only plan indices are recorded in the final map below;
                // the candidate index is stale once refused candidates are
                // skipped, so do not publish it here.
                if candidates.len() <= MAX_FILES_PER_RENDER
                    && candidates[index].reason.is_none()
                    && candidates[index].bytes < FILE_LIMIT_BYTES
                    && candidates[index]
                        .source
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                {
                    collect_embedded_images(
                        index,
                        &mut candidates,
                        &mut seen,
                        boundary,
                        &vault,
                        ref_type,
                        stem,
                        &hash12,
                        vault_root,
                    );
                }
            }
            Ok(None) => {}
            Err(reason) => {
                linked_errors.insert(target.clone(), reason);
            }
        }
    }

    let mut warnings = Vec::new();
    for (index, candidate) in candidates.iter_mut().enumerate() {
        if candidate.reason.is_none() {
            if index >= MAX_FILES_PER_RENDER {
                candidate.reason = Some(UnlinkReason::CapReached);
            } else if candidate.bytes >= FILE_LIMIT_BYTES {
                candidate.reason = Some(UnlinkReason::TooLarge);
            } else if relative_has_dot_component(&candidate.relative) {
                // Obsidian never opens dot paths and the gate strips them.
                candidate.reason = Some(UnlinkReason::HiddenPath);
            } else if !destination_is_contained(vault_root, &candidate.relative)
            {
                candidate.reason = Some(UnlinkReason::CarriedCopyDiffers(
                    candidate.relative.clone(),
                ));
            } else if let Ok(meta) =
                fs::symlink_metadata(&candidate.destination)
            {
                if !meta.is_file() || meta.file_type().is_symlink() {
                    candidate.reason = Some(UnlinkReason::CarriedCopyDiffers(
                        candidate.relative.clone(),
                    ));
                } else if same_file(
                    &candidate.destination,
                    &candidate.sha256,
                    candidate.bytes,
                )
                .unwrap_or(false)
                {
                    candidate.reused = true;
                } else {
                    candidate.reason = Some(UnlinkReason::CarriedCopyDiffers(
                        candidate.relative.clone(),
                    ));
                }
            }
        }
        if candidate.bytes >= LARGE_WARNING_BYTES && candidate.reason.is_none()
        {
            warnings.push(format!(
                "large carried file {} ({}); vault sync warns at 50 MiB",
                candidate.relative.display(),
                crate::native::human_bytes::human_bytes(candidate.bytes),
            ));
        }
    }

    let probe = candidates
        .iter()
        .filter(|candidate| candidate.reason.is_none())
        .map(|candidate| candidate.relative.clone())
        .collect::<Vec<_>>();
    if vault_root.join(".git").exists() && !probe.is_empty() {
        let child_env = crate::native::ob::child_env();
        if let Ok(ignored) = crate::native::vault_git::check_ignored_many(
            vault_root, &child_env, &probe,
        ) {
            let ignored = ignored
                .into_iter()
                .map(|item| item.path)
                .collect::<BTreeSet<_>>();
            for candidate in &mut candidates {
                if ignored.contains(&candidate.relative) {
                    candidate.reason = Some(UnlinkReason::WouldNotSync);
                    candidate.reused = false;
                }
            }
        }
    }

    let mut plan = CarryPlan {
        files: Vec::new(),
        linked: BTreeMap::new(),
        warnings,
        extra_files: Vec::new(),
    };
    let stage_root = scratch.join("local-links/carry");
    for candidate in candidates {
        if let Some(reason) = candidate.reason {
            // Every refused candidate maps all of its link targets to Err,
            // including direct links that share an embedded image's source.
            // Otherwise a direct link keeps a stale candidate index that is
            // out of bounds for plan.files.
            for target in &candidate.linked_targets {
                if !target.starts_with("image in ") {
                    linked_errors.insert(target.clone(), reason.clone());
                }
            }
            if candidate.target.starts_with("image in ") {
                plan.warnings.push(format!(
                    "unlinked carried image {} ({})",
                    candidate.target,
                    reason.as_label(),
                ));
                plan.extra_files.push(StoredFile {
                    target: candidate.target,
                    kind: FileKind::Unlinked,
                    path: None,
                    uri: None,
                    sha256: None,
                    bytes: None,
                    reason: Some(reason.as_label()),
                });
            }
            // A refused embedded image still needs its direct link targets
            // recorded above; the image pseudo-target itself never appears
            // in plan.linked because it is not in targets.
            continue;
        }
        let staged = if candidate.reused {
            None
        } else if dry_run {
            // Dry runs hash and plan only; never copy into scratch.
            None
        } else {
            let staged = stage_root.join(&candidate.relative);
            if let Some(parent) = staged.parent()
                && fs::create_dir_all(parent).is_err()
            {
                for target in candidate.linked_targets {
                    linked_errors.insert(target, UnlinkReason::Missing);
                }
                continue;
            }
            if fs::copy(&candidate.source, &staged).is_err()
                || !same_file(&staged, &candidate.sha256, candidate.bytes)
                    .unwrap_or(false)
            {
                for target in candidate.linked_targets {
                    linked_errors.insert(target, UnlinkReason::Missing);
                }
                continue;
            }
            Some(staged)
        };
        let plan_index = plan.files.len();
        for target in candidate.linked_targets {
            linked_paths.insert(target, plan_index);
        }
        plan.files.push(CarriedFile {
            source: candidate.source,
            staged,
            relative: candidate.relative,
            sha256: candidate.sha256,
            bytes: candidate.bytes,
            reused: candidate.reused,
            target: candidate.target,
        });
    }
    for target in targets {
        if let Some(reason) = linked_errors.remove(target) {
            plan.linked.insert(target.clone(), Err(reason));
        } else if let Some(index) = linked_paths.get(target)
            && *index < plan.files.len()
        {
            plan.linked.insert(target.clone(), Ok(*index));
        } else if linked_paths.contains_key(target) {
            plan.linked
                .insert(target.clone(), Err(super::UnlinkReason::Missing));
        }
    }
    plan
}

#[derive(Debug)]
struct Candidate {
    source: PathBuf,
    destination: PathBuf,
    relative: PathBuf,
    sha256: String,
    bytes: u64,
    target: String,
    linked_targets: Vec<String>,
    reason: Option<UnlinkReason>,
    reused: bool,
}

#[allow(clippy::too_many_arguments)]
fn add_candidate(
    candidates: &mut Vec<Candidate>,
    _seen: &mut BTreeSet<PathBuf>,
    source: PathBuf,
    target: String,
    boundary: &Path,
    ref_type: &str,
    stem: &str,
    hash12: &str,
    vault_root: &Path,
) -> usize {
    let source = canonicalize_or(&source);
    if let Some(index) = candidates
        .iter()
        .position(|candidate| candidate.source == source)
    {
        if !candidates[index].linked_targets.contains(&target) {
            candidates[index].linked_targets.push(target);
        }
        return index;
    }
    let relative = source.strip_prefix(boundary).unwrap_or(Path::new(""));
    let relative = normalized_relative(relative);
    let destination = PathBuf::from(format!(
        "_generated/ref-files/{ref_type}/{stem}--{hash12}"
    ))
    .join(&relative);
    let (bytes, sha256, reason) = match fs::metadata(&source) {
        Ok(metadata) if candidates.len() >= MAX_FILES_PER_RENDER => (
            metadata.len(),
            String::new(),
            Some(UnlinkReason::CapReached),
        ),
        Ok(metadata) if metadata.len() >= FILE_LIMIT_BYTES => {
            (metadata.len(), String::new(), Some(UnlinkReason::TooLarge))
        }
        Ok(metadata) => match hash_file(&source) {
            Ok((bytes, hash)) if bytes == metadata.len() => (bytes, hash, None),
            Ok(_) | Err(_) => {
                (metadata.len(), String::new(), Some(UnlinkReason::Missing))
            }
        },
        Err(_) => (u64::MAX, String::new(), Some(UnlinkReason::Missing)),
    };
    let index = candidates.len();
    candidates.push(Candidate {
        source,
        destination: vault_root.join(&destination),
        relative: destination,
        sha256,
        bytes,
        target: target.clone(),
        linked_targets: vec![target],
        reason,
        reused: false,
    });
    index
}

#[allow(clippy::too_many_arguments)]
fn collect_embedded_images(
    markdown_index: usize,
    candidates: &mut Vec<Candidate>,
    seen: &mut BTreeSet<PathBuf>,
    boundary: &Path,
    _vault: &Path,
    ref_type: &str,
    stem: &str,
    hash12: &str,
    vault_root: &Path,
) {
    let markdown_path = candidates[markdown_index].source.clone();
    let Ok(markdown) = fs::read_to_string(&markdown_path) else {
        return;
    };
    let base = markdown_path.parent().unwrap_or(Path::new("."));
    for event in Parser::new(&markdown) {
        let Event::Start(Tag::Image { dest_url, .. }) = event else {
            continue;
        };
        let target = dest_url.as_ref();
        if super::scheme_of(target).is_some() || target.starts_with('#') {
            continue;
        }
        let (path, _) = super::split_query_fragment(target);
        let Ok(decoded) = super::percent_decode_path(path) else {
            continue;
        };
        let joined = super::join_target(base, &decoded);
        let normalized = super::lexical_normalize(&joined);
        if !super::is_under(&normalized, boundary) {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(&normalized) else {
            continue;
        };
        if !super::is_under(&canonical, boundary) || !is_image(&canonical) {
            continue;
        }
        if seen.insert(canonical.clone()) {
            add_candidate(
                candidates,
                seen,
                canonical,
                format!("image in {}: {target}", markdown_path.display()),
                boundary,
                ref_type,
                stem,
                hash12,
                vault_root,
            );
        }
    }
}

fn candidate_for_target(
    target: &str,
    source_dir: &Path,
    boundary: &Path,
    vault: &Path,
) -> std::result::Result<Option<PathBuf>, UnlinkReason> {
    if target.starts_with('#') || super::scheme_of(target).is_some() {
        return Ok(None);
    }
    let (path, _) = super::split_query_fragment(target);
    if path.is_empty() {
        return Ok(None);
    }
    let decoded = super::percent_decode_path(path)?;
    let joined = super::join_target(source_dir, &decoded);
    let normalized = super::lexical_normalize(&joined);
    if !super::is_under(&normalized, boundary) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    let metadata = fs::metadata(&normalized).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            UnlinkReason::Missing
        } else {
            UnlinkReason::Missing
        }
    })?;
    if !metadata.is_file() {
        return Ok(None);
    }
    let canonical =
        fs::canonicalize(&normalized).map_err(|_| UnlinkReason::Missing)?;
    if !super::is_under(&canonical, boundary) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    if canonical.starts_with(vault) {
        return Ok(None);
    }
    if !is_carriable(&canonical) {
        return Err(UnlinkReason::UnsupportedFileType);
    }
    Ok(Some(canonical))
}

fn is_carriable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            let extension = extension.to_ascii_lowercase();
            extension == "md"
                || IMAGE_EXTENSIONS.contains(&extension.as_str())
                || AUDIO_EXTENSIONS.contains(&extension.as_str())
                || VIDEO_EXTENSIONS.contains(&extension.as_str())
                || extension == "pdf"
        })
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        })
}

fn normalized_relative(path: &Path) -> PathBuf {
    let mut relative = PathBuf::new();
    for component in path.components() {
        if let Component::Normal(name) = component {
            relative.push(name);
        }
    }
    relative
}

fn canonicalize_or(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn hash_file(path: &Path) -> std::io::Result<(u64, String)> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        hasher.update(&buffer[..count]);
    }
    Ok((bytes, hex::encode(hasher.finalize())))
}

fn same_file(
    path: &Path,
    expected_hash: &str,
    expected_bytes: u64,
) -> std::io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Ok(false);
    }
    let (bytes, hash) = hash_file(path)?;
    Ok(bytes == expected_bytes && hash == expected_hash)
}

fn install_one(
    staged: &Path,
    destination: &Path,
    vault: &Path,
    relative: &Path,
    expected_hash: &str,
    expected_bytes: u64,
) -> std::result::Result<bool, CommandError> {
    if !destination_is_contained(vault, relative) {
        return Err(CommandError::new(format!(
            "carried destination leaves the vault: {}",
            relative.display()
        )));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CommandError::new(format!(
                "create carried-file directory {}: {error}",
                parent.display()
            ))
        })?;
    }
    if !destination_is_contained(vault, relative) {
        return Err(CommandError::new(format!(
            "carried destination leaves the vault: {}",
            relative.display()
        )));
    }
    if destination.exists() {
        return if same_file(destination, expected_hash, expected_bytes)
            .unwrap_or(false)
        {
            Ok(false)
        } else {
            Err(CommandError::new(format!(
                "carried copy differs ({})",
                destination.display()
            )))
        };
    }
    let tmp = destination.with_file_name(format!(
        ".{}.{}.carry-tmp",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file"),
        std::process::id(),
    ));
    if let Err(error) = fs::copy(staged, &tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(CommandError::new(format!(
            "stage carried file {}: {error}",
            destination.display()
        )));
    }
    if !same_file(&tmp, expected_hash, expected_bytes).unwrap_or(false) {
        let _ = fs::remove_file(&tmp);
        return Err(CommandError::new(format!(
            "carried file changed after planning: {}",
            destination.display()
        )));
    }
    match fs::hard_link(&tmp, destination) {
        Ok(()) => {
            let _ = fs::remove_file(&tmp);
            Ok(true)
        }
        Err(_error)
            if destination.exists()
                && same_file(destination, expected_hash, expected_bytes)
                    .unwrap_or(false) =>
        {
            let _ = fs::remove_file(&tmp);
            Ok(false)
        }
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(CommandError::new(format!(
                "install carried file {}: {error}",
                destination.display()
            )))
        }
    }
}

pub(crate) fn destination_is_contained(vault: &Path, relative: &Path) -> bool {
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return false;
    }
    let Ok(vault) = fs::canonicalize(vault) else {
        return false;
    };
    let mut current = vault.clone();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return false;
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(_) => {
                let Ok(canonical) = fs::canonicalize(&current) else {
                    return false;
                };
                if !canonical.starts_with(&vault) {
                    return false;
                }
                current = canonical;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return true;
            }
            Err(_) => return false,
        }
    }
    true
}

fn rollback_created(vault: &Path, created: &[PathBuf]) {
    for relative in created.iter().rev() {
        let _ = fs::remove_file(vault.join(relative));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git_init(root: &Path) {
        fs::create_dir_all(root).expect("create git root");
        assert!(Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["init", "--quiet"])
            .status()
            .expect("git init")
            .success());
    }

    /// Plan a carry for a source at the root of `repo`, with the directory
    /// and boundary production resolves. macOS temp directories sit behind a
    /// `/var` symlink, so passing raw paths here would put every canonical
    /// candidate outside the boundary.
    fn plan_from(
        repo: &Path,
        vault: &Path,
        ref_type: &str,
        source_bytes: &[u8],
        targets: &[&str],
        scratch: &Path,
        dry_run: bool,
    ) -> CarryPlan {
        let ctx = ResolveContext::new(&repo.join("source.md"), vault);
        let targets: Vec<String> =
            targets.iter().map(|target| target.to_string()).collect();
        prepare(
            &ctx.source_dir,
            &ctx.boundary,
            vault,
            ref_type,
            "reading",
            source_bytes,
            &targets,
            scratch,
            dry_run,
        )
    }

    #[test]
    fn carries_sibling_markdown_and_one_hop_image_write_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        fs::create_dir_all(repo.join("reports/media")).expect("report media");
        let markdown = b"# Report\n\n![Figure](media/figure.png)\n";
        fs::write(repo.join("reports/sibling.md"), markdown)
            .expect("sibling Markdown");
        fs::write(repo.join("reports/media/figure.png"), b"image bytes")
            .expect("figure");
        let source_bytes = b"# Source\n\n[report](reports/sibling.md#report)\n";
        let scratch = temp.path().join("scratch");
        let plan = plan_from(
            &repo,
            &vault,
            "chat",
            source_bytes,
            &["reports/sibling.md#report"],
            &scratch,
            false,
        );
        assert_eq!(plan.files.len(), 2, "Markdown and its image are carried");
        let hash12 =
            super::super::super::source_store::hash12_for(source_bytes);
        let md_rel = PathBuf::from(format!(
            "_generated/ref-files/chat/reading--{hash12}/reports/sibling.md"
        ));
        let image_rel = PathBuf::from(format!(
            "_generated/ref-files/chat/reading--{hash12}/reports/media/figure.png"
        ));
        assert!(plan.files.iter().any(|file| file.relative == md_rel));
        assert!(plan.files.iter().any(|file| file.relative == image_rel));
        assert!(plan
            .linked
            .get("reports/sibling.md#report")
            .unwrap()
            .is_ok());
        assert_eq!(plan.files[0].sha256.len(), 64);
        assert!(
            !vault.join(&md_rel).exists(),
            "planning only stages in scratch"
        );

        let created = plan.install(&vault).expect("install carried files");
        assert_eq!(created.len(), 2);
        assert_eq!(fs::read(vault.join(&md_rel)).unwrap(), markdown);
        assert_eq!(fs::read(vault.join(&image_rel)).unwrap(), b"image bytes");

        let rerender = plan_from(
            &repo,
            &vault,
            "chat",
            source_bytes,
            &["reports/sibling.md#report"],
            &scratch,
            false,
        );
        assert!(rerender.files.iter().all(|file| file.reused));
        assert!(rerender.install(&vault).unwrap().is_empty());

        fs::write(vault.join(&md_rel), b"a human edit\n").expect("edit carry");
        let changed = plan_from(
            &repo,
            &vault,
            "chat",
            source_bytes,
            &["reports/sibling.md#report"],
            &scratch,
            false,
        );
        assert!(matches!(
            changed.linked.get("reports/sibling.md#report"),
            Some(Err(UnlinkReason::CarriedCopyDiffers(path))) if path == &md_rel
        ));
    }

    #[test]
    fn ignored_carry_destination_is_demoted() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        fs::write(vault.join(".gitignore"), "_generated/ref-files/\n")
            .expect("gitignore");
        fs::write(repo.join("report.pdf"), b"pdf bytes").expect("report");
        let plan = plan_from(
            &repo,
            &vault,
            "papers",
            b"source bytes",
            &["report.pdf"],
            &temp.path().join("scratch"),
            false,
        );
        assert!(matches!(
            plan.linked.get("report.pdf"),
            Some(Err(UnlinkReason::WouldNotSync))
        ));
    }

    #[test]
    fn refused_embedded_image_does_not_poison_direct_link() {
        // Regression: a carried .md embeds Shot.png, which is also linked
        // directly after the .md, and the image is refused. The direct link
        // must resolve to Err, never to a stale candidate index that panics
        // or picks the wrong file in plan.files[*index].
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        fs::create_dir_all(repo.join("reports")).expect("reports");
        fs::write(repo.join("reports/note.md"), b"# N\n\n![S](Shot.png)\n")
            .expect("note");
        fs::write(repo.join("reports/Shot.png"), b"png bytes").expect("shot");
        let source_bytes = b"# Source\n";
        let scratch = temp.path().join("scratch");
        // Force the image to be refused by pre-creating a differing carried
        // copy at its destination.
        let hash12 =
            super::super::super::source_store::hash12_for(source_bytes);
        let image_rel = PathBuf::from(format!(
            "_generated/ref-files/chat/reading--{hash12}/reports/Shot.png"
        ));
        let dest = vault.join(&image_rel);
        fs::create_dir_all(dest.parent().expect("parent")).expect("parent");
        fs::write(&dest, b"a human edit\n").expect("differing copy");
        let plan = plan_from(
            &repo,
            &vault,
            "chat",
            source_bytes,
            &["reports/note.md", "reports/Shot.png"],
            &scratch,
            false,
        );
        // Both the embed and the direct link are unlinked with a reason;
        // neither resolves to an out-of-bounds plan index.
        for target in [
            "reports/note.md".to_string(),
            "reports/Shot.png".to_string(),
        ] {
            match plan.linked.get(&target) {
                Some(Err(_)) => {}
                Some(Ok(index)) => {
                    assert!(
                        *index < plan.files.len(),
                        "{target} index {index} out of bounds for {} files",
                        plan.files.len()
                    );
                }
                None => panic!("{target} has no linked decision"),
            }
        }
        assert!(
            matches!(
                plan.linked.get("reports/Shot.png"),
                Some(Err(UnlinkReason::CarriedCopyDiffers(path)))
                    if path == &image_rel
            ),
            "the direct link reports the refused copy: {:?}",
            plan.linked
        );
    }

    #[test]
    fn dot_component_destination_is_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        fs::create_dir_all(repo.join(".hidden")).expect("hidden");
        fs::write(repo.join(".hidden/note.md"), b"# H\n").expect("note");
        let plan = plan_from(
            &repo,
            &vault,
            "chat",
            b"source",
            &[".hidden/note.md"],
            &temp.path().join("scratch"),
            false,
        );
        assert!(
            matches!(
                plan.linked.get(".hidden/note.md"),
                Some(Err(UnlinkReason::HiddenPath))
            ),
            "dot path refused: {:?}",
            plan.linked
        );
    }

    #[test]
    fn oversize_file_is_unlinked() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        // Sparse 100 MiB file: no disk cost, still reports its length.
        let big = repo.join("big.pdf");
        let file = fs::File::create(&big).expect("create sparse");
        file.set_len(100 * 1024 * 1024).expect("sparse length");
        drop(file);
        let plan = plan_from(
            &repo,
            &vault,
            "papers",
            b"source bytes",
            &["big.pdf"],
            &temp.path().join("scratch"),
            false,
        );
        assert!(
            matches!(
                plan.linked.get("big.pdf"),
                Some(Err(UnlinkReason::TooLarge))
            ),
            "oversize unlinked: {:?}",
            plan.linked
        );
    }

    #[test]
    fn dry_run_plans_without_copying_to_scratch() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        fs::write(repo.join("a.md"), b"# A\n").expect("a");
        let scratch = temp.path().join("scratch");
        let plan = plan_from(
            &repo,
            &vault,
            "chat",
            b"source",
            &["a.md"],
            &scratch,
            true,
        );
        assert!(
            plan.linked.get("a.md").is_some_and(|d| d.is_ok()),
            "dry run still plans: {:?}",
            plan.linked
        );
        // Nothing copied anywhere, including scratch.
        let carry_dir = scratch.join("local-links/carry");
        fn count_files(dir: &std::path::Path) -> u32 {
            let Ok(read) = std::fs::read_dir(dir) else {
                return 0;
            };
            let mut n = 0u32;
            for entry in read.flatten() {
                let path = entry.path();
                if path.is_file() {
                    n += 1;
                } else if path.is_dir() {
                    n += count_files(&path);
                }
            }
            n
        }
        assert_eq!(
            count_files(&carry_dir),
            0,
            "dry run must not copy carried files"
        );
        // Staged paths are absent on dry runs; install is never called.
        assert!(plan.files.iter().all(|f| f.staged.is_none()));
    }

    #[test]
    fn non_ascii_ignored_path_is_demoted() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("checkout");
        let vault = temp.path().join("vault");
        git_init(&repo);
        git_init(&vault);
        fs::write(vault.join(".gitignore"), "_generated/ref-files/\n")
            .expect("gitignore");
        fs::write(repo.join("café.pdf"), b"pdf bytes").expect("pdf");
        let plan = plan_from(
            &repo,
            &vault,
            "papers",
            b"source bytes",
            &["café.pdf"],
            &temp.path().join("scratch"),
            false,
        );
        assert!(
            matches!(
                plan.linked.get("café.pdf"),
                Some(Err(UnlinkReason::WouldNotSync))
            ),
            "UTF-8 ignored path demoted: {:?}",
            plan.linked
        );
    }
}
