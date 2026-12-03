//! Obsidian Tasks settings read, parse, and validation.
use super::*;
use std::cell::RefCell;

thread_local! {
    /// Per-thread request-scoped Tasks settings cache. One
    /// `capture --dry-run` shares a single settings read across the
    /// planner, the budget's before/after vaults, and every link-clock
    /// context. Serve and store only while a `RequestScope` is active;
    /// outside a scope every read hits disk and stores nothing.
    static REQUEST_SETTINGS_CACHE: RefCell<Option<(PathBuf, TasksSettings)>> =
        const { RefCell::new(None) };
}

#[cfg(test)]
static SETTINGS_READ_COUNTS: std::sync::Mutex<Vec<(PathBuf, usize)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) fn test_settings_read_count(vault: &Path) -> usize {
    SETTINGS_READ_COUNTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find_map(|(path, count)| (path == vault).then_some(*count))
        .unwrap_or(0)
}

#[cfg(test)]
fn bump_settings_read_count(vault: &Path) {
    let mut counts = SETTINGS_READ_COUNTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some((_, count)) = counts.iter_mut().find(|(path, _)| path == vault)
    {
        *count += 1;
    } else {
        counts.push((vault.to_path_buf(), 1));
    }
}

/// Clear the per-thread request settings cache. Called once at the start
/// of every capture batch so a new dry-run never reuses a previous
/// request's settings.
pub(crate) fn clear_request_settings_cache() {
    REQUEST_SETTINGS_CACHE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

pub(crate) fn read_tasks_settings(vault: &Path) -> TasksSettings {
    if crate::native::request_scope::is_active()
        && let Some(cached) = REQUEST_SETTINGS_CACHE.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|(path, _)| path == vault)
                .map(|(_, settings)| settings.clone())
        })
    {
        return cached;
    }
    #[cfg(test)]
    bump_settings_read_count(vault);
    let path = vault.join(TASKS_SETTINGS);
    let settings = match fs::read_to_string(&path) {
        Ok(contents) => parse_tasks_settings(&path, Some(&contents)),
        Err(_) => parse_tasks_settings(&path, None),
    };
    if crate::native::request_scope::is_active() {
        REQUEST_SETTINGS_CACHE.with(|slot| {
            *slot.borrow_mut() = Some((vault.to_path_buf(), settings.clone()));
        });
    }
    settings
}

pub(crate) fn parse_tasks_settings(
    path: &Path,
    contents: Option<&str>,
) -> TasksSettings {
    let mut settings = TasksSettings {
        global_filter: DEFAULT_GLOBAL_FILTER.to_string(),
        gmail_folder: crate::native::gmail::config::DEFAULT_FOLDER.to_string(),
        done_statuses: BTreeSet::from(['x', 'X']),
        status_types: BTreeMap::from([
            (' ', TaskStatusType::Todo),
            ('x', TaskStatusType::Done),
            ('X', TaskStatusType::Done),
            ('/', TaskStatusType::InProgress),
            ('*', TaskStatusType::OnHold),
            ('-', TaskStatusType::Cancelled),
        ]),
        status_definitions: Vec::new(),
        status_settings_error: None,
    };
    let Some(contents) = contents else {
        settings.status_settings_error =
            Some(format!("Tasks settings are missing at {}", path.display()));
        return settings;
    };
    let Ok(value) = serde_json::from_str::<Value>(contents) else {
        settings.status_settings_error = Some(format!(
            "Tasks settings are not valid JSON at {}",
            path.display()
        ));
        return settings;
    };
    settings.global_filter = value
        .get("globalFilter")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_GLOBAL_FILTER)
        .to_string();
    let mut configured_symbols = BTreeSet::new();
    for collection in ["coreStatuses", "customStatuses"] {
        let statuses = value
            .get("statusSettings")
            .and_then(|settings| settings.get(collection))
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for status in statuses {
            let symbol = status
                .get("symbol")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let status_type = TaskStatusType::from_settings(
                status.get("type").and_then(Value::as_str).unwrap_or("TODO"),
            );
            let definition = TaskStatusDefinition {
                symbol: symbol.to_string(),
                name: status
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                next_status_symbol: status
                    .get("nextStatusSymbol")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                available_as_command: status
                    .get("availableAsCommand")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                status_type,
            };
            settings.status_definitions.push(definition);

            let mut chars = symbol.chars();
            if let Some(symbol) = chars.next()
                && chars.next().is_none()
            {
                if configured_symbols.insert(symbol) {
                    settings.status_types.insert(symbol, status_type);
                }
                if status_type == TaskStatusType::Done {
                    settings.done_statuses.insert(symbol);
                }
            }
        }
    }
    settings
}

pub(crate) fn validate_blocked_status(
    settings: &TasksSettings,
) -> Result<(), SyncError> {
    if let Some(error) = &settings.status_settings_error {
        return Err(SyncError::new(format!(
            "cannot reconcile Blocked [?] tasks: {error}; configure one custom status named Blocked with symbol '?', type ON_HOLD, next status ' ', and availableAsCommand true"
        )));
    }
    let candidates = settings
        .status_definitions
        .iter()
        .filter(|definition| {
            definition.symbol == "?"
                || definition.name.eq_ignore_ascii_case("Blocked")
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Err(SyncError::new(
            "cannot reconcile Blocked [?] tasks: Tasks settings have no Blocked status; configure one custom status named Blocked with symbol '?', type ON_HOLD, next status ' ', and availableAsCommand true",
        ));
    }
    if candidates.len() > 1 {
        return Err(SyncError::new(format!(
            "cannot reconcile Blocked [?] tasks: Tasks settings contain {} definitions using symbol '?' or name Blocked; keep exactly one compatible definition",
            candidates.len()
        )));
    }
    let definition = candidates[0];
    if definition.symbol != "?"
        || definition.name != "Blocked"
        || definition.status_type != TaskStatusType::OnHold
        || definition.next_status_symbol != " "
        || !definition.available_as_command
    {
        return Err(SyncError::new(format!(
            "cannot reconcile Blocked [?] tasks: the Tasks status is incompatible (symbol={:?}, name={:?}, type={:?}, next={:?}, availableAsCommand={}); expected symbol '?', name Blocked, type ON_HOLD, next status ' ', and availableAsCommand true",
            definition.symbol,
            definition.name,
            definition.status_type,
            definition.next_status_symbol,
            definition.available_as_command
        )));
    }
    Ok(())
}
