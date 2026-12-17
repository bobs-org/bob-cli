//! Rung 4: bake `obsidian://bob-ref` links for unambiguous reference matches.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{source_repo_for, ResolveContext, UnlinkReason};
use crate::native::highlights_ref::{
    note_snapshot::percent_encode, source_store,
};
use crate::native::ref_library::{self, LibraryConfig};

/// One baked reference landing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Match {
    pub(crate) uri: String,
    pub(crate) path: String,
    pub(crate) sha256: Option<String>,
    pub(crate) bytes: Option<u64>,
}

/// Read-only store-digest and identity index, built lazily from the
/// reference library when a document has local path targets.
#[derive(Debug, Clone, Default)]
pub(crate) struct Lookup {
    hits: Vec<Hit>,
    by_hash12: BTreeMap<String, Vec<usize>>,
    by_origin: BTreeMap<String, Vec<usize>>,
    by_repo: BTreeMap<(String, String), Vec<usize>>,
    by_id: BTreeMap<String, Vec<usize>>,
    by_source_pdf: BTreeMap<String, Vec<usize>>,
}

#[derive(Debug, Clone, Default)]
struct Hit {
    id: String,
    hash12: Option<String>,
    pointer: Option<String>,
    source_pdf: Option<String>,
    title: String,
    origin: Option<String>,
    repo: Option<(String, String)>,
    digest: Option<String>,
    bytes: Option<u64>,
}

impl Lookup {
    pub(crate) fn load(vault_root: &Path) -> Self {
        let ref_dir = ref_library::configured_ref_dir(vault_root);
        if !ref_dir.is_dir() {
            return Self::default();
        }
        let Ok(index) = ref_library::build_index(&LibraryConfig {
            bob_dir: vault_root.to_path_buf(),
            ref_dir,
            xlib_dir: vault_root.join("xlib"),
        }) else {
            return Self::default();
        };
        let mut lookup = Self::default();
        for row in &index.rows {
            let id = row
                .id
                .clone()
                .or_else(|| row.marker_id.clone())
                .unwrap_or_default();
            let pointer = row.source_markdown.clone();
            let hash12 = pointer
                .as_deref()
                .and_then(hash12_from_pointer)
                .map(str::to_string);
            let mut digest = None;
            let mut bytes = None;
            let mut origin = None;
            let mut repo = None;
            if let Some(pointer) = pointer.as_deref() {
                let read = source_store::read_store(vault_root, pointer);
                if let Some(raw) = read.bytes {
                    digest = Some(source_store::sha256_hex(&raw));
                    bytes = Some(raw.len() as u64);
                }
                if let Some(catalog) = read.catalog {
                    if !catalog.source.origin.is_empty() {
                        origin = Some(catalog.source.origin);
                    }
                    if let Some(stored) = catalog.source.repo
                        && let Some(remote) = stored.remote
                    {
                        repo = Some((remote, stored.path));
                    }
                }
            }
            lookup.hits.push(Hit {
                id,
                hash12,
                pointer,
                source_pdf: row.source_pdf.clone(),
                title: row.title.clone(),
                origin,
                repo,
                digest,
                bytes,
            });
        }
        lookup.build_maps();
        lookup
    }

    fn build_maps(&mut self) {
        for (i, hit) in self.hits.iter().enumerate() {
            if let Some(hash12) = hit.hash12.as_deref() {
                self.by_hash12
                    .entry(hash12.to_string())
                    .or_default()
                    .push(i);
            }
            if let Some(origin) = hit.origin.as_deref() {
                self.by_origin
                    .entry(normalize_key(origin))
                    .or_default()
                    .push(i);
                if let Ok(canonical) = fs::canonicalize(origin) {
                    self.by_origin
                        .entry(normalize_key(&canonical.to_string_lossy()))
                        .or_default()
                        .push(i);
                }
            }
            if let Some(repo) = hit.repo.clone() {
                self.by_repo.entry(repo).or_default().push(i);
            }
            if !hit.id.is_empty() {
                self.by_id.entry(hit.id.clone()).or_default().push(i);
            }
            if let Some(pdf) = hit.source_pdf.as_deref() {
                self.by_source_pdf
                    .entry(normalize_key(pdf))
                    .or_default()
                    .push(i);
            }
        }
    }

    /// Gate class `bob_ref`: `src` names an existing store and a
    /// reference resolves, or `id` resolves.
    pub(crate) fn resolves(&self, src: Option<&str>, id: Option<&str>) -> bool {
        if let Some(src) = src.filter(|value| is_hash12(value))
            && self.src_resolves(src)
        {
            return true;
        }
        id.filter(|value| !value.is_empty())
            .is_some_and(|id| self.by_id.contains_key(id))
    }

    fn src_resolves(&self, src: &str) -> bool {
        self.by_hash12.get(src).is_some_and(|indices| {
            indices.iter().any(|&i| self.hits[i].digest.is_some())
        })
    }

    pub(super) fn match_lib_pdf(&self, vault_rel: &str) -> Option<Match> {
        let key = normalize_key(vault_rel);
        let index = unique_index(self.by_source_pdf.get(&key)?)?;
        self.hit_to_match(&self.hits[index], None, None)
    }

    pub(super) fn match_target(
        &self,
        target: &str,
        ctx: &ResolveContext,
    ) -> Option<Match> {
        let file = resolve_existing_file(target, ctx).ok()??;
        let bytes = fs::read(&file).ok()?;
        let digest = hex::encode(Sha256::digest(&bytes));
        if let Some(hit) = self.match_digest(&digest) {
            return self.hit_to_match(
                hit,
                Some(digest),
                Some(bytes.len() as u64),
            );
        }
        if let Some(hit) = self.match_origin_or_repo(target, &file, ctx) {
            return self.hit_to_match(
                hit,
                Some(digest),
                Some(bytes.len() as u64),
            );
        }
        self.match_stem_and_h1(&file, &bytes).and_then(|hit| {
            self.hit_to_match(hit, Some(digest), Some(bytes.len() as u64))
        })
    }

    fn match_digest(&self, digest: &str) -> Option<&Hit> {
        if digest.len() < 12 {
            return None;
        }
        let hash12 = &digest[..12];
        let indices = self.by_hash12.get(hash12)?;
        let matches: Vec<&Hit> = indices
            .iter()
            .filter_map(|&i| {
                let hit = &self.hits[i];
                (hit.digest.as_deref() == Some(digest)).then_some(hit)
            })
            .collect();
        match matches.as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }

    fn match_origin_or_repo(
        &self,
        target: &str,
        file: &Path,
        ctx: &ResolveContext,
    ) -> Option<&Hit> {
        let mut candidates = Vec::new();
        let (path_part, _) = super::split_query_fragment(target);
        if let Ok(decoded) = super::percent_decode_path(path_part) {
            extend_unique(
                &mut candidates,
                self.by_origin.get(&normalize_key(&decoded)),
            );
            let joined = super::join_target(&ctx.source_dir, &decoded);
            extend_unique(
                &mut candidates,
                self.by_origin
                    .get(&normalize_key(&joined.to_string_lossy())),
            );
        }
        extend_unique(
            &mut candidates,
            self.by_origin.get(&normalize_key(&file.to_string_lossy())),
        );
        if let Ok(canonical) = fs::canonicalize(file) {
            extend_unique(
                &mut candidates,
                self.by_origin
                    .get(&normalize_key(&canonical.to_string_lossy())),
            );
        }
        if let Some(repo) = source_repo_for(file)
            && let Some(remote) = repo.remote
        {
            extend_unique(
                &mut candidates,
                self.by_repo.get(&(remote, repo.path)),
            );
        }
        unique_index(&candidates).map(|i| &self.hits[i])
    }

    fn match_stem_and_h1(&self, file: &Path, bytes: &[u8]) -> Option<&Hit> {
        let stem = file.file_stem()?.to_str()?;
        let indices = self.by_id.get(stem)?;
        let index = unique_index(indices)?;
        let hit = &self.hits[index];
        let markdown = std::str::from_utf8(bytes).ok()?;
        let heading = first_h1(markdown)?;
        (heading == hit.title.trim()).then_some(hit)
    }

    fn hit_to_match(
        &self,
        hit: &Hit,
        sha256: Option<String>,
        bytes: Option<u64>,
    ) -> Option<Match> {
        let uri = bob_ref_uri(hit.hash12.as_deref(), &hit.id)?;
        let path = hit
            .pointer
            .clone()
            .or_else(|| hit.source_pdf.clone())
            .unwrap_or_else(|| hit.id.clone());
        Some(Match {
            uri,
            path,
            sha256: sha256.or_else(|| hit.digest.clone()),
            bytes: bytes.or(hit.bytes),
        })
    }
}

/// Vault-relative `lib/**.pdf` fall-through from rung 3.
pub(crate) fn is_lib_pdf(vault_rel: &str) -> bool {
    let rel = normalize_key(vault_rel);
    rel.starts_with("lib/") && rel.to_ascii_lowercase().ends_with(".pdf")
}

pub(crate) fn bob_ref_uri(src: Option<&str>, id: &str) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(src) = src.filter(|value| is_hash12(value)) {
        parts.push(format!("src={src}"));
    }
    if !id.is_empty() {
        parts.push(format!("id={}", percent_encode(id)));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("obsidian://bob-ref?{}", parts.join("&")))
}

pub(crate) fn hash12_from_pointer(pointer: &str) -> Option<&str> {
    let name = Path::new(pointer).parent()?.file_name()?.to_str()?;
    let (_, hash) = name.rsplit_once("--")?;
    is_hash12(hash).then_some(hash)
}

fn is_hash12(value: &str) -> bool {
    value.len() == 12
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn normalize_key(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_string()
}

fn unique_index(indices: &[usize]) -> Option<usize> {
    let mut seen = Vec::new();
    for index in indices {
        if !seen.contains(index) {
            seen.push(*index);
        }
    }
    match seen.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

fn extend_unique(out: &mut Vec<usize>, indices: Option<&Vec<usize>>) {
    if let Some(indices) = indices {
        for index in indices {
            if !out.contains(index) {
                out.push(*index);
            }
        }
    }
}

fn first_h1(markdown: &str) -> Option<String> {
    let body = super::super::frontmatter::split_frontmatter(markdown)
        .map(|(_, body)| body)
        .unwrap_or_else(|| markdown.to_string());
    for line in body.lines() {
        if let Some((1, title)) = crate::native::markdown::atx_heading(line) {
            return Some(title.trim().to_string());
        }
    }
    None
}

fn resolve_existing_file(
    target: &str,
    ctx: &ResolveContext,
) -> std::result::Result<Option<PathBuf>, UnlinkReason> {
    if target.starts_with('#') || super::scheme_of(target).is_some() {
        return Ok(None);
    }
    let (path, _) = super::split_query_fragment(target);
    if path.is_empty() {
        return Ok(None);
    }
    let decoded = super::percent_decode_path(path)?;
    let joined = super::join_target(&ctx.source_dir, &decoded);
    let normalized = super::lexical_normalize(&joined);
    if !super::is_under(&normalized, &ctx.boundary) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    let metadata = match fs::symlink_metadata(&normalized) {
        Ok(metadata) => metadata,
        Err(_) => return Ok(None),
    };
    if metadata.file_type().is_symlink() {
        let canonical = fs::canonicalize(&normalized)
            .map_err(|_| UnlinkReason::OutsideSourceRepository)?;
        if !super::is_under(&canonical, &ctx.boundary) {
            return Err(UnlinkReason::OutsideSourceRepository);
        }
        if canonical.is_file() {
            return Ok(Some(canonical));
        }
        return Ok(None);
    }
    if metadata.is_dir() {
        return Ok(None);
    }
    let canonical =
        fs::canonicalize(&normalized).unwrap_or_else(|_| normalized.clone());
    if !super::is_under(&canonical, &ctx.boundary) {
        return Err(UnlinkReason::OutsideSourceRepository);
    }
    Ok(Some(canonical))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash12_from_store_pointer() {
        assert_eq!(
            hash12_from_pointer(
                ".bob/ref-sources/chat/old--0123456789ab/source.md"
            ),
            Some("0123456789ab")
        );
        assert_eq!(
            hash12_from_pointer(".bob/ref-sources/chat/old/source.md"),
            None
        );
        assert_eq!(
            hash12_from_pointer(
                ".bob/ref-sources/chat/old--ABCDEF123456/source.md"
            ),
            None
        );
    }

    #[test]
    fn lib_pdf_detects_library_pdfs() {
        assert!(is_lib_pdf("lib/chat/weekly.pdf"));
        assert!(is_lib_pdf("lib/weekly.PDF"));
        assert!(!is_lib_pdf("notes/weekly.pdf"));
        assert!(!is_lib_pdf("lib/chat/weekly.md"));
    }

    #[test]
    fn bob_ref_uri_omits_src_without_a_store() {
        assert_eq!(
            bob_ref_uri(Some("0123456789ab"), "weekly"),
            Some("obsidian://bob-ref?src=0123456789ab&id=weekly".to_string())
        );
        assert_eq!(
            bob_ref_uri(None, "weekly"),
            Some("obsidian://bob-ref?id=weekly".to_string())
        );
        assert_eq!(bob_ref_uri(None, ""), None);
        assert_eq!(
            bob_ref_uri(None, "id with space"),
            Some("obsidian://bob-ref?id=id%20with%20space".to_string())
        );
    }
}
