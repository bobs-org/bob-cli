//! One shared lazy request context for `capture --dry-run`.
//!
//! A single preview shares one Tasks-plugin settings read, one theme
//! `Catalog`, one note catalog walk, and one link-resolver basename index
//! across the planner and the budget's before/after close vaults. The
//! sharing is per-thread and per-batch: `clear()` runs once at the start
//! of every `plan_capture_batch`, so separate dry-runs and separate test
//! threads never observe each other's vaults.
//!
//! All cached values are disk-only. Staged-batch overlays stay in the
//! planner and the close vaults, which layer staged text over the shared
//! disk facts on every read. Sharing therefore never hides staged edits,
//! and dry-run JSON stays byte-identical.
//!
//! Counters stay vault-keyed (see `FULL_ROOT_SCAN_COUNT`,
//! `CATALOG_LOAD_COUNTS`, and the settings/resolver counters) so parallel
//! tests on their own temp vaults never observe each other's reads.

use std::path::Path;

/// Clear every per-thread request cache. Called once at the start of every
/// capture batch so one dry-run shares fresh disk facts and never reuses a
/// previous request's values.
pub(super) fn clear() {
    crate::native::task_status_hooks::clear_request_settings_cache();
    crate::native::pomodoro_themes::clear_request_catalog_cache();
    crate::native::vault_links::clear_request_resolver_index();
}

/// Clear every per-thread request cache for `vault`. Currently the caches
/// are keyed by vault path internally, so this clears the whole thread
/// slot; the vault argument documents which request is starting.
pub(super) fn clear_for(_vault: &Path) {
    clear();
}
