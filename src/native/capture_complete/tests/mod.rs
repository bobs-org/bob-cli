use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use super::{
    engine::{build_result, build_result_for, CompleteRequest},
    model::CaptureCompleteResult,
};
use crate::native::env::TestEnvGuard;

mod active_tasks;
mod before_recipe;
mod blocked_tasks;
mod directives;
mod draft_candidates;
mod drawers;
mod home_expand;
mod home_scopes;
mod machines;
mod marks;
mod merge_in;
mod output;
mod parent_tasks;
mod pomodoros;
mod records;
mod relations;
mod route_scopes;
mod routes_tasks;
mod snooze;
mod task_links;
mod task_tags;
mod work_log;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

// Overrides below are thread-local (see `crate::native::env`), so no
// serializing lock is needed: a test's `BOB_DAY_FILE` override is
// invisible to every other test thread. Isolate `BOB_CONFIG_FILE` so a
// host `themes:` vocabulary cannot leak Recent rows into temp-vault
// menus (PT12).

fn isolate_missing_config() -> TestEnvGuard {
    TestEnvGuard::set(&[(
        "BOB_CONFIG_FILE",
        Some(OsStr::new("/nonexistent/bob-cli-test-config.yml")),
    )])
}

fn result(bob_dir: &Path, raw: &str, cursor: usize) -> CaptureCompleteResult {
    let _guard = isolate_missing_config();
    build_result(bob_dir, raw, cursor, false, false).expect("build result")
}

fn result_with_config(
    bob_dir: &Path,
    config: &Path,
    raw: &str,
    cursor: usize,
) -> CaptureCompleteResult {
    let _guard =
        TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
    build_result(bob_dir, raw, cursor, false, false).expect("build result")
}

fn result_all(
    bob_dir: &Path,
    raw: &str,
    cursor: usize,
) -> CaptureCompleteResult {
    let _guard = isolate_missing_config();
    build_result(bob_dir, raw, cursor, true, false).expect("build result")
}

fn result_with_draft_candidates(
    bob_dir: &Path,
    raw: &str,
    cursor: usize,
    draft_candidates: bool,
) -> CaptureCompleteResult {
    result_with_draft_scope(bob_dir, raw, cursor, draft_candidates, false)
}

/// Draft-aware completion with `-C` when `closed_tasks` is set.
fn result_with_draft_scope(
    bob_dir: &Path,
    raw: &str,
    cursor: usize,
    draft_candidates: bool,
    closed_tasks: bool,
) -> CaptureCompleteResult {
    let _guard = isolate_missing_config();
    build_result_for(&CompleteRequest {
        bob_dir,
        raw_text: raw,
        cursor,
        all_tasks: false,
        archived_notes: false,
        closed_tasks,
        goto: None,
        open_first: false,
        links_only: false,
        next_missing_field: false,
        record_field: None,
        source_note: None,
        task_links: false,
        draft_candidates,
        draft_splices_allowed: true,
    })
    .expect("build draft-aware completion")
}

fn result_with_modes(
    bob_dir: &Path,
    raw: &str,
    cursor: usize,
    open_first: bool,
    closed_tasks: bool,
    links_only: bool,
    task_links: bool,
) -> CaptureCompleteResult {
    let _guard = isolate_missing_config();
    build_result_for(&CompleteRequest {
        bob_dir,
        raw_text: raw,
        cursor,
        all_tasks: false,
        archived_notes: false,
        closed_tasks,
        goto: None,
        open_first,
        links_only,
        next_missing_field: false,
        record_field: None,
        source_note: None,
        task_links,
        draft_candidates: false,
        draft_splices_allowed: false,
    })
    .expect("build result with picker modes")
}

fn write_settings(root: &Path) {
    write_file(
        &root.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"}
            ],
            "customStatuses": [
              {"symbol":"*","name":"Next","type":"ON_HOLD"}
            ]
          }
        }"##,
    );
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|error| {
            panic!("create parent {}: {error}", parent.display())
        });
    }
    fs::write(path, contents)
        .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "{}-{}-{}-{}",
            prefix,
            std::process::id(),
            current_time_nanos(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap_or_else(|error| {
            panic!("create temp dir {}: {error}", path.display())
        });
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.path) {
            eprintln!("failed to remove {}: {error}", self.path.display());
        }
    }
}

fn current_time_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time before epoch")
        .as_nanos()
}
