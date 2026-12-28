//! Shared saved-source reads for references and agent requests.

use std::{
    fs,
    io::Read,
    path::{Component, Path},
};

use serde::Deserialize;

use super::{show::resolve_show, RefIndex, RefRow};
use crate::native::highlights_ref::local_links::StoredSourceRepo;
use crate::native::highlights_ref::source_store::{
    self, StoreRead, StoreStatus,
};

/// The pointer is frontmatter data. Restrict reads to the store's documented
/// layout so a malformed note cannot make `bob ref code` read outside the vault.
pub(crate) fn valid_store_pointer(pointer: &str) -> bool {
    let path = Path::new(pointer);
    let parts = path.components().collect::<Vec<_>>();
    parts.len() == 5
        && matches!(parts[0], Component::Normal(part) if part == ".bob")
        && matches!(parts[1], Component::Normal(part) if part == "ref-sources")
        && parts[2..]
            .iter()
            .all(|part| matches!(part, Component::Normal(_)))
        && matches!(parts[4], Component::Normal(part) if part == "source.md")
}

/// Read only the Git address. A request never needs the Markdown, local
/// origin, code blocks, or links. Even a growing catalog has a hard limit.
pub(crate) fn saved_source_repo(
    root: &Path,
    pointer: &str,
) -> Option<StoredSourceRepo> {
    const MAX_BYTES: u64 = 1024 * 1024;
    #[derive(Deserialize)]
    struct Catalog {
        source: Source,
    }
    #[derive(Deserialize)]
    struct Source {
        sha256: Option<String>,
        repo: StoredSourceRepo,
    }

    if !valid_store_pointer(pointer) {
        return None;
    }
    let path = root
        .canonicalize()
        .ok()?
        .join(pointer)
        .with_file_name("code.json");
    if path.canonicalize().ok()? != path {
        return None;
    }
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let source = serde_json::from_slice::<Catalog>(&bytes).ok()?.source;
    if let Some(digest) = source.sha256 {
        let (_, hash) =
            path.parent()?.file_name()?.to_str()?.rsplit_once("--")?;
        if digest.len() != 64
            || hash.len() != 12
            || !digest.starts_with(hash)
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
    }
    let repo = source.repo;
    if repo.path.is_empty()
        || repo.commit.is_empty()
        || !Path::new(&repo.path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    Some(repo)
}

pub(crate) fn source_read(index: &RefIndex, row: &RefRow) -> StoreRead {
    match row.source_markdown.as_deref() {
        None => source_store::read_store(&index.bob_dir, ""),
        Some(pointer) if pointer.trim().is_empty() => {
            source_store::read_store(&index.bob_dir, "")
        }
        Some(pointer) if valid_store_pointer(pointer) => {
            source_store::read_store(&index.bob_dir, pointer)
        }
        Some(_) => StoreRead {
            status: StoreStatus::SourceInvalid,
            detail: Some(
                "saved Markdown pointer is outside .bob/ref-sources".into(),
            ),
            bytes: None,
            catalog: None,
        },
    }
}

pub(crate) fn page_label(page: Option<u32>, page_end: Option<u32>) -> String {
    match (page, page_end) {
        (Some(start), Some(end)) if start != end => {
            format!("pp. {start}–{end}")
        }
        (Some(page), _) => format!("p. {page}"),
        _ => "p. ?".to_string(),
    }
}

pub(crate) fn shortest_ref(index: &RefIndex, row_index: usize) -> String {
    let row = &index.rows[row_index];
    let stem = row
        .path
        .rsplit('/')
        .next()
        .unwrap_or(&row.path)
        .strip_suffix(".md")
        .unwrap_or(&row.path);
    let mut candidates =
        vec![row.path.clone(), stem.to_string(), row.title.clone()];
    if let Some(id) = row.marker_id.as_deref() {
        candidates.push(id.to_string());
    }
    candidates.extend(row.urls.iter().cloned());
    candidates.extend(row.identity.arxiv.iter().cloned());
    candidates.extend(row.identity.doi.iter().cloned());
    candidates.extend(row.source_pdf.iter().cloned());
    candidates.sort_by_key(|candidate| candidate.chars().count());
    candidates.dedup();
    candidates
        .into_iter()
        .find(|candidate| {
            resolve_show(index, candidate)
                .is_ok_and(|resolved| resolved.row == row_index)
        })
        .unwrap_or_else(|| row.path.clone())
}

pub(crate) fn shell_quote(text: &str) -> String {
    if text
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || "_./:-".contains(ch))
    {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

pub(crate) fn usage_error(message: &str) -> i32 {
    eprintln!("bob ref: error: {message}");
    2
}

pub(crate) fn print_unavailable(detail: &str, query: &str, verb: &str) {
    eprintln!("bob ref: error: {detail}");
    eprintln!("hint: bob ref {verb} {} -f json", shell_quote(query));
}
