//! Atomic `bob bank flag` planning and writing.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::{Datelike, NaiveDate};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    ack::normalize_id,
    grammar::{self, ParsedRow},
    model::{self, BankRow},
    scan::BankScan,
};
use crate::native::{
    agent_tags,
    capture::{self, StagedTextFile},
    env as bob_env,
    freshness::placement,
    idea_notes::{self, NoCaptures},
    note_tasks::{self, BlockIdLookup, NoteTask},
    ob, parent_notes,
    projects::{self, frontmatter_value, parse_frontmatter},
    task_fields,
    task_todos::{
        card::ArmGesture,
        confirm::{self, AgentTodoReport, Landed, TaskOrigin},
    },
    vault_links::VaultLinkResolver,
};

const SCHEMA_VERSION: u32 = 1;
static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RequestRow {
    pub(crate) path: String,
    pub(crate) line: usize,
    pub(crate) line_text: String,
    #[serde(default)]
    pub(crate) bank_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct Request {
    pub(crate) schema_version: Option<u32>,
    pub(crate) title: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) route: Option<String>,
    pub(crate) append: Option<String>,
    pub(crate) rows: Vec<RequestRow>,
    pub(crate) expect: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Options {
    pub(crate) selectors: Vec<String>,
    pub(crate) route: Option<String>,
    pub(crate) append: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) note: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SelectedRow {
    pub(crate) row: BankRow,
    pub(crate) line_text: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PlannedFile {
    pub(crate) path: String,
    pub(crate) before: String,
    pub(crate) after: String,
}

#[derive(Debug, Clone)]
pub(crate) struct FlagPlan {
    pub(crate) rows: Vec<SelectedRow>,
    pub(crate) files: Vec<PlannedFile>,
    pub(crate) task_path: String,
    pub(crate) task_line: usize,
    pub(crate) task_id: String,
    pub(crate) task_title: String,
    pub(crate) task_target: String,
    pub(crate) created: bool,
    pub(crate) appended: bool,
    pub(crate) created_at: String,
    settings: note_tasks::NoteTaskSettings,
}

#[derive(Debug, Clone)]
pub(crate) struct FlagError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl FlagError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn exit_code(&self) -> i32 {
        match self.code {
            "bank_scan_failed"
            | "block_id_census_failed"
            | "row_path_missing"
            | "roundtrip_failed"
            | "task_home_read_failed"
            | "task_read_failed" => 1,
            _ => 2,
        }
    }
}

pub(crate) fn parse_request(text: &str) -> Result<Request, FlagError> {
    let request: Request = serde_json::from_str(text).map_err(|error| {
        FlagError::new(
            "input_invalid",
            format!("invalid JSON envelope: {error}"),
        )
    })?;
    if request.schema_version != Some(SCHEMA_VERSION) {
        return Err(FlagError::new(
            "input_version",
            "schema_version must be 1",
        ));
    }
    Ok(request)
}

pub(crate) fn plan(
    vault: &Path,
    scan: &BankScan,
    options: &Options,
    request: Option<&Request>,
) -> Result<FlagPlan, FlagError> {
    if !scan.io_errors.is_empty() {
        return Err(FlagError::new(
            "bank_scan_failed",
            scan.io_errors.join("; "),
        ));
    }
    if options.append.is_some()
        && (options.route.is_some() || options.title.is_some())
    {
        return Err(FlagError::new(
            "option_conflict",
            "-a/--append cannot be combined with -r/--route or -t/--title",
        ));
    }
    if request.is_some()
        && (!options.selectors.is_empty()
            || options.route.is_some()
            || options.append.is_some()
            || options.title.is_some()
            || options.note.is_some())
    {
        return Err(FlagError::new(
            "option_conflict",
            "-i/--input cannot be combined with positional IDs or task options",
        ));
    }
    let mut rows = collect_selected_rows(scan, &options.selectors, request)?;
    if rows.is_empty() {
        return Err(FlagError::new(
            "empty_selection",
            "select at least one bank row",
        ));
    }
    rows.sort_by(|a, b| {
        a.row
            .date
            .cmp(&b.row.date)
            .then(a.row.path.cmp(&b.row.path))
            .then(a.row.line.cmp(&b.row.line))
    });

    let append = request
        .and_then(|r| r.append.as_deref())
        .or(options.append.as_deref());
    let route = request
        .and_then(|r| r.route.as_deref())
        .or(options.route.as_deref());
    let title_input = request
        .and_then(|r| r.title.as_deref())
        .or(options.title.as_deref());
    if append.is_some() && (route.is_some() || title_input.is_some()) {
        return Err(FlagError::new(
            "option_conflict",
            "route and append cannot be combined",
        ));
    }
    let note = request
        .and_then(|r| r.note.as_deref())
        .or(options.note.as_deref());
    let note = note.map(sanitize_prose).transpose()?;

    // Resolve existing |⚑ links before applying the selected overlap policy.
    let mut bank_rows = model::collect_rows(scan, None, None);
    super::flag_resolve::attach_flag_tasks(vault, &mut bank_rows);
    for selected in &mut rows {
        if let Some(full) = bank_rows.iter().find(|row| {
            row.path == selected.row.path && row.line == selected.row.line
        }) {
            selected.row.flag_tasks = full.flag_tasks.clone();
        }
    }

    let today = bob_env::current_datetime().date();
    let created_at = bob_env::current_datetime()
        .format("%Y-%m-%dT%H:%M")
        .to_string();
    let settings = note_tasks::read_settings(vault);
    let (
        task_path,
        task_id,
        task_title,
        task_target,
        created,
        appended,
        task_line,
        task_before,
        task_after,
    ) = if let Some(append_target) = append {
        let resolved = resolve_task_target(vault, append_target)?;
        let contents =
            fs::read_to_string(vault.join(&resolved.0)).map_err(|error| {
                FlagError::new(
                    "task_read_failed",
                    format!("read {}: {error}", resolved.0),
                )
            })?;
        if let Some(expected) = request.and_then(|r| r.expect.as_deref()) {
            let actual = sha256(contents.as_bytes());
            if expected.trim_start_matches("sha256:") != actual {
                return Err(FlagError::new(
                    "preimage_conflict",
                    format!(
                        "{} changed since the request was prepared",
                        resolved.0
                    ),
                ));
            }
        }
        let scan_task = note_tasks::scan(&contents, &settings);
        let task = match scan_task.by_block_id(&resolved.1) {
            BlockIdLookup::Found(task) => task.clone(),
            BlockIdLookup::Missing => {
                return Err(FlagError::new(
                    "task_missing",
                    format!("no task ^{} in {}", resolved.1, resolved.0),
                ))
            }
            BlockIdLookup::NotATask { .. } => {
                return Err(FlagError::new(
                    "task_not_task",
                    format!("^{} in {} is not a task", resolved.1, resolved.0),
                ))
            }
            BlockIdLookup::Duplicate(count) => {
                return Err(FlagError::new(
                    "task_id_duplicate",
                    format!(
                        "^{} appears {count} times in {}",
                        resolved.1, resolved.0
                    ),
                ))
            }
        };
        if !task.status_type.is_open() {
            return Err(FlagError::new(
                "task_closed",
                format!(
                    "cannot append rows to a done or cancelled task in {}",
                    resolved.0
                ),
            ));
        }
        if rows.iter().any(|row| {
            row.row
                .flag_tasks
                .iter()
                .any(|flag| flag.path == resolved.0 && flag.id == resolved.1)
        }) {
            return Err(FlagError::new(
                "bank_row_already_flagged_by_task",
                "a selected row already links to this task",
            ));
        }
        let (updated, title) = append_to_task(
            &contents,
            &task,
            &rows,
            note.as_deref(),
            today,
            &settings,
            &bank_rows,
            &resolved.0,
            &resolved.1,
            scan,
        )?;
        (
            resolved.0.clone(),
            resolved.1.clone(),
            title,
            format!("{}#^{}", resolved.0.trim_end_matches(".md"), resolved.1),
            false,
            true,
            task.line_index + 1,
            contents,
            updated,
        )
    } else {
        let dest_route = match route {
            Some(route) => route.to_owned(),
            None => bank_parent_route(scan).ok_or_else(|| {
                FlagError::new(
                    "default_route_missing",
                    "bank.md needs a parent: task home; pass -r HOME",
                )
            })?,
        };
        let (path, canonical_route) = resolve_home(vault, &dest_route)?;
        let before =
            fs::read_to_string(vault.join(&path)).map_err(|error| {
                FlagError::new(
                    "task_home_read_failed",
                    format!("read {path}: {error}"),
                )
            })?;
        if let Some(expected) = request.and_then(|r| r.expect.as_deref()) {
            let actual = sha256(before.as_bytes());
            if expected.trim_start_matches("sha256:") != actual {
                return Err(FlagError::new(
                    "preimage_conflict",
                    format!("{path} changed since the request was prepared"),
                ));
            }
        }
        let title = match title_input {
            Some(title) => sanitize_title(title)?,
            None => generated_title(&rows, note.as_deref()),
        };
        let id = mint_block_id(vault)?;
        let block = new_task_block(
            &title,
            &id,
            &rows,
            note.as_deref(),
            today,
            &created_at,
        );
        let block =
            crate::native::task_block_layout::canonicalize_new_task_block(
                &block, &settings,
            )
            .map(|canonical| canonical.updated)
            .unwrap_or(block);
        let after = insert_task_at_top(&before, &block);
        validate_task_roundtrip(&after, &id, &settings, &rows)?;
        let task_line =
            match note_tasks::scan(&after, &settings).by_block_id(&id) {
                BlockIdLookup::Found(task) => task.line_index + 1,
                _ => {
                    return Err(FlagError::new(
                        "roundtrip_failed",
                        "created task line could not be located",
                    ))
                }
            };
        (
            path.clone(),
            id.clone(),
            title,
            format!("{}#^{}", canonical_route, id),
            true,
            false,
            task_line,
            before,
            after,
        )
    };

    let mut edits: BTreeMap<String, (String, String)> = BTreeMap::new();
    edits.insert(task_path.clone(), (task_before, task_after));
    for row in &rows {
        let month = scan
            .months
            .iter()
            .find(|month| month.path == row.row.path)
            .ok_or_else(|| {
                FlagError::new(
                    "row_path_missing",
                    format!("bank month {} disappeared", row.row.path),
                )
            })?;
        let entry = edits.entry(row.row.path.clone()).or_insert_with(|| {
            (month.contents.clone(), month.contents.clone())
        });
        let target_route = task_target
            .split_once("#^")
            .map(|pair| pair.0)
            .unwrap_or(task_target.as_str());
        let link = format!("[[{}#^{}|⚑]]", target_route, task_id);
        let updated =
            insert_flag_link(&entry.1, row.row.line, &row.line_text, &link)?;
        entry.1 = updated;
    }
    for (path, (_, after)) in &edits {
        if path.starts_with("bank/") {
            validate_month_roundtrip(
                path,
                after,
                &rows,
                task_target
                    .split_once("#^")
                    .map(|pair| pair.0)
                    .unwrap_or(&task_target),
                &task_id,
            )?;
        } else {
            validate_task_roundtrip(after, &task_id, &settings, &rows)?;
        }
    }
    let files = edits
        .into_iter()
        .filter_map(|(path, (before, after))| {
            (before != after).then_some(PlannedFile {
                path,
                before,
                after,
            })
        })
        .collect::<Vec<_>>();
    if files.is_empty() {
        return Err(FlagError::new(
            "no_change",
            "selected rows already link to this task",
        ));
    }
    Ok(FlagPlan {
        rows,
        files,
        task_path,
        task_line,
        task_id,
        task_title,
        task_target,
        created,
        appended,
        created_at,
        settings,
    })
}

/// The question this write raises: it makes a live `#agent` request of the
/// one task it creates or appends to, and that task still has TODOs.
///
/// A signed agent may not add a request at all. That refusal covers every
/// file of the write and comes first, in a dry run too.
pub(crate) fn agent_todos(
    plan: &FlagPlan,
) -> Result<Option<AgentTodoReport>, FlagError> {
    agent_tags::refuse_added_for_agent_with_settings(
        plan.files
            .iter()
            .map(|file| (file.before.as_str(), file.after.as_str())),
        &plan.settings,
    )
    .map_err(|message| {
        FlagError::new(agent_tags::AGENT_REQUEST_REFUSED, message)
    })?;
    let Some(home) = plan.files.iter().find(|file| file.path == plan.task_path)
    else {
        return Ok(None);
    };
    let path = Path::new(&plan.task_path);
    // An append keeps the task on its line, so one index names it before
    // and after the write.
    let line_index = plan.task_line - 1;
    let origin = if plan.created {
        // Its ID is minted anew on every run, so nothing names it yet.
        Some(TaskOrigin::New { name: None })
    } else {
        confirm::existing_task(
            path,
            &home.before,
            &note_tasks::scan(&home.before, &plan.settings),
            line_index,
            &plan.settings,
        )
    };
    let landed = origin.map(|origin| Landed {
        path: path.to_path_buf(),
        line_index,
        gesture: ArmGesture::Arm,
        origin,
    });
    Ok(confirm::landed_report(
        landed.into_iter().collect(),
        |_| Some(home.after.as_str()),
        &plan.settings,
    ))
}

fn collect_selected_rows(
    scan: &BankScan,
    selectors: &[String],
    request: Option<&Request>,
) -> Result<Vec<SelectedRow>, FlagError> {
    let rows = model::collect_rows(scan, None, None);
    let mut by_id: HashMap<String, Vec<&BankRow>> = HashMap::new();
    for row in &rows {
        if let Some(id) = &row.id {
            by_id.entry(normalize_id(id)).or_default().push(row);
        }
    }
    let mut selected = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    if let Some(request) = request {
        if !selectors.is_empty() {
            return Err(FlagError::new(
                "option_conflict",
                "positional selectors cannot be combined with -i/--input",
            ));
        }
        for requested in &request.rows {
            let row = rows
                .iter()
                .find(|row| {
                    row.path == requested.path && row.line == requested.line
                })
                .ok_or_else(|| {
                    FlagError::new(
                        "row_stale",
                        format!(
                            "{}:{} no longer names a bank row",
                            requested.path, requested.line
                        ),
                    )
                })?;
            refuse_selected_duplicate(row, &by_id)?;
            let raw = line_at(scan, &row.path, row.line).unwrap_or_default();
            let requested_id = requested.bank_id.as_deref().map(normalize_id);
            let actual_id = row.id.as_deref().map(normalize_id);
            if raw != requested.line_text || requested_id != actual_id {
                return Err(FlagError::new(
                    "row_stale",
                    format!(
                        "{}:{} changed since the request was prepared",
                        requested.path, requested.line
                    ),
                ));
            }
            if seen.insert((row.path.clone(), row.line)) {
                selected.push(SelectedRow {
                    row: row.clone(),
                    line_text: raw,
                });
            }
        }
    } else {
        for selector in selectors {
            if let Some((path, line)) = parse_line_selector(selector) {
                let row = rows
                    .iter()
                    .find(|row| row.path == path && row.line == line)
                    .ok_or_else(|| {
                        FlagError::new(
                            "row_unknown",
                            format!("{selector} does not identify a bank row"),
                        )
                    })?;
                refuse_selected_duplicate(row, &by_id)?;
                let raw =
                    line_at(scan, &row.path, row.line).unwrap_or_default();
                if seen.insert((row.path.clone(), row.line)) {
                    selected.push(SelectedRow {
                        row: row.clone(),
                        line_text: raw,
                    });
                }
            } else {
                let id = normalize_id(selector);
                match by_id.get(&id).map(Vec::as_slice) {
                    None | Some([]) => {
                        return Err(FlagError::new(
                            "bank_id_unknown",
                            format!("unknown bank row ID: {selector}"),
                        ))
                    }
                    Some([row]) => {
                        let row = *row;
                        let raw = line_at(scan, &row.path, row.line)
                            .unwrap_or_default();
                        if seen.insert((row.path.clone(), row.line)) {
                            selected.push(SelectedRow {
                                row: row.clone(),
                                line_text: raw,
                            });
                        }
                    }
                    Some(duplicates) => {
                        return Err(FlagError::new(
                            "bank_id_duplicate",
                            format!(
                                "bank row ID {selector} appears {} times",
                                duplicates.len()
                            ),
                        ))
                    }
                }
            }
        }
    }
    Ok(selected)
}

fn parse_line_selector(value: &str) -> Option<(String, usize)> {
    let (path, line) = value.rsplit_once(':')?;
    if !path.starts_with("bank/") || !path.ends_with(".md") {
        return None;
    }
    Some((path.to_owned(), line.parse().ok()?))
}

fn refuse_selected_duplicate(
    row: &BankRow,
    by_id: &HashMap<String, Vec<&BankRow>>,
) -> Result<(), FlagError> {
    if let Some(id) = &row.id
        && let Some(matches) = by_id.get(&normalize_id(id))
        && matches.len() > 1
    {
        return Err(FlagError::new(
            "bank_id_duplicate",
            format!("bank row ID {id} appears {} times", matches.len()),
        ));
    }
    Ok(())
}

fn line_at(scan: &BankScan, path: &str, line: usize) -> Option<String> {
    scan.months
        .iter()
        .find(|month| month.path == path)?
        .contents
        .lines()
        .nth(line.checked_sub(1)?)
        .map(|line| line.to_owned())
}

fn bank_parent_route(scan: &BankScan) -> Option<String> {
    let contents = scan.hub.as_ref()?.contents.as_str();
    let frontmatter = parse_frontmatter(contents)?;
    let parent = frontmatter_value(&frontmatter, "parent")?;
    let trimmed = projects::trim_yaml_scalar(parent);
    let normalized = parent_notes::normalize_parent_input(trimmed);
    (!normalized.is_empty()).then_some(normalized)
}

fn resolve_home(
    vault: &Path,
    input: &str,
) -> Result<(String, String), FlagError> {
    let normalized = parent_notes::normalize_parent_input(input);
    if normalized.is_empty() {
        return Err(FlagError::new(
            "route_invalid",
            "destination task home is empty",
        ));
    }
    if normalized.eq_ignore_ascii_case("bank") {
        return Err(FlagError::new(
            "bank_holds_no_tasks",
            format!("{normalized}.md cannot hold tasks"),
        ));
    }
    if crate::native::vault_root::is_vault_root_route(&normalized) {
        return Err(FlagError::new(
            "root_holds_no_tasks",
            format!("{} cannot hold tasks", crate::native::vault_root::path()),
        ));
    }
    if is_daily_note(&normalized) {
        return Err(FlagError::new(
            "daily_note_holds_no_tasks",
            format!("{normalized}.md is a daily note and cannot hold tasks"),
        ));
    }
    let resolved =
        parent_notes::resolve_parent(vault, &normalized).map_err(|error| {
            if let parent_notes::ParentError::NotParent { ref label }
            | parent_notes::ParentError::IdeaNote { ref label, .. } = error
                && let Ok(contents) = fs::read_to_string(vault.join(label))
                && let Some(specific) =
                    non_task_home_frontmatter_error(vault, label, &contents)
            {
                return specific;
            }
            FlagError::new(parent_error_code(&error), error.message())
        })?;
    if resolved.route.eq_ignore_ascii_case("bank")
        || crate::native::vault_root::is_vault_root_route(&resolved.route)
    {
        return Err(FlagError::new(
            "route_invalid",
            format!(
                "bank and {} notes cannot hold tasks",
                crate::native::vault_root::stem()
            ),
        ));
    }
    let path = format!("{}.md", resolved.route);
    let contents = fs::read_to_string(vault.join(&path)).map_err(|error| {
        let code = if error.kind() == std::io::ErrorKind::NotFound {
            "route_missing"
        } else {
            "route_read_failed"
        };
        FlagError::new(code, format!("read {path}: {error}"))
    })?;
    if let Some(specific) =
        non_task_home_frontmatter_error(vault, &path, &contents)
    {
        return Err(specific);
    }
    Ok((path, resolved.route))
}

fn non_task_home_frontmatter_error(
    vault: &Path,
    path: &str,
    contents: &str,
) -> Option<FlagError> {
    let frontmatter = projects::parse_frontmatter(contents)?;
    if projects::frontmatter_is_prose(&frontmatter) {
        return Some(FlagError::new(
            "prose_holds_no_tasks",
            format!("{path} is a prose note and cannot hold tasks"),
        ));
    }
    if projects::frontmatter_is_notebook(&frontmatter) {
        return Some(FlagError::new(
            "notebook_holds_no_tasks",
            format!("{path} is a notebook and cannot hold tasks"),
        ));
    }
    if projects::frontmatter_is_album(&frontmatter) {
        return Some(FlagError::new(
            "album_holds_no_tasks",
            format!("{path} is an album and cannot hold tasks"),
        ));
    }
    let links = VaultLinkResolver::new(vault);
    NoCaptures::for_text(&links, Path::new(path), contents)
        .map(|refusal| FlagError::new(refusal.code(), refusal.to_string()))
}

fn parent_error_code(error: &parent_notes::ParentError) -> &'static str {
    match error {
        parent_notes::ParentError::Notebook { .. } => "notebook_holds_no_tasks",
        parent_notes::ParentError::Album { .. } => "album_holds_no_tasks",
        parent_notes::ParentError::NotParent { .. }
        | parent_notes::ParentError::IdeaNote { .. } => "route_not_task_home",
        parent_notes::ParentError::Terminal { .. } => "route_terminal",
        _ => "route_invalid",
    }
}

fn is_daily_note(route: &str) -> bool {
    let stem = route
        .rsplit('/')
        .next()
        .unwrap_or(route)
        .strip_suffix(".md")
        .unwrap_or(route);
    stem.len() == 8 && stem.bytes().all(|byte| byte.is_ascii_digit())
}

fn resolve_task_target(
    vault: &Path,
    input: &str,
) -> Result<(String, String), FlagError> {
    let (route, id) = input.split_once("#^").ok_or_else(|| {
        FlagError::new(
            "append_target_invalid",
            "-a/--append expects HOME#^TASK-ID",
        )
    })?;
    if id.is_empty() || id.chars().any(char::is_whitespace) {
        return Err(FlagError::new(
            "append_target_invalid",
            "append target needs a task block ID",
        ));
    }
    let links = VaultLinkResolver::new(vault);
    // An idea note is no home for a new task, but its tasks take rows.
    let named = format!("{}.md", parent_notes::normalize_parent_input(route));
    if NoCaptures::for_note(&links, Path::new(&named)).is_some() {
        return Ok((named, id.to_owned()));
    }
    let (path, _) = resolve_home(vault, route)?;
    let settings = note_tasks::read_settings(vault);
    let holder = idea_notes::note_with_task_on_disk(
        &links,
        Path::new(&path),
        id,
        &settings,
    )
    .map_err(|both| FlagError::new(both.code(), both.to_string()))?;
    Ok((
        format!("{}.md", idea_notes::route_of(&holder)),
        id.to_owned(),
    ))
}

fn sanitize_prose(text: &str) -> Result<String, FlagError> {
    let text = text.trim();
    if text.is_empty()
        || text.contains(['\n', '\r'])
        || text.contains("#hide")
        || !task_fields::all_inline_fields(text).is_empty()
        || crate::native::collect_done::trailing_block_id_in_line(text)
            .is_some()
    {
        return Err(FlagError::new("prose_invalid", "note must be one line of prose without inline fields, #hide, or a trailing block ID"));
    }
    Ok(text.to_owned())
}

fn sanitize_title(text: &str) -> Result<String, FlagError> {
    let clean = sanitize_prose(text)?;
    if clean.split_whitespace().any(|token| token == "#task") {
        return Err(FlagError::new(
            "title_invalid",
            "title cannot contain #task",
        ));
    }
    Ok(clean)
}

fn generated_title(rows: &[SelectedRow], note: Option<&str>) -> String {
    let body = if rows.len() == 1 {
        let row = &rows[0].row;
        format!(
            "{} · {} · {}",
            safe_component(row.payee.trim()),
            row.date.format("%b %-d"),
            display_amount(row.cents)
        )
    } else {
        let first = rows.first().expect("non-empty selection");
        let last = rows.last().expect("non-empty selection");
        let (out, incoming) =
            rows.iter().fold((0_i64, 0_i64), |(out, incoming), row| {
                if row.row.cents < 0 {
                    (out + row.row.cents.unsigned_abs() as i64, incoming)
                } else {
                    (out, incoming + row.row.cents)
                }
            });
        let mut amounts = Vec::new();
        if out > 0 {
            amounts.push(format!("{} out", display_amount(-out)));
        }
        if incoming > 0 {
            amounts.push(format!("{} in", grammar::render_amount(incoming)));
        }
        let payees = rows
            .iter()
            .map(|row| safe_component(row.row.payee.trim()))
            .filter(|payee| !payee.is_empty())
            .take(2)
            .collect::<Vec<_>>()
            .join(" + ");
        format!(
            "{} · {}–{} · {} bank rows · {}",
            payees,
            first.row.date.format("%b %-d"),
            last.row.date.format("%b %-d"),
            rows.len(),
            amounts.join(", ")
        )
    };
    match note {
        Some(note) => format!("{body} · {note}"),
        None => body,
    }
}

fn safe_component(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '[' | ']' | '|'))
        .map(|ch| if ch == '#' { '＃' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn row_display(row: &BankRow) -> String {
    let payee = safe_component(&row.payee)
        .chars()
        .take(36)
        .collect::<String>();
    format!(
        "{} {} {} · {} · {}",
        grammar::weekday_abbr(row.date),
        grammar::month_abbr(row.date.month()),
        row.date.day(),
        display_amount(row.cents),
        payee
    )
}

fn display_amount(cents: i64) -> String {
    if cents < 0 {
        grammar::render_amount(cents.unsigned_abs() as i64)
            .trim_start_matches('+')
            .to_owned()
    } else {
        grammar::render_amount(cents)
    }
}

fn row_link(row: &BankRow) -> String {
    let display = row_display(row);
    if let Some(id) = &row.id {
        format!(
            "[[{}#^bank-{}|{}]]{}",
            row.path.trim_end_matches(".md"),
            id.to_ascii_lowercase(),
            display,
            row.note
                .as_ref()
                .map(|note| format!(" — {note}"))
                .unwrap_or_default()
        )
    } else {
        format!(
            "[[{}#{}|{}]] — awaiting import",
            row.path.trim_end_matches(".md"),
            row.heading.trim_start_matches("## "),
            display
        )
    }
}

fn new_task_block(
    title: &str,
    id: &str,
    rows: &[SelectedRow],
    note: Option<&str>,
    date: NaiveDate,
    created_at: &str,
) -> String {
    let mut lines = vec![format!(
        "- [ ] #task {title} [created_at:: {created_at}] [created::{}] ^{id}",
        date.format("%Y-%m-%d")
    )];
    if let Some(note) = note {
        lines.push(format!("  - {note}"));
    }
    lines.push("  - **Flagged rows**".to_owned());
    lines.extend(
        rows.iter()
            .map(|row| format!("    - {}", row_link(&row.row))),
    );
    lines.join("\n")
}

/// Insert `block` as the first task of `## Tasks`, below the generated
/// status-count row, with one blank line between it and its neighbors.
fn insert_task_at_top(contents: &str, block: &str) -> String {
    let ending = capture::document_line_ending(contents);
    let block = block.replace('\n', ending);
    let Some(body_start) = capture::h2_tasks_body_start(contents) else {
        let headed = capture::append_h2_at_end(contents, "Tasks");
        return format!("{headed}{ending}{block}{ending}");
    };
    // Reuse the blank line already under the heading or count row.
    let next_line = contents[body_start..].split_inclusive('\n').next();
    let (insert_at, before) = match next_line {
        Some(line) if line.ends_with('\n') && line.trim().is_empty() => {
            (body_start + line.len(), String::new())
        }
        _ if contents[..body_start].ends_with('\n') => {
            (body_start, ending.to_owned())
        }
        _ => (body_start, format!("{ending}{ending}")),
    };
    let after = match contents[insert_at..].lines().next() {
        Some(line) if !line.trim().is_empty() => ending,
        _ => "",
    };
    capture::insert_at(
        contents,
        insert_at,
        &format!("{before}{block}{ending}{after}"),
    )
}

fn append_to_task(
    contents: &str,
    task: &NoteTask,
    rows: &[SelectedRow],
    note: Option<&str>,
    today: NaiveDate,
    settings: &note_tasks::NoteTaskSettings,
    bank_rows: &[BankRow],
    task_path: &str,
    task_id: &str,
    bank_scan: &BankScan,
) -> Result<(String, String), FlagError> {
    let mut updated = contents.to_owned();
    let (start, end) =
        task_byte_span(contents, task.line_index, task.block_end);
    let block = &contents[start..end];
    let root_line_end = block.find('\n').unwrap_or(block.len());
    let root_start = start;
    let root_end = start + root_line_end;
    let raw_root = updated[root_start..root_end].to_owned();
    let fields = task_fields::all_inline_fields(&raw_root);
    let scheduled = fields.iter().any(|field| field.key == "scheduled");
    if task.status_symbol == ' '
        && !scheduled
        && fields.iter().any(|field| field.key == "fresh")
    {
        let ranges = fields
            .iter()
            .filter(|field| field.key == "fresh" || field.key == "keeps")
            .map(|field| (field.start, field.end))
            .collect();
        let cleared = placement::remove_ranges_collapsing(&raw_root, ranges);
        updated.replace_range(root_start..root_end, &cleared);
    }
    let current_task =
        match note_tasks::scan(&updated, settings).by_block_id(task_id) {
            BlockIdLookup::Found(task) => task.clone(),
            _ => {
                return Err(FlagError::new(
                    "roundtrip_failed",
                    "target task disappeared while preparing append",
                ))
            }
        };
    let ending = capture::document_line_ending(&updated);
    let (start, end) = task_byte_span(
        &updated,
        current_task.line_index,
        current_task.block_end,
    );
    let block = &updated[start..end];
    let context = block
        .lines()
        .skip(1)
        .take_while(|line| !line.contains("**Flagged rows**"))
        .find_map(|line| {
            line.strip_prefix("  - ")
                .and_then(|value| sanitize_prose(value).ok())
        });
    let drawer_offset = block.find("  - **Flagged rows**");
    let row_additions = rows
        .iter()
        .map(|row| format!("    - {}", row_link(&row.row)))
        .collect::<Vec<_>>()
        .join(ending);
    let mut inserted = updated.clone();
    if let Some(offset) = drawer_offset {
        let drawer_start = start + offset;
        if let Some(note) = note {
            inserted.insert_str(drawer_start, &format!("  - {note}{ending}"));
        }
        let (_, end_after_note) = task_byte_span(
            &inserted,
            current_task.line_index,
            current_task.block_end
                + note.map_or(0, |note| note.len() + 4 + ending.len()),
        );
        let block_after_note = &inserted[start..end_after_note];
        let drawer_offset = block_after_note
            .find("  - **Flagged rows**")
            .expect("drawer remains after note insert");
        let drawer_start = start + drawer_offset;
        let drawer_line_end = inserted[drawer_start..end_after_note]
            .find('\n')
            .map(|index| drawer_start + index + 1)
            .unwrap_or(end_after_note);
        let target_end =
            drawer_subtree_end(&inserted, drawer_line_end, end_after_note, 2);
        let prefix =
            if target_end > 0 && !inserted[..target_end].ends_with(ending) {
                ending
            } else {
                ""
            };
        inserted.insert_str(
            target_end,
            &format!("{prefix}{row_additions}{ending}"),
        );
    } else {
        let mut lines = Vec::new();
        if let Some(note) = note {
            lines.push(format!("  - {note}"));
        }
        lines.push("  - **Flagged rows**".to_owned());
        lines.extend(
            rows.iter()
                .map(|row| format!("    - {}", row_link(&row.row))),
        );
        let text = lines.join(ending);
        let prefix = if end > 0 && !updated[..end].ends_with(ending) {
            ending
        } else {
            ""
        };
        inserted.insert_str(end, &format!("{prefix}{text}{ending}"));
    }
    let mut title = current_task.description.clone();
    let mut prior = bank_rows
        .iter()
        .filter(|row| {
            row.flag_tasks.iter().any(|flag| {
                flag.path == task_path
                    && flag.id == task_id
                    && flag.status == "open"
            })
        })
        .map(|row| SelectedRow {
            row: row.clone(),
            line_text: line_at(bank_scan, &row.path, row.line)
                .unwrap_or_default(),
        })
        .collect::<Vec<_>>();
    prior.sort_by(|a, b| {
        a.row
            .date
            .cmp(&b.row.date)
            .then(a.row.path.cmp(&b.row.path))
            .then(a.row.line.cmp(&b.row.line))
    });
    if !prior.is_empty() {
        let generated_before = generated_title(&prior, context.as_deref());
        if current_task.description == generated_before {
            prior.extend(rows.iter().cloned());
            prior.sort_by(|a, b| {
                a.row
                    .date
                    .cmp(&b.row.date)
                    .then(a.row.path.cmp(&b.row.path))
                    .then(a.row.line.cmp(&b.row.line))
            });
            title = generated_title(&prior, context.as_deref().or(note));
            let raw_root_end = inserted[start..]
                .find('\n')
                .map(|offset| start + offset)
                .unwrap_or(inserted.len());
            let root = inserted[start..raw_root_end]
                .trim_end_matches('\r')
                .to_owned();
            let replace_end = start + root.len();
            let marker = root.find("#task ").ok_or_else(|| {
                FlagError::new(
                    "roundtrip_failed",
                    "target task line lost #task marker",
                )
            })? + "#task ".len();
            let suffix = task_fields::all_inline_fields(&root)
                .into_iter()
                .filter(|field| field.start >= marker)
                .map(|field| {
                    marker
                        + root[marker..field.start]
                            .trim_end_matches([' ', '\t'])
                            .len()
                })
                .min()
                .unwrap_or_else(|| {
                    root[marker..]
                        .find(" ^")
                        .map(|offset| marker + offset)
                        .unwrap_or(root.len())
                });
            let mut changed_root = root;
            changed_root.replace_range(marker..suffix, &title);
            inserted.replace_range(start..replace_end, &changed_root);
        }
    }
    validate_task_roundtrip(&inserted, task_id, settings, rows)?;
    let _ = today;
    Ok((inserted, title))
}

fn drawer_subtree_end(
    contents: &str,
    start: usize,
    end: usize,
    drawer_indent: usize,
) -> usize {
    let block = &contents[start..end];
    let mut offset = start;
    let mut last_end = start;
    for segment in block.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\n', '\r']);
        let indent = line
            .chars()
            .take_while(|ch| *ch == ' ' || *ch == '\t')
            .count();
        if !line.trim().is_empty() && indent <= drawer_indent {
            break;
        }
        last_end = offset + segment.len();
        offset += segment.len();
    }
    last_end
}

fn task_byte_span(
    contents: &str,
    line_index: usize,
    block_end: usize,
) -> (usize, usize) {
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in contents.split_inclusive('\n') {
        starts.push(offset);
        offset += line.len();
    }
    let start = starts.get(line_index).copied().unwrap_or(contents.len());
    let end = block_end.min(contents.len());
    (start, end.max(start))
}

fn insert_flag_link(
    contents: &str,
    line: usize,
    expected: &str,
    link: &str,
) -> Result<String, FlagError> {
    let mut lines = contents
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let raw = lines.get_mut(line.saturating_sub(1)).ok_or_else(|| {
        FlagError::new("row_stale", format!("bank row line {line} disappeared"))
    })?;
    let actual = raw.trim_end_matches(['\n', '\r']);
    if actual != expected {
        return Err(FlagError::new(
            "row_stale",
            format!("bank row line {line} changed while planning"),
        ));
    }
    if actual.contains(link) {
        return Err(FlagError::new(
            "bank_row_already_flagged_by_task",
            format!("bank row line {line} already links to this task"),
        ));
    }
    let mut new_line = actual.to_owned();
    if let Some(index) = find_bare_flag(actual) {
        let len = if actual[index..].starts_with("!!") {
            2
        } else {
            '⚑'.len_utf8()
        };
        new_line.replace_range(index..index + len, link);
    } else {
        let insert_at = last_wikilink_end(actual)
            .or_else(|| note_marker_start(actual))
            .unwrap_or_else(|| {
                trailing_id_start(actual).unwrap_or(actual.len())
            });
        let before = actual[..insert_at].trim_end_matches([' ', '\t']);
        let after = &actual[before.len()..];
        new_line = format!("{before} {link}{after}");
    }
    if let Some(existing) = lines.get_mut(line - 1) {
        let ending = if existing.ends_with("\r\n") {
            "\r\n"
        } else if existing.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        *existing = format!("{new_line}{ending}");
    }
    Ok(lines.concat())
}

fn find_bare_flag(line: &str) -> Option<usize> {
    let before_note = note_marker_start(line).unwrap_or(line.len());
    let prefix = &line[..before_note];
    let mut cursor = 0;
    while cursor < prefix.len() {
        if prefix[cursor..].starts_with("[[")
            && let Some(close) = prefix[cursor + 2..].find("]]")
        {
            cursor += close + 4;
            continue;
        }
        if prefix[cursor..].starts_with("!!")
            || prefix[cursor..].starts_with('⚑')
        {
            return Some(cursor);
        }
        cursor += prefix[cursor..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn last_wikilink_end(line: &str) -> Option<usize> {
    let limit = note_marker_start(line)
        .or_else(|| trailing_id_start(line))
        .unwrap_or(line.len());
    let prefix = &line[..limit];
    let mut cursor = 0;
    let mut last = None;
    while cursor < prefix.len() {
        let Some(open) = prefix[cursor..].find("[[") else {
            break;
        };
        let start = cursor + open;
        let Some(close) = prefix[start + 2..].find("]]") else {
            break;
        };
        let end = start + 2 + close + 2;
        last = Some(end);
        cursor = end;
    }
    last
}

fn note_marker_start(line: &str) -> Option<usize> {
    let mut best = None;
    for marker in [" — ", " -- "] {
        if let Some(at) = line.find(marker) {
            best = Some(best.map_or(at, |current: usize| current.min(at)));
        }
    }
    best
}

fn trailing_id_start(line: &str) -> Option<usize> {
    let trimmed = line.trim_end();
    let id = crate::native::collect_done::trailing_block_id_in_line(trimmed)?;
    let caret = trimmed.rfind('^')?;
    let _ = id;
    Some(caret)
}

fn validate_month_roundtrip(
    path: &str,
    contents: &str,
    rows: &[SelectedRow],
    target: &str,
    id: &str,
) -> Result<(), FlagError> {
    let month = grammar::YearMonth::parse(
        path.strip_prefix("bank/")
            .unwrap_or(path)
            .strip_suffix(".md")
            .unwrap_or(""),
    )
    .ok_or_else(|| {
        FlagError::new(
            "roundtrip_failed",
            format!("invalid bank month path {path}"),
        )
    })?;
    let parsed = super::month::parse_month_note(path, contents, month);
    for selected in rows.iter().filter(|row| row.row.path == path) {
        let found = parsed
            .days
            .iter()
            .flat_map(|day| &day.rows)
            .find(|row| row.line == selected.row.line)
            .ok_or_else(|| {
                FlagError::new(
                    "roundtrip_failed",
                    format!(
                        "{}:{} disappeared after flag edit",
                        path, selected.row.line
                    ),
                )
            })?;
        let super::month::LocatedRowKind::Parsed(ParsedRow {
            flag_links, ..
        }) = &found.kind
        else {
            return Err(FlagError::new(
                "roundtrip_failed",
                format!(
                    "{}:{} no longer parses as a row",
                    path, selected.row.line
                ),
            ));
        };
        if !flag_links
            .iter()
            .any(|flag| flag.target == target && flag.block_id == id)
        {
            return Err(FlagError::new(
                "roundtrip_failed",
                format!(
                    "{}:{} flag link did not round-trip",
                    path, selected.row.line
                ),
            ));
        }
    }
    Ok(())
}

fn validate_task_roundtrip(
    contents: &str,
    id: &str,
    settings: &note_tasks::NoteTaskSettings,
    rows: &[SelectedRow],
) -> Result<(), FlagError> {
    let scan = note_tasks::scan(contents, settings);
    let task = match scan.by_block_id(id) {
        BlockIdLookup::Found(task) => task,
        _ => {
            return Err(FlagError::new(
                "roundtrip_failed",
                format!("task block ^{id} did not round-trip"),
            ));
        }
    };
    let (start, end) =
        task_byte_span(contents, task.line_index, task.block_end);
    let block = &contents[start..end];
    for row in rows {
        if !block.contains(&row_link(&row.row)) {
            return Err(FlagError::new(
                "roundtrip_failed",
                format!("task block ^{id} lost a selected bank row"),
            ));
        }
    }
    Ok(())
}

fn mint_block_id(vault: &Path) -> Result<String, FlagError> {
    let (paths, warnings) =
        crate::native::capture_dependency_tasks::vault_note_paths(vault);
    if !warnings.is_empty() {
        return Err(FlagError::new(
            "block_id_census_failed",
            warnings.join("; "),
        ));
    }
    let mut used = std::collections::BTreeSet::new();
    for path in paths {
        let contents =
            fs::read_to_string(vault.join(path)).map_err(|error| {
                FlagError::new("block_id_census_failed", error.to_string())
            })?;
        used.extend(crate::native::collect_done::block_ids_in_markdown(
            &contents,
        ));
    }
    loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let digest = Sha256::digest(
            format!("{nanos}:{counter}:{}", std::process::id()).as_bytes(),
        );
        let id = format!("flag-{}", hex::encode(digest)[..8].to_owned());
        if !used.contains(&id) {
            return Ok(id);
        }
    }
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn staged_files(
    vault: &Path,
    plan: &FlagPlan,
) -> Vec<StagedTextFile> {
    plan.files
        .iter()
        .map(|file| StagedTextFile {
            target: vault.join(&file.path),
            target_existed: true,
            original_target: file.before.clone(),
            updated_target: file.after.clone(),
        })
        .collect()
}

pub(crate) fn to_json(
    plan: &FlagPlan,
    dry_run: bool,
    changed: bool,
    diffs: &HashMap<String, String>,
    agent_todo: Option<&AgentTodoReport>,
) -> Value {
    let changes = plan.files.iter().map(|file| {
        if dry_run { json!({"path":file.path,"diff":diffs.get(&file.path).cloned().unwrap_or_default()}) }
        else { json!({"path":file.path}) }
    }).collect::<Vec<_>>();
    let write_images = plan.files.iter().map(|file| json!({
        "path": file.path, "before_sha256": sha256(file.before.as_bytes()), "after_sha256": sha256(file.after.as_bytes()),
    })).collect::<Vec<_>>();
    let mut output = json!({
        "ok":true, "schema_version":SCHEMA_VERSION, "dry_run":dry_run, "changed":changed,
        "task":{"path":plan.task_path,"line":plan.task_line,"id":plan.task_id,"title":plan.task_title,"target":plan.task_target,"created":plan.created,"appended":plan.appended,"created_at":plan.created_at},
        "rows":plan.rows.iter().map(|row| json!({"path":row.row.path,"line":row.row.line,"bank_id":row.row.id,"date":row.row.date.format("%Y-%m-%d").to_string()})).collect::<Vec<_>>(),
        "changes":changes,"write_images":write_images,
    });
    if let Some(todos) = agent_todo {
        output["agent_todo"] = json!(todos);
    }
    output
}

pub(crate) fn diff(before: &str, after: &str, path: &str) -> String {
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string()
}

pub(crate) fn execute_apply(
    vault: &Path,
    plan: &FlagPlan,
) -> Result<(), String> {
    let _lock = ob::acquire_lock_waiting(Duration::from_secs(5), || {})
        .map_err(|error| error.to_string())?;
    let files = staged_files(vault, plan);
    capture::write_staged_files_guarded(&files, || Ok(()))
        .map_err(|error| error.message)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::super::scan;
    use super::*;

    fn write(vault: &Path, path: &str, text: &str) {
        let target = vault.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(target, text).unwrap();
    }

    fn vault() -> tempfile::TempDir {
        let vault = tempfile::tempdir().unwrap();
        write(vault.path(), "bank.md", "---\nparent: [[cash]]\n---\n");
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $4.79 Amazon Reta [cat:: shopping] — posted charge ^bank-a1b2c3d4\n",
        );
        vault
    }

    fn options(selectors: &[&str]) -> Options {
        Options {
            selectors: selectors
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            route: None,
            append: None,
            title: None,
            note: None,
        }
    }

    #[test]
    fn flag_cli_help_and_option_aliases_are_complete() {
        let mut command = super::super::cli::build_cli_flag();
        let help = command.render_help().to_string();
        for option in [
            "-a, --append <TASK>",
            "-b, --bob-dir <DIR>",
            "-d, --dry-run",
            "-f, --format <FORMAT>",
            "-h, --help",
            "-i, --input <FILE>",
            "-n, --note <NOTE>",
            "-r, --route <HOME>",
            "-t, --title <TITLE>",
        ] {
            assert!(help.contains(option), "missing {option} in:\n{help}");
        }
        let parsed = super::super::cli::build_cli_flag()
            .try_get_matches_from([
                "bob bank flag",
                "8f3a2c1d",
                "-a",
                "cash#^flag-a1b2c3d4",
                "-d",
                "-f",
                "json",
            ])
            .expect("IDs and options parse together");
        assert!(parsed.get_flag("dry-run"));
        assert_eq!(
            parsed.get_one::<String>("format").map(String::as_str),
            Some("json")
        );
    }

    #[test]
    fn plans_bidirectional_new_task_with_row_tail_preserved() {
        let vault = vault();
        let scan = scan::scan_bank(vault.path());
        let plan =
            plan(vault.path(), &scan, &options(&["^bank-A1B2C3D4"]), None)
                .expect("flag plan");
        let bank = plan
            .files
            .iter()
            .find(|file| file.path == "bank/2026-11.md")
            .unwrap();
        assert!(bank.after.contains("[cat:: shopping] [[cash#^flag-"));
        assert!(bank.after.contains(" — posted charge ^bank-a1b2c3d4"));
        let task = plan
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(task.after.contains("#task Amazon Reta · Nov 12 · $4.79"));
        assert!(task.after.contains("  - **Flagged rows**\n    - [[bank/2026-11#^bank-a1b2c3d4|Thu Nov 12 · $4.79 · Amazon Reta]] — posted charge"));
        assert!(plan.created);
        assert!(!plan.appended);
    }

    #[test]
    fn typed_rows_use_day_heading_link_and_remain_idless() {
        let vault = vault();
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] +$12.50 Interest income\n",
        );
        let scan = scan::scan_bank(vault.path());
        let plan =
            plan(vault.path(), &scan, &options(&["bank/2026-11.md:4"]), None)
                .expect("typed row plan");
        let bank = plan
            .files
            .iter()
            .find(|file| file.path == "bank/2026-11.md")
            .unwrap();
        let task = plan
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(task.after.contains("[[bank/2026-11#Thu Nov 12|Thu Nov 12 · +$12.50 · Interest income]] — awaiting import"));
        assert!(!bank.after.contains("^bank-"));
    }

    #[test]
    fn duplicate_row_ids_refuse_before_staging() {
        let vault = vault();
        write(
            vault.path(),
            "bank/2026-12.md",
            "# 🏦 December 2026\n\n## Tue Dec 1\n- [ ] $4.79 Amazon Reta ^bank-a1b2c3d4\n",
        );
        let scan = scan::scan_bank(vault.path());
        let error = plan(vault.path(), &scan, &options(&["a1b2c3d4"]), None)
            .unwrap_err();
        assert_eq!(error.code, "bank_id_duplicate");
        let error =
            plan(vault.path(), &scan, &options(&["bank/2026-12.md:4"]), None)
                .unwrap_err();
        assert_eq!(error.code, "bank_id_duplicate");
    }

    #[test]
    fn append_clears_ready_freshness_and_keeps_but_keeps_task_open() {
        let vault = vault();
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Existing inquiry [fresh:: 2026-11-01] [keeps:: 2] ^flag-aabbccdd\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-11111111|Thu Nov 12 · $1.00 · Store]]\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $1.00 Store [[cash#^flag-aabbccdd|⚑]] ^bank-11111111\n- [ ] $2.00 Store ^bank-22222222\n",
        );
        let scan = scan::scan_bank(vault.path());
        let mut opts = options(&["22222222"]);
        opts.append = Some("cash#^flag-aabbccdd".to_owned());
        let plan = plan(vault.path(), &scan, &opts, None).expect("append plan");
        let task = plan
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(!task.after.contains("[fresh::"));
        assert!(!task.after.contains("[keeps::"));
        assert!(task.after.contains("#task Existing inquiry"));
        assert!(task.after.contains(
            "    - [[bank/2026-11#^bank-22222222|Thu Nov 12 · $2.00 · Store]]"
        ));
        assert!(plan.appended);
        assert!(!plan.created);
    }

    #[test]
    fn generated_append_title_changes_only_when_still_generated() {
        let vault = vault();
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Amazon Reta · Nov 12 · $1.00 [created_at:: 2026-11-12T09:00] [created::2026-11-12] ^flag-aabbccdd\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-11111111|Thu Nov 12 · $1.00 · Amazon Reta]]\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $1.00 Amazon Reta [[cash#^flag-aabbccdd|⚑]] ^bank-11111111\n- [ ] $2.00 Amazon Reta ^bank-22222222\n",
        );
        let scan = scan::scan_bank(vault.path());
        let mut opts = options(&["22222222"]);
        opts.append = Some("cash#^flag-aabbccdd".to_owned());
        let plan = plan(vault.path(), &scan, &opts, None).expect("append plan");
        let task = plan
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(task.after.contains("#task Amazon Reta + Amazon Reta · Nov 12–Nov 12 · 2 bank rows · $3.00 out"));
    }

    #[test]
    fn append_refuses_same_row_and_closed_targets() {
        let vault = vault();
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Existing inquiry ^flag-aabbccdd\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $1.00 Store [[cash#^flag-aabbccdd|⚑]] ^bank-11111111\n",
        );
        let scan = scan::scan_bank(vault.path());
        let mut opts = options(&["11111111"]);
        opts.append = Some("cash#^flag-aabbccdd".to_owned());
        assert_eq!(
            plan(vault.path(), &scan, &opts, None).unwrap_err().code,
            "bank_row_already_flagged_by_task"
        );
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [x] #task Existing inquiry ^flag-aabbccdd\n",
        );
        let scan = scan::scan_bank(vault.path());
        assert_eq!(
            plan(vault.path(), &scan, &opts, None).unwrap_err().code,
            "task_closed"
        );
    }

    #[test]
    fn request_requires_version_and_guards_row_preimages() {
        assert_eq!(
            parse_request("{\"rows\":[]}").unwrap_err().code,
            "input_version"
        );
        let request = parse_request(r#"{"schema_version":1,"rows":[{"path":"bank/2026-11.md","line":4,"line_text":"old"}]}"#).unwrap();
        let vault = vault();
        let scan = scan::scan_bank(vault.path());
        assert_eq!(
            plan(vault.path(), &scan, &options(&[]), Some(&request))
                .unwrap_err()
                .code,
            "row_stale"
        );
    }

    #[test]
    fn task_home_guards_reject_bank_root_and_daily_notes() {
        let vault = vault();
        assert_eq!(
            resolve_home(vault.path(), "bank").unwrap_err().code,
            "bank_holds_no_tasks"
        );
        assert_eq!(
            resolve_home(vault.path(), "root").unwrap_err().code,
            "root_holds_no_tasks"
        );
        assert_eq!(
            resolve_home(vault.path(), "20261112").unwrap_err().code,
            "daily_note_holds_no_tasks"
        );
    }

    #[test]
    fn default_route_strips_yaml_quotes_on_bank_parent() {
        let vault = vault();
        for fm in [
            "---\nparent: \"[[cash]]\"\n---\n",
            "---\nparent: '[[cash]]'\n---\n",
        ] {
            write(vault.path(), "bank.md", fm);
            let scan = scan::scan_bank(vault.path());
            let plan = plan(vault.path(), &scan, &options(&["a1b2c3d4"]), None)
                .expect("plan with quoted parent");
            assert_eq!(plan.task_path, "cash.md");
        }
    }

    #[test]
    fn runtime_failures_and_refusals_have_distinct_exit_codes() {
        assert_eq!(
            FlagError::new("task_read_failed", "read failure").exit_code(),
            1
        );
        assert_eq!(
            FlagError::new("roundtrip_failed", "invariant failure").exit_code(),
            1
        );
        assert_eq!(FlagError::new("row_stale", "stale row").exit_code(), 2);
        assert_eq!(
            FlagError::new("route_missing", "missing route").exit_code(),
            2
        );
    }

    #[test]
    fn append_with_note_and_multibyte_utf8_updates_generated_title_without_panic(
    ) {
        let vault = vault();
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Amazon Reta · Nov 12 · $1.00 [created_at:: 2026-11-12T09:00] [created::2026-11-12] ^flag-aabbccdd\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-11111111|Thu Nov 12 · $1.00 · Amazon Reta]] — posted · charge\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $1.00 Amazon Reta [[cash#^flag-aabbccdd|⚑]] — posted · charge ^bank-11111111\n- [ ] $2.00 Amazon Reta — second · charge ^bank-22222222\n",
        );
        let scan = scan::scan_bank(vault.path());
        let mut opts = options(&["22222222"]);
        opts.append = Some("cash#^flag-aabbccdd".to_owned());
        opts.note = Some("double billed".to_owned());
        let planned = plan(vault.path(), &scan, &opts, None)
            .expect("append with note and utf8");
        let task = planned
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(task.after.contains(
            "#task Amazon Reta + Amazon Reta · Nov 12–Nov 12 · 2 bank rows · $3.00 out · double billed [created_at:: 2026-11-12T09:00] [created::2026-11-12] ^flag-aabbccdd"
        ));
        let note_pos =
            task.after.find("  - double billed\n").expect("Zone-4 note");
        let drawer_pos = task
            .after
            .find("  - **Flagged rows**\n")
            .expect("Zone-5 drawer");
        assert!(note_pos < drawer_pos, "Zone-4 note sits above drawer");

        // Task whose first inline field is [created::...] (without [created_at::]) preserves it cleanly.
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Amazon Reta · Nov 12 · $1.00 [created::2026-11-12] ^flag-aabbccdd\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-11111111|Thu Nov 12 · $1.00 · Amazon Reta]] — posted · charge\n",
        );
        let scan = scan::scan_bank(vault.path());
        let planned = plan(vault.path(), &scan, &opts, None)
            .expect("append with [created::] only");
        let task = planned
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(task.after.contains(
            "#task Amazon Reta + Amazon Reta · Nov 12–Nov 12 · 2 bank rows · $3.00 out · double billed [created::2026-11-12] ^flag-aabbccdd"
        ));
    }

    #[test]
    fn append_on_hand_edited_title_leaves_title_untouched() {
        let vault = vault();
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [ ] #task Investigate vendor dispute [created_at:: 2026-11-12T09:00] [created::2026-11-12] ^flag-aabbccdd\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-11111111|Thu Nov 12 · $1.00 · Store]]\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $1.00 Store [[cash#^flag-aabbccdd|⚑]] ^bank-11111111\n- [ ] $2.00 Store ^bank-22222222\n",
        );
        let scan = scan::scan_bank(vault.path());
        let mut opts = options(&["22222222"]);
        opts.append = Some("cash#^flag-aabbccdd".to_owned());
        opts.note = Some("follow up".to_owned());
        let planned = plan(vault.path(), &scan, &opts, None).expect("append");
        let task = planned
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(task.after.contains(
            "- [ ] #task Investigate vendor dispute [created_at:: 2026-11-12T09:00] [created::2026-11-12] ^flag-aabbccdd"
        ));
        assert!(task.after.contains("  - follow up\n  - **Flagged rows**"));
    }

    #[test]
    fn append_preserves_sticky_next_and_in_progress_lanes_and_freshness() {
        let vault = vault();
        write(
            vault.path(),
            "cash.md",
            "---\ntype: [[area]]\n---\n## Tasks\n- [*] #task Next inquiry [fresh:: 2026-11-01] [keeps:: 2] ^flag-1111aaaa\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-11111111|Thu Nov 12 · $1.00 · Store]]\n- [/] #task In progress inquiry [fresh:: 2026-11-01] [keeps:: 3] ^flag-2222bbbb\n  - **Flagged rows**\n    - [[bank/2026-11#^bank-22222222|Thu Nov 12 · $2.00 · Cafe]]\n",
        );
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $1.00 Store [[cash#^flag-1111aaaa|⚑]] ^bank-11111111\n- [ ] $2.00 Cafe [[cash#^flag-2222bbbb|⚑]] ^bank-22222222\n- [ ] $3.00 Bakery ^bank-33333333\n- [ ] $4.00 Diner ^bank-44444444\n",
        );
        let scan = scan::scan_bank(vault.path());

        let mut next_opts = options(&["33333333"]);
        next_opts.append = Some("cash#^flag-1111aaaa".to_owned());
        let next_plan = plan(vault.path(), &scan, &next_opts, None).unwrap();
        let next_task = next_plan
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(next_task.after.contains(
            "- [*] #task Next inquiry [fresh:: 2026-11-01] [keeps:: 2] ^flag-1111aaaa"
        ));

        let mut wip_opts = options(&["44444444"]);
        wip_opts.append = Some("cash#^flag-2222bbbb".to_owned());
        let wip_plan = plan(vault.path(), &scan, &wip_opts, None).unwrap();
        let wip_task = wip_plan
            .files
            .iter()
            .find(|file| file.path == "cash.md")
            .unwrap();
        assert!(wip_task.after.contains(
            "- [/] #task In progress inquiry [fresh:: 2026-11-01] [keeps:: 3] ^flag-2222bbbb"
        ));
    }

    #[test]
    fn bare_flag_and_bang_bang_upgrade_in_place_preserving_tokens() {
        let vault = vault();
        write(
            vault.path(),
            "bank/2026-11.md",
            "# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $4.79 Store [cat:: dining] [[other#^x1|ref]] ⚑ — memo ^bank-11111111\n- [ ] $8.00 Cafe !! [acct:: card] — split ^bank-22222222\n",
        );
        let scan = scan::scan_bank(vault.path());
        let planned = plan(
            vault.path(),
            &scan,
            &options(&["11111111", "22222222"]),
            None,
        )
        .expect("upgrade bare flags");
        let bank = planned
            .files
            .iter()
            .find(|file| file.path == "bank/2026-11.md")
            .unwrap();
        let id = &planned.task_id;
        assert!(bank.after.contains(&format!(
            "- [ ] $4.79 Store [cat:: dining] [[other#^x1|ref]] [[cash#^{id}|⚑]] — memo ^bank-11111111"
        )));
        assert!(bank.after.contains(&format!(
            "- [ ] $8.00 Cafe [[cash#^{id}|⚑]] [acct:: card] — split ^bank-22222222"
        )));
        assert!(!bank.after.contains("!!"));
        assert!(!bank.after.contains(" ⚑ "));
    }

    #[test]
    fn resolve_home_refuses_notebook_prose_album_and_root_album() {
        let vault = vault();
        write(
            vault.path(),
            "nb.md",
            "---\nparent: \"[[cash]]\"\ntype: \"[[notebook]]\"\n---\n",
        );
        write(vault.path(), "art.md", "---\ntype: \"[[prose]]\"\n---\n");
        write(
            vault.path(),
            "subs.md",
            "---\nparent: \"[[cash]]\"\ntype: \"[[album]]\"\n---\n",
        );
        write(
            vault.path(),
            "root_album.md",
            "---\nparent: \"[[root]]\"\ntype: \"[[album]]\"\narea: \"[[cash]]\"\n---\n",
        );
        for (route, expected_code) in [
            ("nb", "notebook_holds_no_tasks"),
            ("art", "prose_holds_no_tasks"),
            ("subs", "album_holds_no_tasks"),
            ("root_album", "album_holds_no_tasks"),
        ] {
            let err = resolve_home(vault.path(), route).unwrap_err();
            assert_eq!(err.code, expected_code, "route {route}");
            assert_eq!(err.exit_code(), 2, "route {route}");
        }
    }

    const BADGE_ROW: &str = "[`⚪ 2 open`](#Tasks) · [`🔵 1 next/wip`](#Tasks#Next%20&%20In%20Progress) · [`🔴 0 blocked`](#Tasks#Blocked) · [`🟢 3 done/canceled`](#Tasks#Done%20&%20Canceled)";
    const BLOCK: &str =
        "- [ ] #task New ^flag-aabbccdd\n  - **Flagged rows**\n    - row";

    #[test]
    fn new_task_goes_below_the_status_row_and_above_existing_tasks() {
        let marker = "<!-- bob:task-status-badges:v1 -->\n";
        for legacy in ["", marker] {
            for blank in ["", "\n"] {
                let head = format!("# Cash\n\n## Tasks\n{legacy}{BADGE_ROW}\n");
                let tail = "- [ ] #task Old ^old\n\n### Blocked\n";
                assert_eq!(
                    insert_task_at_top(&format!("{head}{blank}{tail}"), BLOCK),
                    format!("{head}\n{BLOCK}\n\n{tail}"),
                    "legacy: {legacy:?}, blank: {blank:?}"
                );
            }
        }
    }

    #[test]
    fn new_task_keeps_crlf_line_endings() {
        let before = format!(
            "# Cash\n\n## Tasks\n{BADGE_ROW}\n\n- [ ] #task Old ^old\n"
        )
        .replace('\n', "\r\n");
        let expected = format!(
            "# Cash\n\n## Tasks\n{BADGE_ROW}\n\n{BLOCK}\n\n- [ ] #task Old ^old\n"
        )
        .replace('\n', "\r\n");
        assert_eq!(insert_task_at_top(&before, BLOCK), expected);
    }

    #[test]
    fn new_task_follows_a_status_row_at_end_of_file() {
        let head = format!("## Tasks\n{BADGE_ROW}");
        for ending in ["", "\n", "\n\n"] {
            assert_eq!(
                insert_task_at_top(&format!("{head}{ending}"), BLOCK),
                format!("{head}\n\n{BLOCK}\n"),
                "ending: {ending:?}"
            );
        }
    }

    #[test]
    fn new_task_ignores_tasks_decoys() {
        let decoys = "---\nnote: |\n## Tasks\n---\n# Cash\n\n```md\n## Tasks\n```\n\n### Tasks\n- [ ] #task Nested ^nested\n\n";
        let with_section =
            format!("{decoys}## Tasks\n{BADGE_ROW}\n\n- [ ] #task Old ^old\n");
        assert_eq!(
            insert_task_at_top(&with_section, BLOCK),
            format!("{decoys}## Tasks\n{BADGE_ROW}\n\n{BLOCK}\n\n- [ ] #task Old ^old\n")
        );
        assert_eq!(
            insert_task_at_top(decoys, BLOCK),
            format!("{decoys}## Tasks\n\n{BLOCK}\n")
        );
    }

    #[test]
    fn new_task_handles_a_missing_status_row_or_section() {
        for blank in ["", "\n"] {
            assert_eq!(
                insert_task_at_top(
                    &format!("## Tasks\n{blank}- [ ] #task Old ^old\n"),
                    BLOCK
                ),
                format!("## Tasks\n\n{BLOCK}\n\n- [ ] #task Old ^old\n"),
                "blank: {blank:?}"
            );
        }
        // Prose under the heading is not a count row.
        assert_eq!(
            insert_task_at_top("## Tasks\nContext.\n", BLOCK),
            format!("## Tasks\n\n{BLOCK}\n\nContext.\n")
        );
        assert_eq!(
            insert_task_at_top("", BLOCK),
            format!("## Tasks\n\n{BLOCK}\n")
        );
        for contents in ["# Cash", "# Cash\n", "# Cash\n\n"] {
            assert_eq!(
                insert_task_at_top(contents, BLOCK),
                format!("# Cash\n\n## Tasks\n\n{BLOCK}\n"),
                "contents: {contents:?}"
            );
        }
    }
}
