//! Immutable, content-addressed `chapters.json` storage.

use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
};

use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::{
    outline::BookOutline,
    schema::{
        outline_from_chapters_file, serialize_effective_chapters, ChaptersFile,
    },
};

const STORE_ROOT: &str = ".bob/ref-sources/books";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChapterStoreWrite {
    pub(crate) pointer: String,
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) reused: bool,
}

/// Pointer and bytes for the immutable effective outline, without writing.
/// Execution calls [`write_chapters_store`] with the same stem and outline.
pub(crate) fn plan_chapters_store(
    stem: &str,
    outline: &BookOutline,
) -> Result<(String, Vec<u8>), String> {
    validate_stem(stem)?;
    let bytes = serialize_effective_chapters(outline)?;
    let digest = sha256_hex(&bytes);
    let hash12 = &digest[..12];
    let pointer = format!("{STORE_ROOT}/{stem}--{hash12}/chapters.json");
    Ok((pointer, bytes))
}

/// Write or reuse the immutable effective outline for a finalized reference
/// stem. The returned `bytes` are the exact content-addressed postimage.
pub(crate) fn write_chapters_store(
    bob_dir: &Path,
    stem: &str,
    outline: &BookOutline,
) -> Result<ChapterStoreWrite, String> {
    validate_stem(stem)?;
    let bytes = serialize_effective_chapters(outline)?;
    let digest = sha256_hex(&bytes);
    let hash12 = &digest[..12];
    let rel =
        PathBuf::from(format!("{STORE_ROOT}/{stem}--{hash12}/chapters.json"));
    let pointer = rel.to_string_lossy().replace('\\', "/");
    let bob_root = fs::canonicalize(bob_dir).map_err(|error| {
        format!("canonicalize vault {}: {error}", bob_dir.display())
    })?;
    let parent = ensure_store_parent(&bob_root, &rel, true)?;
    let path = parent.join("chapters.json");

    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(format!(
                    "chapters.json destination is not a regular file: {}",
                    path.display()
                ));
            }
            let existing = fs::read(&path).map_err(|error| {
                format!("read chapter store {}: {error}", path.display())
            })?;
            if existing != bytes {
                return Err(format!(
                    "chapters.json content address already holds different bytes: {pointer}"
                ));
            }
            return Ok(ChapterStoreWrite {
                pointer,
                path,
                sha256: digest,
                bytes,
                reused: true,
            });
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "inspect chapter store {}: {error}",
                path.display()
            ));
        }
    }

    let mut temporary = NamedTempFile::new_in(&parent).map_err(|error| {
        format!(
            "create temporary chapter store in {}: {error}",
            parent.display()
        )
    })?;
    temporary.write_all(&bytes).map_err(|error| {
        format!(
            "write temporary chapter store {}: {error}",
            temporary.path().display()
        )
    })?;
    temporary.as_file().sync_all().map_err(|error| {
        format!(
            "sync temporary chapter store {}: {error}",
            temporary.path().display()
        )
    })?;
    let reused = match temporary.persist_noclobber(&path) {
        Ok(_) => false,
        Err(error)
            if error.error.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            let existing = fs::read(&path).map_err(|read_error| {
                format!("read chapter store {}: {read_error}", path.display())
            })?;
            if existing != bytes {
                return Err(format!(
                    "chapters.json content address already holds different bytes: {pointer}"
                ));
            }
            true
        }
        Err(error) => {
            return Err(format!(
                "install chapter store {}: {}",
                path.display(),
                error.error
            ));
        }
    };
    Ok(ChapterStoreWrite {
        pointer,
        path,
        sha256: digest,
        bytes,
        reused,
    })
}

/// Read a pointer only when it has the exact safe store shape and its hash
/// prefix matches the file bytes. The store path retains the stem from book
/// birth across reference renames, so it need not match the current stem.
pub(crate) fn read_chapters_store(
    bob_dir: &Path,
    current_stem: &str,
    pointer: &str,
) -> Result<BookOutline, String> {
    validate_stem(current_stem)?;
    let rel = validate_pointer(pointer)?;
    let root = fs::canonicalize(bob_dir).map_err(|error| {
        format!("canonicalize vault {}: {error}", bob_dir.display())
    })?;
    let parent = ensure_store_parent(&root, &rel, false)?;
    let path = parent.join("chapters.json");
    let metadata = fs::symlink_metadata(&path).map_err(|error| {
        format!("read chapter store {}: {error}", path.display())
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "chapters.json pointer is not a regular file: {pointer}"
        ));
    }
    let bytes = fs::read(&path).map_err(|error| {
        format!("read chapter store {}: {error}", path.display())
    })?;
    let address = rel
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .and_then(|name| name.rsplit_once("--").map(|(_, hash)| hash))
        .ok_or_else(|| format!("invalid chapters.json pointer: {pointer}"))?;
    let digest = sha256_hex(&bytes);
    if digest.get(..12) != Some(address) {
        return Err(format!(
            "chapters.json pointer hash does not match its content: {pointer}"
        ));
    }
    let file: ChaptersFile =
        serde_json::from_slice(&bytes).map_err(|error| {
            format!("invalid chapters.json at {pointer}: {error}")
        })?;
    outline_from_chapters_file(file)
}

/// Walk each store directory explicitly so a vault symlink cannot redirect
/// either reads or writes outside the canonical vault root.
fn ensure_store_parent(
    root: &Path,
    rel_file: &Path,
    create: bool,
) -> Result<PathBuf, String> {
    let mut parent = root.to_path_buf();
    let Some(directory) = rel_file.parent() else {
        return Err("chapters.json path has no parent".to_string());
    };
    for component in directory.components() {
        let Component::Normal(name) = component else {
            return Err(format!(
                "unsafe chapters.json path component in {}",
                rel_file.display()
            ));
        };
        parent.push(name);
        match fs::symlink_metadata(&parent) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return Err(format!(
                        "chapters.json store directory is not a regular directory: {}",
                        parent.display()
                    ));
                }
            }
            Err(error)
                if create && error.kind() == std::io::ErrorKind::NotFound =>
            {
                fs::create_dir(&parent).map_err(|create_error| {
                    format!(
                        "create chapter store directory {}: {create_error}",
                        parent.display()
                    )
                })?;
            }
            Err(error) => {
                return Err(format!(
                    "inspect chapter store directory {}: {error}",
                    parent.display()
                ));
            }
        }
        let canonical = fs::canonicalize(&parent).map_err(|error| {
            format!(
                "canonicalize chapter store directory {}: {error}",
                parent.display()
            )
        })?;
        if !canonical.starts_with(root) {
            return Err(format!(
                "chapters.json store escapes the vault: {}",
                parent.display()
            ));
        }
    }
    Ok(parent)
}

pub(crate) fn validate_pointer(pointer: &str) -> Result<PathBuf, String> {
    if pointer.contains('\\') || pointer.starts_with('/') {
        return Err(format!("unsafe chapters.json pointer `{pointer}`"));
    }
    let path = Path::new(pointer);
    let components = path.components().collect::<Vec<_>>();
    if components.len() != 5
        || components[0] != Component::Normal(".bob".as_ref())
        || components[1] != Component::Normal("ref-sources".as_ref())
        || components[2] != Component::Normal("books".as_ref())
        || components[4] != Component::Normal("chapters.json".as_ref())
    {
        return Err(format!("unsafe chapters.json pointer `{pointer}`"));
    }
    let directory = components[3]
        .as_os_str()
        .to_str()
        .ok_or_else(|| format!("unsafe chapters.json pointer `{pointer}`"))?;
    let Some((pointer_stem, hash)) = directory.rsplit_once("--") else {
        return Err(format!("invalid chapters.json pointer `{pointer}`"));
    };
    if validate_stem(pointer_stem).is_err() || !valid_hash12(hash) {
        return Err(format!("invalid chapters.json pointer `{pointer}`"));
    }
    Ok(path.to_path_buf())
}

fn validate_stem(stem: &str) -> Result<(), String> {
    let path = Path::new(stem);
    let mut components = path.components();
    let safe = !stem.is_empty()
        && !stem.starts_with('.')
        && !stem.contains('\\')
        && !stem.chars().any(char::is_control)
        && components
            .next()
            .is_some_and(|part| matches!(part, Component::Normal(_)))
        && components.next().is_none();
    if safe {
        Ok(())
    } else {
        Err(format!("unsafe reference stem `{stem}` for chapters.json"))
    }
}

fn valid_hash12(hash: &str) -> bool {
    hash.len() == 12
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::outline::{
        BookOutline, ChapterRole, OutlineEntry, OutlineSource,
    };

    fn outline(count: usize) -> BookOutline {
        let entries = (1..=count)
            .map(|index| {
                let title = format!("Chapter {index}");
                OutlineEntry {
                    block_id: None,
                    title: title.clone(),
                    display_title: title,
                    role: ChapterRole::Chapter,
                    level: 1,
                    part: None,
                    locator: None,
                    length: None,
                }
            })
            .collect();
        BookOutline::new(OutlineSource::PdfOutline, entries)
    }

    #[test]
    fn plan_chapters_store_matches_the_write_pointer() {
        let vault = tempfile::tempdir().expect("vault");
        let outline = outline(2);
        let (pointer, bytes) =
            plan_chapters_store("four_thousand_weeks", &outline).expect("plan");
        let written =
            write_chapters_store(vault.path(), "four_thousand_weeks", &outline)
                .expect("write");
        assert_eq!(pointer, written.pointer);
        assert_eq!(bytes, written.bytes);
    }

    #[test]
    fn chapter_store_is_content_addressed_and_reuses_identical_bytes() {
        let vault = tempfile::tempdir().expect("vault");
        let first = write_chapters_store(
            vault.path(),
            "four_thousand_weeks",
            &outline(3),
        )
        .expect("write");
        assert_eq!(
            first.pointer,
            format!(
                ".bob/ref-sources/books/four_thousand_weeks--{}/chapters.json",
                &first.sha256[..12]
            )
        );
        assert!(!first.reused);
        let second = write_chapters_store(
            vault.path(),
            "four_thousand_weeks",
            &outline(3),
        )
        .expect("reuse");
        assert!(second.reused);
        assert_eq!(first.bytes, second.bytes);
    }

    #[test]
    fn chapter_store_pointer_survives_reference_rename() {
        let vault = tempfile::tempdir().expect("vault");
        let source = outline(2);
        let stored = write_chapters_store(vault.path(), "book_old", &source)
            .expect("write original store");

        let at_birth =
            read_chapters_store(vault.path(), "book_old", &stored.pointer)
                .expect("read original store at birth");
        let after_rename =
            read_chapters_store(vault.path(), "book_new", &stored.pointer)
                .expect("read original immutable store after rename");

        assert_eq!(after_rename, at_birth);
        assert_eq!(after_rename.source, source.source);
        assert!(stored.pointer.contains("/book_old--"));
    }

    #[test]
    fn stored_ids_are_preserved_and_bad_ids_are_rejected() {
        let vault = tempfile::tempdir().expect("vault");
        let mut source = outline(3);
        source.entries[0].block_id = Some("ch-custom".to_string());
        let stored = write_chapters_store(vault.path(), "book_one", &source)
            .expect("write");
        let restored =
            read_chapters_store(vault.path(), "book_one", &stored.pointer)
                .expect("read");
        assert_eq!(restored.entries[0].block_id.as_deref(), Some("ch-custom"));
        assert_eq!(restored.entries, source.entries);
    }

    #[test]
    fn duplicate_ids_and_unsafe_or_wrong_stem_pointers_refuse() {
        let mut duplicate = outline(3).entries;
        duplicate[1].block_id = duplicate[0].block_id.clone();
        assert!(outline_from_chapters_file(ChaptersFile {
            version: 1,
            source: OutlineSource::PdfOutline,
            entries: duplicate,
        })
        .unwrap_err()
        .contains("duplicate task ID"));
        assert!(validate_pointer(
            ".bob/ref-sources/books/../outside--0123456789ab/chapters.json"
        )
        .is_err());
        assert!(validate_pointer(
            ".bob/ref-sources/books/book_two--0123456789ab/chapters.json"
        )
        .is_ok());
        assert!(validate_stem("../outside").is_err());
    }

    #[test]
    fn unconfident_candidates_store_no_task_ids() {
        let vault = tempfile::tempdir().expect("vault");
        let mut over_cap = outline(41);
        assert!(!over_cap.confident);
        // The store re-derives confidence so stale/malformed callers cannot
        // persist task rows from an over-cap candidate.
        over_cap.confident = true;
        let stored = write_chapters_store(vault.path(), "book_one", &over_cap)
            .expect("write empty effective outline");
        let restored =
            read_chapters_store(vault.path(), "book_one", &stored.pointer)
                .expect("read");
        assert!(restored.entries.is_empty());
        assert!(!restored.confident);

        let empty = BookOutline::new(OutlineSource::PdfOutline, Vec::new());
        let empty_store =
            write_chapters_store(vault.path(), "book_empty", &empty)
                .expect("write empty outline");
        let restored_empty = read_chapters_store(
            vault.path(),
            "book_empty",
            &empty_store.pointer,
        )
        .expect("read empty outline");
        assert!(restored_empty.entries.is_empty());
        assert!(!restored_empty.confident);
    }

    #[test]
    fn different_bytes_at_the_content_address_refuse_and_bad_hash_refuses() {
        let vault = tempfile::tempdir().expect("vault");
        let source = outline(3);
        let expected = serialize_effective_chapters(&source).expect("bytes");
        let digest = sha256_hex(&expected);
        let relative = format!(
            ".bob/ref-sources/books/book_conflict--{}/chapters.json",
            &digest[..12]
        );
        let path = vault.path().join(&relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(&path, b"different bytes").expect("conflicting content");
        let error =
            write_chapters_store(vault.path(), "book_conflict", &source)
                .expect_err("write-once conflict");
        assert!(error.contains("different bytes"), "{error}");

        let stored = write_chapters_store(vault.path(), "book_hash", &source)
            .expect("write");
        fs::write(vault.path().join(&stored.pointer), b"tampered")
            .expect("tamper");
        assert!(read_chapters_store(
            vault.path(),
            "book_hash",
            &stored.pointer
        )
        .unwrap_err()
        .contains("hash does not match"));
    }
}
