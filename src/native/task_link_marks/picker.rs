//! Agent marks for `capture-complete` pickers and `capture-related`.
//!
//! Each returned open task supplies its note-local [`TaskAgentFacts`] (from
//! live lines where available, or from `dependency-task-facts`). Linked agent
//! notes come from the shared fingerprinted `agent-note-facts` cache owned by
//! [`crate::native::task_agent_ids`]: pickers read directly from the request's
//! already-loaded [`TaskAgentIndex`] with zero extra I/O, and
//! `capture-related` loads only the distinct linked agent notes on its final
//! open matches. Machine routing and time-sensitive Working/Checking pips are
//! resolved at response time.

use std::{cell::RefCell, collections::BTreeSet, path::Path};

use chrono::DateTime;
use chrono_tz::Tz;

use super::{agent, now_in, Mark, TaskAgentFacts};
use crate::native::{
    agents::{
        links::strip_agent_links_in, ownership::MachineRouting, requests::Lane,
    },
    config::{self, AgentsConfig},
    request_scope, snooze,
    task_agent_ids::{self, TaskAgentIndex},
    vault_sync::hostname_slug,
    walks::agents::{is_agent_note, AgentNotes},
};

#[cfg(test)]
pub(crate) use crate::native::task_agent_ids::AGENT_NOTE_NAMESPACE;

thread_local! {
    /// Request-scoped `agents:` config, cleared when a `RequestScope` opens or
    /// closes so a keystroke request parses the `agents:` block at most once.
    static REQUEST_AGENTS_CONFIG: RefCell<Option<AgentsConfig>> =
        const { RefCell::new(None) };
}

/// Clear the request-scoped `agents:` config cache.
pub(crate) fn clear_request_agents_config() {
    REQUEST_AGENTS_CONFIG.with(|slot| *slot.borrow_mut() = None);
}

/// Configured `agents:` settings for picker mark resolution. Parses only the
/// `agents:` YAML block (shared across a `RequestScope`), and falls back to
/// defaults on broken config so pickers never fail on it.
pub(crate) fn current_agents_config() -> AgentsConfig {
    if request_scope::is_active()
        && let Some(cached) =
            REQUEST_AGENTS_CONFIG.with(|slot| slot.borrow().clone())
    {
        return cached;
    }
    let loaded = load_agents_config_uncached();
    if request_scope::is_active() {
        REQUEST_AGENTS_CONFIG
            .with(|slot| *slot.borrow_mut() = Some(loaded.clone()));
    }
    loaded
}

/// Configured `agents.folder` for the current request without cloning the
/// rest of [`AgentsConfig`].
pub(crate) fn current_agents_folder() -> String {
    if request_scope::is_active()
        && let Some(folder) = REQUEST_AGENTS_CONFIG
            .with(|slot| slot.borrow().as_ref().map(|cfg| cfg.folder.clone()))
    {
        return folder;
    }
    current_agents_config().folder
}

fn load_agents_config_uncached() -> AgentsConfig {
    #[cfg(test)]
    {
        // Unit tests without an explicit test config path stay isolated from
        // the developer's personal `~/.config/bob/config.yml`.
        if crate::native::env::var_os("BOB_CONFIG_FILE").is_none()
            && crate::native::env::var_os("XDG_CONFIG_HOME").is_none()
        {
            return AgentsConfig::default();
        }
    }
    config::load_agents_block(&config::config_path()).unwrap_or_default()
}

/// Current instant in Bob's configured timezone (or host timezone / UTC).
fn current_now() -> DateTime<Tz> {
    let zone = config::load_day_timezone(&config::config_path())
        .ok()
        .flatten()
        .or_else(snooze::host_timezone)
        .unwrap_or(chrono_tz::UTC);
    now_in(zone)
}

/// Strip line-borne agent links from a picker row's display title without
/// touching search inputs (callers rank against the raw description first).
pub(crate) fn clean_picker_title(text: &str, agents_folder: &str) -> String {
    if !text.contains("[[") {
        return text.to_owned();
    }
    strip_agent_links_in(text, agents_folder).trim().to_owned()
}

/// Resolve picker agent marks for one batch of returned task rows from an
/// already-loaded [`TaskAgentIndex`] (zero extra filesystem I/O).
pub(crate) fn resolve_picker_marks_with_index(
    agents_config: &AgentsConfig,
    index: &TaskAgentIndex,
    tasks: &[(Lane, &TaskAgentFacts)],
) -> Vec<Vec<Mark>> {
    let Some(distinct_notes) = distinct_linked_notes(agents_config, tasks)
    else {
        return vec![Vec::new(); tasks.len()];
    };
    let readings = if distinct_notes.is_empty() {
        Default::default()
    } else {
        index.readings_for(&distinct_notes)
    };
    finish_picker_marks(agents_config, current_now(), tasks, readings)
}

/// Resolve picker agent marks for one batch of returned task rows by loading
/// only the distinct linked agent notes through `agent-note-facts` (or reusing
/// the request's held [`TaskAgentIndex`] when already loaded).
pub(crate) fn resolve_picker_marks(
    bob_dir: &Path,
    agents_config: &AgentsConfig,
    tasks: &[(Lane, &TaskAgentFacts)],
) -> Vec<Vec<Mark>> {
    let Some(distinct_notes) = distinct_linked_notes(agents_config, tasks)
    else {
        return vec![Vec::new(); tasks.len()];
    };
    let readings = if distinct_notes.is_empty() {
        Default::default()
    } else {
        task_agent_ids::load_runs_subset(
            bob_dir,
            &agents_config.folder,
            &distinct_notes,
        )
    };
    finish_picker_marks(agents_config, current_now(), tasks, readings)
}

/// Returns `None` when no row can produce a mark (fast path). Otherwise
/// returns the sorted distinct agent-note paths referenced by open rows.
fn distinct_linked_notes(
    agents_config: &AgentsConfig,
    tasks: &[(Lane, &TaskAgentFacts)],
) -> Option<BTreeSet<String>> {
    if !tasks.iter().any(|(lane, facts)| facts.may_have_mark(*lane)) {
        return None;
    }
    let folder = &agents_config.folder;
    let mut distinct_notes = BTreeSet::<String>::new();
    for (lane, facts) in tasks {
        if !facts.may_have_mark(*lane) {
            continue;
        }
        for link in &facts.links {
            let note_path = link.note_path();
            if is_agent_note(folder, note_path) {
                distinct_notes.insert(note_path.to_owned());
            }
        }
    }
    Some(distinct_notes)
}

fn finish_picker_marks(
    agents_config: &AgentsConfig,
    now: DateTime<Tz>,
    tasks: &[(Lane, &TaskAgentFacts)],
    readings: std::collections::HashMap<
        String,
        crate::native::walks::agents::Reading,
    >,
) -> Vec<Vec<Mark>> {
    let mut notes = AgentNotes::preloaded(&agents_config.folder, readings);
    let routing = MachineRouting::from_config(agents_config, hostname_slug());
    tasks
        .iter()
        .map(|(lane, facts)| {
            agent::mark_from_facts(facts, *lane, &routing, &mut notes, now)
                .into_iter()
                .collect()
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn reset_agent_note_body_opens(bob_dir: &Path) {
    crate::native::vault_cache::reset_namespace_body_opens(
        bob_dir,
        AGENT_NOTE_NAMESPACE,
    );
}

#[cfg(test)]
pub(crate) fn agent_note_body_opens(bob_dir: &Path) -> Vec<String> {
    crate::native::vault_cache::namespace_body_opens(
        bob_dir,
        AGENT_NOTE_NAMESPACE,
    )
}
