//! Collect, resolve, and swap local links for generic Markdown PDFs.
//!
//! [`prepare`] runs a cheap pandoc collect pass, classifies each distinct
//! target through rungs 0–3 and 6, and writes a swap table the Lua filter
//! reads. `carry` and `reference` add rungs later in this module's
//! submodules. [`super::create::render_temp_pdf_from`] runs the swap
//! immediately before `code_catalog` so catalog URIs match clicks.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    note_snapshot::{
        obsidian_uri, obsidian_uri_with_fragment, relative_has_dot_directory,
        LinkFragment,
    },
    CommandError, Result,
};
use crate::native::style::Styler;

pub(crate) mod carry;

/// Pandoc metadata key carrying the collect-pass manifest path.
pub(crate) const MANIFEST_METADATA_KEY: &str = "bob-local-links-manifest";

/// Pandoc metadata key carrying the swap-filter results path.
pub(crate) const RESULTS_METADATA_KEY: &str = "bob-local-links-results";

/// Throwaway collect filter.
pub(crate) const COLLECT_FILTER: &str = include_str!("local_links_collect.lua");

/// Swap filter: rewrite vault URIs or replace a Link with a Span.
pub(crate) const SWAP_FILTER: &str = include_str!("local_links.lua");

const KEEP_SCHEMES: &[&str] = &["http", "https", "mailto", "tel", "obsidian"];

/// Paths the swap filter needs when
/// [`super::create::RenderFilters::local_links`] is `Some`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalLinksFilter {
    pub(crate) filter: PathBuf,
    pub(crate) results: PathBuf,
    pub(crate) carry_rel_paths: Vec<PathBuf>,
}

/// `--lua-filter` then `--metadata bob-local-links-results=…`.
pub(crate) fn apply_swap_filter_args(
    cmd: &mut Command,
    filter: &Path,
    results: &Path,
) {
    cmd.arg("--lua-filter")
        .arg(filter)
        .arg("--metadata")
        .arg(format!("{}={}", RESULTS_METADATA_KEY, results.display()));
}

/// Resolver outcome for one authored target. `carry` and `reference`
/// add variants in their own submodules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkOutcome {
    Keep,
    Vault {
        uri: String,
        path: String,
        sha256: String,
        bytes: u64,
    },
    Carried {
        uri: String,
        path: String,
        sha256: String,
        bytes: u64,
    },
    Unlinked {
        reason: UnlinkReason,
    },
}

/// User-facing reason for a rung-6 (or rung-2) demotion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UnlinkReason {
    Missing,
    Directory,
    OutsideSourceRepository,
    UnknownScheme(String),
    #[allow(dead_code)]
    UnsupportedFileType,
    OptOut,
    TooLarge,
    WouldNotSync,
    CapReached,
    CarriedCopyDiffers(PathBuf),
}

impl UnlinkReason {
    fn as_label(&self) -> String {
        match self {
            Self::Missing => "missing".to_string(),
            Self::Directory => "directory".to_string(),
            Self::OutsideSourceRepository => {
                "outside the source repository".to_string()
            }
            Self::UnknownScheme(scheme) => {
                format!("unknown scheme {scheme}")
            }
            Self::UnsupportedFileType => "unsupported file type".to_string(),
            Self::OptOut => "opt-out".to_string(),
            Self::TooLarge => "too large".to_string(),
            Self::WouldNotSync => "would not sync".to_string(),
            Self::CapReached => "cap reached".to_string(),
            Self::CarriedCopyDiffers(path) => {
                format!("carried copy differs ({})", path.display())
            }
        }
    }
}

/// `files[]` kind recorded in `code.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FileKind {
    Vault,
    Reference,
    Carried,
    Unlinked,
}

/// One local-link outcome stored on `StoredCatalog.files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredFile {
    pub(crate) target: String,
    pub(crate) kind: FileKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
}

/// `source.repo` recorded in `code.json` when the source sits in git.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredSourceRepo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remote: Option<String>,
    pub(crate) path: String,
    pub(crate) commit: String,
}

/// Swap-filter results JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SwapResults {
    opt_out: bool,
    by_target: BTreeMap<String, SwapEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SwapEntry {
    action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uri: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    target: String,
    #[serde(default)]
    #[allow(dead_code)]
    title: String,
    #[serde(default)]
    autolink: bool,
}

#[derive(Debug, Clone)]
struct CollectedLink {
    target: String,
    autolink: bool,
}

/// Swap-filter paths plus the `files:` line, warnings, and catalog records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalLinksPass {
    pub(crate) filter: Option<LocalLinksFilter>,
    pub(crate) files: Vec<StoredFile>,
    pub(crate) source_repo: Option<StoredSourceRepo>,
    opt_out: bool,
    had_local_targets: bool,
    warnings: Vec<String>,
    pub(crate) carry: Option<carry::CarryPlan>,
}

impl LocalLinksPass {
    fn skipped(source_repo: Option<StoredSourceRepo>) -> Self {
        Self {
            filter: None,
            files: Vec::new(),
            source_repo,
            opt_out: false,
            had_local_targets: false,
            warnings: Vec::new(),
            carry: None,
        }
    }

    /// `files:` on stdout when the document had local targets, then
    /// stderr warnings with [`Styler::warning_prefix`].
    pub(crate) fn emit(&self, styler: &Styler) {
        if let Some(line) = self.files_line() {
            println!("{line}");
        }
        for warning in &self.warnings {
            eprintln!("{}: {warning}", styler.warning_prefix());
        }
    }

    pub(crate) fn files_line(&self) -> Option<String> {
        files_line(self.opt_out, self.had_local_targets, &self.files)
    }
}

/// Cheap dry-run summary. Runs collect+resolve when pandoc is available
/// so the line matches a real create.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn dry_run_line(
    pandoc: Option<&OsStr>,
    source: &Path,
    markdown: &str,
    vault_root: &Path,
    scratch: &Path,
) -> Option<String> {
    dry_run_line_with_carry(pandoc, source, markdown, vault_root, scratch, None)
}

pub(crate) fn dry_run_line_with_carry(
    pandoc: Option<&OsStr>,
    source: &Path,
    markdown: &str,
    vault_root: &Path,
    scratch: &Path,
    carry_store: Option<(&str, &str, &[u8])>,
) -> Option<String> {
    if !has_link_candidates(markdown) {
        return None;
    }
    let pass = prepare_with_carry(
        pandoc,
        source,
        source,
        markdown,
        vault_root,
        scratch,
        carry_store,
    );
    pass.files_line()
}

/// Frontmatter `bob-local-links: false`.
pub(crate) fn opted_out(markdown: &str) -> bool {
    let Some((entries, _)) = super::frontmatter::split_frontmatter(markdown)
    else {
        return false;
    };
    for raw in entries {
        let entry = super::frontmatter::parse_frontmatter_entry(&raw);
        if entry.key.as_deref() != Some("bob_local_links") {
            continue;
        }
        return match entry.value {
            Some(super::model::MarkerValue::Bool(false)) => true,
            Some(super::model::MarkerValue::String(value)) => {
                value.eq_ignore_ascii_case("false")
            }
            _ => false,
        };
    }
    false
}

/// Over-match: a markdown link opener or a scheme-like token. May
/// over-match; must never under-match, so every pandoc `Link` is
/// collected.
pub(crate) fn has_link_candidates(markdown: &str) -> bool {
    markdown.contains("](") || has_bare_uri_candidate(markdown)
}

fn has_bare_uri_candidate(markdown: &str) -> bool {
    let bytes = markdown.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'+' | b'.' | b'-'))
            {
                i += 1;
            }
            if i < bytes.len()
                && bytes[i] == b':'
                && i + 1 < bytes.len()
                && !bytes[i + 1].is_ascii_whitespace()
                && i > start
            {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

/// Collect → resolve → write `results.json`. Never fails the import:
/// a collect error still installs a swap filter that demotes non-keep
/// links so scheme-less `/URI` cannot ship.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn prepare(
    pandoc: Option<&OsStr>,
    collect_source: &Path,
    origin_source: &Path,
    markdown: &str,
    vault_root: &Path,
    scratch: &Path,
) -> LocalLinksPass {
    prepare_with_carry(
        pandoc,
        collect_source,
        origin_source,
        markdown,
        vault_root,
        scratch,
        None,
    )
}

pub(crate) fn prepare_with_carry(
    pandoc: Option<&OsStr>,
    collect_source: &Path,
    origin_source: &Path,
    markdown: &str,
    vault_root: &Path,
    scratch: &Path,
    carry_store: Option<(&str, &str, &[u8])>,
) -> LocalLinksPass {
    let source_repo = source_repo_for(origin_source);
    if !has_link_candidates(markdown) {
        return LocalLinksPass::skipped(source_repo);
    }
    let workdir = scratch.join("local-links");
    if let Err(error) = fs::create_dir_all(&workdir) {
        return fallback_pass(
            &workdir,
            format!(
                "create local-links workdir {}: {error}",
                workdir.display()
            ),
            source_repo,
        );
    }
    let filter_path = workdir.join("local-links.lua");
    if let Err(error) = fs::write(&filter_path, SWAP_FILTER) {
        return fallback_pass(
            &workdir,
            format!(
                "write local-links filter {}: {error}",
                filter_path.display()
            ),
            source_repo,
        );
    }
    let results_path = workdir.join("results.json");
    let opt_out = opted_out(markdown);
    let Some(pandoc) = pandoc else {
        return resolved_pass(
            filter_path,
            results_path,
            Vec::new(),
            opt_out,
            origin_source,
            vault_root,
            source_repo,
            true,
            carry_store,
        );
    };
    let collected = match collect(pandoc, collect_source, &workdir) {
        Ok(items) => items,
        Err(_) => {
            return resolved_pass(
                filter_path,
                results_path,
                Vec::new(),
                opt_out,
                origin_source,
                vault_root,
                source_repo,
                true,
                carry_store,
            );
        }
    };
    resolved_pass(
        filter_path,
        results_path,
        collected,
        opt_out,
        origin_source,
        vault_root,
        source_repo,
        false,
        carry_store,
    )
}

fn fallback_pass(
    workdir: &Path,
    _reason: String,
    source_repo: Option<StoredSourceRepo>,
) -> LocalLinksPass {
    let filter_path = workdir.join("local-links.lua");
    let results_path = workdir.join("results.json");
    let _ = fs::create_dir_all(workdir);
    let _ = fs::write(&filter_path, SWAP_FILTER);
    let _ = write_results(
        &results_path,
        &SwapResults {
            opt_out: false,
            by_target: BTreeMap::new(),
        },
    );
    LocalLinksPass {
        filter: Some(LocalLinksFilter {
            filter: filter_path,
            results: results_path,
            carry_rel_paths: Vec::new(),
        }),
        files: Vec::new(),
        source_repo,
        opt_out: false,
        had_local_targets: true,
        warnings: Vec::new(),
        carry: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolved_pass(
    filter_path: PathBuf,
    results_path: PathBuf,
    collected: Vec<CollectedLink>,
    opt_out: bool,
    origin_source: &Path,
    vault_root: &Path,
    source_repo: Option<StoredSourceRepo>,
    force_safety_net: bool,
    carry_store: Option<(&str, &str, &[u8])>,
) -> LocalLinksPass {
    let ctx = ResolveContext::new(origin_source, vault_root);
    let mut first_order: Vec<String> = Vec::new();
    let mut autolink_only: BTreeMap<String, bool> = BTreeMap::new();
    for item in &collected {
        if !autolink_only.contains_key(&item.target) {
            first_order.push(item.target.clone());
            autolink_only.insert(item.target.clone(), item.autolink);
        } else if !item.autolink {
            autolink_only.insert(item.target.clone(), false);
        }
    }
    let mut by_target = BTreeMap::new();
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in &collected {
        *counts.entry(item.target.clone()).or_insert(0) += 1;
    }
    let mut had_local_targets = force_safety_net;
    let mut carry = if !opt_out {
        carry_store.map(|(ref_type, stem, source_bytes)| {
            carry::prepare(
                &ctx.source_dir,
                &ctx.boundary,
                vault_root,
                ref_type,
                stem,
                source_bytes,
                &first_order,
                scratch_from_results(&results_path),
            )
        })
    } else {
        None
    };
    if let Some(plan) = &mut carry {
        warnings.append(&mut plan.warnings);
    }
    for target in &first_order {
        let autolink = autolink_only.get(target).copied().unwrap_or(false);
        let mut outcome = resolve_target(target, autolink, opt_out, &ctx);
        if matches!(outcome, LinkOutcome::Unlinked { .. })
            && let Some(plan) = &carry
            && let Some(decision) = plan.linked.get(target)
        {
            outcome = match decision {
                Ok(index) => {
                    let file = &plan.files[*index];
                    let path =
                        file.relative.to_string_lossy().replace('\\', "/");
                    let (_, fragment) = split_query_fragment(target);
                    let fragment = fragment
                        .filter(|value| !value.is_empty())
                        .map(|value| {
                            if let Some(id) = value.strip_prefix('^') {
                                LinkFragment::Block(id.to_string())
                            } else {
                                LinkFragment::Heading(value.to_string())
                            }
                        });
                    LinkOutcome::Carried {
                        uri: obsidian_uri_with_fragment(
                            &ctx.vault_name,
                            &path,
                            fragment.as_ref(),
                        ),
                        path,
                        sha256: file.sha256.clone(),
                        bytes: file.bytes,
                    }
                }
                Err(reason) => LinkOutcome::Unlinked {
                    reason: reason.clone(),
                },
            };
        }
        match &outcome {
            LinkOutcome::Keep => {
                by_target.insert(
                    target.clone(),
                    SwapEntry {
                        action: "keep".to_string(),
                        uri: None,
                    },
                );
            }
            LinkOutcome::Vault { uri, .. } => {
                had_local_targets = true;
                by_target.insert(
                    target.clone(),
                    SwapEntry {
                        action: "rewrite".to_string(),
                        uri: Some(uri.clone()),
                    },
                );
            }
            LinkOutcome::Carried { uri, .. } => {
                had_local_targets = true;
                by_target.insert(
                    target.clone(),
                    SwapEntry {
                        action: "rewrite".to_string(),
                        uri: Some(uri.clone()),
                    },
                );
            }
            LinkOutcome::Unlinked { .. } => {
                had_local_targets = true;
                by_target.insert(
                    target.clone(),
                    SwapEntry {
                        action: "unlink".to_string(),
                        uri: None,
                    },
                );
            }
        }
        if let Some(record) = stored_file(target, &outcome) {
            files.push(record);
        }
        if let LinkOutcome::Unlinked { reason } = &outcome
            && should_warn(reason, autolink)
        {
            let mut message =
                format!("unlinked local file {target} ({})", reason.as_label());
            let n = counts.get(target).copied().unwrap_or(1);
            if n > 1 {
                message.push_str(&format!(" ({n} links)"));
            }
            warnings.push(message);
        }
    }
    if let Some(plan) = &carry {
        for file in &plan.files {
            if file.target.starts_with("image in ") {
                files.push(StoredFile {
                    target: file.target.clone(),
                    kind: FileKind::Carried,
                    path: Some(
                        file.relative.to_string_lossy().replace('\\', "/"),
                    ),
                    uri: None,
                    sha256: Some(file.sha256.clone()),
                    bytes: Some(file.bytes),
                    reason: None,
                });
            }
        }
        files.extend(plan.extra_files.iter().cloned());
    }
    let _ = write_results(&results_path, &SwapResults { opt_out, by_target });
    let carry_rel_paths = carry
        .as_ref()
        .map(carry::CarryPlan::relative_paths)
        .unwrap_or_default();
    LocalLinksPass {
        filter: Some(LocalLinksFilter {
            filter: filter_path,
            results: results_path,
            carry_rel_paths,
        }),
        files,
        source_repo,
        opt_out,
        had_local_targets,
        warnings,
        carry,
    }
}

fn scratch_from_results(results: &Path) -> &Path {
    results
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."))
}

fn should_warn(reason: &UnlinkReason, autolink: bool) -> bool {
    match reason {
        UnlinkReason::OptOut => false,
        UnlinkReason::UnknownScheme(_) if autolink => false,
        _ => true,
    }
}

fn stored_file(target: &str, outcome: &LinkOutcome) -> Option<StoredFile> {
    match outcome {
        LinkOutcome::Keep => None,
        LinkOutcome::Vault {
            uri,
            path,
            sha256,
            bytes,
        } => Some(StoredFile {
            target: target.to_string(),
            kind: FileKind::Vault,
            path: Some(path.clone()),
            uri: Some(uri.clone()),
            sha256: Some(sha256.clone()),
            bytes: Some(*bytes),
            reason: None,
        }),
        LinkOutcome::Carried {
            uri,
            path,
            sha256,
            bytes,
        } => Some(StoredFile {
            target: target.to_string(),
            kind: FileKind::Carried,
            path: Some(path.clone()),
            uri: Some(uri.clone()),
            sha256: Some(sha256.clone()),
            bytes: Some(*bytes),
            reason: None,
        }),
        LinkOutcome::Unlinked { reason } => Some(StoredFile {
            target: target.to_string(),
            kind: FileKind::Unlinked,
            path: None,
            uri: None,
            sha256: None,
            bytes: None,
            reason: match reason {
                UnlinkReason::OptOut => None,
                other => Some(other.as_label()),
            },
        }),
    }
}

fn files_line(
    opt_out: bool,
    had_local_targets: bool,
    files: &[StoredFile],
) -> Option<String> {
    if !had_local_targets {
        return None;
    }
    if opt_out {
        return Some("files: off (bob-local-links: false)".to_string());
    }
    if files.is_empty() {
        return None;
    }
    let mut vault = 0usize;
    let mut reference = 0usize;
    let mut carried = 0usize;
    let mut carried_bytes = 0u64;
    let mut unlinked = 0usize;
    for file in files {
        match file.kind {
            FileKind::Vault => vault += 1,
            FileKind::Reference => reference += 1,
            FileKind::Carried => {
                carried += 1;
                carried_bytes += file.bytes.unwrap_or(0);
            }
            FileKind::Unlinked => unlinked += 1,
        }
    }
    let mut parts = Vec::new();
    if vault > 0 {
        parts.push(format!("{vault} in vault"));
    }
    if reference > 0 {
        parts.push(format!(
            "{reference} {}",
            if reference == 1 {
                "reference"
            } else {
                "references"
            }
        ));
    }
    if carried > 0 {
        parts.push(format!(
            "{carried} carried ({})",
            format_bytes(carried_bytes)
        ));
    }
    if unlinked > 0 {
        parts.push(format!("{unlinked} unlinked"));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("files: {}", parts.join(" · ")))
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let n = bytes as f64;
    if n >= MIB {
        format!("{:.1} MiB", n / MIB)
    } else if n >= KIB {
        format!("{:.1} KiB", n / KIB)
    } else {
        format!("{bytes} B")
    }
}

struct ResolveContext {
    source_dir: PathBuf,
    boundary: PathBuf,
    vault_root: Option<PathBuf>,
    vault_name: String,
}

impl ResolveContext {
    fn new(origin_source: &Path, vault_root: &Path) -> Self {
        let source_dir = origin_source
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let source_dir = canonicalize_or(&source_dir);
        let boundary = git_toplevel(&source_dir)
            .map(|path| canonicalize_or(&path))
            .unwrap_or_else(|| source_dir.clone());
        let vault_root = vault_root.canonicalize().ok().or_else(|| {
            vault_root.is_dir().then(|| canonicalize_or(vault_root))
        });
        let vault_name = vault_root
            .as_ref()
            .and_then(|root| root.file_name())
            .and_then(OsStr::to_str)
            .unwrap_or("vault")
            .to_string();
        Self {
            source_dir,
            boundary,
            vault_root,
            vault_name,
        }
    }
}

fn canonicalize_or(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Classify one authored target through rungs 0, 1, 2, 3, and 6.
fn resolve_target(
    target: &str,
    autolink: bool,
    opt_out: bool,
    ctx: &ResolveContext,
) -> LinkOutcome {
    let _ = autolink;
    if target.is_empty() {
        return unlinked(if opt_out {
            UnlinkReason::OptOut
        } else {
            UnlinkReason::Missing
        });
    }
    // Rung 0: same-document anchors stay with return_links.lua.
    if target.starts_with('#') {
        return LinkOutcome::Keep;
    }
    if let Some(scheme) = scheme_of(target) {
        // Rung 1: known URI schemes kept byte-exact.
        if is_keep_scheme(&scheme) {
            return LinkOutcome::Keep;
        }
        // Rung 2: any other scheme, including bare `file:line` autolinks.
        if opt_out {
            return unlinked(UnlinkReason::OptOut);
        }
        return unlinked(UnlinkReason::UnknownScheme(scheme));
    }
    if opt_out {
        return unlinked(UnlinkReason::OptOut);
    }
    match resolve_path_target(target, ctx) {
        Ok(LinkOutcome::Vault {
            uri,
            path,
            sha256,
            bytes,
        }) => LinkOutcome::Vault {
            uri,
            path,
            sha256,
            bytes,
        },
        Ok(other) => other,
        Err(reason) => unlinked(reason),
    }
}

fn unlinked(reason: UnlinkReason) -> LinkOutcome {
    LinkOutcome::Unlinked { reason }
}

fn scheme_of(target: &str) -> Option<String> {
    let bytes = target.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let mut i = 1;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || matches!(bytes[i], b'+' | b'.' | b'-'))
    {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b':' {
        Some(target[..i].to_ascii_lowercase())
    } else {
        None
    }
}

fn is_keep_scheme(scheme: &str) -> bool {
    KEEP_SCHEMES.contains(&scheme)
}

fn split_query_fragment(target: &str) -> (&str, Option<&str>) {
    let query = target.find('?');
    let fragment = target.find('#');
    match (query, fragment) {
        (Some(q), Some(f)) if q < f => (&target[..q], Some(&target[f + 1..])),
        (Some(_q), Some(f)) => (&target[..f], Some(&target[f + 1..])),
        (Some(q), None) => (&target[..q], None),
        (None, Some(f)) => (&target[..f], Some(&target[f + 1..])),
        (None, None) => (target, None),
    }
}

fn has_encoded_separator(path: &str) -> bool {
    let lower = path.as_bytes();
    let mut i = 0;
    while i + 2 < lower.len() {
        if lower[i] == b'%' {
            let h = lower[i + 1].to_ascii_lowercase();
            let l = lower[i + 2].to_ascii_lowercase();
            if h == b'2' && l == b'f' {
                return true;
            }
            if h == b'5' && l == b'c' {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn percent_decode_path(
    path: &str,
) -> std::result::Result<String, UnlinkReason> {
    if !path.as_bytes().contains(&b'%') {
        if path.bytes().any(|b| b < 0x20 || b == 0x7F) {
            return Err(UnlinkReason::OutsideSourceRepository);
        }
        return Ok(path.to_string());
    }
    if has_encoded_separator(path) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let high = bytes
                .get(i + 1)
                .copied()
                .and_then(from_hex)
                .ok_or(UnlinkReason::OutsideSourceRepository)?;
            let low = bytes
                .get(i + 2)
                .copied()
                .and_then(from_hex)
                .ok_or(UnlinkReason::OutsideSourceRepository)?;
            out.push(high * 16 + low);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.iter().any(|b| *b < 0x20 || *b == 0x7F) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    String::from_utf8(out).map_err(|_| UnlinkReason::OutsideSourceRepository)
}

fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn resolve_path_target(
    target: &str,
    ctx: &ResolveContext,
) -> std::result::Result<LinkOutcome, UnlinkReason> {
    let (path_part, fragment) = split_query_fragment(target);
    if path_part.is_empty() {
        return Err(UnlinkReason::Missing);
    }
    let decoded = percent_decode_path(path_part)?;
    let joined = join_target(&ctx.source_dir, &decoded);
    let normalized = lexical_normalize(&joined);
    if !is_under(&normalized, &ctx.boundary) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    match fs::symlink_metadata(&normalized) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let canonical = fs::canonicalize(&normalized)
                .map_err(|_| UnlinkReason::OutsideSourceRepository)?;
            if !is_under(&canonical, &ctx.boundary) {
                return Err(UnlinkReason::OutsideSourceRepository);
            }
            classify_existing(&canonical, fragment, ctx)
        }
        Ok(meta) if meta.is_dir() => Err(UnlinkReason::Directory),
        Ok(_) => {
            let canonical = fs::canonicalize(&normalized)
                .unwrap_or_else(|_| normalized.clone());
            if !is_under(&canonical, &ctx.boundary) {
                return Err(UnlinkReason::OutsideSourceRepository);
            }
            classify_existing(&canonical, fragment, ctx)
        }
        Err(_) => Err(UnlinkReason::Missing),
    }
}

fn join_target(source_dir: &Path, decoded: &str) -> PathBuf {
    let target = Path::new(decoded);
    if target.is_absolute() {
        target.to_path_buf()
    } else {
        source_dir.join(target)
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(component),
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            Component::Normal(name) => out.push(name),
        }
    }
    out
}

fn is_under(path: &Path, boundary: &Path) -> bool {
    let path = lexical_normalize(path);
    let boundary = lexical_normalize(boundary);
    path == boundary || path.starts_with(&boundary)
}

fn classify_existing(
    canonical: &Path,
    fragment: Option<&str>,
    ctx: &ResolveContext,
) -> std::result::Result<LinkOutcome, UnlinkReason> {
    if canonical.is_dir() {
        return Err(UnlinkReason::Directory);
    }
    let Some(vault_root) = ctx.vault_root.as_ref() else {
        return Err(UnlinkReason::Missing);
    };
    let Ok(relative) = canonical.strip_prefix(vault_root) else {
        return Err(UnlinkReason::Missing);
    };
    if relative.as_os_str().is_empty() {
        return Err(UnlinkReason::Directory);
    }
    if relative_has_dot_directory(relative) {
        return Err(UnlinkReason::Missing);
    }
    let rel = relative.to_string_lossy().replace('\\', "/");
    let uri = match fragment.filter(|value| !value.is_empty()) {
        Some(fragment) => {
            let parsed = if let Some(id) = fragment.strip_prefix('^') {
                LinkFragment::Block(id.to_string())
            } else {
                LinkFragment::Heading(fragment.to_string())
            };
            obsidian_uri_with_fragment(&ctx.vault_name, &rel, Some(&parsed))
        }
        None => obsidian_uri(&ctx.vault_name, &rel),
    };
    let bytes = fs::read(canonical).unwrap_or_default();
    let sha256 = hex::encode(Sha256::digest(&bytes));
    Ok(LinkOutcome::Vault {
        uri,
        path: rel,
        sha256,
        bytes: bytes.len() as u64,
    })
}

fn write_results(path: &Path, results: &SwapResults) -> Result<()> {
    let json = serde_json::to_string(results).map_err(|error| {
        CommandError::new(format!(
            "encode local-links results {}: {error}",
            path.display()
        ))
    })?;
    fs::write(path, json).map_err(|error| {
        CommandError::new(format!(
            "write local-links results {}: {error}",
            path.display()
        ))
    })
}

fn collect(
    pandoc: &OsStr,
    source: &Path,
    workdir: &Path,
) -> Result<Vec<CollectedLink>> {
    fs::create_dir_all(workdir).map_err(|error| {
        CommandError::new(format!(
            "create local-links workdir {}: {error}",
            workdir.display()
        ))
    })?;
    let filter_path = workdir.join("local-links-collect.lua");
    fs::write(&filter_path, COLLECT_FILTER).map_err(|error| {
        CommandError::new(format!(
            "write collect filter {}: {error}",
            filter_path.display()
        ))
    })?;
    let manifest_path = workdir.join("manifest.json");
    let throwaway = workdir.join("collect.out");
    let output = Command::new(pandoc)
        .arg(source)
        .arg("--preserve-tabs")
        .arg("-f")
        .arg(super::code_catalog::MARKDOWN_PANDOC_READER)
        .arg("-o")
        .arg(&throwaway)
        .arg("--lua-filter")
        .arg(&filter_path)
        .arg("--metadata")
        .arg(format!(
            "{}={}",
            MANIFEST_METADATA_KEY,
            manifest_path.display()
        ))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            CommandError::new(format!(
                "run pandoc local-links collect {}: {error}",
                Path::new(pandoc).display()
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CommandError::new(format!(
            "pandoc local-links collect failed while reading {} (exit {}): {}",
            source.display(),
            output
                .status
                .code()
                .map_or_else(|| "signal".to_string(), |c| c.to_string()),
            stderr
        )));
    }
    let raw = fs::read_to_string(&manifest_path).map_err(|error| {
        CommandError::new(format!(
            "read local-links manifest {}: {error}",
            manifest_path.display()
        ))
    })?;
    parse_manifest(&raw)
}

fn parse_manifest(raw: &str) -> Result<Vec<CollectedLink>> {
    let entries: Vec<ManifestEntry> =
        serde_json::from_str(raw).map_err(|error| {
            CommandError::new(format!("parse local-links manifest: {error}"))
        })?;
    Ok(entries
        .into_iter()
        .map(|entry| CollectedLink {
            target: entry.target,
            autolink: entry.autolink,
        })
        .collect())
}

fn git_toplevel(dir: &Path) -> Option<PathBuf> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("rev-parse")
        .arg("--show-toplevel")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

fn git_head(dir: &Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("rev-parse")
        .arg("HEAD")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn git_origin(dir: &Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .arg("config")
        .arg("--get")
        .arg("remote.origin.url")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn source_repo_for(source: &Path) -> Option<StoredSourceRepo> {
    let dir = source.parent().unwrap_or(source);
    let toplevel = git_toplevel(dir)?;
    let commit = git_head(&toplevel)?;
    let relative = source.strip_prefix(&toplevel).ok()?;
    let path = relative.to_string_lossy().replace('\\', "/");
    Some(StoredSourceRepo {
        remote: git_origin(&toplevel),
        path,
        commit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs, os::unix::fs::symlink};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = env::temp_dir().join(format!(
                "bob-cli-local-links-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp directory");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn git_init(dir: &Path) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["init", "-q"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .status()
            .expect("git init");
        assert!(status.success(), "git init");
    }

    fn ctx_for(temp: &TempDir) -> ResolveContext {
        git_init(&temp.path);
        let vault = temp.path.join("vault");
        fs::create_dir_all(&vault).expect("vault");
        let source = temp.path.join("src/doc.md");
        fs::create_dir_all(source.parent().expect("src")).expect("src");
        fs::write(&source, "# Doc\n").expect("source");
        ResolveContext::new(&source, &vault)
    }

    #[test]
    fn rung0_keeps_hash_anchors() {
        let temp = TempDir::new("rung0");
        let ctx = ctx_for(&temp);
        assert_eq!(
            resolve_target("#Heading", false, false, &ctx),
            LinkOutcome::Keep
        );
    }

    #[test]
    fn rung1_keeps_known_schemes() {
        let temp = TempDir::new("rung1");
        let ctx = ctx_for(&temp);
        for target in [
            "https://example.com/x?q=1#frag",
            "http://example.com",
            "mailto:a@b.c",
            "tel:+1555",
            "obsidian://open?vault=v&file=n",
        ] {
            assert_eq!(
                resolve_target(target, false, false, &ctx),
                LinkOutcome::Keep,
                "{target}"
            );
        }
    }

    #[test]
    fn rung2_unlinks_unknown_schemes() {
        let temp = TempDir::new("rung2");
        let ctx = ctx_for(&temp);
        match resolve_target("create.rs:12", true, false, &ctx) {
            LinkOutcome::Unlinked {
                reason: UnlinkReason::UnknownScheme(scheme),
            } => assert_eq!(scheme, "create.rs"),
            other => panic!("{other:?}"),
        }
        match resolve_target("ftp://files.example/a", false, false, &ctx) {
            LinkOutcome::Unlinked {
                reason: UnlinkReason::UnknownScheme(scheme),
            } => assert_eq!(scheme, "ftp"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rung3_builds_snapshot_style_vault_uri() {
        let temp = TempDir::new("rung3");
        git_init(&temp.path);
        let vault = temp.path.join("vault");
        fs::create_dir_all(vault.join("notes")).expect("notes");
        fs::write(vault.join("notes/hello.md"), "# Hi\n").expect("note");
        // Put the source inside the vault so relative links stay in-repo.
        let source = vault.join("notes/doc.md");
        fs::write(&source, "# Doc\n").expect("source in vault");
        let ctx = ResolveContext::new(&source, &vault);
        let outcome = resolve_target("hello.md#Heading", false, false, &ctx);
        let LinkOutcome::Vault { uri, path, .. } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(path, "notes/hello.md");
        let expected = obsidian_uri_with_fragment(
            vault.file_name().unwrap().to_str().unwrap(),
            "notes/hello.md",
            Some(&LinkFragment::Heading("Heading".to_string())),
        );
        assert_eq!(uri, expected);
        assert!(uri.contains("%23"), "fragment inside file param: {uri}");
    }

    #[test]
    fn rung5_carries_outside_markdown_and_records_its_digest() {
        let temp = TempDir::new("rung5");
        let repo = temp.path.join("checkout");
        let vault = temp.path.join("vault");
        fs::create_dir_all(repo.join("source")).expect("source dir");
        fs::create_dir_all(&vault).expect("vault");
        git_init(&repo);
        git_init(&vault);
        let source = repo.join("source/doc.md");
        let markdown = "# Source\n\n[read](../reference.md#Part)\n";
        let source_bytes = markdown.as_bytes();
        fs::write(&source, markdown).expect("source");
        let reference = b"# Reference\n";
        fs::write(repo.join("reference.md"), reference).expect("reference");
        let fake_pandoc = temp.path.join("pandoc");
        fs::write(
            &fake_pandoc,
            "#!/bin/sh\nfor arg in \"$@\"; do\n  case \"$arg\" in bob-local-links-manifest=*) manifest=\"${arg#*=}\";; esac\ndone\nprintf '%s\\n' '[{\"target\":\"../reference.md#Part\",\"autolink\":false}]' > \"$manifest\"\n",
        )
        .expect("fake pandoc");
        let mut permissions = fs::metadata(&fake_pandoc).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o755);
        fs::set_permissions(&fake_pandoc, permissions).expect("executable");

        let pass = prepare_with_carry(
            Some(fake_pandoc.as_os_str()),
            &source,
            &source,
            markdown,
            &vault,
            &temp.path.join("scratch"),
            Some(("chat", "reading", source_bytes)),
        );
        let file = pass
            .files
            .iter()
            .find(|file| file.kind == FileKind::Carried)
            .expect("carried manifest entry");
        let hash12 = super::super::source_store::hash12_for(source_bytes);
        assert_eq!(
            file.path.as_deref(),
            Some(
                format!(
                    "_generated/ref-files/chat/reading--{hash12}/reference.md"
                )
                .as_str()
            )
        );
        let expected_sha = hex::encode(Sha256::digest(reference));
        assert_eq!(file.sha256.as_deref(), Some(expected_sha.as_str()));
        assert_eq!(file.bytes, Some(reference.len() as u64));
        assert!(pass.files_line().unwrap().contains("1 carried"));
        assert!(
            file.uri
                .as_deref()
                .is_some_and(|uri| uri.contains("%23Part")),
            "fragment should be carried: {file:?}"
        );
    }

    #[test]
    fn missing_and_directory_unlink() {
        let temp = TempDir::new("missing");
        git_init(&temp.path);
        let vault = temp.path.join("vault");
        fs::create_dir_all(vault.join("notes")).expect("notes");
        fs::create_dir_all(vault.join("notes/subdir")).expect("subdir");
        let source = vault.join("notes/doc.md");
        fs::write(&source, "# Doc\n").expect("source");
        let ctx = ResolveContext::new(&source, &vault);
        assert!(matches!(
            resolve_target("gone.md", false, false, &ctx),
            LinkOutcome::Unlinked {
                reason: UnlinkReason::Missing
            }
        ));
        assert!(matches!(
            resolve_target("subdir", false, false, &ctx),
            LinkOutcome::Unlinked {
                reason: UnlinkReason::Directory
            }
        ));
    }

    #[test]
    fn encoded_separator_and_symlink_escape_are_outside() {
        let temp = TempDir::new("hostile");
        let vault = temp.path.join("vault");
        fs::create_dir_all(vault.join("notes")).expect("notes");
        git_init(&vault);
        let source = vault.join("notes/doc.md");
        fs::write(&source, "# Doc\n").expect("source");
        let outside = temp.path.join("secret.md");
        fs::write(&outside, "nope\n").expect("outside");
        let ctx = ResolveContext::new(&source, &vault);
        assert!(matches!(
            resolve_target("foo%2Fbar.md", false, false, &ctx),
            LinkOutcome::Unlinked {
                reason: UnlinkReason::OutsideSourceRepository
            }
        ));
        let link = vault.join("notes/escape.md");
        symlink(&outside, &link).expect("symlink");
        assert!(matches!(
            resolve_target("escape.md", false, false, &ctx),
            LinkOutcome::Unlinked {
                reason: UnlinkReason::OutsideSourceRepository
            }
        ));
    }

    #[test]
    fn opt_out_demotes_non_keep_targets() {
        let temp = TempDir::new("optout");
        git_init(&temp.path);
        let vault = temp.path.join("vault");
        fs::create_dir_all(vault.join("notes")).expect("notes");
        fs::write(vault.join("notes/hello.md"), "# Hi\n").expect("note");
        let source = vault.join("notes/doc.md");
        fs::write(&source, "# Doc\n").expect("source");
        let ctx = ResolveContext::new(&source, &vault);
        assert_eq!(
            resolve_target("https://ex.com", false, true, &ctx),
            LinkOutcome::Keep
        );
        assert_eq!(resolve_target("#x", false, true, &ctx), LinkOutcome::Keep);
        assert!(matches!(
            resolve_target("hello.md", false, true, &ctx),
            LinkOutcome::Unlinked {
                reason: UnlinkReason::OptOut
            }
        ));
    }

    #[test]
    fn files_line_lists_nonzero_classes() {
        let files = vec![
            StoredFile {
                target: "a.md".into(),
                kind: FileKind::Vault,
                path: Some("a.md".into()),
                uri: Some("obsidian://open".into()),
                sha256: None,
                bytes: Some(1),
                reason: None,
            },
            StoredFile {
                target: "b.md".into(),
                kind: FileKind::Vault,
                path: Some("b.md".into()),
                uri: Some("obsidian://open".into()),
                sha256: None,
                bytes: Some(1),
                reason: None,
            },
            StoredFile {
                target: "c.md".into(),
                kind: FileKind::Unlinked,
                path: None,
                uri: None,
                sha256: None,
                bytes: None,
                reason: Some("missing".into()),
            },
            StoredFile {
                target: "d.pdf".into(),
                kind: FileKind::Reference,
                path: Some("lib/chat/d.pdf".into()),
                uri: Some("bob-ref://chat/d".into()),
                sha256: None,
                bytes: None,
                reason: None,
            },
            StoredFile {
                target: "e.png".into(),
                kind: FileKind::Carried,
                path: Some("carried/e.png".into()),
                uri: None,
                sha256: None,
                bytes: Some(2048),
                reason: None,
            },
        ];
        assert_eq!(
            files_line(false, true, &files).as_deref(),
            Some(
                "files: 2 in vault · 1 reference · 1 carried (2.0 KiB) · 1 unlinked"
            )
        );
        assert_eq!(
            files_line(true, true, &files).as_deref(),
            Some("files: off (bob-local-links: false)")
        );
        assert_eq!(files_line(false, false, &[]), None);
        assert_eq!(files_line(true, false, &[]), None);
    }

    #[test]
    fn opted_out_reads_frontmatter() {
        assert!(opted_out("---\nbob-local-links: false\n---\n\n# Hi\n"));
        assert!(!opted_out("---\nbob-local-links: true\n---\n\n# Hi\n"));
        assert!(!opted_out("# Hi\n"));
    }

    #[test]
    fn prescan_finds_markdown_and_bare_uri() {
        assert!(has_link_candidates("see [x](y.md)"));
        assert!(has_link_candidates("see create.rs:12"));
        assert!(!has_link_candidates("no links here"));
    }

    #[test]
    fn utf8_vault_names_round_trip() {
        let temp = TempDir::new("utf8");
        git_init(&temp.path);
        let vault = temp.path.join("vault");
        fs::create_dir_all(vault.join("notes")).expect("notes");
        fs::write(vault.join("notes/café.md"), "# Hi\n").expect("note");
        let source = vault.join("notes/doc.md");
        fs::write(&source, "# Doc\n").expect("source");
        let ctx = ResolveContext::new(&source, &vault);
        let outcome = resolve_target("caf%C3%A9.md", false, false, &ctx);
        let LinkOutcome::Vault { path, .. } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(path, "notes/café.md");
    }
}
