//! Host-local durable intent for queued book births.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::request::BookBirthRequest;

const PENDING_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookBirthIdentity {
    pub(crate) vault_identity: String,
    pub(crate) ref_type: String,
    pub(crate) stem: String,
    pub(crate) pdf_sha256: String,
}

impl BookBirthIdentity {
    /// Resolve the vault once and bind the durable identity to its canonical
    /// path, reference target, and complete installed-PDF digest.
    pub(crate) fn new(
        vault: &Path,
        ref_type: &str,
        stem: &str,
        pdf_sha256: &str,
    ) -> Result<Self, String> {
        let canonical = fs::canonicalize(vault).map_err(|error| {
            format!(
                "canonicalize book birth vault {}: {error}",
                vault.display()
            )
        })?;
        let vault_identity = canonical
            .to_str()
            .ok_or_else(|| {
                format!(
                    "book birth vault path is not UTF-8: {}",
                    canonical.display()
                )
            })?
            .to_string();
        let value = Self {
            vault_identity,
            ref_type: ref_type.to_string(),
            stem: stem.to_string(),
            pdf_sha256: pdf_sha256.to_ascii_lowercase(),
        };
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<(), String> {
        if self.vault_identity.is_empty() {
            return Err(
                "pending book birth has an empty vault identity".to_string()
            );
        }
        if self.ref_type.is_empty()
            || !self.ref_type.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || byte == b'-'
            })
        {
            return Err(format!(
                "pending book birth has unsafe reference type `{}`",
                self.ref_type
            ));
        }
        if self.stem.is_empty()
            || self.stem.starts_with('.')
            || self.stem.contains('/')
            || self.stem.contains('\\')
            || self.stem.chars().any(char::is_control)
        {
            return Err(format!(
                "pending book birth has unsafe reference stem `{}`",
                self.stem
            ));
        }
        if self.pdf_sha256.len() != 64
            || !self.pdf_sha256.bytes().all(|byte| {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            })
        {
            return Err(
                "pending book birth has an invalid PDF SHA-256".to_string()
            );
        }
        Ok(())
    }

    fn target_key(&self) -> String {
        sha256_hex(format!("{}\0{}", self.ref_type, self.stem).as_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PendingRecord {
    schema_version: u32,
    vault_identity: String,
    ref_type: String,
    stem: String,
    pdf_sha256: String,
    request: BookBirthRequest,
}

impl PendingRecord {
    fn from_identity(
        identity: &BookBirthIdentity,
        request: &BookBirthRequest,
    ) -> Result<Self, String> {
        identity.validate()?;
        request.validate()?;
        Ok(Self {
            schema_version: PENDING_VERSION,
            vault_identity: identity.vault_identity.clone(),
            ref_type: identity.ref_type.clone(),
            stem: identity.stem.clone(),
            pdf_sha256: identity.pdf_sha256.clone(),
            request: request.clone(),
        })
    }

    fn validate_for(&self, identity: &BookBirthIdentity) -> Result<(), String> {
        if self.schema_version != PENDING_VERSION {
            return Err(format!(
                "pending book birth version {} is not supported (want {PENDING_VERSION})",
                self.schema_version
            ));
        }
        self.request.validate()?;
        if self.vault_identity != identity.vault_identity
            || self.ref_type != identity.ref_type
            || self.stem != identity.stem
            || self.pdf_sha256 != identity.pdf_sha256
        {
            return Err(
                "pending book birth identity does not match the installed PDF"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Record a queued birth choice at `bob_cli_state_dir()/ref/book-birth/...`.
/// Repeating the same choice is idempotent; a conflicting choice at the same
/// target and PDF identity is refused.
pub(crate) fn write_pending(
    identity: &BookBirthIdentity,
    request: &BookBirthRequest,
) -> Result<PathBuf, String> {
    write_pending_at(
        &crate::native::env::bob_cli_state_dir(),
        identity,
        request,
    )
}

pub(crate) fn read_pending(
    identity: &BookBirthIdentity,
) -> Result<Option<BookBirthRequest>, String> {
    read_pending_at(&crate::native::env::bob_cli_state_dir(), identity)
}

/// Remove intent only after the caller has verified successful birth.
pub(crate) fn remove_pending(
    identity: &BookBirthIdentity,
) -> Result<(), String> {
    remove_pending_at(&crate::native::env::bob_cli_state_dir(), identity)
}

fn write_pending_at(
    state_dir: &Path,
    identity: &BookBirthIdentity,
    request: &BookBirthRequest,
) -> Result<PathBuf, String> {
    let record = PendingRecord::from_identity(identity, request)?;
    let bytes = encode_record(&record)?;
    let path = pending_path(state_dir, identity);
    let parent = path
        .parent()
        .ok_or_else(|| "pending book birth path has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|error| {
        format!(
            "create pending book birth directory {}: {error}",
            parent.display()
        )
    })?;
    if let Some(existing) = read_record(&path)? {
        existing.validate_for(identity)?;
        if existing == record {
            return Ok(path);
        }
        return Err(format!(
            "different pending book birth intent already exists for {}",
            identity.stem
        ));
    }

    let mut temporary = NamedTempFile::new_in(parent).map_err(|error| {
        format!("create pending book birth temporary file: {error}")
    })?;
    temporary.write_all(&bytes).map_err(|error| {
        format!("write pending book birth temporary file: {error}")
    })?;
    temporary.as_file().sync_all().map_err(|error| {
        format!("sync pending book birth temporary file: {error}")
    })?;
    match temporary.persist_noclobber(&path) {
        Ok(_) => Ok(path),
        Err(error)
            if error.error.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            let existing = read_record(&path)?.ok_or_else(|| {
                "pending book birth disappeared during write".to_string()
            })?;
            existing.validate_for(identity)?;
            if existing == record {
                Ok(path)
            } else {
                Err(format!(
                    "different pending book birth intent already exists for {}",
                    identity.stem
                ))
            }
        }
        Err(error) => Err(format!(
            "install pending book birth record {}: {}",
            path.display(),
            error.error
        )),
    }
}

fn read_pending_at(
    state_dir: &Path,
    identity: &BookBirthIdentity,
) -> Result<Option<BookBirthRequest>, String> {
    identity.validate()?;
    let path = pending_path(state_dir, identity);
    let Some(record) = read_record(&path)? else {
        return Ok(None);
    };
    record.validate_for(identity)?;
    Ok(Some(record.request))
}

fn remove_pending_at(
    state_dir: &Path,
    identity: &BookBirthIdentity,
) -> Result<(), String> {
    identity.validate()?;
    let path = pending_path(state_dir, identity);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "remove pending book birth record {}: {error}",
            path.display()
        )),
    }
}

fn read_record(path: &Path) -> Result<Option<PendingRecord>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(format!(
                "read pending book birth record {}: {error}",
                path.display()
            ));
        }
    };
    let record = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "invalid pending book birth record {}: {error}",
            path.display()
        )
    })?;
    Ok(Some(record))
}

fn encode_record(record: &PendingRecord) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(record)
        .map_err(|error| format!("serialize pending book birth: {error}"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn pending_path(state_dir: &Path, identity: &BookBirthIdentity) -> PathBuf {
    let vault_key = sha256_hex(identity.vault_identity.as_bytes());
    let target_key = identity.target_key();
    state_dir
        .join("ref/book-birth")
        .join(vault_key)
        .join(format!("{target_key}--{}.json", identity.pdf_sha256))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::books::request::BookBirthRequest;

    const PDF_SHA: &str =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn identity(vault: &Path, digest: &str) -> BookBirthIdentity {
        BookBirthIdentity::new(vault, "books", "four_thousand_weeks", digest)
            .expect("identity")
    }

    #[test]
    fn pending_authored_request_round_trips_and_is_idempotent() {
        let state = tempfile::tempdir().expect("state");
        let vault = tempfile::tempdir().expect("vault");
        let request =
            BookBirthRequest::authored("Chapter 1\nChapter 2\nChapter 3")
                .expect("parse");
        let identity = identity(vault.path(), PDF_SHA);
        let path =
            write_pending_at(state.path(), &identity, &request).expect("write");
        assert_eq!(
            read_pending_at(state.path(), &identity).expect("read"),
            Some(request.clone())
        );
        assert_eq!(
            write_pending_at(state.path(), &identity, &request)
                .expect("idempotent write"),
            path
        );
    }

    #[test]
    fn pending_identity_isolated_by_vault_target_and_full_pdf_digest() {
        let state = tempfile::tempdir().expect("state");
        let vault_one = tempfile::tempdir().expect("vault one");
        let vault_two = tempfile::tempdir().expect("vault two");
        let request = BookBirthRequest::WholeBook;
        let one = identity(vault_one.path(), PDF_SHA);
        let other_pdf = identity(
            vault_one.path(),
            "1123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        );
        let other_vault = identity(vault_two.path(), PDF_SHA);
        write_pending_at(state.path(), &one, &request).expect("write");
        assert_eq!(
            read_pending_at(state.path(), &other_pdf).expect("read"),
            None
        );
        assert_eq!(
            read_pending_at(state.path(), &other_vault).expect("read"),
            None
        );
        let mut other_target = one.clone();
        other_target.stem = "other_book".to_string();
        assert_eq!(
            read_pending_at(state.path(), &other_target).expect("read"),
            None
        );
        assert!(pending_path(state.path(), &one).exists());
        assert_ne!(
            pending_path(state.path(), &one),
            pending_path(state.path(), &other_pdf)
        );
    }

    #[test]
    fn conflicting_or_corrupt_matching_intent_refuses() {
        let state = tempfile::tempdir().expect("state");
        let vault = tempfile::tempdir().expect("vault");
        let identity = identity(vault.path(), PDF_SHA);
        write_pending_at(state.path(), &identity, &BookBirthRequest::WholeBook)
            .expect("write");
        assert!(write_pending_at(
            state.path(),
            &identity,
            &BookBirthRequest::Automatic,
        )
        .unwrap_err()
        .contains("different pending"));
        let path = pending_path(state.path(), &identity);
        fs::write(&path, b"{broken").expect("corrupt record");
        assert!(read_pending_at(state.path(), &identity)
            .unwrap_err()
            .contains("invalid pending"));
    }

    #[test]
    fn cleanup_is_idempotent() {
        let state = tempfile::tempdir().expect("state");
        let vault = tempfile::tempdir().expect("vault");
        let identity = identity(vault.path(), PDF_SHA);
        write_pending_at(state.path(), &identity, &BookBirthRequest::Automatic)
            .expect("write");
        remove_pending_at(state.path(), &identity).expect("remove");
        remove_pending_at(state.path(), &identity).expect("already absent");
        assert_eq!(
            read_pending_at(state.path(), &identity).expect("read"),
            None
        );
    }
}
