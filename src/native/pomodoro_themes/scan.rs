use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDate;

use crate::native::{
    capture_pomodoros::{self, PomodoroState},
    is_always_excluded_note_directory_name,
    plan_budget::{normalize_component, split_components},
    pomodoro_homes::{fallback_hue, Hue, NoteColor},
    projects::{
        frontmatter_is_area, frontmatter_value, parse_frontmatter,
        wikilink_path_target,
    },
    stats::index::canonical_daily_date,
};

/// Test-only read counters for the keep-moving routing regression: full
/// root scans (unrestricted) versus narrow key-restricted scans. The
/// successor router must never pay a full scan.
///
/// Counts are keyed by vault path so concurrent tests on their own temp
/// vaults never observe each other's reads.
#[cfg(test)]
pub(crate) struct VaultCounter(
    std::sync::Mutex<std::collections::BTreeMap<PathBuf, usize>>,
);

#[cfg(test)]
impl VaultCounter {
    pub(crate) const fn new() -> Self {
        Self(std::sync::Mutex::new(std::collections::BTreeMap::new()))
    }

    pub(crate) fn bump(&self, vault: &Path) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *map.entry(vault.to_path_buf()).or_insert(0) += 1;
    }

    pub(crate) fn get(&self, vault: &Path) -> usize {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(vault).copied().unwrap_or(0)
    }
}

#[cfg(test)]
pub(crate) static FULL_ROOT_SCAN_COUNT: VaultCounter = VaultCounter::new();
#[cfg(test)]
pub(crate) static NARROW_ROOT_SCAN_COUNT: VaultCounter = VaultCounter::new();

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct FileTheme {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) entries: u32,
    pub(crate) open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct FileSummary {
    pub(crate) date: String,
    pub(crate) themes: Vec<FileTheme>,
}

pub(crate) fn canonical_relative(date: NaiveDate) -> String {
    format!("{}/{}", date.format("%Y"), date.format("%Y%m%d.md"))
}

pub(crate) fn scan_contents(contents: &str) -> Vec<FileTheme> {
    themes_from_scan(&capture_pomodoros::scan(contents))
}

pub(crate) fn themes_from_scan(
    scan: &capture_pomodoros::PomodoroScan,
) -> Vec<FileTheme> {
    let mut by_key: BTreeMap<String, FileTheme> = BTreeMap::new();
    for entry in &scan.entries {
        let Some(name) = entry.name.as_deref() else {
            continue;
        };
        for component in split_components(name) {
            let key = normalize_component(&component);
            if key.is_empty() {
                continue;
            }
            let open = entry.state == PomodoroState::Open;
            let slot = by_key.entry(key.clone()).or_insert(FileTheme {
                key,
                name: component.clone(),
                entries: 0,
                open: false,
            });
            slot.name = component;
            slot.entries = slot.entries.saturating_add(1);
            slot.open |= open;
        }
    }
    by_key.into_values().collect()
}

pub(crate) fn list_daily_notes(
    vault: &Path,
) -> Vec<(NaiveDate, String, PathBuf)> {
    let entries = match fs::read_dir(vault) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut notes = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_always_excluded_note_directory_name(std::ffi::OsStr::new(name)) {
            continue;
        }
        if name.len() != 4 || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let year_entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for file in year_entries.flatten() {
            let file_path = file.path();
            let Ok(file_type) = file.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let Ok(relative) = file_path.strip_prefix(vault) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            let Some(date) = canonical_daily_date(&relative) else {
                continue;
            };
            notes.push((date, relative, file_path));
        }
    }
    notes
        .sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    notes
}

pub(crate) fn year_dir_fingerprints(
    vault: &Path,
) -> BTreeMap<String, (u64, u64)> {
    let mut years = BTreeMap::new();
    let entries = match fs::read_dir(vault) {
        Ok(entries) => entries,
        Err(_) => return years,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.len() != 4 || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        if let Some(fingerprint) = super::cache::fingerprint(&path) {
            years.insert(name.to_string(), fingerprint);
        }
    }
    years
}

/// Top-level area stem key → that area's hue; `None` is a grey area.
pub(crate) fn scan_root_areas(vault: &Path) -> BTreeMap<String, Option<Hue>> {
    scan_root_areas_matching(vault, None)
}

pub(crate) fn scan_root_areas_for_keys(
    vault: &Path,
    keys: &std::collections::BTreeSet<String>,
) -> BTreeMap<String, Option<Hue>> {
    scan_root_areas_matching(vault, Some(keys))
}

fn scan_root_areas_matching(
    vault: &Path,
    keys: Option<&std::collections::BTreeSet<String>>,
) -> BTreeMap<String, Option<Hue>> {
    #[cfg(test)]
    {
        if keys.is_none() {
            FULL_ROOT_SCAN_COUNT.bump(vault);
        } else {
            NARROW_ROOT_SCAN_COUNT.bump(vault);
        }
    }
    let mut areas = BTreeMap::new();
    if keys.is_some_and(|keys| keys.is_empty()) {
        return areas;
    }
    let entries = match fs::read_dir(vault) {
        Ok(entries) => entries,
        Err(_) => return areas,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.ends_with(".md") {
            continue;
        }
        let stem = name.trim_end_matches(".md");
        let key = normalize_component(stem);
        if keys.is_some_and(|keys| !keys.contains(&key)) {
            continue;
        }
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(hue) = root_area_hue(stem, &contents) else {
            continue;
        };
        areas.insert(key, hue);
    }
    areas
}

/// Shared with the explicit list's note-facts cache. `None` when the note
/// is not a top-level area; `Some(None)` for a grey area (R8). An invalid
/// `color:` still hashes the stem.
///
/// A top-level area is an area note at the vault root directory whose parent
/// target is the configured vault root (`<stem>` or `<stem>.md`) with no
/// folder, plus the legacy `area` spelling for one train.
pub(crate) fn root_area_hue(stem: &str, contents: &str) -> Option<Option<Hue>> {
    if crate::native::vault_root::is_vault_root_route(stem) {
        return None;
    }
    let frontmatter = parse_frontmatter(contents)?;
    if !frontmatter_is_area(&frontmatter) {
        return None;
    }
    let parent = frontmatter_value(&frontmatter, "parent")
        .and_then(wikilink_path_target)?;
    let is_legacy_area = !parent.contains('/')
        && !parent.contains('\\')
        && parent
            .strip_suffix(".md")
            .or_else(|| parent.strip_suffix(".MD"))
            .unwrap_or(&parent)
            .eq_ignore_ascii_case("area");
    if !(crate::native::vault_root::is_vault_root_link_target(&parent)
        || is_legacy_area)
    {
        return None;
    }
    Some(match NoteColor::from_frontmatter(&frontmatter) {
        Some(NoteColor::Hue(hue)) => Some(hue),
        Some(NoteColor::Grey) => None,
        Some(NoteColor::Invalid(_)) | None => Some(fallback_hue(stem)),
    })
}

pub(crate) fn parse_summary_date(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()
}
