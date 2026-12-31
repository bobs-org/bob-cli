//! Vault scan for `bob freshness`: rich task rows, Today
//! membership, per-note `task_refresh`, file contents for the seed's
//! concurrent-change guard, and warning collection.
//!
//! The contract lives in `docs/freshness.md`. Row evaluation itself is
//! [`super::state`]; this module only gathers its inputs.

use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, NaiveDateTime};

use super::super::{
    config::{self, ConfigError, FreshnessConfig},
    dataview::{self, parse_details, DataviewError, RichTask, TaskFormat},
    env as bob_env,
    gmail::close_guard::predicate::{
        MailNoteFacts, MailNoteReader, NoteLines, OwnLinks,
    },
    idea_notes, note_tasks,
    plan_budget::today::today_tasks,
    pomodoro,
    projects::{frontmatter_value, parse_frontmatter},
    snooze,
    task_block_layout::{TaskBlock, Zone},
    task_complete::is_recurring_task_line,
    task_fields::{inline_fields, present_fields, RECURRING_STALE_FIELDS},
    task_instants::task_instants,
    task_recur::rule::parse_rule,
    task_status_hooks::{
        canonical_daily_date, daily_anchor_date, parse_tasks_settings,
    },
    vault_links::VaultLinkResolver,
    walks::agents::{waiting_on, AgentNotes},
};
use super::{
    mail::MailWire,
    placement::read_freshness,
    reading::is_reading,
    state::{
        checklist_from_tags, conflict_winner, counts, evaluate,
        evaluate_before_ref, unused_stages, ChecklistKind, Counts,
        FreshnessRow, StageMember, Tier,
    },
};

/// Today membership plus warnings for one daily note.
type TodayScan = (
    BTreeSet<(String, String)>,
    BTreeSet<(String, u32)>,
    Vec<Warning>,
);

/// A scanned task row plus the scope inputs the evaluator needs.
#[derive(Debug, Clone)]
pub(crate) struct RowCtx {
    pub(crate) task: RichTask,
    pub(crate) note_refresh_raw: Option<String>,
    pub(crate) is_daily_note: bool,
    pub(crate) is_today: bool,
    pub(crate) is_snoozed_today: bool,
}

impl RowCtx {
    /// Build the evaluator input. `lane_visible` is the NEXT/PENDING
    /// lane predicate: rows from [`dataview::READY_QUERY`] already
    /// carry it from the engine, so callers pass `true` there.
    /// Every row uses the ordinary predicate: a `#hide` tag hides
    /// it like any task, including exact `^ref` rows (the
    /// transitional hide bypass was removed at closeout) and exact
    /// `^prj` rows.
    ///
    /// The row carries no mail wires and no agent, so it evaluates without
    /// the GMAIL and REVIEW overlays. [`review_rows`] adds both for the
    /// review queue.
    pub(crate) fn freshness_row(&self, lane_visible: bool) -> FreshnessRow {
        FreshnessRow {
            path: self.task.path.clone(),
            line: self.task.line,
            status: self.task.status_symbol.chars().next().unwrap_or(' '),
            is_todo: self.task.status_type == "TODO",
            recurring: self.task.is_recurring,
            lane_visible,
            is_daily_note: self.is_daily_note,
            is_today: self.is_today,
            is_snoozed_today: self.is_snoozed_today,
            scheduled: self.task.scheduled,
            due: self.task.due,
            start: self.task.start,
            created: self.task.created,
            raw_line: self.task.original_markdown.clone(),
            note_refresh_raw: self.note_refresh_raw.clone(),
            tracker: super::state::TrackerKind::from_block_id(
                self.task.block_id.as_deref(),
            ),
            checklist: checklist_from_tags(&self.task.tags),
            tags: self.task.tags.clone(),
            mail: Vec::new(),
            reading: is_reading(&self.task),
            agent: None,
        }
    }
}

/// One lint or Today warning for human and JSON output.
#[derive(Debug, Clone)]
pub(crate) struct Warning {
    pub(crate) code: String,
    pub(crate) path: String,
    pub(crate) line: Option<u32>,
    pub(crate) message: String,
}

/// Everything `list` and `seed` need from the vault.
pub(crate) struct Snapshot {
    pub(crate) bob_dir: PathBuf,
    pub(crate) resolver: VaultLinkResolver,
    /// The scan's clock; `today` is its date.
    pub(crate) now: NaiveDateTime,
    pub(crate) today: NaiveDate,
    pub(crate) weekday: String,
    pub(crate) config: FreshnessConfig,
    /// Rows matching [`dataview::READY_QUERY`]; the engine already
    /// applied the lane predicate.
    pub(crate) ready: Vec<RowCtx>,
    /// Rows matching [`dataview::PENDING_QUERY`]: the `[/]` lane,
    /// lane-visible by construction.
    pub(crate) pending: Vec<RowCtx>,
    /// Rows matching [`dataview::NEXT_QUERY`]: the `[*]` lane,
    /// lane-visible by construction.
    pub(crate) next: Vec<RowCtx>,
    /// Open PRE/POST checklist candidates from the all-task scan
    /// that are not already in a lane query. `[?]` chores land here;
    /// lane-query members already carry `checklist`. (The transitional
    /// hidden exact-`^ref` tracker set was removed at closeout: a
    /// `#hide` tag now hides those rows like any other task.)
    pub(crate) checklist: Vec<RowCtx>,
    /// Rows matching [`dataview::OPEN_QUERY`]: the seed universe.
    pub(crate) open: Vec<RowCtx>,
    /// Every task of any status: `refreshed_today`, `upkeep_today`,
    /// and warnings.
    pub(crate) all: Vec<RowCtx>,
    /// `today_link_unresolved` passthrough from the Today engine.
    pub(crate) today_warnings: Vec<Warning>,
    /// Scan-time file contents for the seed's concurrent-change guard.
    pub(crate) file_contents: HashMap<String, String>,
}

/// Scan failures: I/O-like errors exit 1, usage errors (invalid
/// config, unsupported task format) exit 2.
pub(crate) enum ScanError {
    Io(String),
    Usage(String),
}

impl ScanError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Io(message) | Self::Usage(message) => message,
        }
    }

    pub(crate) fn exit_code(&self) -> i32 {
        match self {
            Self::Io(_) => 1,
            Self::Usage(_) => 2,
        }
    }
}

/// The review input: the Ready, Pending, and Next rows plus the checklist
/// candidates, with `rows[i]` evaluating `contexts[i]`. `bob freshness
/// list` and `bob walks` both start here, so they cannot disagree on
/// `walk` or `by_tier`.
pub(crate) struct ReviewRows<'a> {
    pub(crate) contexts: Vec<&'a RowCtx>,
    pub(crate) rows: Vec<FreshnessRow>,
}

/// `agents` is `None` when the `agents:` config is invalid. Bob cannot tell
/// who waits then, so REVIEW stays empty and its rows walk in PENDING, or in
/// REF when they are reading tasks.
pub(crate) fn review_rows<'a>(
    snapshot: &'a Snapshot,
    agents: Option<&mut AgentNotes>,
) -> ReviewRows<'a> {
    review_rows_with(snapshot, &mut MailLookup::new(snapshot), agents)
}

/// [`review_rows`] on the caller's mail lookup, for a report that asks about
/// more rows of the same scan.
pub(crate) fn review_rows_with<'a>(
    snapshot: &'a Snapshot,
    mail: &mut MailLookup<'a>,
    mut agents: Option<&mut AgentNotes>,
) -> ReviewRows<'a> {
    let contexts: Vec<&RowCtx> = snapshot
        .ready
        .iter()
        .chain(snapshot.pending.iter())
        .chain(snapshot.next.iter())
        .chain(snapshot.checklist.iter())
        .collect();
    let mut rows: Vec<FreshnessRow> =
        contexts.iter().map(|row| row.freshness_row(true)).collect();
    // Only a row that could move to GMAIL or REVIEW is looked up. REF moves
    // what they leave, so it must not hide a row from either lookup. A PENDING
    // row keeps its agent even when a newer reply walks it in GMAIL, because
    // the agent also holds its decay question.
    for (context, row) in contexts.iter().zip(&mut rows) {
        let base = evaluate_before_ref(row, snapshot.today, &snapshot.config)
            .base_tier;
        if base.is_some_and(Tier::can_regroup) {
            row.mail = mail.review_wires(&row.path, row.line);
        }
        if base == Some(Tier::Pending)
            && let Some(notes) = agents.as_deref_mut()
        {
            row.agent =
                waiting_on(&snapshot.bob_dir, &context.task, notes).agent();
        }
    }
    ReviewRows { contexts, rows }
}

/// The mail notes that task rows of one scan are wired to. Only a row with a
/// link on it or in its block is looked at, each note's fences are found
/// once, and each mail note is read once. A mail note that cannot be read
/// wires nothing.
pub(crate) struct MailLookup<'a> {
    files: &'a HashMap<String, String>,
    reader: MailNoteReader<'a>,
    notes: HashMap<&'a str, NoteLines<'a>>,
}

impl<'a> MailLookup<'a> {
    pub(crate) fn new(snapshot: &'a Snapshot) -> Self {
        Self {
            files: &snapshot.file_contents,
            reader: MailNoteReader::new(&snapshot.bob_dir, &snapshot.resolver),
            notes: HashMap::new(),
        }
    }

    /// The wires of a review row. Like `bob gmail sync`, the review reads
    /// `-` rows and unnumbered child bullets.
    fn review_wires(&mut self, path: &str, line: u32) -> Vec<MailWire> {
        self.wires(path, line, |reader, note, index| {
            reader.linked(Path::new(path), note, index, OwnLinks::Unstruck)
        })
    }

    /// The wires of an indexed task row, whatever its list marker: what
    /// Obsidian's Gmail task indicator counts.
    pub(crate) fn row_wires(&mut self, path: &str, line: u32) -> Vec<MailWire> {
        self.wires(path, line, |reader, note, index| {
            reader.wired(Path::new(path), note, index)
        })
    }

    fn wires(
        &mut self,
        path: &str,
        line: u32,
        read: impl Fn(
            &MailNoteReader<'a>,
            &NoteLines<'a>,
            usize,
        ) -> Vec<MailNoteFacts>,
    ) -> Vec<MailWire> {
        let Some((path, contents)) = self.files.get_key_value(path) else {
            return Vec::new();
        };
        let index = line.saturating_sub(1) as usize;
        let note = self
            .notes
            .entry(path)
            .or_insert_with(|| NoteLines::new(contents.lines().collect()));
        if !note.block_has_wikilink(index) {
            return Vec::new();
        }
        read(&self.reader, note, index)
            .into_iter()
            .map(MailWire::new)
            .collect()
    }
}

/// Whole-vault review counts over [`review_rows`].
pub(crate) fn review_counts(
    snapshot: &Snapshot,
    review: &ReviewRows<'_>,
) -> Counts {
    let mut counts = counts(&review.rows, snapshot.today, &snapshot.config);
    counts.refreshed_today = refreshed_today(&snapshot.all, snapshot.today);
    counts.upkeep_today = upkeep_today(&snapshot.all, snapshot.today);
    counts.budget_met = snapshot
        .config
        .rotten_daily_budget
        .is_some_and(|goal| counts.upkeep_today >= goal && counts.new == 0);
    counts
}

/// Scan the vault for a freshness review or seed.
pub(crate) fn scan(bob_dir: &Path) -> Result<Snapshot, ScanError> {
    let config = config::load_freshness_config(&config::config_path())
        .map_err(|error| match error {
            ConfigError::Read(message) => ScanError::Io(message),
            ConfigError::Invalid(message) => ScanError::Usage(message),
        })?;

    let now = bob_env::current_datetime();
    let task_index = dataview::RichTaskIndex::read(bob_dir, now)
        .map_err(|error| ScanError::Io(dataview_message(&error)))?;
    if task_index.task_format() != TaskFormat::Dataview {
        return Err(ScanError::Usage(
            "bob freshness needs the vault's Tasks task format to be \
            Dataview (docs/freshness.md rule 1); refusing to run"
                .to_string(),
        ));
    }

    let today = now.date();
    let weekday = today.format("%a").to_string();

    let ready_tasks = task_index
        .query(bob_dir, dataview::READY_QUERY)
        .map_err(|error| ScanError::Io(dataview_message(&error)))?;
    let pending_tasks = task_index
        .query(bob_dir, dataview::PENDING_QUERY)
        .map_err(|error| ScanError::Io(dataview_message(&error)))?;
    let next_tasks = task_index
        .query(bob_dir, dataview::NEXT_QUERY)
        .map_err(|error| ScanError::Io(dataview_message(&error)))?;
    let open_tasks = task_index
        .query(bob_dir, dataview::OPEN_QUERY)
        .map_err(|error| ScanError::Io(dataview_message(&error)))?;
    let all_tasks = task_index.all();

    let day_file = pomodoro::day_file_for(bob_dir);
    let daily_relative = relative_path(&day_file, bob_dir);
    let mut file_contents: HashMap<String, String> = HashMap::new();
    for task in &all_tasks {
        if !file_contents.contains_key(&task.path) {
            let contents = fs::read_to_string(bob_dir.join(&task.path))
                .map_err(|error| {
                    ScanError::Io(format!("read {}: {error}", task.path))
                })?;
            file_contents.insert(task.path.clone(), contents);
        }
    }
    let day_read = file_contents
        .get(&daily_relative)
        .cloned()
        .map_or_else(|| fs::read_to_string(&day_file), Ok);
    let day_contents = match day_read {
        Ok(contents) => {
            file_contents.insert(daily_relative.clone(), contents.clone());
            contents
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(ScanError::Io(format!(
                "read {}: {error}",
                day_file.display()
            )))
        }
    };
    let (today_blocks, today_lines, today_warnings) =
        read_today(bob_dir, &daily_relative, &day_contents);
    let resolver = VaultLinkResolver::new(bob_dir);
    let planned = snooze::read::planned_from_snapshot(
        &day_contents,
        Path::new(&daily_relative),
        daily_anchor_date(&day_file, today),
        today,
        resolver.note_index(),
        &note_tasks::read_settings(bob_dir),
        |path| {
            file_contents
                .get(&path.to_string_lossy().replace('\\', "/"))
                .map(String::as_str)
        },
    );
    let mut notes: HashMap<String, Option<String>> = HashMap::new();
    let mut context = |task: &RichTask| -> Result<RowCtx, ScanError> {
        let note_refresh_raw = match notes.get(&task.path) {
            Some(cached) => cached.clone(),
            None => {
                let value =
                    task_note_refresh(&resolver, &task.path, &file_contents);
                notes.insert(task.path.clone(), value.clone());
                value
            }
        };
        Ok(RowCtx {
            task: task.clone(),
            note_refresh_raw,
            is_daily_note: canonical_daily_date(Path::new(&task.path))
                .is_some(),
            is_today: is_today_task(task, &today_blocks, &today_lines),
            is_snoozed_today: task.block_id.as_ref().is_some_and(|id| {
                planned.contains(&snooze::state::TaskIdentity {
                    route: task.path.clone().into(),
                    block_id: id.clone(),
                })
            }),
        })
    };

    let mut ready = Vec::with_capacity(ready_tasks.len());
    for task in &ready_tasks {
        ready.push(context(task)?);
    }
    let mut pending = Vec::with_capacity(pending_tasks.len());
    for task in &pending_tasks {
        pending.push(context(task)?);
    }
    let mut next = Vec::with_capacity(next_tasks.len());
    for task in &next_tasks {
        next.push(context(task)?);
    }
    let mut open = Vec::with_capacity(open_tasks.len());
    for task in &open_tasks {
        open.push(context(task)?);
    }
    let mut all = Vec::with_capacity(all_tasks.len());
    for task in &all_tasks {
        // Files behind done tasks feed `recurring_recipe_stranded`,
        // which reads the closed occurrence's children; still record
        // them so the map covers the vault uniformly.
        all.push(context(task)?);
    }

    // Lane membership for checklist dedupe by (path, line).
    let mut seen_keys: std::collections::BTreeSet<(String, u32)> =
        std::collections::BTreeSet::new();
    for row in ready.iter().chain(pending.iter()).chain(next.iter()) {
        seen_keys.insert((row.task.path.clone(), row.task.line));
    }

    // Checklist candidates: open tagged rows from the all-task scan
    // that pass checklist visibility and are not already in a lane
    // query. Dedupe by (path, line).
    let mut checklist = Vec::new();
    for row in &all {
        if checklist_from_tags(&row.task.tags).is_none() {
            continue;
        }
        let key = (row.task.path.clone(), row.task.line);
        if seen_keys.contains(&key) {
            continue;
        }
        if checklist_candidate_visible(row, today) {
            checklist.push(row.clone());
        }
    }

    Ok(Snapshot {
        bob_dir: bob_dir.to_path_buf(),
        resolver,
        now,
        today,
        weekday,
        config,
        ready,
        pending,
        next,
        checklist,
        open,
        all,
        today_warnings,
        file_contents,
    })
}

/// Count `refreshed_today` over every task: tasks of any status,
/// outside `_templates` / `_conflicts`, whose `fresh` equals today.
/// Ready-only rows would miss Next, Pending, and done tasks (S15).
pub(crate) fn refreshed_today(rows: &[RowCtx], today: NaiveDate) -> u32 {
    let mut count = 0;
    for row in rows {
        if super::state::is_excluded_count_path(&row.task.path) {
            continue;
        }
        if read_freshness(&row.task.original_markdown, today).fresh
            == Some(today)
        {
            count += 1;
        }
    }
    count
}

/// Count `upkeep_today` over every task: `refreshed_today` tasks
/// whose status symbol is neither `/` nor `*`. Lane stamps are daily
/// review progress, not upkeep.
pub(crate) fn upkeep_today(rows: &[RowCtx], today: NaiveDate) -> u32 {
    let mut count = 0;
    for row in rows {
        if super::state::is_excluded_count_path(&row.task.path) {
            continue;
        }
        if read_freshness(&row.task.original_markdown, today).fresh
            != Some(today)
        {
            continue;
        }
        let symbol = row.task.status_symbol.chars().next().unwrap_or(' ');
        if symbol == '/' || symbol == '*' {
            continue;
        }
        count += 1;
    }
    count
}

/// Visibility for a PRE/POST checklist candidate from the all-task
/// scan: open status, not blocked, not hidden, not under
/// `_templates`/`_conflicts`, and not scheduled after today.
/// Recurring, canonical daily-note, and Today-linked rows stay in.
fn checklist_candidate_visible(row: &RowCtx, today: NaiveDate) -> bool {
    let status = row.task.status_symbol.chars().next().unwrap_or('\0');
    if !matches!(status, ' ' | '*' | '/' | '?') {
        return false;
    }
    if row.task.is_blocked {
        return false;
    }
    if row
        .task
        .tags
        .iter()
        .any(|tag| tag.to_ascii_lowercase().contains("#hide"))
    {
        return false;
    }
    if row.task.path.contains("_templates")
        || row.task.path.contains("_conflicts")
    {
        return false;
    }
    if row.task.scheduled.is_some_and(|date| date > today) {
        return false;
    }
    true
}

fn is_open_for_checklist_lint(task: &RichTask) -> bool {
    let symbol = task.status_symbol.chars().next().unwrap_or(' ');
    if matches!(symbol, 'x' | 'X' | '-') {
        return false;
    }
    task.status_type != "DONE" && task.status_type != "CANCELLED"
}

fn tag_has_exact(tags: &[String], needle: &str) -> bool {
    tags.iter().any(|tag| tag.eq_ignore_ascii_case(needle))
}

fn repeat_lacks_when_done(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let marker = "[repeat::";
    let Some(start) = lower.find(marker) else {
        return false;
    };
    let after = &lower[start + marker.len()..];
    let Some(end) = after.find(']') else {
        return false;
    };
    let value = after[..end].trim();
    !value.is_empty() && !value.contains("when done")
}

/// Checklist lints for one open task (`docs/freshness.md` §4).
fn checklist_lints(task: &RichTask) -> Vec<String> {
    if !is_open_for_checklist_lint(task) {
        return Vec::new();
    }
    let has_gtd = tag_has_exact(&task.tags, "#gtd");
    let has_pre = tag_has_exact(&task.tags, "#pre");
    let has_post = tag_has_exact(&task.tags, "#post");
    let mut lints = Vec::new();
    if (has_pre || has_post) && !has_gtd {
        lints.push("checklist_tag_incomplete".to_string());
    }
    if has_gtd && has_pre && has_post {
        lints.push("checklist_tag_conflict".to_string());
    }
    if has_gtd
        && (has_pre || has_post)
        && repeat_lacks_when_done(&task.original_markdown)
    {
        lints.push("checklist_repeat_not_when_done".to_string());
    }
    lints
}

/// Scan-side lint for an open recurring task with no occurrence
/// date (`docs/freshness.md` §4): recurring, no checklist tags, a
/// lane status, outside `_templates`/`_conflicts`, and no valid
/// `scheduled`, `due`, or `start`. The review walk cannot tell when
/// it comes due.
fn recurring_undated(task: &RichTask) -> Option<String> {
    if !task.is_recurring {
        return None;
    }
    if checklist_from_tags(&task.tags).is_some() {
        return None;
    }
    let status = task.status_symbol.chars().next().unwrap_or('\0');
    let is_todo = task.status_type == "TODO";
    super::state::lane_for_row(status, is_todo)?;
    if task.path.contains("_templates") || task.path.contains("_conflicts") {
        return None;
    }
    if task.scheduled.is_some() || task.due.is_some() || task.start.is_some() {
        return None;
    }
    Some("recurring_undated".to_string())
}

/// Scan-side lint for an open row whose `[repeat::]` the engine refuses
/// (`docs/freshness.md` §4). Keys off the raw field, because
/// `RichTask.is_recurring` is false for invalid rules.
fn recurring_invalid_rule(task: &RichTask) -> Option<String> {
    if !is_open_for_checklist_lint(task) {
        return None;
    }
    if !is_recurring_task_line(&task.original_markdown) {
        return None;
    }
    if task.path.contains("_templates") || task.path.contains("_conflicts") {
        return None;
    }
    let rule = repeat_rule_text(&task.original_markdown)?;
    match parse_rule(&rule) {
        Ok(_) => None,
        Err(_) => Some(rule),
    }
}

/// Scan-side lint for an open recurring row that still carries a
/// per-occurrence field the spawn strips (`docs/freshness.md` §4).
fn recurring_stale_fields(task: &RichTask) -> Option<Vec<&'static str>> {
    if !is_open_for_checklist_lint(task) {
        return None;
    }
    if !is_recurring_task_line(&task.original_markdown) {
        return None;
    }
    if task.path.contains("_templates") || task.path.contains("_conflicts") {
        return None;
    }
    let keys = present_fields(&task.original_markdown, RECURRING_STALE_FIELDS);
    (!keys.is_empty()).then_some(keys)
}

/// The first `[repeat::]` / `(repeat::)` value on `line`.
fn repeat_rule_text(line: &str) -> Option<String> {
    inline_fields(line, "repeat")
        .into_iter()
        .next()
        .map(|field| field.value)
}

/// Indent prefix of a source line, so adjacency compares authored depth.
fn line_indent(line: &str) -> &str {
    let trimmed_len = line.trim_start().len();
    &line[..line.len() - trimmed_len]
}

fn is_closed_status(task: &RichTask) -> bool {
    let symbol = task.status_symbol.chars().next().unwrap_or(' ');
    matches!(symbol, 'x' | 'X' | '-')
        || task.status_type == "DONE"
        || task.status_type == "CANCELLED"
}

fn close_date(line: &str) -> Option<chrono::NaiveDate> {
    let details = parse_details(line, TaskFormat::Dataview);
    details
        .done
        .as_ref()
        .and_then(|date| date.valid_date())
        .or_else(|| {
            details
                .cancelled
                .as_ref()
                .and_then(|date| date.valid_date())
        })
}

fn same_repeat_rule(left: &str, right: &str) -> bool {
    let (Some(left_rule), Some(right_rule)) =
        (repeat_rule_text(left), repeat_rule_text(right))
    else {
        return false;
    };
    match (parse_rule(&left_rule), parse_rule(&right_rule)) {
        (Ok(left_parsed), Ok(right_parsed)) => {
            left_parsed.canonical == right_parsed.canonical
        }
        _ => left_rule.eq_ignore_ascii_case(&right_rule),
    }
}

/// Direct reqs or named drawers (not Notes) under the task at 1-based
/// `line`, using the same classifier as the spawn planner.
fn has_traveling_recipe(
    contents: &str,
    line: u32,
    settings: &note_tasks::NoteTaskSettings,
) -> bool {
    let index = (line as usize).saturating_sub(1);
    let scan = note_tasks::scan(contents, settings);
    let Some(task) = scan.task_at(index) else {
        return false;
    };
    let block = TaskBlock::read(
        contents,
        task,
        &settings.global_filter,
        &settings.gmail_folder,
    );
    block.children.iter().any(|child| {
        child.zone == Zone::Reqs
            || (child.zone == Zone::Drawers && !child.is_notes_drawer())
    })
}

/// Bucket and confirmation date for one Ready-lane row, sharing
/// the single `RowCtx::freshness_row(true)` construction so
/// `note_ready` never duplicates it.
pub(crate) fn row_bucket(
    row: &RowCtx,
    today: NaiveDate,
    config: &FreshnessConfig,
) -> (Option<&'static str>, Option<NaiveDate>) {
    use super::state::bucket_for_state;
    let evaluated = evaluate(&row.freshness_row(true), today, config);
    (bucket_for_state(evaluated.state), evaluated.fresh)
}

/// Collect one warning per linted row over every task, in scan order.
pub(crate) fn collect_warnings(
    rows: &[RowCtx],
    today: NaiveDate,
    config: &FreshnessConfig,
    file_contents: &HashMap<String, String>,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    for row in rows {
        // The lane predicate is irrelevant to lints: evaluation
        // returns the line and note lints whatever the scope.
        let evaluated = evaluate(&row.freshness_row(true), today, config);
        for lint in &evaluated.lints {
            warnings.push(Warning {
                code: lint.clone(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: lint_message(lint),
            });
        }
        for lint in checklist_lints(&row.task) {
            warnings.push(Warning {
                code: lint.clone(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: lint_message(&lint),
            });
        }
        // An open checklist row carrying two or more names from its
        // kind's list walks in the earliest-listed stage; the rest is
        // a lint on the row (`docs/freshness.md` §4).
        if let Some(kind) = checklist_from_tags(&row.task.tags)
            && is_open_for_checklist_lint(&row.task)
            && let Some(winner) = conflict_winner(&row.task.tags, kind, config)
        {
            warnings.push(Warning {
                code: "checklist_stage_conflict".to_string(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: stage_conflict_message(&winner),
            });
        }
        if let Some(lint) = recurring_undated(&row.task) {
            warnings.push(Warning {
                code: lint.clone(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: lint_message(&lint),
            });
        }
        if let Some(rule) = recurring_invalid_rule(&row.task) {
            warnings.push(Warning {
                code: "recurring_invalid_rule".to_string(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: invalid_rule_message(&rule),
            });
        }
        if let Some(keys) = recurring_stale_fields(&row.task) {
            warnings.push(Warning {
                code: "recurring_stale_fields".to_string(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: stale_fields_message(&keys),
            });
        }
        // Birth and close minute companions on any task, open or closed
        // (`docs/task-instants.md` §Validity): one warning per invalid
        // key, `created_at` first.
        for issue in task_instants(&row.task.original_markdown).issues {
            warnings.push(Warning {
                code: issue.code.as_str().to_string(),
                path: row.task.path.clone(),
                line: Some(row.task.line),
                message: issue.message(),
            });
        }
    }
    warnings.extend(recurring_recipe_stranded(rows, file_contents));
    warnings
}

/// One `freshness_stages_invalid` diagnostic per rejected stage
/// list, beside the deprecation diagnostic in `collect_list`.
/// Only the rejected list is ignored; the other list and every
/// other freshness key still apply.
pub(crate) fn stage_list_warnings(
    config: &crate::native::config::FreshnessConfig,
    config_path: &str,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    for (key, problem) in [
        ("pre_stages", config.pre_stages_invalid.as_ref()),
        ("post_stages", config.post_stages_invalid.as_ref()),
    ] {
        if let Some(problem) = problem {
            warnings.push(Warning {
                code: "freshness_stages_invalid".to_string(),
                path: config_path.to_string(),
                line: None,
                message: stages_invalid_message(key, problem),
            });
        }
    }
    warnings
}

/// One `checklist_stage_unused` warning per configured stage with no
/// open member row, over every task like the other checklist lints.
pub(crate) fn unused_stage_warnings(
    rows: &[RowCtx],
    config: &crate::native::config::FreshnessConfig,
    config_path: &str,
) -> Vec<Warning> {
    let members: Vec<StageMember> = rows
        .iter()
        .map(|row| StageMember {
            kind: checklist_from_tags(&row.task.tags),
            open: is_open_for_checklist_lint(&row.task),
            tags: row.task.tags.clone(),
        })
        .collect();
    unused_stages(&members, config)
        .into_iter()
        .map(|(kind, stage)| Warning {
            code: "checklist_stage_unused".to_string(),
            path: config_path.to_string(),
            line: None,
            message: stage_unused_message(kind, &stage),
        })
        .collect()
}

/// Human text for a rejected stage list: names the key and the first
/// problem; the tier keeps file order while that list is ignored.
pub(crate) fn stages_invalid_message(key: &str, problem: &str) -> String {
    let tier = if key == "pre_stages" { "PRE" } else { "POST" };
    format!("freshness.{key} {problem}; list ignored, {tier} keeps file order")
}

/// Human text for a row carrying several stages: names the
/// earliest-listed winner.
pub(crate) fn stage_conflict_message(winner: &str) -> String {
    format!(
        "checklist row carries several stages; the earliest-listed ({winner}) wins"
    )
}

/// Human text for a stage with no open member row.
pub(crate) fn stage_unused_message(kind: ChecklistKind, stage: &str) -> String {
    let (tier, tag) = match kind {
        ChecklistKind::Pre => ("pre", "#pre"),
        ChecklistKind::Post => ("post", "#post"),
    };
    format!(
        "{tier} stage '{stage}' has no open #gtd {tag} row; check the tag or the list"
    )
}

/// Human text for each lint code in `docs/freshness.md`.
pub(crate) fn lint_message(code: &str) -> String {
    match code {
        "fresh_malformed" => {
            "fresh date is not a valid YYYY-MM-DD date; ignored".to_string()
        }
        "fresh_future" => {
            "fresh date is in the future; treated as never confirmed"
                .to_string()
        }
        "fresh_duplicate" => {
            "more than one fresh field; the latest valid one wins"
                .to_string()
        }
        "fresh_misplaced" => {
            "fresh, refresh, keeps, or unblocked sits inside the Tasks suffix; the next stamp repairs it"
                .to_string()
        }
        "unblocked_malformed" => {
            "unblocked date is not a valid YYYY-MM-DD date; ignored"
                .to_string()
        }
        "unblocked_duplicate" => {
            "more than one unblocked field; the latest valid one wins"
                .to_string()
        }
        "refresh_invalid" => {
            "refresh is not 1-365 days; falling through to the next level"
                .to_string()
        }
        "keeps_invalid" => {
            "keeps is not a decimal integer 1-999; ignored".to_string()
        }
        "keeps_duplicate" => {
            "more than one keeps field; the first valid one wins".to_string()
        }
        "task_refresh_invalid" => {
            "note task_refresh is not 1-365 days; falling through to config"
                .to_string()
        }
        "freshness_stale_daily_budget_deprecated" => {
            "freshness.stale_daily_budget is deprecated; use freshness.rotten_daily_budget"
                .to_string()
        }
        "today_link_unresolved" => {
            "a Today Task Link resolves to no countable task".to_string()
        }
        "checklist_tag_incomplete" => {
            "#pre or #post without #gtd; not a checklist member".to_string()
        }
        "checklist_tag_conflict" => {
            "#gtd #pre #post together; PRE wins".to_string()
        }
        "checklist_repeat_not_when_done" => {
            "checklist recurrence is missing 'when done'".to_string()
        }
        "recurring_undated" => {
            "recurring task has no scheduled, due, or start date; the review walk cannot tell when it comes due"
                .to_string()
        }
        "recurring_invalid_rule" => {
            "recurring rule is unsupported; the engine will refuse a close"
                .to_string()
        }
        "recurring_stale_fields" => {
            "open recurring task still carries per-occurrence fields the spawn strips; bob task tidy removes them"
                .to_string()
        }
        "recurring_recipe_stranded" => {
            "the recipe stayed on the closed occurrence; the open clone has none"
                .to_string()
        }
        other => format!("{other}: see docs/freshness.md"),
    }
}

fn invalid_rule_message(rule: &str) -> String {
    format!("unsupported recurrence rule: '{rule}'")
}

fn stale_fields_message(keys: &[&str]) -> String {
    format!(
        "open recurring task still carries {}; bob task tidy strips them",
        keys.join(", ")
    )
}

/// Report-only detector for a raw-click clone: an open and a closed
/// recurring row sit on adjacent lines at the same indent, share a
/// rule and normalized description, the open row's `created` equals
/// the closed row's close date, and the closed row still has reqs or
/// named drawers while the open row has none.
fn recurring_recipe_stranded(
    rows: &[RowCtx],
    file_contents: &HashMap<String, String>,
) -> Vec<Warning> {
    let mut by_path: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row.task.path.contains("_templates")
            || row.task.path.contains("_conflicts")
        {
            continue;
        }
        by_path
            .entry(row.task.path.as_str())
            .or_default()
            .push(index);
    }
    let settings = parse_tasks_settings(Path::new("tasks.json"), None);
    let mut warnings = Vec::new();
    for (path, indices) in by_path {
        let Some(contents) = file_contents.get(path) else {
            continue;
        };
        let mut ordered = indices;
        ordered.sort_by_key(|index| rows[*index].task.line);
        for pair in ordered.windows(2) {
            let left = &rows[pair[0]].task;
            let right = &rows[pair[1]].task;
            if right.line != left.line + 1 {
                continue;
            }
            if line_indent(&left.original_markdown)
                != line_indent(&right.original_markdown)
            {
                continue;
            }
            let (open, closed) = if is_open_for_checklist_lint(left)
                && is_closed_status(right)
            {
                (left, right)
            } else if is_open_for_checklist_lint(right)
                && is_closed_status(left)
            {
                (right, left)
            } else {
                continue;
            };
            if !is_recurring_task_line(&open.original_markdown)
                || !is_recurring_task_line(&closed.original_markdown)
            {
                continue;
            }
            if open.text != closed.text {
                continue;
            }
            if !same_repeat_rule(
                &open.original_markdown,
                &closed.original_markdown,
            ) {
                continue;
            }
            let Some(created) = open.created else {
                continue;
            };
            if close_date(&closed.original_markdown) != Some(created) {
                continue;
            }
            if has_traveling_recipe(contents, open.line, &settings) {
                continue;
            }
            if !has_traveling_recipe(contents, closed.line, &settings) {
                continue;
            }
            warnings.push(Warning {
                code: "recurring_recipe_stranded".to_string(),
                path: open.path.clone(),
                line: Some(open.line),
                message: format!(
                    "open line {} is a clone of closed line {}; the recipe (reqs or named drawers) stayed on the closed occurrence",
                    open.line, closed.line
                ),
            });
        }
    }
    warnings
}

/// A task is Today's when its block ID matches a ledger link, or —
/// for tasks without one — when its line does.
fn is_today_task(
    task: &RichTask,
    today_blocks: &BTreeSet<(String, String)>,
    today_lines: &BTreeSet<(String, u32)>,
) -> bool {
    if let Some(block_id) = &task.block_id
        && today_blocks.contains(&(task.path.clone(), block_id.clone()))
    {
        return true;
    }
    task.block_id.is_none()
        && today_lines.contains(&(task.path.clone(), task.line))
}

fn read_today(
    bob_dir: &Path,
    daily_relative: &str,
    contents: &str,
) -> TodayScan {
    let result = today_tasks(bob_dir, daily_relative, contents);
    let mut blocks = BTreeSet::new();
    let mut lines = BTreeSet::new();
    for task in &result.tasks {
        if !task.block_id.is_empty() {
            blocks.insert((task.path.clone(), task.block_id.clone()));
        }
        lines.insert((
            task.path.clone(),
            u32::try_from(task.line).unwrap_or(u32::MAX),
        ));
    }
    let warnings = result
        .warnings
        .iter()
        .map(|warning| Warning {
            code: warning.code.clone(),
            path: daily_relative.to_string(),
            line: warning.line.map(|line| line as u32),
            message: warning.message.clone(),
        })
        .collect();
    (blocks, lines, warnings)
}

/// The `task_refresh` that covers the tasks in `path`. An idea note's tasks
/// follow their owner's setting, never one written in the idea note.
fn task_note_refresh(
    resolver: &VaultLinkResolver,
    path: &str,
    file_contents: &HashMap<String, String>,
) -> Option<String> {
    let contents = &file_contents[path];
    let note = Path::new(path);
    let pairs = idea_notes::DiskPairs::new(resolver.root(), resolver);
    let Some(owner) = idea_notes::owner_of_text(&pairs, note, contents) else {
        return read_note_refresh(contents);
    };
    let owner_path = owner.to_string_lossy().replace('\\', "/");
    if let Some(contents) = file_contents.get(&owner_path) {
        return read_note_refresh(contents);
    }
    let contents = fs::read_to_string(resolver.root().join(owner)).ok()?;
    read_note_refresh(&contents)
}

fn read_note_refresh(contents: &str) -> Option<String> {
    let frontmatter = parse_frontmatter(contents)?;
    frontmatter_value(&frontmatter, "task_refresh")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn relative_path(path: &Path, bob_dir: &Path) -> String {
    path.strip_prefix(bob_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

fn dataview_message(error: &DataviewError) -> String {
    match error {
        DataviewError::TasksQuery { message }
        | DataviewError::NativeQuery { message }
        | DataviewError::DataviewQuery { message }
        | DataviewError::DataviewMissing { message } => message.clone(),
        DataviewError::NativeVaultRead { path, error } => {
            format!("read {}: {error}", path.display())
        }
        DataviewError::TasksSettingsRead { path, error } => {
            format!("read Tasks settings {}: {error}", path.display())
        }
        DataviewError::TasksSettingsParse { path, error } => {
            format!("parse Tasks settings {}: {error}", path.display())
        }
        other => format!("{other:?}"),
    }
}
