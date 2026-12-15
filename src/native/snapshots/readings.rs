//! Reading copies: reference notes printed from a vault note, read from the
//! source catalog each one records, and the one rule that joins a reading
//! copy to the kept version it was printed from. Prose history and
//! `bob snapshots` share both.

use std::{
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::native::kept_versions::time_key;

/// Where every filed reading's source catalog lives, vault-relative.
pub(crate) const SOURCE_STORE_ROOT: &str = ".bob/ref-sources/";

/// One reference note printed from a vault note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReadingCopy {
    /// The reference note, vault-relative.
    pub(crate) path: String,
    /// The print target as recorded: a route, or a `[[link]]` from older
    /// frontmatter.
    pub(crate) source_note: Option<String>,
    /// The version digest the print read, from its source catalog.
    pub(crate) sha256: Option<String>,
    pub(crate) captured: String,
    /// The reference note's own `status:` right now (`read`, `abandoned`,
    /// …), never cached.
    pub(crate) status: Option<String>,
    /// The print options its source catalog records, sorted. Empty means
    /// the defaults.
    pub(crate) options: Vec<String>,
    /// The reference note's `ref_type:`; `notes` marks a print of a vault
    /// note, including the ones made before source catalogs existed.
    pub(crate) ref_type: Option<String>,
    /// The preserved Markdown the print rendered (`source.md` in the
    /// reference source store), vault-relative, when the reference points
    /// to one.
    pub(crate) source_markdown: Option<String>,
}

impl ReadingCopy {
    /// The print target as a vault route: no brackets, alias, or `.md`.
    pub(crate) fn target_route(&self) -> Option<String> {
        self.source_note.as_deref().map(normalize_route)
    }

    /// Whether this reference is a print of a vault note: its catalog
    /// records the version digest it read, or its `ref_type` is `notes`.
    /// Other references that merely name a `source_note` (a book's or a
    /// topic's hub) are not reading copies.
    pub(crate) fn is_note_print(&self) -> bool {
        self.sha256.is_some() || self.ref_type.as_deref() == Some("notes")
    }
}

/// The few fields of a reference's `code.json` that say which text it
/// printed. The rest of the catalog is skipped, not decoded: history reads
/// one of these for every printed note in the vault.
#[derive(Deserialize)]
pub(crate) struct ReadingCatalog {
    pub(crate) version: u32,
    pub(crate) captured_at: String,
    pub(crate) source: ReadingCatalogSource,
    pub(crate) pdf: ReadingCatalogPdf,
}

#[derive(Deserialize)]
pub(crate) struct ReadingCatalogPdf {
    pub(crate) sha256: String,
}

#[derive(Deserialize)]
pub(crate) struct ReadingCatalogSource {
    #[serde(default)]
    pub(crate) source_note: Option<String>,
    #[serde(default)]
    pub(crate) source_note_sha256: Option<String>,
    /// Print options, sorted (`closed`, `show_hidden`); absent means the
    /// defaults.
    #[serde(default)]
    pub(crate) source_note_options: Option<Vec<String>>,
}

pub(crate) fn read_catalog(path: &Path) -> Option<ReadingCatalog> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// The PDF in this host's intake queue printed from the version with
/// `digest`, when there is one. With `print`, only a copy of that target
/// route with those sorted options counts. The queue is small and its PDFs
/// name their source-store entries, so it is searched instead of the store.
/// A queued PDF that a later print replaced no longer matches its entry's
/// digest.
pub(crate) fn queued_copy(
    bob_dir: &Path,
    digest: &str,
    print: Option<(&str, &[String])>,
) -> Option<PathBuf> {
    let queue =
        crate::native::highlights_ref::Config::for_vault(bob_dir).xlib_dir;
    let directories = |path: &Path| -> Vec<PathBuf> {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect()
    };
    let printed = |catalog: &ReadingCatalog| {
        let Some((target, options)) = print else {
            return true;
        };
        let mut recorded = catalog
            .source
            .source_note_options
            .clone()
            .unwrap_or_default();
        recorded.sort();
        recorded.dedup();
        catalog
            .source
            .source_note
            .as_deref()
            .map(normalize_route)
            .as_deref()
            == Some(target)
            && recorded == options
    };
    directories(&queue).into_iter().find_map(|ref_type| {
        let type_name = ref_type.file_name()?.to_owned();
        let store = bob_dir.join(SOURCE_STORE_ROOT).join(type_name);
        directories(&ref_type).into_iter().find(|pdf| {
            let Some(stem) = pdf
                .extension()
                .is_some_and(|extension| extension == "pdf")
                .then(|| pdf.file_stem()?.to_str())
                .flatten()
            else {
                return false;
            };
            let entry_prefix = format!("{stem}--");
            directories(&store)
                .iter()
                .filter(|entry| {
                    entry
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(&entry_prefix))
                })
                .filter_map(|entry| read_catalog(&entry.join("code.json")))
                .any(|catalog| {
                    catalog.source.source_note_sha256.as_deref() == Some(digest)
                        && printed(&catalog)
                        && fs::read(pdf).is_ok_and(|bytes| {
                            crate::native::kept_versions::sha256_hex(&bytes)
                                == catalog.pdf.sha256
                        })
                })
        })
    })
}

/// Fewer reference notes than this are read on the calling thread.
const PARALLEL_READING_THRESHOLD: usize = 64;

/// Every reading copy of a vault note under the configured ref directory,
/// in capture order.
pub(crate) fn scan(bob_dir: &Path) -> Vec<ReadingCopy> {
    let ref_dir = crate::native::ref_library::configured_ref_dir(bob_dir);
    let mut paths = Vec::new();
    walk_markdown(&ref_dir, &mut paths);
    let read = |paths: &[PathBuf]| {
        paths
            .iter()
            .filter_map(|path| read_reading_copy(bob_dir, path))
            .collect::<Vec<_>>()
    };
    let mut readings = if paths.len() < PARALLEL_READING_THRESHOLD {
        read(&paths)
    } else {
        let workers = crate::native::worker_threads::available(1).clamp(1, 8);
        std::thread::scope(|scope| {
            let handles = paths
                .chunks(paths.len().div_ceil(workers))
                .map(|chunk| scope.spawn(move || read(chunk)))
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().expect("reading copy worker"))
                .collect()
        })
    };
    readings.sort_by(|left, right| {
        time_key(&left.captured)
            .cmp(&time_key(&right.captured))
            .then_with(|| left.path.cmp(&right.path))
    });
    readings
}

/// The reading copy one reference note describes, or `None` when it was not
/// printed from a vault note. `path` is the reference note's full path.
pub(crate) fn read_one(bob_dir: &Path, path: &Path) -> Option<ReadingCopy> {
    read_reading_copy(bob_dir, path)
}

/// The reading copy a reference note describes, or `None` when the note was
/// not printed from a vault note.
fn read_reading_copy(bob_dir: &Path, path: &Path) -> Option<ReadingCopy> {
    let header = read_frontmatter_text(path)?;
    // Most references are web pages and papers. Only a header with one of
    // these keys can name a source note, so the others skip the YAML parser.
    if !header.contains("source_note") && !header.contains("source_markdown") {
        return None;
    }
    let front = parse_frontmatter(&header)?;
    let note_from_front = mapping_text(&front, "source_note");
    let pointer = mapping_text(&front, "source_markdown").filter(|pointer| {
        pointer.starts_with(SOURCE_STORE_ROOT) && !pointer.contains("..")
    });
    let created = mapping_text(&front, "created")
        .or_else(|| mapping_text(&front, "captured"));
    let catalog = pointer
        .as_deref()
        .and_then(|pointer| {
            read_catalog(&bob_dir.join(pointer).with_file_name("code.json"))
        })
        .filter(|catalog| {
            catalog.version == 1
                && catalog
                    .source
                    .source_note_sha256
                    .as_deref()
                    .is_some_and(valid_sha256)
        });
    let source_note = catalog
        .as_ref()
        .and_then(|catalog| catalog.source.source_note.clone())
        .or(note_from_front)?;
    let mut options = catalog
        .as_ref()
        .and_then(|catalog| catalog.source.source_note_options.clone())
        .unwrap_or_default();
    options.sort();
    options.dedup();
    Some(ReadingCopy {
        path: path
            .strip_prefix(bob_dir)
            .map(forward)
            .unwrap_or_else(|_| forward(path)),
        source_note: Some(source_note),
        sha256: catalog
            .as_ref()
            .and_then(|catalog| catalog.source.source_note_sha256.clone()),
        captured: catalog
            .map(|catalog| catalog.captured_at)
            .or(created)
            .unwrap_or_default(),
        status: mapping_text(&front, "status")
            .map(|status| status.trim().to_string())
            .filter(|status| !status.is_empty()),
        options,
        ref_type: mapping_text(&front, "ref_type")
            .map(|value| value.trim().to_string()),
        source_markdown: pointer,
    })
}

fn walk_markdown(directory: &Path, paths: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !crate::native::is_always_excluded_note_directory_name(
                &entry.file_name(),
            ) {
                walk_markdown(&path, paths);
            }
        } else if kind.is_file()
            && path.extension().is_some_and(|ext| ext == "md")
        {
            paths.push(path);
        }
    }
}

/// One kept version as the reading join sees it. Pass versions in history
/// order: capture time, then id.
#[derive(Debug, Clone, Copy)]
pub(crate) struct JoinVersion<'a> {
    pub(crate) id: &'a str,
    pub(crate) captured: &'a str,
    /// The verified version digest; `None` for a damaged version, which
    /// matches nothing.
    pub(crate) digest: Option<&'a str>,
}

/// For each reading, the index of the version it was printed from: the
/// latest version with its digest kept at or before the print, or else the
/// next one when nothing was kept or printed in between. A reading with no
/// recorded digest or target joins nothing, and neither does one whose
/// digest no version holds; history shows those as `text not kept`.
///
/// History is the same whichever order hosts synced their versions in.
pub(crate) fn attach(
    versions: &[JoinVersion<'_>],
    readings: &[ReadingCopy],
) -> Vec<Option<usize>> {
    let order = |left: &JoinVersion<'_>, right: &JoinVersion<'_>| {
        time_key(left.captured)
            .cmp(&time_key(right.captured))
            .then_with(|| left.id.cmp(right.id))
    };
    readings
        .iter()
        .map(|reading| {
            let (Some(hash), Some(_)) =
                (reading.sha256.as_deref(), reading.source_note.as_ref())
            else {
                return None;
            };
            let candidates = versions
                .iter()
                .enumerate()
                .filter(|(_, version)| version.digest == Some(hash))
                .collect::<Vec<_>>();
            let reading_time = time_key(&reading.captured);
            let preceding = candidates
                .iter()
                .filter(|(_, version)| {
                    time_key(version.captured) <= reading_time
                })
                .max_by(|(_, left), (_, right)| order(left, right))
                .map(|(index, _)| *index);
            preceding.or_else(|| {
                let (next, next_version) = candidates
                    .iter()
                    .filter(|(_, version)| {
                        time_key(version.captured) > reading_time
                    })
                    .min_by(|(_, left), (_, right)| order(left, right))?;
                let next_time = time_key(next_version.captured);
                let between =
                    |time: i64| time > reading_time && time < next_time;
                let intervening = versions
                    .iter()
                    .any(|version| between(time_key(version.captured)))
                    || readings.iter().any(|other| {
                        other.path != reading.path
                            && between(time_key(&other.captured))
                    });
                (!intervening).then_some(*next)
            })
        })
        .collect()
}

/// A print target or subject as a vault route: no brackets, alias, or
/// `.md`, and `/` separators.
pub(crate) fn normalize_route(route: &str) -> String {
    route
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]")
        .split('|')
        .next()
        .unwrap_or(route)
        .trim()
        .trim_end_matches(".md")
        .replace('\\', "/")
}

pub(crate) fn note_created(text: &str) -> Option<String> {
    mapping_text(&yaml_frontmatter(text)?, "created")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(crate) fn mapping_text(
    mapping: &serde_yaml::Mapping,
    key: &str,
) -> Option<String> {
    mapping
        .get(serde_yaml::Value::String(key.to_string()))
        .and_then(yaml_scalar)
}

/// The YAML between a note's opening and closing fences. Reads no further.
pub(crate) fn read_frontmatter_text(path: &Path) -> Option<String> {
    let mut reader = BufReader::new(File::open(path).ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    if line.trim_start_matches('\u{feff}').trim() != "---" {
        return None;
    }
    let mut body = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if matches!(line.trim(), "---" | "...") {
            return Some(body);
        }
        body.push_str(&line);
    }
}

pub(crate) fn parse_frontmatter(body: &str) -> Option<serde_yaml::Mapping> {
    serde_yaml::from_str::<serde_yaml::Value>(body)
        .ok()?
        .as_mapping()
        .cloned()
}

pub(crate) fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn yaml_frontmatter(text: &str) -> Option<serde_yaml::Mapping> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut body = String::new();
    for line in lines {
        if matches!(line.trim(), "---" | "...") {
            return serde_yaml::from_str::<serde_yaml::Value>(&body)
                .ok()?
                .as_mapping()
                .cloned();
        }
        body.push_str(line);
        body.push('\n');
    }
    None
}

fn yaml_scalar(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(value) => Some(value.clone()),
        serde_yaml::Value::Number(value) => Some(value.to_string()),
        serde_yaml::Value::Sequence(values) if values.len() == 1 => {
            yaml_scalar(&values[0]).map(|value| format!("[[{value}]]"))
        }
        serde_yaml::Value::Tagged(value) => yaml_scalar(&value.value),
        _ => None,
    }
}

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
