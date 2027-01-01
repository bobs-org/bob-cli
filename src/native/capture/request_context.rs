//! One shared lazy request context for `capture --dry-run`.
//!
//! A single preview shares one Tasks-plugin settings read, one theme
//! `Catalog`, one note catalog walk, one link-resolver basename index, one
//! record-note agent signer, and one index of agent notes across the
//! planner and the budget's before/after close vaults. The sharing is
//! per-thread and per-batch: `plan_capture_batch` holds a [`RequestScope`]
//! for exactly one batch, which clears every slot on entry and on drop.
//! `capture-parse` and `capture-complete` hold the same guard for one
//! invocation so typed parse and `#`/`=` complete still share one catalog.
//! Nested or re-entrant batches increment the same thread-local depth and
//! leave the outer scope's facts in place.
//!
//! Outside a live scope the caches build per caller and store
//! nothing, matching pre-`4bba3521` behavior.
//!
//! A preview reads capacity from disk alone. A save can collect it once
//! before staging any edits. Staged-batch overlays stay in the
//! planner and the close vaults, which layer staged text over the shared
//! disk facts on every read. Sharing therefore never hides staged edits,
//! and dry-run JSON stays byte-identical.
//!
//! Counters stay vault-keyed (see `FULL_ROOT_SCAN_COUNT`,
//! `CATALOG_LOAD_COUNTS`, and the settings/resolver counters) so parallel
//! tests on their own temp vaults never observe each other's reads.

use std::{cell::RefCell, rc::Rc};

use crate::native::agents::capacity::CapacitySnapshot;

thread_local! {
    static CAPACITY: RefCell<Option<Rc<CapacitySnapshot>>> = const { RefCell::new(None) };
}

/// Keep both the data and the instant at which we judged its freshness.
pub(super) fn capacity(
    load: impl FnOnce() -> CapacitySnapshot,
) -> Rc<CapacitySnapshot> {
    if !crate::native::request_scope::is_active() {
        return Rc::new(load());
    }
    CAPACITY.with_borrow_mut(|slot| {
        Rc::clone(slot.get_or_insert_with(|| Rc::new(load())))
    })
}

/// RAII guard for one capture-batch request scope. Clears the per-thread
/// settings, theme catalog, and resolver-index slots on first entry and
/// when the outermost guard drops. Nested guards do not clear.
pub(crate) struct RequestScope {
    _private: (),
}

impl RequestScope {
    pub(crate) fn enter() -> Self {
        if !crate::native::request_scope::is_active() {
            clear();
        }
        crate::native::request_scope::enter();
        Self { _private: () }
    }
}

impl Drop for RequestScope {
    fn drop(&mut self) {
        if crate::native::request_scope::exit() == 0 {
            clear();
        }
    }
}

/// Clear every per-thread request cache. Called by [`RequestScope`] on
/// outermost entry and drop so one dry-run shares fresh disk facts and
/// never reuses a previous request's values.
fn clear() {
    CAPACITY.set(None);
    crate::native::task_status_hooks::clear_request_settings_cache();
    crate::native::note_tasks::clear_request_gmail_folder();
    crate::native::pomodoro_themes::clear_request_catalog_cache();
    crate::native::vault_links::clear_request_resolver_index();
    crate::native::agent_signature::clear_request_agent_cache();
    crate::native::task_agent_ids::clear_request_index();
    crate::native::task_link_marks::picker::clear_request_agents_config();
}
