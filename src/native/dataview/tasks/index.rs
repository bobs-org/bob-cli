use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
};

use chrono::NaiveDateTime;

use super::{
    parse::frontmatter_block,
    settings::TasksSettings,
    task::{parse_list_line, StatusRegistry, Task, TaskFact, TaskFile},
};
use crate::native::{
    dataview::DataviewError,
    vault_cache::{self, CacheError},
};

#[derive(Debug)]
pub(super) struct TaskIndex {
    pub(super) tasks: Vec<Task>,
}

impl TaskIndex {
    pub(super) fn read(
        vault: &Path,
        settings: &TasksSettings,
        now: NaiveDateTime,
    ) -> Result<Self, DataviewError> {
        let statuses = StatusRegistry::new(&settings.status_settings);
        let markdown_paths = vault_cache::inventory(
            vault,
            |name| {
                !name.to_string_lossy().starts_with('.')
                    && !crate::native::is_always_excluded_note_directory_name(
                        name,
                    )
            },
            vault_cache::markdown_file,
        )
        .map_err(cache_error)?;
        let input_fingerprint = serde_json::to_vec(settings)
            .expect("Tasks settings are serializable");
        let mut facts_by_path = vault_cache::load_namespace(
            vault,
            &markdown_paths,
            "tasks",
            1,
            &input_fingerprint,
            |path, relative, bytes| {
                let contents = std::str::from_utf8(bytes).map_err(|error| {
                    CacheError::new(
                        path,
                        io::Error::new(io::ErrorKind::InvalidData, error),
                    )
                })?;
                Ok(parse_file_facts(
                    contents,
                    relative.to_string(),
                    settings,
                    &statuses,
                    now,
                ))
            },
        )
        .map_err(cache_error)?;

        let mut tasks = Vec::new();
        for path in markdown_paths {
            let relative_path = path.strip_prefix(vault).map_err(|error| {
                DataviewError::TasksQuery {
                    message: format!(
                        "failed to make {} vault-relative: {error}",
                        path.display()
                    ),
                }
            })?;
            let relative_path =
                relative_path.to_string_lossy().replace('\\', "/");
            if let Some(facts) = facts_by_path.remove(&relative_path) {
                tasks.extend(facts.into_iter().map(|fact| {
                    fact.into_task(&relative_path, &statuses, now)
                }));
            }
        }
        apply_dependencies(&mut tasks);
        Ok(Self { tasks })
    }
}

fn cache_error(error: CacheError) -> DataviewError {
    DataviewError::NativeVaultRead {
        path: error.path,
        error: error.error,
    }
}

fn parse_file_facts(
    contents: &str,
    relative_path: String,
    settings: &TasksSettings,
    statuses: &StatusRegistry,
    now: NaiveDateTime,
) -> Vec<TaskFact> {
    let mut tasks = Vec::new();
    parse_file(
        contents,
        TaskFile::new(relative_path),
        settings,
        statuses,
        now,
        &mut tasks,
    );
    tasks.into_iter().map(TaskFact::from_task).collect()
}

/// Minimal task facts needed by Daily Stats, parsed by the same Tasks
/// parser and settings context used by vault queries.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatsTaskRecord {
    pub(crate) path: String,
    pub(crate) status_type: String,
    pub(crate) created: Option<String>,
    pub(crate) done: Option<String>,
    pub(crate) cancelled: Option<String>,
    pub(crate) scheduled: Option<String>,
    pub(crate) recurring: bool,
    pub(crate) tags: Vec<String>,
    pub(crate) block_id: Option<String>,
    pub(crate) description: String,
    pub(crate) line_number: usize,
    pub(crate) line: String,
}

/// Reusable one-file parser context. Settings and status configuration are
/// loaded once for the whole stats input pass, while each already-read file
/// is parsed through the canonical Tasks implementation.
pub(crate) struct StatsTaskParser {
    settings: TasksSettings,
    statuses: StatusRegistry,
    now: NaiveDateTime,
}

impl StatsTaskParser {
    pub(crate) fn read_settings(
        vault: &Path,
        now: NaiveDateTime,
    ) -> Result<Self, DataviewError> {
        let settings = TasksSettings::read(vault)?;
        let statuses = StatusRegistry::new(&settings.status_settings);
        Ok(Self {
            settings,
            statuses,
            now,
        })
    }

    pub(crate) fn is_dataview(&self) -> bool {
        self.settings.task_format == super::settings::TaskFormat::Dataview
    }

    /// Settings that affect the canonical one-file parser. The current date
    /// is deliberately excluded: StatsIndex rehydrates date validity from
    /// these authored raw values on every load.
    pub(crate) fn cache_fingerprint(&self) -> Vec<u8> {
        serde_json::to_vec(&self.settings)
            .expect("Tasks settings are serializable")
    }

    pub(crate) fn parse_file(
        &self,
        contents: &str,
        relative_path: String,
    ) -> Vec<StatsTaskRecord> {
        let mut tasks = Vec::new();
        parse_file(
            contents,
            TaskFile::new(relative_path),
            &self.settings,
            &self.statuses,
            self.now,
            &mut tasks,
        );
        tasks
            .into_iter()
            .map(|task| StatsTaskRecord {
                path: task.path,
                status_type: task.status.status_type.as_str().to_string(),
                created: task.created.map(|date| date.raw),
                done: task.done.map(|date| date.raw),
                cancelled: task.cancelled.map(|date| date.raw),
                scheduled: task.scheduled.map(|date| date.raw),
                recurring: task.is_recurring,
                tags: task.tags,
                block_id: task.block_id,
                description: task.description,
                line_number: task.line_number.saturating_add(1),
                line: task.original_markdown,
            })
            .collect()
    }
}

#[derive(Debug)]
struct ListNode {
    line_number: usize,
    depth: usize,
    parent: Option<usize>,
    children: Vec<usize>,
    task_index: Option<usize>,
}

fn parse_file(
    contents: &str,
    file: TaskFile,
    settings: &TasksSettings,
    statuses: &StatusRegistry,
    now: NaiveDateTime,
    all_tasks: &mut Vec<Task>,
) {
    let task_start = all_tasks.len();
    let mut nodes = Vec::<ListNode>::new();
    let mut stack = Vec::<usize>::new();
    let mut current_heading = None;
    let mut previous_plain_line = None::<String>;
    let mut fence = None;
    let frontmatter_line_count = frontmatter_block(contents)
        .map(|block| block.lines().count() + 2)
        .unwrap_or(0);
    let mut in_comment = false;

    for (line_number, line) in contents.lines().enumerate() {
        let trimmed = line.trim();
        if line_number < frontmatter_line_count {
            continue;
        }
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            in_comment = !trimmed.contains("-->");
            continue;
        }

        if update_fence(line, &mut fence) {
            stack.clear();
            previous_plain_line = None;
            continue;
        }
        if fence.is_some() {
            continue;
        }

        if let Some(heading) = parse_atx_heading(line) {
            current_heading = Some(heading);
            stack.clear();
            previous_plain_line = None;
            continue;
        }
        if is_setext_underline(trimmed)
            && let Some(heading) = previous_plain_line.take()
        {
            current_heading = Some(heading);
            stack.clear();
            continue;
        }

        let Some(list) = parse_list_line(line) else {
            if trimmed.is_empty() {
                previous_plain_line = None;
            } else {
                stack.clear();
                previous_plain_line = Some(trimmed.to_string());
            }
            continue;
        };
        previous_plain_line = None;

        while stack
            .last()
            .is_some_and(|index| nodes[*index].depth >= list.depth)
        {
            stack.pop();
        }
        let parent = stack.last().copied();
        let node_index = nodes.len();
        if let Some(parent) = parent {
            nodes[parent].children.push(node_index);
        }

        let task_index = Task::from_line(
            line,
            file.clone(),
            line_number,
            current_heading.clone(),
            settings,
            statuses,
            now,
        )
        .map(|task| {
            let index = all_tasks.len();
            all_tasks.push(task);
            index
        });
        nodes.push(ListNode {
            line_number,
            depth: list.depth,
            parent,
            children: Vec::new(),
            task_index,
        });
        stack.push(node_index);
    }

    apply_hierarchy(&nodes, all_tasks, task_start);
}

fn apply_hierarchy(nodes: &[ListNode], tasks: &mut [Task], task_start: usize) {
    let mut task_by_line = BTreeMap::new();
    for node in nodes {
        if let Some(task_index) = node.task_index {
            task_by_line.insert(node.line_number, task_index);
        }
    }

    let mut relationships = Vec::new();
    for (node_index, node) in nodes.iter().enumerate() {
        let Some(task_index) = node.task_index else {
            continue;
        };
        let parent_line_number =
            node.parent.map(|parent| nodes[parent].line_number);
        let mut ancestor = node.parent;
        let mut parent_task_line_number = None;
        let mut root = node_index;
        while let Some(index) = ancestor {
            root = index;
            if parent_task_line_number.is_none()
                && nodes[index].task_index.is_some()
            {
                parent_task_line_number = Some(nodes[index].line_number);
            }
            ancestor = nodes[index].parent;
        }
        let child_line_numbers = node
            .children
            .iter()
            .map(|child| nodes[*child].line_number)
            .collect::<Vec<_>>();
        relationships.push((
            task_index,
            parent_line_number,
            parent_task_line_number,
            child_line_numbers,
            nodes[root].line_number,
        ));
    }

    for (
        task_index,
        parent_line_number,
        parent_task_line_number,
        child_line_numbers,
        root_line_number,
    ) in relationships
    {
        let task = &mut tasks[task_index];
        task.parent_line_number = parent_line_number;
        task.parent_task_line_number = parent_task_line_number;
        task.child_line_numbers = child_line_numbers;
        task.root_line_number = root_line_number;
        task.is_root = parent_line_number.is_none();
    }

    let child_tasks = tasks[task_start..]
        .iter()
        .filter_map(|task| {
            task.parent_task_line_number
                .map(|parent| (parent, task.line_number))
        })
        .collect::<Vec<_>>();
    for (parent_line, child_line) in child_tasks {
        if let Some(parent_index) = task_by_line.get(&parent_line) {
            tasks[*parent_index]
                .child_task_line_numbers
                .push(child_line);
        }
    }
}

fn apply_dependencies(tasks: &mut [Task]) {
    let unfinished_ids = tasks
        .iter()
        .filter(|task| !task.is_done && !task.id.is_empty())
        .map(|task| task.id.clone())
        .collect::<HashSet<_>>();
    let mut unfinished_dependents = HashMap::<String, usize>::new();
    for dependency in tasks
        .iter()
        .filter(|task| !task.is_done)
        .flat_map(|task| &task.depends_on)
    {
        *unfinished_dependents.entry(dependency.clone()).or_default() += 1;
    }

    for task in tasks {
        task.is_blocked = !task.is_done
            && !task.depends_on.is_empty()
            && task
                .depends_on
                .iter()
                .any(|dependency| unfinished_ids.contains(dependency));
        task.is_blocking = !task.is_done
            && !task.id.is_empty()
            && unfinished_dependents.contains_key(&task.id);
    }
}

fn parse_atx_heading(line: &str) -> Option<String> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let hashes = trimmed.chars().take_while(|value| *value == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    let closing_start = rest.trim_end_matches('#').len();
    let heading = if closing_start < rest.len()
        && rest[..closing_start].ends_with(char::is_whitespace)
    {
        rest[..closing_start].trim().to_string()
    } else {
        rest.to_string()
    };
    Some(heading)
}

fn is_setext_underline(line: &str) -> bool {
    let mut characters = line.chars();
    let Some(marker @ ('=' | '-')) = characters.next() else {
        return false;
    };
    line.chars().all(|value| value == marker)
}

fn update_fence(line: &str, fence: &mut Option<(char, usize)>) -> bool {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next();
    let Some(marker @ ('`' | '~')) = marker else {
        return false;
    };
    let count = trimmed.chars().take_while(|value| *value == marker).count();
    if count < 3 {
        return false;
    }

    match *fence {
        Some((open_marker, open_count))
            if marker == open_marker && count >= open_count =>
        {
            *fence = None;
        }
        None => *fence = Some((marker, count)),
        Some(_) => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::env as bob_env;
    use chrono::NaiveDate;

    fn parsed(contents: &str) -> Vec<Task> {
        let settings = TasksSettings::default();
        let statuses = StatusRegistry::new(&settings.status_settings);
        let mut tasks = Vec::new();
        parse_file(
            contents,
            TaskFile::new("Note.md".to_string()),
            &settings,
            &statuses,
            bob_env::current_datetime(),
            &mut tasks,
        );
        tasks
    }

    #[test]
    fn fixture_index_builds_hierarchy_and_skips_excluded_directories() {
        let _no_cache = bob_env::TestEnvGuard::set(&[(
            "BOB_NO_CACHE",
            Some(std::ffi::OsStr::new("1")),
        )]);
        let vault = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tasks_parity/vault");
        let settings = TasksSettings::read(&vault).unwrap();
        let index =
            TaskIndex::read(&vault, &settings, bob_env::current_datetime())
                .unwrap();

        // The `_generated` and `_templates` fixture notes each hold one
        // task, and both stay out of the index.
        assert_eq!(index.tasks.len(), 32);
        assert!(
            index.tasks.iter().all(|task| !task.path.starts_with('.')),
            "dot directories must not be indexed"
        );
        assert!(
            index.tasks.iter().all(|task| {
                !task.path.starts_with("_generated/")
                    && !task.path.starts_with("_templates/")
                    && !task.path.starts_with("_conflicts/")
            }),
            "always-excluded note directories must not be indexed"
        );
        assert!(index
            .tasks
            .iter()
            .all(|task| !task.description.contains("Fenced example")));

        let nested = index
            .tasks
            .iter()
            .filter(|task| task.path == "Tasks/Nested.md")
            .collect::<Vec<_>>();
        let parent = nested
            .iter()
            .find(|task| task.description.contains("Parent task"))
            .unwrap();
        let child = nested
            .iter()
            .find(|task| task.description.contains("Child task"))
            .unwrap();
        let grandchild = nested
            .iter()
            .find(|task| task.description.contains("Done grandchild"))
            .unwrap();
        let non_task_child = nested
            .iter()
            .find(|task| task.description.contains("non-task list item"))
            .unwrap();
        assert_eq!(parent.child_task_line_numbers, [child.line_number]);
        assert_eq!(child.parent_task_line_number, Some(parent.line_number));
        assert_eq!(child.child_task_line_numbers, [grandchild.line_number]);
        assert_eq!(grandchild.parent_task_line_number, Some(child.line_number));
        assert_eq!(non_task_child.parent_line_number, Some(5));
        assert_eq!(non_task_child.parent_task_line_number, None);
        assert_eq!(parent.heading.as_deref(), Some("Nested Tasks"));
    }

    #[test]
    fn warm_task_facts_rehydrate_clock_and_dependency_state() {
        use std::time::{Duration, SystemTime};

        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        std::fs::create_dir_all(&vault).unwrap();
        let prerequisite = vault.join("A.md");
        let dependent_path = vault.join("B.md");
        std::fs::write(&prerequisite, "- [ ] prerequisite 🆔 base\n").unwrap();
        std::fs::write(
            &dependent_path,
            "- [ ] dependent ⛔ base 📅 2026-07-11\n",
        )
        .unwrap();
        let old_mtime = SystemTime::now() - Duration::from_secs(10);
        for path in [&prerequisite, &dependent_path] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(old_mtime))
                .unwrap();
        }
        let _env = bob_env::TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);
        let settings = TasksSettings::default();
        let first_now = NaiveDate::from_ymd_opt(2026, 7, 10)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let first = TaskIndex::read(&vault, &settings, first_now).unwrap();
        let first_dependent = first
            .tasks
            .iter()
            .find(|task| {
                task.id.is_empty() && task.description.starts_with("dependent")
            })
            .expect("dependent task");
        assert!(first_dependent.is_blocked);
        let first_urgency = first_dependent.urgency;

        std::fs::write(&prerequisite, "- [x] prerequisite 🆔 base\n").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&prerequisite)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(old_mtime))
            .unwrap();
        let second_now = NaiveDate::from_ymd_opt(2026, 7, 20)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let second = TaskIndex::read(&vault, &settings, second_now).unwrap();
        let second_dependent = second
            .tasks
            .iter()
            .find(|task| task.description.starts_with("dependent"))
            .expect("dependent task after prerequisite change");
        assert!(!second_dependent.is_blocked);
        assert_ne!(second_dependent.urgency, first_urgency);
    }

    #[test]
    #[ignore = "manual read-only measurement of the real vault cache floor"]
    fn measure_real_vault_task_cache_components() {
        use std::{ffi::OsStr, time::Instant};

        let vault = bob_env::bob_dir();
        let settings =
            TasksSettings::read(&vault).expect("read Tasks settings");
        let inventory_start = Instant::now();
        let paths = vault_cache::inventory(
            &vault,
            |name| {
                !name.to_string_lossy().starts_with('.')
                    && !crate::native::is_always_excluded_note_directory_name(
                        name,
                    )
            },
            vault_cache::markdown_file,
        )
        .expect("inventory real vault");
        let inventory_elapsed = inventory_start.elapsed();
        let cache_home = tempfile::tempdir().unwrap();
        let _cache_env = bob_env::TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.path().as_os_str())),
            ("BOB_NO_CACHE", None),
        ]);
        let now = bob_env::current_datetime();

        let cold_start = Instant::now();
        let cold = TaskIndex::read(&vault, &settings, now).expect("cold index");
        let cold_elapsed = cold_start.elapsed();
        let warm_start = Instant::now();
        let warm = TaskIndex::read(&vault, &settings, now).expect("warm index");
        let warm_elapsed = warm_start.elapsed();
        let _bypass = bob_env::TestEnvGuard::set(&[(
            "BOB_NO_CACHE",
            Some(OsStr::new("1")),
        )]);
        let bypass_start = Instant::now();
        let bypass =
            TaskIndex::read(&vault, &settings, now).expect("bypass index");
        let bypass_elapsed = bypass_start.elapsed();
        let serialized_bytes =
            std::fs::read_dir(cache_home.path().join("bob-cli/vault-cache"))
                .ok()
                .and_then(|mut directories| directories.next())
                .and_then(Result::ok)
                .map(|directory| directory.path().join("tasks.json"))
                .and_then(|path| std::fs::metadata(path).ok())
                .map_or(0, |metadata| metadata.len());

        assert_eq!(cold.tasks.len(), warm.tasks.len());
        assert_eq!(cold.tasks.len(), bypass.tasks.len());
        eprintln!(
            "vault={} files={} tasks={} inventory_ms={:.3} cold_ms={:.3} warm_ms={:.3} bypass_ms={:.3} cache_bytes={}",
            vault.display(),
            paths.len(),
            cold.tasks.len(),
            inventory_elapsed.as_secs_f64() * 1000.0,
            cold_elapsed.as_secs_f64() * 1000.0,
            warm_elapsed.as_secs_f64() * 1000.0,
            bypass_elapsed.as_secs_f64() * 1000.0,
            serialized_bytes,
        );
    }

    #[test]
    fn dependency_graph_matches_direct_tasks_v8_semantics() {
        let settings = TasksSettings::default();
        let statuses = StatusRegistry::new(&settings.status_settings);
        let now = bob_env::current_datetime();
        let file = TaskFile::new("Dependencies.md".to_string());
        let lines = [
            "- [ ] root 🆔 root",
            "- [ ] blocked ⛔ root",
            "- [x] done 🆔 done-root",
            "- [ ] ready ⛔ done-root,missing",
            "- [ ] self 🆔 self ⛔ self",
            "- [x] duplicate done 🆔 duplicate",
            "- [ ] duplicate open 🆔 duplicate",
            "- [ ] duplicate dependent ⛔ duplicate",
        ];
        let mut tasks = lines
            .iter()
            .enumerate()
            .map(|(line_number, line)| {
                Task::from_line(
                    line,
                    file.clone(),
                    line_number,
                    None,
                    &settings,
                    &statuses,
                    now,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        apply_dependencies(&mut tasks);

        assert!(tasks[0].is_blocking);
        assert!(tasks[1].is_blocked);
        assert!(!tasks[2].is_blocking);
        assert!(!tasks[3].is_blocked);
        assert!(tasks[4].is_blocked && tasks[4].is_blocking);
        assert!(!tasks[5].is_blocking);
        assert!(tasks[6].is_blocking);
        assert!(tasks[7].is_blocked);
    }

    #[test]
    fn heading_parser_supports_atx_and_setext_headings() {
        assert_eq!(
            parse_atx_heading("## A heading ##").as_deref(),
            Some("A heading")
        );
        assert!(parse_atx_heading("####### Not a heading").is_none());
        assert!(is_setext_underline("---"));
        assert!(is_setext_underline("===="));
        assert!(is_setext_underline("="));
        assert_eq!(
            parse_atx_heading("## Learning C#").as_deref(),
            Some("Learning C#")
        );
    }

    #[test]
    fn frontmatter_is_only_a_strictly_closed_column_zero_block() {
        let closed = parsed("---\ntitle: Note\n---\n- [ ] visible\n");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].description, "visible");

        let unclosed = parsed("---\n- [ ] visible despite opener\n");
        assert_eq!(unclosed.len(), 1);
        let indented = parsed("  ---\n- [ ] visible after indent\n");
        assert_eq!(indented.len(), 1);
        let dots = parsed("---\n- [ ] before dots\n...\n- [ ] after dots\n");
        assert_eq!(dots.len(), 2);
    }

    #[test]
    fn paragraphs_break_list_hierarchy() {
        let tasks = parsed(
            "- [ ] parent\nA paragraph between lists.\n  - [ ] independent\n",
        );
        assert_eq!(tasks.len(), 2);
        assert!(tasks[1].is_root);
        assert_eq!(tasks[1].parent_task_line_number, None);
    }
}
