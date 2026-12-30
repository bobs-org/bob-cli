pub(crate) mod sase_blocks;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
    sync::LazyLock,
};

use regex::Regex;
use sha2::{Digest, Sha256};

use super::{
    collect_done, markdown,
    task_status_hooks::{self, TasksSettings},
};

pub(crate) use super::task_status_hooks::TaskStatusType;

static INLINE_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[[A-Za-z][A-Za-z0-9_-]*::\s*[^\]]*\]")
        .expect("valid inline field regex")
});

pub(crate) type NoteTaskSettings = TasksSettings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteTask {
    pub(crate) line_index: usize,
    pub(crate) indentation: String,
    pub(crate) status_symbol: char,
    pub(crate) status_name: String,
    pub(crate) status_type: TaskStatusType,
    pub(crate) description: String,
    pub(crate) block_id: Option<String>,
    pub(crate) section: Option<String>,
    pub(crate) child_count: usize,
    pub(crate) block_end: usize,
    pub(crate) digest: String,
    pub(crate) task_kind: Option<&'static str>,
}

/// True when the parsed task body carries the global filter token
/// immediately followed by a `#ref` token (ASCII case-insensitive).
/// This is the same predicate `clean_description` uses to drop the `#ref`
/// glyph token.
pub(crate) fn is_ref_task_kind(body: &str, global_filter: &str) -> bool {
    if global_filter.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = body.split_whitespace().collect();
    for window in tokens.windows(2) {
        if window[0] == global_filter && window[1].eq_ignore_ascii_case("#ref")
        {
            return true;
        }
    }
    false
}

impl NoteTask {
    pub(crate) fn task_ref(&self) -> String {
        TaskRef::from_task(self).to_string()
    }
}

/// Stale-safe picker ref: one-based line plus the 8-hex digest of the
/// physical task line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskRef {
    pub(crate) line: usize,
    pub(crate) digest: String,
}

impl TaskRef {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let (line, digest) = value.split_once(':')?;
        let line = line.parse::<usize>().ok().filter(|line| *line > 0)?;
        let valid_digest = digest.len() == 8
            && digest.bytes().all(|byte| {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            });
        valid_digest.then(|| Self {
            line,
            digest: digest.to_string(),
        })
    }

    pub(crate) fn from_task(task: &NoteTask) -> Self {
        Self {
            line: task.line_index + 1,
            digest: task.digest.clone(),
        }
    }
}

impl fmt::Display for TaskRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.line, self.digest)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockIdOccurrence {
    pub(crate) line_index: usize,
    pub(crate) excerpt: String,
    pub(crate) task_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteTaskScan {
    tasks: Vec<NoteTask>,
    pub(crate) markdown: markdown::MarkdownIndex,
    sase: BTreeMap<usize, sase_blocks::OwnerBlocks>,
    block_ids: BTreeMap<String, Vec<BlockIdOccurrence>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockIdLookup<'a> {
    Found(&'a NoteTask),
    NotATask { line_index: usize, excerpt: &'a str },
    Duplicate(usize),
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefLookup<'a> {
    Found(&'a NoteTask),
    Stale,
    Ambiguous,
}

impl NoteTaskScan {
    /// Every scanned task, including done and cancelled ones.
    pub(crate) fn tasks(&self) -> &[NoteTask] {
        &self.tasks
    }

    pub(crate) fn open_tasks(&self) -> impl Iterator<Item = &NoteTask> {
        self.tasks.iter().filter(|task| task.status_type.is_open())
    }

    pub(crate) fn task_at(&self, line_index: usize) -> Option<&NoteTask> {
        self.tasks
            .binary_search_by_key(&line_index, |task| task.line_index)
            .ok()
            .map(|i| &self.tasks[i])
    }

    #[cfg(test)]
    pub(crate) fn task_named(&self, description: &str) -> Option<&NoteTask> {
        self.tasks
            .iter()
            .find(|task| task.description == description)
    }

    pub(crate) fn hits_for(&self, id: &str) -> &[BlockIdOccurrence] {
        self.block_ids.get(id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub(crate) fn all_block_ids(&self) -> impl Iterator<Item = &str> {
        self.block_ids.keys().map(String::as_str)
    }

    pub(crate) fn by_block_id(&self, id: &str) -> BlockIdLookup<'_> {
        let Some(occurrences) = self.block_ids.get(id) else {
            return BlockIdLookup::Missing;
        };
        if occurrences.len() > 1 {
            return BlockIdLookup::Duplicate(occurrences.len());
        }
        let occurrence = &occurrences[0];
        match occurrence.task_index {
            Some(index) => BlockIdLookup::Found(&self.tasks[index]),
            None => BlockIdLookup::NotATask {
                line_index: occurrence.line_index,
                excerpt: &occurrence.excerpt,
            },
        }
    }

    /// Update one already-scanned task line in place after a single-line
    /// status or metadata edit (preserving line count, indentation, and block
    /// ID). Returns `false` if the line can no longer be parsed as a task with
    /// the same block ID so the caller falls back to a full rescan.
    pub(crate) fn update_task_line_in_place(
        &mut self,
        line_index: usize,
        replacement: &str,
        settings: &NoteTaskSettings,
    ) -> bool {
        if replacement.contains('\n') || replacement.contains('\r') {
            return false;
        }
        let Ok(idx) = self
            .tasks
            .binary_search_by_key(&line_index, |task| task.line_index)
        else {
            return false;
        };
        let Some(parsed) = parse_task_line(replacement, settings) else {
            return false;
        };
        let block_id = collect_done::trailing_block_id_in_line(replacement);
        let task = &mut self.tasks[idx];
        if task.indentation != parsed.indentation || task.block_id != block_id {
            return false;
        }
        task.status_symbol = parsed.status_symbol;
        task.status_name = status_name(settings, parsed.status_symbol);
        task.status_type = settings
            .status_types
            .get(&parsed.status_symbol)
            .copied()
            .unwrap_or(TaskStatusType::Todo);
        task.description = clean_description(
            parsed.body,
            &settings.global_filter,
            block_id.as_deref(),
        );
        task.digest = line_digest(replacement);
        task.task_kind = is_ref_task_kind(parsed.body, &settings.global_filter)
            .then_some("ref");
        true
    }

    /// Resolve a task ref whose line component is one-based.
    pub(crate) fn by_ref(&self, line: usize, digest: &str) -> RefLookup<'_> {
        if line > 0
            && let Some(task) =
                self.tasks.iter().find(|task| task.line_index + 1 == line)
            && task.digest == digest
        {
            return RefLookup::Found(task);
        }

        let mut matches =
            self.tasks.iter().filter(|task| task.digest == digest);
        match (matches.next(), matches.next()) {
            (Some(task), None) => RefLookup::Found(task),
            (None, _) => RefLookup::Stale,
            (Some(_), Some(_)) => RefLookup::Ambiguous,
        }
    }

    /// Task-toggle lookup and diagnostics shared with read-only explanations.
    pub(crate) fn lookup_capture_task(
        &self,
        route: &str,
        block_id: &str,
    ) -> Result<&NoteTask, String> {
        match self.by_block_id(block_id) {
        BlockIdLookup::Found(task) => Ok(task),
        BlockIdLookup::NotATask {
            line_index,
            excerpt,
        } => {
            Err(format!(
                "^{block_id} in {route}.md is not a task (line {}: {excerpt})",
                line_index + 1
            ))
        }
        BlockIdLookup::Duplicate(count) => {
            Err(format!(
                "block ID ^{block_id} appears {count} times in {route}.md; make it unique before capturing"
            ))
        }
        BlockIdLookup::Missing => {
            let choices = format!(
                "run 'bob capture-tasks -r {route}' to list task block IDs"
            );
            let message = match self.suggest_block_id(block_id) {
                Some(suggestion) => format!(
                    "no task with block ID ^{block_id} in {route}.md; did you mean ^{suggestion}? ({choices})"
                ),
                None => format!("no task with block ID ^{block_id} in {route}.md ({choices})"),
            };
            Err(message)
        }
        }
    }

    pub(crate) fn suggest_block_id(&self, id: &str) -> Option<&str> {
        let task_ids = self
            .tasks
            .iter()
            .filter_map(|task| task.block_id.as_deref())
            .collect::<BTreeSet<_>>();
        if let Some(candidate) = task_ids
            .iter()
            .copied()
            .find(|candidate| candidate.eq_ignore_ascii_case(id))
        {
            return Some(candidate);
        }

        let requested = id.to_ascii_lowercase();
        let mut close = task_ids.into_iter().filter(|candidate| {
            bounded_levenshtein(&requested, &candidate.to_ascii_lowercase(), 2)
                .is_some()
        });
        match (close.next(), close.next()) {
            (Some(candidate), None) => Some(candidate),
            _ => None,
        }
    }
}

pub(crate) fn read_settings(bob_dir: &Path) -> NoteTaskSettings {
    let mut settings = task_status_hooks::read_tasks_settings(bob_dir);
    // The task classifier stays pure by receiving the configured mail folder
    // as data. A Gmail setup error must not disable unrelated task readers, so
    // keep the default folder when Gmail config cannot be resolved.
    if let Some(folder) = request_gmail_folder() {
        settings.gmail_folder = folder;
    }
    settings
}

thread_local! {
    /// The configured mail folder, held only inside a `RequestScope`: one
    /// request reads these settings several times.
    static REQUEST_GMAIL_FOLDER: RefCell<Option<Option<String>>> =
        const { RefCell::new(None) };
}

/// Forget the request's mail folder. Called when a request scope opens or
/// closes.
pub(crate) fn clear_request_gmail_folder() {
    REQUEST_GMAIL_FOLDER.set(None);
}

fn request_gmail_folder() -> Option<String> {
    if !super::request_scope::is_active() {
        return resolved_gmail_folder();
    }
    REQUEST_GMAIL_FOLDER.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(resolved_gmail_folder)
            .clone()
    })
}

#[cfg(not(test))]
fn resolved_gmail_folder() -> Option<String> {
    crate::native::gmail::config::GmailConfig::resolve()
        .ok()
        .map(|gmail| gmail.folder().to_string())
}

#[cfg(test)]
fn resolved_gmail_folder() -> Option<String> {
    None
}

pub(crate) fn scan(
    contents: &str,
    settings: &NoteTaskSettings,
) -> NoteTaskScan {
    let mut tasks = Vec::new();
    let mut block_ids = BTreeMap::<String, Vec<BlockIdOccurrence>>::new();
    let mut section = None;

    let markdown =
        markdown::MarkdownIndex::scan(contents, |line_index, line| {
            if let Some((_, title)) = markdown::atx_heading(line) {
                section = Some(title.to_string());
            }

            let parsed = parse_task_line(line, settings);
            let block_id = collect_done::trailing_block_id_in_line(line);
            let task_index = parsed.map(|parsed| {
                let task_index = tasks.len();
                let task_kind =
                    is_ref_task_kind(parsed.body, &settings.global_filter)
                        .then_some("ref");
                tasks.push(NoteTask {
                    line_index,
                    indentation: parsed.indentation.to_string(),
                    status_symbol: parsed.status_symbol,
                    status_name: status_name(settings, parsed.status_symbol),
                    status_type: settings
                        .status_types
                        .get(&parsed.status_symbol)
                        .copied()
                        .unwrap_or(TaskStatusType::Todo),
                    description: clean_description(
                        parsed.body,
                        &settings.global_filter,
                        block_id.as_deref(),
                    ),
                    block_id: block_id.clone(),
                    section: section.clone(),
                    // The index finishes the extent on container exit.
                    child_count: 0,
                    block_end: 0,
                    digest: line_digest(line),
                    task_kind,
                });
                task_index
            });

            if let Some(id) = block_id {
                block_ids.entry(id).or_default().push(BlockIdOccurrence {
                    line_index,
                    excerpt: line.trim().to_string(),
                    task_index,
                });
            }
            task_index.is_some()
        });
    for task in &mut tasks {
        let info = &markdown.lines[task.line_index];
        task.child_count = info.child_count;
        task.block_end = info.block_end;
    }
    let sase = sase_blocks::by_owner(contents, &markdown);
    NoteTaskScan {
        tasks,
        block_ids,
        markdown,
        sase,
    }
}

/// Find the source line for a uniquely identified capture task without
/// building the full note-task index. Capture completion only needs to know
/// whether the supplied block ID names one task and, if so, its line.
pub(crate) fn unique_capture_task_line<'a>(
    contents: &'a str,
    settings: &NoteTaskSettings,
    block_id: &str,
) -> Option<&'a str> {
    let mut occurrences = 0;
    let mut task_line = None;
    markdown::MarkdownIndex::scan(contents, |_, line| {
        if collect_done::trailing_block_id_in_line(line).as_deref()
            == Some(block_id)
        {
            occurrences += 1;
            if parse_task_line(line, settings).is_some() {
                task_line = Some(line);
            }
        }
        false
    });
    (occurrences == 1).then_some(task_line?)
}

/// Picker hints need only the named task's text. Leave the rest of the
/// note's descriptions, digests and child blocks unbuilt.
pub(crate) fn unique_capture_task_description(
    contents: &str,
    settings: &NoteTaskSettings,
    block_id: &str,
) -> Option<String> {
    let line = unique_capture_task_line(contents, settings, block_id)?;
    let task = parse_task_line(line, settings)?;
    Some(clean_description(
        task.body,
        &settings.global_filter,
        Some(block_id),
    ))
}

#[derive(Debug, Clone, Copy)]
struct ParsedTask<'a> {
    indentation: &'a str,
    status_symbol: char,
    body: &'a str,
}

fn parse_task_line<'a>(
    line: &'a str,
    settings: &NoteTaskSettings,
) -> Option<ParsedTask<'a>> {
    let indentation_end = line
        .find(|character: char| !character.is_whitespace())
        .unwrap_or(line.len());
    let indentation = &line[..indentation_end];
    let after_open = line[indentation_end..].strip_prefix("- [")?;
    let mut chars = after_open.chars();
    let status_symbol = chars.next()?;
    let after_status = &after_open[status_symbol.len_utf8()..];
    let body = after_status.strip_prefix("] ")?;
    if !settings.global_filter.is_empty()
        && !body
            .split_whitespace()
            .any(|token| token == settings.global_filter)
    {
        return None;
    }
    Some(ParsedTask {
        indentation,
        status_symbol,
        body,
    })
}

fn status_name(settings: &NoteTaskSettings, symbol: char) -> String {
    settings
        .status_definitions
        .iter()
        .find(|definition| {
            let mut characters = definition.symbol.chars();
            characters.next() == Some(symbol) && characters.next().is_none()
        })
        .map(|definition| definition.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unknown".to_string())
}

pub(crate) fn clean_description(
    body: &str,
    global_filter: &str,
    block_id: Option<&str>,
) -> String {
    let without_block = block_id
        .and_then(|id| body.trim_end().strip_suffix(&format!("^{id}")))
        .unwrap_or(body);
    let without_fields = INLINE_FIELD_RE.replace_all(without_block, " ");
    let tokens: Vec<&str> = without_fields.split_whitespace().collect();
    // Drop the global filter, plus a `#ref` token (ASCII case-insensitive)
    // that directly follows a dropped global-filter token. This matches
    // the landed `docs/task-tag-marks.md` reference rule and bob-plugins
    // `REF_AFTER_TASK_RE`: `#task #ref X` → `X`, `#task #references X`
    // keeps `#references`, `#ref #task X` keeps `#ref`.
    let mut out = Vec::new();
    let mut prev_dropped_filter = false;
    for token in tokens {
        if !global_filter.is_empty() && token == global_filter {
            prev_dropped_filter = true;
            continue;
        }
        if prev_dropped_filter && token.eq_ignore_ascii_case("#ref") {
            prev_dropped_filter = false;
            continue;
        }
        prev_dropped_filter = false;
        out.push(token);
    }
    out.join(" ")
}

/// [`clean_description`] for title and copy surfaces: also drops agent links
/// (`[[<agents.folder>/…|🤖 <name>]]`), which name who works a task, not what
/// it is. Text written back to the task's own line must keep its link, so
/// never rebuild a task line from this.
pub(crate) fn clean_title(
    body: &str,
    global_filter: &str,
    block_id: Option<&str>,
) -> String {
    super::agents::links::strip_agent_links(&clean_description(
        body,
        global_filter,
        block_id,
    ))
}

/// Stable candidate key shared by capture inbox routing and successor
/// offers. ID-bearing tasks use their block identity; id-less tasks use the
/// digest of the cleaned display text and a per-note duplicate ordinal.
pub(crate) fn stable_task_key(
    relative_path: &Path,
    block_id: Option<&str>,
    description: &str,
    global_filter: &str,
    digest_ordinal: usize,
) -> String {
    let path = relative_path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/");
    if let Some(id) = block_id {
        return format!("{path}#^{id}");
    }
    let description = clean_description(description, global_filter, None);
    let digest = Sha256::digest(description.as_bytes());
    let hex = hex::encode(digest);
    if digest_ordinal >= 2 {
        format!("{path}@{}~{digest_ordinal}", &hex[..8])
    } else {
        format!("{path}@{}", &hex[..8])
    }
}

pub(crate) fn line_digest(line: &str) -> String {
    let digest = Sha256::digest(line.trim_end().as_bytes());
    hex::encode(digest)[..8].to_string()
}

pub(crate) fn bounded_levenshtein(
    left: &str,
    right: &str,
    limit: usize,
) -> Option<usize> {
    if left.len().abs_diff(right.len()) > limit {
        return None;
    }
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    let mut current = vec![0; right.len() + 1];
    for (left_index, left_byte) in left.bytes().enumerate() {
        current[0] = left_index + 1;
        for (right_index, right_byte) in right.bytes().enumerate() {
            current[right_index + 1] = (previous[right_index + 1] + 1)
                .min(current[right_index] + 1)
                .min(
                    previous[right_index]
                        + usize::from(left_byte != right_byte),
                );
        }
        if current
            .iter()
            .copied()
            .min()
            .is_some_and(|distance| distance > limit)
        {
            return None;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    (previous[right.len()] <= limit).then_some(previous[right.len()])
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn missing_settings() -> (TempDir, NoteTaskSettings) {
        let root = TempDir::new();
        let settings = read_settings(root.path());
        (root, settings)
    }

    fn task<'a>(scan: &'a NoteTaskScan, description: &str) -> &'a NoteTask {
        scan.tasks
            .iter()
            .find(|task| task.description == description)
            .unwrap_or_else(|| {
                panic!("missing task {description:?}: {scan:#?}")
            })
    }

    #[test]
    fn reads_real_statuses_and_missing_settings_fall_back_to_defaults() {
        let root = TempDir::new();
        let path = root
            .path()
            .join(".obsidian/plugins/obsidian-tasks-plugin/data.json");
        fs::create_dir_all(path.parent().expect("settings parent"))
            .expect("create settings parent");
        fs::write(
            path,
            r##"{
              "globalFilter": "#work",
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
        )
        .expect("write settings");
        let settings = read_settings(root.path());
        let configured_scan = scan(
            "- [ ] #work todo\n- [x] #work done\n- [-] #work canceled\n- [/] #work active\n- [*] #work next\n- [?] #work blocked\n- [Q] #work custom\n",
            &settings,
        );
        assert_eq!(
            configured_scan
                .open_tasks()
                .map(|task| task.status_symbol)
                .collect::<Vec<_>>(),
            vec![' ', '/', '*', '?', 'Q']
        );
        assert_eq!(task(&configured_scan, "blocked").status_name, "Blocked");
        assert_eq!(task(&configured_scan, "custom").status_name, "Unknown");

        let (_root, defaults) = missing_settings();
        let fallback = scan(
            "- [ ] #task todo\n- [x] #task done\n- [/] #task active\n- [*] #task next\n- [-] #task canceled\n",
            &defaults,
        );
        assert_eq!(
            fallback
                .open_tasks()
                .map(|task| task.status_symbol)
                .collect::<Vec<_>>(),
            vec![' ', '/', '*']
        );
    }

    #[test]
    fn gates_on_filter_and_cleans_descriptions_with_sections() {
        let (_root, settings) = missing_settings();
        let scan = scan(
            "- [ ] #task Above [created:: 2026-01-01]\n- [ ] Not a task\n## Work ##\n- [ ] #task   Keep #prj [[Link]] [due:: tomorrow] words   ^abc\n",
            &settings,
        );
        assert_eq!(scan.tasks.len(), 2);
        assert_eq!(task(&scan, "Above").section, None);
        let below = task(&scan, "Keep #prj [[Link]] words");
        assert_eq!(below.section.as_deref(), Some("Work"));
        assert_eq!(below.block_id.as_deref(), Some("abc"));
    }

    #[test]
    fn block_id_lookup_distinguishes_found_non_task_duplicate_and_missing() {
        let (_root, settings) = missing_settings();
        let scan = scan(
            "- [ ] #task Found ^found\nPlain line ^plain\n- [ ] #task First ^dupe\n- [x] #task Second ^dupe\n",
            &settings,
        );
        assert!(matches!(
            scan.by_block_id("found"),
            BlockIdLookup::Found(task) if task.description == "Found"
        ));
        assert!(matches!(
            scan.by_block_id("plain"),
            BlockIdLookup::NotATask {
                line_index: 1,
                excerpt: "Plain line ^plain"
            }
        ));
        assert_eq!(scan.by_block_id("dupe"), BlockIdLookup::Duplicate(2));
        assert_eq!(scan.by_block_id("absent"), BlockIdLookup::Missing);
    }

    #[test]
    fn lightweight_capture_lookup_matches_full_index_task_rules() {
        let (_root, settings) = missing_settings();
        let contents = concat!(
            "---\nmetadata: ^hidden\n---\n",
            "```md\n- [ ] #task ^fenced\n```\n",
            "- [ ] #task Found ^found\n",
            "Plain text ^not-a-task\n",
            "- [ ] #task First ^duplicate\n",
            "- [x] #task Second ^duplicate\n",
        );

        assert_eq!(
            unique_capture_task_line(contents, &settings, "found"),
            Some("- [ ] #task Found ^found")
        );
        assert_eq!(
            unique_capture_task_line(contents, &settings, "not-a-task"),
            None
        );
        assert_eq!(
            unique_capture_task_line(contents, &settings, "duplicate"),
            None
        );
        assert_eq!(
            unique_capture_task_line(contents, &settings, "hidden"),
            None
        );
        assert_eq!(
            unique_capture_task_line(contents, &settings, "fenced"),
            None
        );
    }

    #[test]
    fn computes_child_spans_for_mixed_indentation_blanks_and_eof() {
        let (_root, settings) = missing_settings();
        let contents = concat!(
            "- [ ] #task Tab\n",
            "\t- child\n",
            "\n",
            "\t\t- grandchild\n",
            "\n",
            "- [ ] #task Spaces\n",
            "  - child\n",
            "  - child two\n",
            "  - [ ] #task Nested\n",
            "    - nested child\n",
            "- [ ] #task EOF\n",
            "  - final child"
        );
        let scan = scan(contents, &settings);
        let tab = task(&scan, "Tab");
        assert_eq!(tab.child_count, 2);
        assert_eq!(
            &contents[..tab.block_end],
            "- [ ] #task Tab\n\t- child\n\n\t\t- grandchild\n"
        );
        let spaces = task(&scan, "Spaces");
        assert_eq!(spaces.child_count, 4);
        let nested = task(&scan, "Nested");
        assert_eq!(nested.indentation, "  ");
        assert_eq!(nested.child_count, 1);
        let eof = task(&scan, "EOF");
        assert_eq!(eof.child_count, 1);
        assert_eq!(eof.block_end, contents.len());
    }

    #[test]
    fn ignores_frontmatter_and_fenced_code_tasks() {
        let (_root, settings) = missing_settings();
        let scan = scan(
            "---\nexample: '- [ ] #task YAML'\n---\n# Tasks\n```md\n- [ ] #task Fence\n```\n- [ ] #task Real\n",
            &settings,
        );
        assert_eq!(scan.tasks.len(), 1);
        assert_eq!(scan.tasks[0].description, "Real");
        assert_eq!(scan.tasks[0].section.as_deref(), Some("Tasks"));
    }

    #[test]
    fn refs_resolve_exact_shifted_stale_and_ambiguous_tasks() {
        let (_root, settings) = missing_settings();
        let original =
            scan("Intro\n- [ ] #task Same\n- [ ] #task Unique\n", &settings);
        let same_digest = task(&original, "Same").digest.clone();
        let unique_digest = task(&original, "Unique").digest.clone();
        assert!(matches!(
            original.by_ref(2, &same_digest),
            RefLookup::Found(_)
        ));

        let shifted = scan(
            "New\nIntro\n- [ ] #task Same\n- [ ] #task Unique\n",
            &settings,
        );
        assert!(
            matches!(shifted.by_ref(2, &unique_digest), RefLookup::Found(task) if task.line_index == 3)
        );
        assert_eq!(shifted.by_ref(2, "deadbeef"), RefLookup::Stale);

        let ambiguous =
            scan("- [ ] #task Same\nOther\n- [ ] #task Same\n", &settings);
        assert_eq!(ambiguous.by_ref(2, &same_digest), RefLookup::Ambiguous);
    }

    #[test]
    fn suggests_case_matches_and_unique_nearby_block_ids_only() {
        let (_root, settings) = missing_settings();
        let scan = scan(
            "- [ ] #task One ^Alpha\n- [ ] #task Two ^bravo\n- [ ] #task Three ^brava\n",
            &settings,
        );
        assert_eq!(scan.suggest_block_id("alpha"), Some("Alpha"));
        assert_eq!(scan.suggest_block_id("Alphx"), Some("Alpha"));
        assert_eq!(scan.suggest_block_id("bravx"), None);
        assert_eq!(scan.suggest_block_id("nothing-close"), None);
    }

    #[test]
    fn clean_description_drops_ref_after_task_filter() {
        assert_eq!(clean_description("#task #ref X", "#task", None), "X");
        assert_eq!(clean_description("#task #REF X", "#task", None), "X");
        assert_eq!(
            clean_description("#task #references X", "#task", None),
            "#references X"
        );
        assert_eq!(clean_description("#ref #task X", "#task", None), "#ref X");
    }

    #[test]
    fn clean_description_strips_minute_companions() {
        assert_eq!(
            clean_description(
                "Call the dentist [created_at:: 2026-12-14T19:15] [created::2026-12-14]",
                "#task",
                None,
            ),
            "Call the dentist"
        );
        assert_eq!(
            clean_description(
                "#task Call the dentist [closed_at:: 2026-12-14T19:42] \
                 [created_at:: 2026-12-14T19:15] [created::2026-12-14] \
                 [completion:: 2026-12-14] ^dentist",
                "#task",
                Some("dentist"),
            ),
            "Call the dentist"
        );
    }

    #[test]
    fn ref_task_kind_marks_filter_then_ref_rows() {
        let (_root, mut settings) = missing_settings();
        settings.global_filter = "#task".to_string();
        let scan = scan(
            "- [ ] #task #ref Read paper ^r\n- [ ] #task Other ^o\n",
            &settings,
        );
        assert_eq!(scan.tasks[0].task_kind, Some("ref"));
        assert_eq!(scan.tasks[0].description, "Read paper");
        assert_eq!(scan.tasks[1].task_kind, None);
    }

    /// The shared line-digest fixture drives the Rust digest verbatim
    /// (see `tests/fixtures/line_digest/vectors.json`, also mirrored by
    /// the bob-navigation-hotkeys `bob-goto-task` handler). `js`-only
    /// vectors are skipped here.
    #[test]
    fn line_digest_fixture_vectors_match_rust() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/line_digest/vectors.json");
        let text = fs::read_to_string(&path).expect("read digest fixture");
        let fixture: serde_json::Value =
            serde_json::from_str(&text).expect("parse digest fixture");
        assert_eq!(fixture["schema"], 1);
        let vectors = fixture["vectors"].as_array().expect("vectors array");
        assert!(!vectors.is_empty(), "fixture must carry vectors");
        for vector in vectors {
            let id = vector["id"].as_str().unwrap_or("?");
            let runners: Vec<&str> = vector["runners"]
                .as_array()
                .expect("runners array")
                .iter()
                .map(|runner| runner.as_str().expect("runner string"))
                .collect();
            if !runners.contains(&"rust") {
                continue;
            }
            let line = vector["line"].as_str().expect("vector line");
            assert_eq!(
                line_digest(line),
                vector["digest"].as_str().expect("vector digest"),
                "{id}: digest"
            );
        }
    }

    #[test]
    fn task_refs_parse_strictly_and_round_trip_scan_metadata() {
        assert_eq!(
            TaskRef::parse("24:1f3a9c2b"),
            Some(TaskRef {
                line: 24,
                digest: "1f3a9c2b".to_string(),
            })
        );
        for value in ["", "0:1f3a9c2b", "24:ABCDEF12", "24:abc", "x:1f3a9c2b"] {
            assert_eq!(TaskRef::parse(value), None, "{value}");
        }

        let (_root, settings) = missing_settings();
        let scan = scan("- [ ] #task Same\n", &settings);
        let task = &scan.tasks[0];
        assert_eq!(task.task_ref(), format!("1:{}", task.digest));
        assert_eq!(
            TaskRef::parse(&task.task_ref()),
            Some(TaskRef::from_task(task))
        );
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "bob-note-tasks-{}-{}",
                std::process::id(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp vault");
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
}
