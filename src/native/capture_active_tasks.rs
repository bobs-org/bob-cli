//! Active-task discovery for the `^` picker.
//!
//! A read-only scanner that lists In Progress (`/`) and Next (`*`) tasks
//! with block IDs from routable vault-root notes, annotated with the open
//! Pomodoro (if any) whose children hold the task's dedicated
//! `[[route#^id]]` Task Link. The editor-contract phase wires this into
//! `capture-complete`'s `active_task` context.

use std::{
    cell::LazyCell,
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{
    agents::links::strip_agent_links_in,
    capture, capture_pomodoros, capture_targets, capture_task_toggle,
    capture_tasks, collect_done,
    idea_notes::{self, InBothNotes, PairFacts, Parking},
    note_tasks::{self, TaskStatusType},
    pomodoro, projects, task_agent_ids,
    task_link_marks::{picker::current_agents_folder, TaskAgentFacts},
    vault_links::NoteIndex,
};

/// An open Pomodoro holding a task's dedicated Task Link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ActiveTaskPomodoro {
    pub(crate) line: usize,
    pub(crate) name: Option<String>,
    pub(crate) time_range: Option<String>,
    pub(crate) is_current: bool,
}

/// One In Progress or Next task with a block ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ActiveTask {
    /// The note it lists under: a parked task lists under its owner.
    pub(crate) route: String,
    /// The note it is in, which a Task Link names.
    #[serde(skip)]
    pub(crate) linked_route: String,
    /// The route that reaches it. It differs from `route` only when the
    /// owner's name cannot reach a parked task.
    #[serde(skip)]
    pub(crate) typed_route: String,
    /// Set when the note's idea note uses this block ID too.
    #[serde(skip)]
    pub(crate) in_both_notes: Option<InBothNotes>,
    pub(crate) block_id: String,
    pub(crate) status_symbol: char,
    pub(crate) status_name: String,
    pub(crate) status_type: &'static str,
    #[serde(skip)]
    pub(crate) status_type_enum: TaskStatusType,
    pub(crate) text: String,
    /// See `task_agent_ids`.
    #[serde(skip)]
    pub(crate) agent_ids: Vec<String>,
    #[serde(skip)]
    pub(crate) agent: TaskAgentFacts,
    pub(crate) section: Option<String>,
    #[serde(rename = "ref")]
    pub(crate) task_ref: String,
    pub(crate) line: usize,
    pub(crate) pomodoro: Option<ActiveTaskPomodoro>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) task_kind: Option<&'static str>,
}

impl ActiveTask {
    /// `route:block-id`, the string a `^` accept inserts. Empty when no
    /// route reaches the task.
    pub(crate) fn replacement(&self) -> String {
        if self.in_both_notes.is_some() {
            return String::new();
        }
        format!("{}:{}", self.typed_route, self.block_id)
    }

    fn link_key(&self) -> TaskKey {
        (self.linked_route.clone(), self.block_id.clone())
    }

    fn is_parked(&self) -> bool {
        self.linked_route != self.route
    }

    fn list_under_owner(&mut self, parking: &Parking) {
        let note = PathBuf::from(capture::route_label(&self.linked_route));
        self.in_both_notes = parking.in_both(&note, &self.block_id);
        if let Some(owner) = parking.owner_of(&note) {
            self.route = idea_notes::route_of(owner);
            self.typed_route = idea_notes::route_of(
                parking.typed_note(&note, Some(&self.block_id)),
            );
            self.section =
                Some(idea_notes::listed_section(self.section.as_deref()));
        }
    }
}

/// Discovery output: ordered candidates plus bounded warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActiveTaskResult {
    pub(crate) tasks: Vec<ActiveTask>,
    pub(crate) warnings: Vec<String>,
}

/// Scan every routable vault-root note for active tasks.
///
/// With an empty query the order is: queued tasks in ledger order
/// (entry order, then child order), unqueued In Progress tasks, then
/// unqueued Next tasks. Within the unqueued groups tasks are ordered by
/// route, then line. A failed or partial read still returns the other
/// candidates alongside a warning.
pub(crate) fn discover(bob_dir: &Path) -> ActiveTaskResult {
    discover_at(bob_dir, &pomodoro::day_file_for(bob_dir))
}

/// [`discover`] with an explicit daily-note path, so tests can pass a
/// temp ledger without mutating the shared `BOB_DAY_FILE` override.
pub(crate) fn discover_at(bob_dir: &Path, day_file: &Path) -> ActiveTaskResult {
    let mut warnings = Vec::new();
    let routes = routable_routes(bob_dir, &mut warnings);
    let settings = note_tasks::read_settings(bob_dir);
    let agents_folder = current_agents_folder();
    let agents = task_agent_ids::shared(bob_dir);
    let mut tasks = Vec::new();
    let mut pair_facts = BTreeMap::new();
    let mut pair_ids = BTreeMap::new();
    for route in &routes {
        let contents =
            match fs::read_to_string(bob_dir.join(capture::route_label(route)))
            {
                Ok(contents) => contents,
                Err(error) => {
                    warnings.push(bounded_warning(format!(
                        "failed to read {}.md: {error}",
                        route
                    )));
                    continue;
                }
            };
        let facts = PairFacts::parse(&contents);
        if facts.can_pair() {
            let note = PathBuf::from(capture::route_label(route));
            // Without this word the note is no idea note and names none.
            if idea_notes::mentions_idea_notes(contents.as_bytes()) {
                pair_ids.insert(
                    note.clone(),
                    collect_done::block_ids_in_markdown(&contents),
                );
            }
            pair_facts.insert(note, facts);
        }
        let scan = note_tasks::scan(&contents, &settings);
        let lines = LazyCell::new(|| contents.lines().collect::<Vec<&str>>());
        let note_path = capture::route_label(route);
        tasks.extend(
            scan.open_tasks()
                .filter(|task| {
                    task.block_id.is_some()
                        && matches!(task.status_symbol, '/' | '*')
                })
                .map(|task| {
                    let raw_line =
                        lines.get(task.line_index).copied().unwrap_or_default();
                    let links =
                        task_agent_ids::line_links_in(raw_line, &agents_folder);
                    let agent_ids = agents.ids_for(
                        &note_path,
                        task.block_id.as_deref(),
                        &links,
                        None,
                    );
                    let agent = TaskAgentFacts::from_line_with_links(
                        raw_line,
                        scan.sase_block(task.line_index),
                        links,
                    );
                    ActiveTask {
                        route: route.clone(),
                        linked_route: route.clone(),
                        typed_route: route.clone(),
                        in_both_notes: None,
                        block_id: task
                            .block_id
                            .clone()
                            .expect("filtered to tasks with a block ID"),
                        status_symbol: task.status_symbol,
                        status_name: task.status_name.clone(),
                        status_type: capture_tasks::status_type_label(
                            task.status_type,
                        ),
                        status_type_enum: task.status_type,
                        text: task.description.clone(),
                        agent_ids,
                        agent,
                        section: task.section.clone(),
                        task_ref: task.task_ref(),
                        line: task.line_index + 1,
                        pomodoro: None,
                        task_kind: task.task_kind,
                    }
                }),
        );
    }

    let notes = NoteIndex::from_paths(
        routes
            .iter()
            .map(|route| PathBuf::from(capture::route_label(route))),
    );
    let parking = Parking::among(&pair_facts, &notes, |note| {
        pair_ids.get(note).cloned().unwrap_or_default()
    });
    if !parking.is_empty() {
        for task in &mut tasks {
            task.list_under_owner(&parking);
        }
    }
    let ledger = read_ledger(day_file, &mut warnings);
    for task in &mut tasks {
        task.pomodoro = ledger.owners.get(&task.link_key()).cloned();
    }
    order_tasks(&mut tasks, &ledger.positions);
    ActiveTaskResult { tasks, warnings }
}

/// Rank candidates for a `^` query: prefix matches before
/// substring matches over `route:block-id`, the block ID, the task
/// text, the section, and the Pomodoro name. Order is stable
/// inside each tier, so `^dee`, `^sase:dee`, and `^outline` all
/// find their tasks. An empty query keeps every task. An agent ID the
/// query names strongly leads the prefix matches, and a weaker one joins
/// them (`task_agent_ids`).
pub(crate) fn rank<'a>(
    tasks: &'a [ActiveTask],
    query: &str,
) -> Vec<&'a ActiveTask> {
    if query.is_empty() {
        return tasks.iter().collect();
    }
    let mut ranked: Vec<_> = tasks
        .iter()
        .filter_map(|task| {
            let fields = rank_fields(task);
            task_agent_ids::match_prefix_or_substring(
                query,
                &task.agent_ids,
                &fields,
            )
            .map(|rank| (rank, task))
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, task)| task).collect()
}

fn rank_fields(task: &ActiveTask) -> Vec<String> {
    let agents_folder = current_agents_folder();
    let mut fields = vec![
        task.replacement(),
        task.block_id.clone(),
        strip_agent_links_in(&task.text, &agents_folder),
    ];
    if let Some(section) = &task.section {
        fields.push(section.clone());
    }
    if let Some(name) = task
        .pomodoro
        .as_ref()
        .and_then(|pomodoro| pomodoro.name.as_ref())
    {
        fields.push(name.clone());
    }
    fields
}

/// Vault-root `*.md` notes whose stem is a valid capture route,
/// reusing the `capture-targets` eligible-filename predicate. Area
/// and project frontmatter is deliberately ignored: every routable
/// note (including the inbox) can hold active tasks.
fn routable_routes(bob_dir: &Path, warnings: &mut Vec<String>) -> Vec<String> {
    let entries = match fs::read_dir(bob_dir) {
        Ok(entries) => entries,
        Err(error) => {
            warnings.push(bounded_warning(format!(
                "failed to read vault directory {}: {error}",
                bob_dir.display()
            )));
            return Vec::new();
        }
    };
    let mut entries = match entries.collect::<Result<Vec<_>, io::Error>>() {
        Ok(entries) => entries,
        Err(error) => {
            warnings.push(bounded_warning(format!(
                "failed to read vault directory {}: {error}",
                bob_dir.display()
            )));
            return Vec::new();
        }
    };
    entries.sort_by_key(|entry| entry.path());
    let mut routes = Vec::new();
    for entry in entries {
        let path = entry.path();
        let is_file = entry
            .file_type()
            .as_ref()
            .map(|file_type| file_type.is_file())
            .unwrap_or(false);
        if !is_file || !projects::is_markdown_file(&path) {
            continue;
        }
        if let Some(route) =
            capture_targets::routable_route_for_root_file(&path)
        {
            routes.push(route);
        }
    }
    routes
}

pub(crate) type TaskKey = (String, String);

#[derive(Debug, Default)]
pub(crate) struct Ledger {
    /// First open entry (in ledger order) holding each link.
    pub(crate) owners: HashMap<TaskKey, ActiveTaskPomodoro>,
    /// Ledger order per link: entry order, then child order.
    positions: HashMap<TaskKey, (usize, usize)>,
}

impl Ledger {
    /// Ledger order for a queued link: entry order, then child order.
    pub(crate) fn position(&self, key: &TaskKey) -> Option<(usize, usize)> {
        self.positions.get(key).copied()
    }
}

/// Today's open entries and their dedicated links.
pub(crate) fn read_ledger(
    day_file: &Path,
    warnings: &mut Vec<String>,
) -> Ledger {
    let contents = match fs::read_to_string(day_file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            warnings.push(bounded_warning(format!(
                "Bob daily note does not exist: {}",
                day_file.display()
            )));
            return Ledger::default();
        }
        Err(error) => {
            warnings.push(bounded_warning(format!(
                "failed to read {}: {error}",
                day_file.display()
            )));
            return Ledger::default();
        }
    };
    if !capture_pomodoros::scan(&contents).has_section {
        warnings.push(bounded_warning(format!(
            "Bob daily note has no Pomodoros section: {}",
            day_file.display()
        )));
        return Ledger::default();
    }
    ledger_from_contents(&contents)
}

/// Build the open-entry ledger from a daily-note snapshot. Capture uses this
/// for the current staged day text so authoring indications match earlier
/// edits in the same batch.
pub(crate) fn ledger_from_contents(contents: &str) -> Ledger {
    if !capture_pomodoros::scan(contents).has_section {
        return Ledger::default();
    }
    let mut ledger = Ledger::default();
    for (entry_index, entry) in
        capture_task_toggle::list_open_entry_links(contents)
            .iter()
            .enumerate()
    {
        let pomodoro = ActiveTaskPomodoro {
            line: entry.line,
            name: entry.name.clone(),
            time_range: entry.time_range.clone(),
            is_current: entry.is_current,
        };
        for (link_index, link) in entry.links.iter().enumerate() {
            if let Some((route, id)) = parse_dedicated_link(link) {
                ledger
                    .owners
                    .entry((route.clone(), id.clone()))
                    .or_insert_with(|| pomodoro.clone());
                ledger
                    .positions
                    .entry((route, id))
                    .or_insert((entry_index, link_index));
            }
        }
    }
    ledger
}

/// Split a dedicated `[[route#^id]]` link into its route and block ID.
fn parse_dedicated_link(link: &str) -> Option<(String, String)> {
    let inner = link.strip_prefix("[[")?.strip_suffix("]]")?;
    let (route, fragment) = inner.split_once('#')?;
    let id = fragment.strip_prefix('^')?;
    if route.is_empty() || id.is_empty() {
        return None;
    }
    Some((route.to_string(), id.to_string()))
}

fn order_tasks(
    tasks: &mut Vec<ActiveTask>,
    positions: &HashMap<TaskKey, (usize, usize)>,
) {
    tasks.sort_by(|left, right| {
        queue_key(left, positions)
            .cmp(&queue_key(right, positions))
            .then_with(|| left.route.cmp(&right.route))
            .then_with(|| left.is_parked().cmp(&right.is_parked()))
            .then_with(|| left.line.cmp(&right.line))
    });
}

fn queue_key(
    task: &ActiveTask,
    positions: &HashMap<TaskKey, (usize, usize)>,
) -> (u8, usize, usize) {
    if let Some((entry, link)) = positions.get(&task.link_key()) {
        return (0, *entry, *link);
    }
    if task.status_symbol == '/' {
        return (1, 0, 0);
    }
    (2, 0, 0)
}

pub(crate) fn bounded_warning(message: String) -> String {
    const LIMIT: usize = 300;
    if message.chars().count() <= LIMIT {
        return message;
    }
    let mut truncated = message.chars().take(LIMIT - 3).collect::<String>();
    truncated.push_str("...");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap_or_else(|error| {
                panic!("create parent {}: {error}", parent.display())
            });
        }
        fs::write(path, contents).unwrap_or_else(|error| {
            panic!("write {}: {error}", path.display())
        });
    }

    fn write_settings(root: &Path) {
        write_file(
            &root.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
            r##"{
              "globalFilter": "#task",
              "statusSettings": {
                "coreStatuses": [
                  {"symbol":" ","name":"Todo","type":"TODO"},
                  {"symbol":"x","name":"Done","type":"DONE"},
                  {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
                  {"symbol":"*","name":"Next","type":"ON_HOLD"},
                  {"symbol":"-","name":"Canceled","type":"CANCELLED"}
                ],
                "customStatuses": [
                  {"symbol":"?","name":"Blocked","type":"ON_HOLD"}
                ]
              }
            }"##,
        );
    }

    /// A temp ledger outside the vault root, so route enumeration never
    /// picks the daily note itself up as a task note.
    fn day_ledger(root: &Path, contents: &str) -> PathBuf {
        let day_file = root.join("ledger/day.md");
        write_file(&day_file, contents);
        day_file
    }

    fn discover_with_ledger(root: &Path, contents: &str) -> ActiveTaskResult {
        let day_file = day_ledger(root, contents);
        discover_at(root, &day_file)
    }

    fn write_standard_notes(root: &Path) {
        write_settings(root);
        write_file(
            &root.join("sase.md"),
            "# Tasks\n\
             - [/] Outline the fix #task ^outline\n\
             - [*] Fix deep bug #task ^deep-fix\n\
             - [ ] Ready thing #task ^ready\n\
             - [?] Blocked thing #task ^blocked\n\
             - [x] Done thing #task ^done\n\
             - [*] Parent without an ID #task\n\
             \x20 - [*] Nested next #task ^nested\n",
        );
        write_file(
            &root.join("work.md"),
            "# Tasks\n\
             - [/] Unqueued wip #task ^wip\n\
             - [*] Unqueued later #task ^later\n",
        );
        write_file(
            &root.join("mac_inbox.md"),
            "- [*] Inbox next #task ^inbox-next\n",
        );
        write_file(
            &root.join("Uppercase.md"),
            "- [*] Upper next #task ^upper-next\n",
        );
        write_file(
            &root.join("not a route.md"),
            "- [*] Spaced next #task ^spaced-next\n",
        );
    }

    fn replacements(result: &ActiveTaskResult) -> Vec<String> {
        result.tasks.iter().map(|task| task.replacement()).collect()
    }

    #[test]
    fn orders_queued_first_then_wip_then_next() {
        let temp = TempDir::new("bob-cli-active-tasks-order");
        write_standard_notes(temp.path());
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n\
             - [ ] (**0905-0930** [t:: 25m]) — BUGS\n\
             \x20 - [[sase#^deep-fix]]\n\
             \x20 \x20 - repro notes\n\
             \x20 - [[mac_inbox#^inbox-next]]\n\
             - [ ] () — FOCUS\n\
             \x20 - [[work#^wip]]\n",
        );
        assert!(result.warnings.is_empty());
        assert_eq!(
            replacements(&result),
            vec![
                "sase:deep-fix",
                "mac_inbox:inbox-next",
                "work:wip",
                "sase:outline",
                "sase:nested",
                "work:later",
            ]
        );

        let deep_fix = &result.tasks[0];
        assert_eq!(deep_fix.status_symbol, '*');
        assert_eq!(deep_fix.status_name, "Next");
        assert_eq!(deep_fix.status_type, "ON_HOLD");
        assert_eq!(deep_fix.text, "Fix deep bug");
        assert_eq!(deep_fix.section.as_deref(), Some("Tasks"));
        let pomodoro = deep_fix.pomodoro.as_ref().expect("queued annotation");
        assert_eq!(pomodoro.name.as_deref(), Some("BUGS"));
        assert_eq!(pomodoro.line, 2);
        assert!(pomodoro.time_range.is_some());
        assert!(pomodoro.is_current);

        let wip = &result.tasks[2];
        assert_eq!(wip.status_symbol, '/');
        assert_eq!(wip.status_name, "In Progress");
        assert_eq!(wip.status_type, "IN_PROGRESS");
        let pomodoro = wip.pomodoro.as_ref().expect("queued annotation");
        assert_eq!(pomodoro.name.as_deref(), Some("FOCUS"));
        assert!(!pomodoro.is_current);

        assert!(result.tasks[3].pomodoro.is_none());
        assert!(result.tasks[4].pomodoro.is_none());
    }

    #[test]
    fn excludes_tasks_without_ids_and_closed_statuses() {
        let temp = TempDir::new("bob-cli-active-tasks-filter");
        write_standard_notes(temp.path());
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n- [ ] () — BUGS\n",
        );
        let found: Vec<&str> = result
            .tasks
            .iter()
            .map(|task| task.block_id.as_str())
            .collect();
        for excluded in
            ["ready", "blocked", "done", "upper-next", "spaced-next"]
        {
            assert!(!found.contains(&excluded), "{excluded} must be excluded");
        }
        assert!(
            !result
                .tasks
                .iter()
                .any(|task| task.text.contains("without an ID")),
            "tasks without a block ID are excluded"
        );
        assert!(
            result.tasks.iter().any(|task| task.block_id == "nested"),
            "nested tasks are included"
        );
        assert!(
            result.tasks.iter().any(|task| task.route == "mac_inbox"),
            "mac_inbox.md is included"
        );
    }

    #[test]
    fn excludes_ready_tasks_even_with_now_text() {
        let temp = TempDir::new("bob-cli-active-tasks-now");
        write_settings(temp.path());
        write_file(
            &temp.path().join("sase.md"),
            "# Tasks\n\
             - [*] Next one #task ^next\n\
             - [ ] Ready bet #task #now ^ready-now\n\
             - [ ] Ready plain #task ^ready-plain\n\
             - [/] Wip bet #task #now ^wip-now\n",
        );
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n- [ ] () — BUGS\n",
        );
        assert!(result.warnings.is_empty());
        // `#now` is ordinary text: Ready tasks stay excluded, while In
        // Progress and Next tasks list with the tag kept in their text.
        assert_eq!(replacements(&result), vec!["sase:wip-now", "sase:next"]);
        assert!(
            result
                .tasks
                .iter()
                .find(|task| task.block_id == "wip-now")
                .is_some_and(|task| task.text.contains("#now")),
            "the `#now` text stays on listed tasks"
        );
    }

    #[test]
    fn ranks_prefix_matches_before_substring_matches() {
        let temp = TempDir::new("bob-cli-active-tasks-rank");
        write_standard_notes(temp.path());
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n\
             - [ ] (**0905-0930** [t:: 25m]) — BUGS\n\
             \x20 - [[sase#^deep-fix]]\n",
        );
        let ranked = rank(&result.tasks, "dee")
            .iter()
            .map(|task| task.replacement())
            .collect::<Vec<_>>();
        assert_eq!(ranked, vec!["sase:deep-fix"]);

        let ranked = rank(&result.tasks, "sase:dee")
            .iter()
            .map(|task| task.replacement())
            .collect::<Vec<_>>();
        assert_eq!(ranked, vec!["sase:deep-fix"]);

        let ranked = rank(&result.tasks, "outline")
            .iter()
            .map(|task| task.replacement())
            .collect::<Vec<_>>();
        assert_eq!(ranked, vec!["sase:outline"]);

        // "wip" is a prefix of the block ID and a substring of "Unqueued wip".
        let ranked = rank(&result.tasks, "wip")
            .iter()
            .map(|task| task.replacement())
            .collect::<Vec<_>>();
        assert_eq!(ranked.first().map(String::as_str), Some("work:wip"));

        // Pomodoro names are searchable: BUGS matches queued tasks.
        let ranked = rank(&result.tasks, "bugs")
            .iter()
            .map(|task| task.replacement())
            .collect::<Vec<_>>();
        assert!(ranked.contains(&"sase:deep-fix".to_string()));

        let all = rank(&result.tasks, "");
        assert_eq!(all.len(), result.tasks.len());
    }

    #[test]
    fn annotates_duplicate_links_with_the_first_owner() {
        let temp = TempDir::new("bob-cli-active-tasks-duplicate");
        write_settings(temp.path());
        write_file(
            &temp.path().join("sase.md"),
            "- [*] Duplicated #task ^dup\n",
        );
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n\
             - [ ] () — AAA\n\
             \x20 - [[sase#^dup]]\n\
             - [ ] () — BBB\n\
             \x20 - [[sase#^dup]]\n",
        );
        assert_eq!(result.tasks.len(), 1);
        let pomodoro = result.tasks[0].pomodoro.as_ref().expect("queued");
        assert_eq!(pomodoro.name.as_deref(), Some("AAA"));
    }

    #[test]
    fn clears_is_current_with_multiple_open_timed_entries() {
        let temp = TempDir::new("bob-cli-active-tasks-timed");
        write_settings(temp.path());
        write_file(
            &temp.path().join("sase.md"),
            "- [*] Deep #task ^deep-fix\n",
        );
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n\
             - [ ] (0900-0925) — AAA\n\
             \x20 - [[sase#^deep-fix]]\n\
             - [ ] (0930-0955) — BBB\n",
        );
        assert_eq!(result.tasks.len(), 1);
        let pomodoro = result.tasks[0].pomodoro.as_ref().expect("queued");
        assert_eq!(pomodoro.name.as_deref(), Some("AAA"));
        assert!(!pomodoro.is_current);
    }

    #[test]
    fn warns_when_the_day_file_is_missing() {
        let temp = TempDir::new("bob-cli-active-tasks-no-day");
        write_settings(temp.path());
        write_file(
            &temp.path().join("sase.md"),
            "- [*] Deep #task ^deep-fix\n",
        );
        let missing = temp.path().join("2010/20100101.md");
        let result = discover_at(temp.path(), &missing);
        assert_eq!(result.tasks.len(), 1);
        assert!(result.tasks[0].pomodoro.is_none());
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("does not exist"));
    }

    #[test]
    fn warns_when_the_pomodoros_section_is_missing() {
        let temp = TempDir::new("bob-cli-active-tasks-no-section");
        write_settings(temp.path());
        write_file(
            &temp.path().join("sase.md"),
            "- [*] Deep #task ^deep-fix\n",
        );
        let result = discover_with_ledger(
            temp.path(),
            "# Just a note\n- [*] Deep #task ^deep-fix\n",
        );
        assert_eq!(result.tasks.len(), 1);
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("no Pomodoros section"));
    }

    #[test]
    fn warns_for_unreadable_notes_and_keeps_other_candidates() {
        let temp = TempDir::new("bob-cli-active-tasks-unreadable");
        write_settings(temp.path());
        write_file(
            &temp.path().join("sase.md"),
            "- [*] Deep #task ^deep-fix\n",
        );
        let locked = temp.path().join("locked.md");
        write_file(&locked, "- [*] Locked #task ^locked\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
                .expect("remove read permission");
        }
        let result = discover_with_ledger(
            temp.path(),
            "## Pomodoros\n- [ ] () — BUGS\n",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o644))
                .expect("restore read permission");
        }
        assert!(
            result.tasks.iter().any(|task| task.block_id == "deep-fix"),
            "a failed read still returns the other candidates"
        );
        if result.tasks.iter().any(|task| task.block_id == "locked") {
            // Running with privileges that ignore file permissions; the
            // candidate set is complete so no warning is required.
            return;
        }
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("failed to read locked.md"));
        assert!(!result.warnings[0].contains("Locked"));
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
}
