//! Per-note reference facts for the shared vault cache.
//!
//! Frontmatter, body metadata, annotation counts, v1 trackers, and the
//! managed-embed flag are file-local. Selection, lineage, supersession,
//! identity uniqueness, blocked reasons, and git dates are rebuilt after
//! load from the current inventory.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::frontmatter::ParsedFrontmatter;
use super::row::Diagnostic;
use super::{annotation_counts, LibraryConfig, LibraryError};
use crate::native::highlights_ref::{split_frontmatter, split_note_body};
use crate::native::ref_tasks::{find_managed_embed, find_trackers, TrackerHit};
use crate::native::vault_cache::{self, CacheError};

pub(crate) const REF_NOTE_NAMESPACE: &str = "ref-note-facts";
const REF_NOTE_SCHEMA: u32 = 1;
const REF_NOTE_INPUT: &[u8] = b"ref-note-facts-v1";

/// File-local reference metadata. Cross-note row fields are filled later.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct RefNoteFact {
    pub(crate) front: ParsedFrontmatter,
    pub(crate) h1: Option<String>,
    pub(crate) annotation_count: usize,
    pub(crate) comment_count: usize,
    pub(crate) region_diagnostics: Vec<Diagnostic>,
    pub(crate) v1_hits: Vec<TrackerHit>,
    pub(crate) has_managed_embed: bool,
}

impl RefNoteFact {
    pub(crate) fn empty() -> Self {
        Self {
            front: ParsedFrontmatter::default(),
            h1: None,
            annotation_count: 0,
            comment_count: 0,
            region_diagnostics: Vec::new(),
            v1_hits: Vec::new(),
            has_managed_embed: false,
        }
    }
}

pub(crate) fn parse_note_fact(contents: &str) -> RefNoteFact {
    let (raw_lines, body) = split_frontmatter(contents)
        .unwrap_or_else(|| (Vec::new(), contents.to_string()));
    let front = ParsedFrontmatter::parse(&raw_lines);
    let v1_hits = find_trackers(&body);
    let has_managed_embed = find_managed_embed(&body).is_some();
    let parts = split_note_body(&body);
    let (annotation_count, comment_count, region_diagnostics) =
        annotation_counts(parts.region.as_deref());
    RefNoteFact {
        front,
        h1: parts.h1,
        annotation_count,
        comment_count,
        region_diagnostics,
        v1_hits,
        has_managed_embed,
    }
}

/// Load note-local facts for library members. Paths outside the vault are
/// parsed without the shared cache so an external `--ref-dir` still yields
/// a real index.
pub(crate) fn load_note_facts(
    config: &LibraryConfig,
    files: &[PathBuf],
) -> Result<
    (BTreeMap<String, RefNoteFact>, Vec<(PathBuf, io::Error)>),
    LibraryError,
> {
    let mut inside = Vec::new();
    let mut outside = Vec::new();
    for path in files {
        if path.strip_prefix(&config.bob_dir).is_ok() {
            inside.push(path.clone());
        } else {
            outside.push(path.clone());
        }
    }

    let mut facts = BTreeMap::new();
    let mut read_errors = Vec::new();

    if !inside.is_empty() {
        let (loaded, cache_errors) = vault_cache::load_namespace_lenient(
            &config.bob_dir,
            &inside,
            REF_NOTE_NAMESPACE,
            REF_NOTE_SCHEMA,
            REF_NOTE_INPUT,
            |path, _relative, bytes| {
                let contents = std::str::from_utf8(bytes).map_err(|_| {
                    CacheError::new(
                        path,
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "stream did not contain valid UTF-8",
                        ),
                    )
                })?;
                Ok(vec![parse_note_fact(contents)])
            },
        )
        .unwrap_or_else(|error| (BTreeMap::new(), vec![error]));
        for (relative, mut fact_vec) in loaded {
            if let Some(fact) = fact_vec.pop() {
                facts.insert(relative, fact);
            }
        }
        for error in cache_errors {
            read_errors.push((error.path, error.error));
        }
    }

    for path in outside {
        match std::fs::read_to_string(&path) {
            Ok(contents) => {
                let display = super::strip_forward(&path, &config.bob_dir)
                    .or_else(|| super::strip_forward(&path, &config.ref_dir))
                    .unwrap_or_else(|| {
                        path.to_string_lossy().replace('\\', "/")
                    });
                facts.insert(display, parse_note_fact(&contents));
            }
            Err(error) => read_errors.push((path, error)),
        }
    }

    Ok((facts, read_errors))
}
