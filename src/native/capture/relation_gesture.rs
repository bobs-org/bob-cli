//! Crate-internal adapter around capture's whole-batch relation planner.
//!
//! Validates locators, synthesizes crate-internal typed relation items, and
//! plans them through `plan_with_pull_in_using` so source/target identities
//! never masquerade as capture route tokens. Serializes the public relation
//! rows and converts staged files plus original read guards into a guarded
//! `WritePlan` without changing planned bytes or writing anything.
//! `encode_relation_draft` remains for capture-compatible parity tests.

#![cfg_attr(not(test), allow(dead_code))]

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    agent_waits::{self, AgentStartJson},
    human_relation_explanation, human_relation_line, parse_pull_in_picks,
    plan_capture_batch_from_items, plan_with_pull_in_using,
    question_close::{gate_question_closes, question_close_lines},
    refuse_unconfirmed, BatchReadGuards, CaptureError, CaptureFailureKind,
    CaptureItemResult, CaptureKind, CaptureRequest, ParsedCaptureItem,
    ParsedCaptureText, ParsedDependencyTarget, ParsedDependencyTargetKind,
    ParsedRelation, PlannedCaptureBatch, RelationDirection, StagedTextFile,
    TaskToggleIntent,
};
use crate::native::capture_block_ids;
use crate::native::capture_dependency_tasks::{
    escape_quoted_note, needs_quoting,
};
use crate::native::collect_done;
use crate::native::questions::close::UnfiledCloses;
use crate::native::style::Styler;
use crate::native::task_complete::relation_successors::copy;
use crate::native::task_locator::TaskLocator;
use crate::native::task_relations::label::{
    normalize_relation_label, relation_label_quoted_form, LabelError,
};
use crate::native::task_status_hooks_write::{
    capture_optional, planned_write, CaptureError as WriteCaptureError,
    InputKind, InputSnapshot, WritePlan,
};
use crate::native::vault_links::{LinkResolution, NoteIndex};

/// Inputs for one crate-internal relate plan.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RelationGestureRequest<'a> {
    pub vault: &'a Path,
    pub sources: &'a [String],
    pub target: &'a str,
    pub label: Option<&'a str>,
    pub preview: bool,
    pub pull_in: Option<&'a str>,
}

/// Planned relate result: serialized capture rows plus a guarded write plan.
#[derive(Debug, Clone)]
pub(crate) struct PreparedRelationGesture {
    pub relation_updates: Vec<Value>,
    pub relation_cancels: Vec<Value>,
    pub relation_completes: Vec<Value>,
    pub merges: Vec<Value>,
    pub pull_in: Value,
    pub warnings: Vec<Value>,
    pub human: String,
    /// Questions a real run refuses to finish. Previews only.
    pub question_close: Option<Value>,
    pub close_after: Option<Value>,
    pub agent_starts: Vec<Value>,
    pub changed_paths: Vec<PathBuf>,
    pub write_plan: WritePlan,
}

/// Structured planning failures for the relate command.
#[derive(Debug)]
pub(crate) enum RelationGestureError {
    MissingBlockId { locator: String, message: String },
    InvalidBlockId { locator: String, message: String },
    InvalidNote { code: &'static str, message: String },
    InvalidLabel { message: String },
    StaleInput { message: String },
    Capture(CaptureError),
    Io(String),
}

impl RelationGestureError {
    pub(crate) fn is_retryable(&self) -> bool {
        match self {
            Self::StaleInput { .. } => true,
            Self::Capture(error) => {
                error.typed == Some(CaptureFailureKind::NoteChanged)
            }
            _ => false,
        }
    }

    pub(crate) fn code(&self) -> Option<&str> {
        match self {
            Self::MissingBlockId { .. } => Some("relate_missing_block_id"),
            Self::InvalidBlockId { .. } => Some("relate_invalid_block_id"),
            Self::InvalidNote { code, .. } => Some(*code),
            Self::InvalidLabel { .. } => Some("relate_invalid_label"),
            Self::StaleInput { .. } => Some("vault_changed"),
            Self::Capture(error) => error.code(),
            Self::Io(_) => None,
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::MissingBlockId { message, .. }
            | Self::InvalidBlockId { message, .. }
            | Self::InvalidNote { message, .. }
            | Self::InvalidLabel { message }
            | Self::StaleInput { message }
            | Self::Io(message) => message,
            Self::Capture(error) => error.message.as_str(),
        }
    }

    #[allow(dead_code)] // consumed by the relate command phase
    pub(crate) fn extra(
        &self,
    ) -> Option<&serde_json::Map<String, serde_json::Value>> {
        match self {
            Self::Capture(error) => error.extra(),
            _ => None,
        }
    }

    fn missing_block_id(locator: impl Into<String>) -> Self {
        let locator = locator.into();
        Self::MissingBlockId {
            message: format!(
                "`{locator}` is not a task locator; use note:block-id or [[note#^block-id]]"
            ),
            locator,
        }
    }

    fn invalid_block_id(locator: impl Into<String>, block_id: &str) -> Self {
        let locator = locator.into();
        Self::InvalidBlockId {
            message: format!(
                "`{locator}` has invalid block ID `{block_id}`; IDs may use only A-Z, a-z, 0-9, or '-'"
            ),
            locator,
        }
    }

    fn invalid_note(code: &'static str, message: impl Into<String>) -> Self {
        Self::InvalidNote {
            code,
            message: message.into(),
        }
    }

    fn stale(message: impl Into<String>) -> Self {
        Self::StaleInput {
            message: message.into(),
        }
    }

    fn io(message: impl Into<String>) -> Self {
        Self::Io(message.into())
    }
}

impl From<CaptureError> for RelationGestureError {
    fn from(error: CaptureError) -> Self {
        Self::Capture(error)
    }
}

/// Encode one relation-only capture draft for the given locators.
pub(crate) fn encode_relation_draft(
    sources: &[String],
    target: &str,
    label: Option<&str>,
) -> Result<String, RelationGestureError> {
    if sources.is_empty() {
        return Err(
            CaptureError::usage("relate needs at least one SOURCE").into()
        );
    }
    let target = parse_locator(target)?;
    let label = encode_label(label)?;
    let mut items = Vec::with_capacity(sources.len());
    for source in sources {
        let source = parse_locator(source)?;
        let mut item = format!(
            "@{}+{} ~{}:{}",
            encode_note(&source.note),
            source.block_id,
            encode_note(&target.note),
            target.block_id,
        );
        if let Some(label) = label.as_deref() {
            item.push_str(label);
        }
        items.push(item);
    }
    Ok(items.join("\n\n"))
}

/// Plan a relate gesture. Performs no writes, lock, sync, or commit.
pub(crate) fn prepare_relation_gesture(
    request: RelationGestureRequest<'_>,
) -> Result<PreparedRelationGesture, RelationGestureError> {
    prepare_after_plan(request, || {})
}

/// Plan, then run `after` before converting capture guards into a write plan.
pub(crate) fn prepare_after_plan(
    request: RelationGestureRequest<'_>,
    after: impl FnOnce(),
) -> Result<PreparedRelationGesture, RelationGestureError> {
    let items = typed_relation_items(
        request.vault,
        request.sources,
        request.target,
        request.label,
    )?;
    let mut capture = relation_capture_request(
        request.vault,
        String::new(),
        request.preview,
        request.pull_in,
    )?;
    let (mut batch, pull_in) = plan_with_pull_in_using(&mut capture, |req| {
        plan_capture_batch_from_items(req, items.clone())
    })?;
    if !request.preview
        && let Some(report) = batch.mail_close.as_ref()
    {
        refuse_unconfirmed(&capture, report)?;
    }
    let question_close = gate_question_closes(&capture, &batch)?;
    let agent_starts = agent_waits::find_agent_starts(&capture, &mut batch);
    let expected_scan = match batch.read_guards.scan_paths() {
        Some(paths) => paths.to_vec(),
        None => collect_done::link_repair_markdown_files(request.vault)
            .map_err(|error| {
                RelationGestureError::io(format!(
                    "scan vault {}: {error}",
                    request.vault.display()
                ))
            })?,
    };
    after();
    finish_prepared(
        request.vault,
        batch,
        pull_in,
        question_close,
        agent_starts,
        &expected_scan,
    )
}

fn parse_locator(raw: &str) -> Result<TaskLocator, RelationGestureError> {
    let locator = TaskLocator::parse(raw)
        .ok_or_else(|| RelationGestureError::missing_block_id(raw))?;
    if !capture_block_ids::is_valid_block_id('^', &locator.block_id) {
        return Err(RelationGestureError::invalid_block_id(
            raw,
            &locator.block_id,
        ));
    }
    Ok(locator)
}

fn typed_relation_items(
    vault: &Path,
    sources: &[String],
    target: &str,
    label: Option<&str>,
) -> Result<Vec<ParsedCaptureItem>, RelationGestureError> {
    if sources.is_empty() {
        return Err(
            CaptureError::usage("relate needs at least one SOURCE").into()
        );
    }
    let target_locator = parse_locator(target)?;
    reject_unsupported_note(&target_locator.note)?;
    let canonical_label = canonical_relation_label(label)?;
    let index = note_index(vault)?;
    let target_note = resolve_relation_note(&index, &target_locator.note)?;
    let mut items = Vec::with_capacity(sources.len());
    for (index_in_batch, source) in sources.iter().enumerate() {
        let source_locator = parse_locator(source)?;
        reject_unsupported_note(&source_locator.note)?;
        let source_route = resolve_relation_note(&index, &source_locator.note)?;
        items.push(typed_relation_item(
            index_in_batch,
            source_route,
            source_locator.block_id,
            target_note.clone(),
            target_locator.block_id.clone(),
            canonical_label.clone(),
        ));
    }
    Ok(items)
}

fn typed_relation_item(
    index: usize,
    source_route: String,
    source_id: String,
    target_note: String,
    target_id: String,
    label: Option<String>,
) -> ParsedCaptureItem {
    let quoted = needs_quoting(&target_note);
    let encoded_note = encode_note(&target_note);
    let mut raw = format!("~{encoded_note}:{target_id}");
    if let Some(label) = label.as_deref() {
        raw.push_str(&relation_label_quoted_form(label));
    }
    ParsedCaptureItem {
        index,
        start: 0,
        end: 0,
        line_start: 0,
        line_end: 0,
        parsed: ParsedCaptureText {
            body: String::new(),
            clip: None,
            route: Some(source_route.clone()),
            kind: CaptureKind::TaskToggle {
                block_id: source_id.clone(),
                intent: TaskToggleIntent::EnsureNext,
            },
            scheduled_offset: None,
            priority_level: None,
            fresh: None,
            task_tags: Vec::new(),
            snooze: None,
            sub_bullets: Vec::new(),
            dependencies: Vec::new(),
            blocked_tasks: Vec::new(),
            relations: vec![ParsedRelation {
                raw,
                direction: RelationDirection::To,
                note: target_note,
                block_id: target_id,
                quoted,
                hidden: false,
                label,
                draft_ref: None,
                home: None,
                span: None,
            }],
            dependency_target: Some(ParsedDependencyTarget {
                kind: ParsedDependencyTargetKind::ExistingTask,
                route: Some(source_route),
                block_id: Some(source_id),
                inherited: false,
            }),
            type_marker: None,
            merge_in: None,
            sase_block:
                crate::native::capture_language::SaseBlockIntent::NoEdit,
        },
        list: None,
        template_row: None,
        ref_source: None,
        fanout: None,
    }
}

fn canonical_relation_label(
    label: Option<&str>,
) -> Result<Option<String>, RelationGestureError> {
    let Some(raw) = label else {
        return Ok(None);
    };
    match normalize_relation_label(raw) {
        Ok(canonical) => Ok(Some(canonical)),
        Err(LabelError::Empty) => Ok(None),
        Err(error) => Err(RelationGestureError::InvalidLabel {
            message: format!(
                "invalid relation label `{raw}`: {}",
                error.as_str()
            ),
        }),
    }
}

fn note_index(vault: &Path) -> Result<NoteIndex, RelationGestureError> {
    let files =
        collect_done::link_repair_markdown_files(vault).map_err(|error| {
            RelationGestureError::io(format!(
                "scan vault {}: {error}",
                vault.display()
            ))
        })?;
    Ok(NoteIndex::from_paths(files.into_iter().filter_map(
        |path| path.strip_prefix(vault).ok().map(Path::to_path_buf),
    )))
}

fn resolve_relation_note(
    index: &NoteIndex,
    note: &str,
) -> Result<String, RelationGestureError> {
    match index.resolve_detailed(None, note) {
        LinkResolution::Found(path) => Ok(markdown_stem(&path)),
        LinkResolution::Ambiguous => Err(RelationGestureError::invalid_note(
            "ambiguous_note",
            format!("`{note}` matches more than one note"),
        )),
        LinkResolution::Missing => Ok(markdown_stem(Path::new(note))),
    }
}

fn markdown_stem(relative: &Path) -> String {
    let mut path = relative.to_path_buf();
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        path.set_extension("");
    }
    path.to_string_lossy().replace('\\', "/")
}

fn reject_unsupported_note(note: &str) -> Result<(), RelationGestureError> {
    if let Some(message) = unsupported_relation_note(note) {
        return Err(RelationGestureError::invalid_note(
            "relate_invalid_note",
            message,
        ));
    }
    Ok(())
}

fn unsupported_relation_note(note: &str) -> Option<String> {
    if note.is_empty() {
        return Some(
            "relation note is empty: use note:block-id or [[note#^block-id]]"
                .to_string(),
        );
    }
    if note.starts_with('/') {
        return Some(format!(
            "relation note '{note}' must be vault-relative, not absolute"
        ));
    }
    if note.contains('\\') {
        return Some(format!(
            "relation note '{note}' contains '\\', which is not allowed in the note component"
        ));
    }
    if note.contains('*') {
        return Some(format!(
            "relation note '{note}' contains '*', which is not allowed in the note component"
        ));
    }
    if note.contains('~') {
        return Some(format!(
            "relation note '{note}' contains '~', which is not allowed in the note component"
        ));
    }
    if note.contains('|') {
        return Some(format!(
            "relation note '{note}' contains '|', which is not allowed in the note component"
        ));
    }
    for component in note.split('/') {
        if component.is_empty() {
            return Some(format!(
                "relation note '{note}' has an empty path component"
            ));
        }
        if component == "." || component == ".." {
            return Some(format!(
                "relation note '{note}' must not contain '.' or '..'"
            ));
        }
    }
    None
}

fn encode_label(
    label: Option<&str>,
) -> Result<Option<String>, RelationGestureError> {
    let Some(raw) = label else {
        return Ok(None);
    };
    match normalize_relation_label(raw) {
        Ok(canonical) => Ok(Some(relation_label_quoted_form(&canonical))),
        Err(LabelError::Empty) => Ok(None),
        Err(error) => Err(RelationGestureError::InvalidLabel {
            message: format!(
                "invalid relation label `{raw}`: {}",
                error.as_str()
            ),
        }),
    }
}

fn encode_note(note: &str) -> String {
    if needs_quoting(note) {
        format!("\"{}\"", escape_quoted_note(note))
    } else {
        note.to_string()
    }
}

fn relation_capture_request(
    vault: &Path,
    draft: String,
    preview: bool,
    pull_in: Option<&str>,
) -> Result<CaptureRequest, RelationGestureError> {
    let pull_in = pull_in
        .map(parse_pull_in_picks)
        .transpose()
        .map_err(RelationGestureError::from)?;
    Ok(CaptureRequest {
        bob_dir: vault.to_path_buf(),
        dry_run: preview,
        copy_text: false,
        forced_clip: None,
        forced_destination_flags: Vec::new(),
        forced_route: None,
        forced_section: None,
        forced_sub_bullet_target: None,
        forced_drawer: None,
        inbox_routes: Vec::new(),
        move_in: None,
        mail_close: None,
        agent_todos: None,
        expect_clip_sha256: None,
        no_clip: true,
        no_ref: true,
        pull_in,
        jump_offer: None,
        complete_offers: Vec::new(),
        cancel_offers: Vec::new(),
        offer_verdicts: Vec::new(),
        carry: Vec::new(),
        refuse_override: false,
        require_inbox_route_choice: false,
        require_pull_in_choice: false,
        expect_past_windows: None,
        expect_took_zero: None,
        took: None,
        took_raw: None,
        argv: false,
        template_origin: None,
        raw_text: draft,
        req_choice: false,
        req_selection: None,
        gap_note: None,
        selection: crate::native::task_complete::SuccessorSelection::None,
    })
}

fn finish_prepared(
    vault: &Path,
    batch: PlannedCaptureBatch,
    pull_in: super::PullInJson,
    question_close: Option<UnfiledCloses>,
    agent_starts: Vec<AgentStartJson>,
    expected_scan: &[PathBuf],
) -> Result<PreparedRelationGesture, RelationGestureError> {
    let mut relation_updates = Vec::new();
    let mut relation_cancels = Vec::new();
    let mut relation_completes = Vec::new();
    let mut merges = Vec::new();
    let mut human_lines = Vec::new();
    for item in &batch.items {
        extend_json_array(
            &item.result,
            "relation_updates",
            &mut relation_updates,
        );
        extend_json_array(
            &item.result,
            "relation_cancels",
            &mut relation_cancels,
        );
        extend_json_array(
            &item.result,
            "relation_completes",
            &mut relation_completes,
        );
        extend_json_array(&item.result, "merges", &mut merges);
        render_item_human(&item.result, &mut human_lines);
    }
    render_offer_human(&batch, &mut human_lines);
    if let Some(report) = &batch.close_after {
        human_lines.push(format!("  {}", report.message));
    }
    if let Some(line) = agent_waits::unnamed_starts_line(
        agent_starts.len(),
        batch.items.iter().map(|item| &item.result),
    ) {
        human_lines.push(line);
    }
    if let Some(report) = &question_close {
        human_lines.extend(question_close_lines(report, &Styler::detect()));
    }
    let question_close = question_close
        .map(|report| serde_json::to_value(report).unwrap_or(Value::Null));
    let agent_starts = agent_starts
        .into_iter()
        .map(|start| serde_json::to_value(start).unwrap_or(Value::Null))
        .collect();
    let warnings = batch
        .warnings
        .iter()
        .map(|warning| serde_json::to_value(warning).unwrap_or(Value::Null))
        .collect();
    let pull_in = serde_json::to_value(&pull_in).unwrap_or(Value::Null);
    let changed_paths = batch
        .text_files
        .iter()
        .filter(|file| {
            !file.target_existed || file.original_target != file.updated_target
        })
        .map(|file| file.target.clone())
        .collect();
    let write_plan = write_plan_from_batch(
        vault,
        &batch.text_files,
        &batch.read_guards,
        expected_scan,
    )?;
    Ok(PreparedRelationGesture {
        relation_updates,
        relation_cancels,
        relation_completes,
        merges,
        pull_in,
        warnings,
        human: human_lines.join("\n"),
        question_close,
        close_after: batch.close_after.map(|report| serde_json::json!(report)),
        agent_starts,
        changed_paths,
        write_plan,
    })
}

fn render_offer_human(batch: &PlannedCaptureBatch, lines: &mut Vec<String>) {
    let dry_run = batch.items.first().is_some_and(|item| item.result.dry_run);
    let mut offers = batch
        .items
        .iter()
        .flat_map(|item| super::all_offer_rows(&item.result))
        .filter(|row| row.offer.is_some())
        .collect::<Vec<_>>();
    offers.sort_by_key(|row| {
        row.offer
            .as_ref()
            .map(|offer| offer.n)
            .unwrap_or(usize::MAX)
    });
    for row in offers {
        let Some(offer) = row.offer.as_ref() else {
            continue;
        };
        let action = if row.link.is_some() {
            if dry_run {
                "would link"
            } else {
                "linked"
            }
        } else {
            "not linked"
        };
        let text = if row.text.is_empty() {
            String::new()
        } else {
            format!(" “{}”", row.text)
        };
        let reason = row
            .not_linked
            .as_deref()
            .map(|reason| format!(" · {reason}"))
            .unwrap_or_default();
        lines.push(format!(
            "  offer {}  {action}{text}  {}#^{}{}",
            offer.n, row.note_path, row.block_id, reason
        ));
    }
}

fn extend_json_array(
    item: &CaptureItemResult,
    key: &str,
    dest: &mut Vec<Value>,
) {
    let Ok(Value::Object(map)) = serde_json::to_value(item) else {
        return;
    };
    if let Some(Value::Array(rows)) = map.get(key) {
        dest.extend(rows.iter().cloned());
    }
}

fn render_item_human(item: &CaptureItemResult, lines: &mut Vec<String>) {
    for update in &item.relation_updates {
        lines.push(format!(
            "  {}",
            human_relation_line(item.dry_run, update, None)
        ));
        if let Some(line) = human_relation_explanation(update) {
            lines.push(format!("  {line}"));
        }
    }
    for cancel in &item.relation_cancels {
        lines.push(format!("  {}", cancel.message));
        if let Some(dependents) = cancel.dependents.as_ref() {
            render_dependents(&cancel.target.text, dependents, lines);
        }
    }
    for complete in &item.relation_completes {
        lines.push(format!(
            "  {}{}",
            complete.message,
            copy::starts_agents(complete.task_complete.starts_agents)
        ));
        if let Some(dependents) = complete.dependents.as_ref() {
            render_dependents(&complete.target.text, dependents, lines);
        }
    }
    for merge in &item.relation_merge_output.merges {
        lines.push(format!("  {}", merge.message));
    }
}

fn render_dependents(
    target_text: &str,
    dependents: &super::RelationDependentsJson,
    lines: &mut Vec<String>,
) {
    if dependents.target_verdict != "accepts" && !dependents.stayed.is_empty() {
        let (status, is_event) = match dependents.target_verdict {
            "closed" => ("Done", false),
            "archived" => ("Archived", false),
            "event_task" => ("", true),
            "read_only" => ("read-only", false),
            _ => ("", false),
        };
        if dependents.target_verdict != "accepts"
            && matches!(
                dependents.target_verdict,
                "closed" | "archived" | "event_task" | "read_only"
            )
        {
            lines.push(format!(
                "    {}",
                super::relations_dependents::target_unavailable_caveat(
                    target_text,
                    status,
                    dependents.stayed.len(),
                    is_event,
                )
            ));
        }
    }
    for moved in &dependents.moved {
        lines.push(format!("    {}", moved.message));
    }
    for stayed in &dependents.stayed {
        lines.push(format!("    {}", stayed.message));
    }
}

pub(super) fn write_plan_from_batch(
    vault: &Path,
    text_files: &[StagedTextFile],
    read_guards: &BatchReadGuards,
    expected_scan: &[PathBuf],
) -> Result<WritePlan, RelationGestureError> {
    let mut current =
        collect_done::link_repair_markdown_files(vault).map_err(|error| {
            RelationGestureError::io(format!(
                "scan vault {}: {error}",
                vault.display()
            ))
        })?;
    current.sort();
    let mut expected = expected_scan.to_vec();
    expected.sort();
    if current != expected {
        return Err(RelationGestureError::stale(
            "vault Markdown membership changed after planning",
        ));
    }

    let mut inputs_by_path: BTreeMap<PathBuf, InputSnapshot> = BTreeMap::new();
    let mut outputs = Vec::with_capacity(text_files.len());
    for file in text_files {
        let snapshot = snapshot_matching(
            &file.target,
            file.target_existed
                .then_some(file.original_target.as_bytes()),
        )?;
        outputs.push(
            planned_write(
                file.target.clone(),
                &snapshot,
                file.updated_target.as_bytes().to_vec(),
                false,
            )
            .map_err(map_write_error)?,
        );
        inputs_by_path.insert(file.target.clone(), snapshot);
    }
    for (path, expected) in read_guards.files() {
        let snapshot = snapshot_matching(
            path,
            expected.as_ref().map(|text| text.as_bytes()),
        )?;
        inputs_by_path.entry(path.clone()).or_insert(snapshot);
    }

    Ok(WritePlan {
        vault_path: vault.to_path_buf(),
        vault_canonical: vault
            .canonicalize()
            .unwrap_or_else(|_| vault.to_path_buf()),
        inputs: inputs_by_path.into_values().collect(),
        scan_paths: expected,
        outputs,
    })
}

fn snapshot_matching(
    path: &Path,
    expected: Option<&[u8]>,
) -> Result<InputSnapshot, RelationGestureError> {
    let snapshot =
        capture_optional(path, input_kind(path)).map_err(map_write_error)?;
    match (expected, snapshot.bytes()) {
        (None, None) => Ok(snapshot),
        (Some(expected), Some(bytes)) if bytes == expected => Ok(snapshot),
        (None, Some(_)) => Err(RelationGestureError::stale(format!(
            "read input {} appeared on disk after planning",
            path.display()
        ))),
        (Some(_), None) => Err(RelationGestureError::stale(format!(
            "read input {} disappeared after planning",
            path.display()
        ))),
        (Some(_), Some(_)) => Err(RelationGestureError::stale(format!(
            "read input {} changed on disk after planning",
            path.display()
        ))),
    }
}

fn input_kind(path: &Path) -> InputKind {
    if path.file_name().is_some_and(|name| name == "data.json") {
        InputKind::TasksSettings
    } else if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext == "yml" || ext == "yaml")
    {
        InputKind::Config
    } else {
        InputKind::Note
    }
}

fn map_write_error(error: WriteCaptureError) -> RelationGestureError {
    match error {
        WriteCaptureError::Unstable(_) | WriteCaptureError::NotFound(_) => {
            RelationGestureError::stale(error.message())
        }
        WriteCaptureError::InvalidUtf8(_)
        | WriteCaptureError::Unsupported { .. }
        | WriteCaptureError::Io { .. } => {
            RelationGestureError::io(error.message())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::capture::plan_with_pull_in;
    use crate::native::capture_language::{
        parse_capture_draft_with_options_coded, CaptureKind,
        CaptureParseOptions, ParsedDependencyTargetKind,
    };
    use crate::native::env::TestEnvGuard;
    use crate::native::pref_journal;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::fs;

    const NOW: &str = "2026-10-14 10:20:00";
    const MAIL_NOW: &str = "2026-11-24 12:00:00";
    const TASK_SETTINGS: &str = concat!(
        "{\"globalFilter\":\"#task\",\"taskFormat\":\"dataview\",",
        "\"statusSettings\":{\"coreStatuses\":[",
        "{\"symbol\":\" \",\"name\":\"Todo\",\"nextStatusSymbol\":\"x\",\"availableAsCommand\":true,\"type\":\"TODO\"},",
        "{\"symbol\":\"x\",\"name\":\"Done\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"DONE\"}],",
        "\"customStatuses\":[",
        "{\"symbol\":\"?\",\"name\":\"Blocked\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"ON_HOLD\"},",
        "{\"symbol\":\"-\",\"name\":\"Canceled\",\"nextStatusSymbol\":\" \",\"availableAsCommand\":true,\"type\":\"CANCELLED\"}]}}"
    );
    const MAIL: &str = concat!(
        "---\n",
        "type: \"[[mail]]\"\n",
        "content: untrusted-email\n",
        "gmail_thread_id: 1a0b9eb2cc26ab96\n",
        "title: Yogi - Senior SWE - Technical Screen\n",
        "who: Derrick Blakely\n",
        "turn: yours\n",
        "turn_since: 2026-11-23T12:00:00\n",
        "gmail_url: https://mail.google.com/mail/u/0/#inbox/FMfcgzQhWTsNRgxMhQNwhZDfgqwXpPsx\n",
        "---\n",
        "Private synthetic body\n",
    );

    struct Vault {
        _dir: tempfile::TempDir,
        path: PathBuf,
        _env: TestEnvGuard,
    }

    impl Vault {
        fn new(config: &str) -> Self {
            Self::with_now(config, NOW)
        }

        fn with_now(config: &str, now: &str) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().to_path_buf();
            fs::write(path.join("day.md"), "## Pomodoros\n")
                .expect("write day");
            let settings = path.join(".obsidian/plugins/obsidian-tasks-plugin");
            fs::create_dir_all(&settings).expect("task settings");
            fs::write(settings.join("data.json"), TASK_SETTINGS)
                .expect("write task settings");
            let config_path = path.join("config.yml");
            fs::write(&config_path, config).expect("write config");
            let day = path.join("day.md");
            let env = TestEnvGuard::set(&[
                ("BOB_DAY_FILE", Some(day.as_os_str())),
                ("BOB_NOW", Some(OsStr::new(now))),
                ("BOB_CONFIG_FILE", Some(config_path.as_os_str())),
            ]);
            Self {
                _dir: dir,
                path,
                _env: env,
            }
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.path.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(path, contents).expect("write note");
        }

        fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
            snapshot_tree(&self.path)
        }

        fn request<'a>(
            &'a self,
            sources: &'a [String],
            target: &'a str,
            label: Option<&'a str>,
            preview: bool,
            pull_in: Option<&'a str>,
        ) -> RelationGestureRequest<'a> {
            RelationGestureRequest {
                vault: &self.path,
                sources,
                target,
                label,
                preview,
                pull_in,
            }
        }
    }

    fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).expect("read dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    walk(&path, files);
                } else if path.is_file() {
                    files.insert(
                        path.clone(),
                        fs::read(&path).expect("read file"),
                    );
                }
            }
        }
        walk(root, &mut files);
        files
    }

    fn parse_draft(
        draft: &str,
    ) -> crate::native::capture_language::ParsedCaptureDraft {
        parse_capture_draft_with_options_coded(
            draft,
            None,
            None,
            &CaptureParseOptions::routing_off(),
        )
        .expect("draft parses")
    }

    fn capture_plan(
        vault: &Path,
        draft: &str,
        preview: bool,
        pull_in: Option<&str>,
    ) -> (PlannedCaptureBatch, Value) {
        let mut request = relation_capture_request(
            vault,
            draft.to_string(),
            preview,
            pull_in,
        )
        .expect("capture request");
        let (batch, pull_in) =
            plan_with_pull_in(&mut request, None).expect("capture plans");
        let pull_in = serde_json::to_value(&pull_in).expect("pull_in json");
        (batch, pull_in)
    }

    fn serialized_rows(
        batch: &PlannedCaptureBatch,
    ) -> (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) {
        let mut updates = Vec::new();
        let mut cancels = Vec::new();
        let mut completes = Vec::new();
        let mut merges = Vec::new();
        for item in &batch.items {
            extend_json_array(&item.result, "relation_updates", &mut updates);
            extend_json_array(&item.result, "relation_cancels", &mut cancels);
            extend_json_array(
                &item.result,
                "relation_completes",
                &mut completes,
            );
            extend_json_array(&item.result, "merges", &mut merges);
        }
        (updates, cancels, completes, merges)
    }

    fn assert_parity(
        prepared: &PreparedRelationGesture,
        batch: &PlannedCaptureBatch,
        pull_in: &Value,
    ) {
        let (updates, cancels, completes, merges) = serialized_rows(batch);
        assert_eq!(prepared.relation_updates, updates);
        assert_eq!(prepared.relation_cancels, cancels);
        assert_eq!(prepared.relation_completes, completes);
        assert_eq!(prepared.merges, merges);
        assert_eq!(&prepared.pull_in, pull_in);
        assert_eq!(prepared.write_plan.outputs.len(), batch.text_files.len());
        for (output, file) in
            prepared.write_plan.outputs.iter().zip(&batch.text_files)
        {
            assert_eq!(output.path, file.target);
            assert_eq!(
                output.proposed_bytes.as_deref(),
                Some(file.updated_target.as_bytes())
            );
            assert!(!output.structural_regrouping);
            if file.target_existed {
                assert!(!output.is_create());
                assert_eq!(
                    output.original_bytes(),
                    file.original_target.as_bytes()
                );
            } else {
                assert!(output.is_create());
            }
        }
        assert!(!prepared.write_plan.scan_paths.is_empty());
    }

    fn plain_config() -> &'static str {
        "relations: {}\n"
    }

    fn moving_cancel_config() -> &'static str {
        "relations:\n  cancel_labels:\n    - {label: superseded by, dependents: move}\n"
    }

    fn free_cancel_config() -> &'static str {
        "relations:\n  cancel_labels:\n    - duplicate of\n"
    }

    fn moving_complete_config() -> &'static str {
        "relations:\n  complete_labels:\n    - {label: implemented by, dependents: move}\n"
    }

    fn free_complete_config() -> &'static str {
        "relations:\n  complete_labels:\n    - implemented by\n"
    }

    fn merge_config() -> &'static str {
        "relations:\n  merge_labels: [merged into]\n"
    }

    #[test]
    fn encoder_round_trips_simple_and_quoted_targets() {
        let draft = encode_relation_draft(
            &["a:source".to_string()],
            "z:target",
            Some("follow-up of"),
        )
        .expect("encode");
        assert_eq!(draft, "@a+source ~z:target|\"follow-up of\"");
        let parsed = parse_draft(&draft);
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0].parsed;
        assert!(item.body.is_empty());
        assert!(item.sub_bullets.is_empty());
        assert!(matches!(item.kind, CaptureKind::TaskToggle { .. }));
        assert_eq!(
            item.dependency_target.as_ref().map(|target| target.kind),
            Some(ParsedDependencyTargetKind::ExistingTask)
        );
        assert_eq!(item.relations.len(), 1);
        assert_eq!(item.relations[0].note, "z");
        assert_eq!(item.relations[0].block_id, "target");
        assert_eq!(item.relations[0].label.as_deref(), Some("follow-up of"));
        assert!(!item.relations[0].hidden);

        let quoted = encode_relation_draft(
            &["work:src".to_string()],
            "My Note:tid",
            Some("starts after"),
        )
        .expect("encode quoted target");
        assert_eq!(quoted, "@work+src ~\"My Note\":tid|\"starts after\"");
        let parsed = parse_draft(&quoted);
        assert_eq!(parsed.items[0].parsed.relations[0].note, "My Note");
        assert!(parsed.items[0].parsed.relations[0].quoted);
        assert!(!parsed.items[0].parsed.relations[0].hidden);
    }

    #[test]
    fn encoder_quotes_spaces_backslashes_quotes_and_unicode() {
        let spaced = encode_relation_draft(
            &["My Source:src".to_string()],
            r#"Note "A"\B:tid"#,
            Some("café link"),
        )
        .expect("encode");
        assert_eq!(
            spaced,
            r#"@"My Source"+src ~"Note \"A\"\\B":tid|"café link""#
        );
        assert!(!spaced.contains("||"));
        assert!(!spaced.contains('!'));
        assert!(!spaced.contains(" :"));

        let unicode_target =
            encode_relation_draft(&["a:s".to_string()], "café:tid", Some("42"))
                .expect("encode unicode target");
        assert_eq!(unicode_target, "@a+s ~café:tid|42");
        let parsed = parse_draft(&unicode_target);
        assert_eq!(parsed.items[0].parsed.relations[0].note, "café");
        assert_eq!(
            parsed.items[0].parsed.relations[0].label.as_deref(),
            Some("42")
        );
    }

    #[test]
    fn encoder_omits_empty_label_and_separates_sources() {
        let draft = encode_relation_draft(
            &["a:one".to_string(), "[[b#^two]]".to_string()],
            "z:target",
            Some("   "),
        )
        .expect("encode");
        assert_eq!(draft, "@a+one ~z:target\n\n@b+two ~z:target");
        let parsed = parse_draft(&draft);
        assert_eq!(parsed.items.len(), 2);
        assert!(parsed.items[0].parsed.relations[0].label.is_none());
        assert!(parsed.items[1].parsed.relations[0].label.is_none());
    }

    #[test]
    fn encoder_refuses_missing_ids_and_illegal_labels() {
        let error = encode_relation_draft(&["inbox".to_string()], "z:t", None)
            .expect_err("id-less source");
        assert_eq!(error.code(), Some("relate_missing_block_id"));
        match &error {
            RelationGestureError::MissingBlockId { locator, .. } => {
                assert_eq!(locator, "inbox");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!error.is_retryable());

        let error =
            encode_relation_draft(&["a:s".to_string()], "[[note]]", None)
                .expect_err("id-less target");
        assert_eq!(error.code(), Some("relate_missing_block_id"));

        let error = encode_relation_draft(
            &["a:s".to_string()],
            "z:t",
            Some("bad|label"),
        )
        .expect_err("illegal label");
        assert_eq!(error.code(), Some("relate_invalid_label"));
        assert!(error.message().contains("bad|label"));
    }

    #[test]
    fn encoder_refuses_empty_sources() {
        let error = encode_relation_draft(&[], "z:t", None).expect_err("empty");
        match error {
            RelationGestureError::Capture(capture) => {
                assert!(capture.message.contains("at least one SOURCE"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn invalid_block_ids_refuse_without_writes_or_label_effects() {
        let vault = Vault::new(free_cancel_config());
        vault.write("target.md", "- [ ] #task Target ^tgt\n");
        vault.write("source.md", "- [ ] #task Source ^src1\n");
        let before = vault.snapshot();
        let suffixes = ["|duplicate", "||duplicate", "!x", "=x", "|other"];
        for suffix in suffixes {
            for locator in [
                format!("target:tgt{suffix}"),
                format!("[[target#^tgt{suffix}]]"),
                format!("source:src1{suffix}"),
                format!("[[source#^src1{suffix}]]"),
            ] {
                let sources = if locator.contains("source") {
                    vec![locator.clone()]
                } else {
                    vec!["source:src1".to_string()]
                };
                let target = if locator.contains("target") {
                    locator.as_str()
                } else {
                    "target:tgt"
                };
                let error = prepare_relation_gesture(
                    vault.request(&sources, target, None, true, None),
                )
                .expect_err(&format!("invalid locator {locator}"));
                assert_eq!(
                    error.code(),
                    Some("relate_invalid_block_id"),
                    "{locator}: {}",
                    error.message()
                );
                match &error {
                    RelationGestureError::InvalidBlockId {
                        locator: got,
                        ..
                    } => {
                        assert_eq!(got, &locator, "{locator}");
                    }
                    other => panic!("{locator}: unexpected {other:?}"),
                }
                assert_no_writes(&vault, &before);
            }
        }
    }

    #[test]
    fn unsupported_note_characters_refuse_without_writes() {
        let vault = Vault::new(plain_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let before = vault.snapshot();
        for (sources, target) in [
            (vec!["foo\\bar:src".to_string()], "z:target"),
            (vec!["a:source".to_string()], "star*note:target"),
            (vec!["a:source".to_string()], "/abs:target"),
            (vec!["a:source".to_string()], "foo/../z:target"),
            (vec!["a:source".to_string()], "foo~bar:target"),
            (vec!["pipe|note:source".to_string()], "z:target"),
        ] {
            let error = prepare_relation_gesture(
                vault.request(&sources, target, None, true, None),
            )
            .expect_err("unsupported note");
            assert_eq!(error.code(), Some("relate_invalid_note"));
            assert_no_writes(&vault, &before);
        }
    }

    #[test]
    fn capture_compatible_names_match_an_independently_authored_draft() {
        let vault = Vault::new(plain_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let sources = vec!["a:source".to_string()];
        let prepared = prepare_relation_gesture(
            vault.request(&sources, "z:target", None, true, None),
        )
        .expect("plain plans");
        let (batch, pull_in) =
            capture_plan(&vault.path, "@a+source ~z:target", true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert_eq!(prepared.relation_updates.len(), 1);
        assert_eq!(prepared.relation_updates[0]["action"], "added");
        assert_eq!(batch.items.len(), 1);
    }

    #[test]
    fn general_source_names_resolve_through_the_typed_planner() {
        let vault = Vault::new(plain_config());
        let area = |title: &str, id: &str| {
            format!("---\ntype: [[area]]\n---\n\n- [ ] #task {title} ^{id}\n")
        };
        vault.write("My Source.md", &area("Spaced", "src1"));
        vault.write("a+b.md", &area("Plus", "src2"));
        vault.write("café.md", &area("Unicode", "src3"));
        vault.write("projects/nested.md", &area("Nested", "src4"));
        vault.write("stem.md", &area("Suffixed", "src5"));
        vault.write("z.md", &area("Target", "target"));

        let cases = [
            ("My Source:src1", "src1", "My Source.md"),
            ("a+b:src2", "src2", "a+b.md"),
            ("café:src3", "src3", "café.md"),
            ("projects/nested:src4", "src4", "projects/nested.md"),
            ("nested:src4", "src4", "projects/nested.md"),
            ("stem.md:src5", "src5", "stem.md"),
            ("[[My Source#^src1]]", "src1", "My Source.md"),
        ];
        for (locator, block_id, note) in cases {
            let sources = vec![locator.to_string()];
            let prepared = prepare_relation_gesture(
                vault.request(&sources, "z:target", None, true, None),
            )
            .expect(locator);
            assert_eq!(prepared.relation_updates.len(), 1, "{locator}");
            assert_eq!(
                prepared.relation_updates[0]["action"], "added",
                "{locator}"
            );
            assert_eq!(
                prepared.relation_updates[0]["source"]["block_id"], block_id,
                "{locator}"
            );
            assert!(
                prepared
                    .changed_paths
                    .iter()
                    .any(|path| path.ends_with(note)),
                "{locator} should write {note}: {:?}",
                prepared.changed_paths
            );
            assert!(prepared.relation_cancels.is_empty(), "{locator}");
            assert!(prepared.relation_completes.is_empty(), "{locator}");
        }
    }

    fn assert_no_writes(vault: &Vault, before: &BTreeMap<PathBuf, Vec<u8>>) {
        assert_eq!(vault.snapshot(), *before, "prepare must not write");
    }

    #[test]
    fn plain_relation_matches_capture_and_writes_nothing() {
        let vault = Vault::new(plain_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        vault.write("readonly.md", "scanned note\n");
        let before = vault.snapshot();
        let sources = vec!["a:source".to_string()];
        let request = vault.request(&sources, "z:target", None, true, None);
        let prepared = prepare_relation_gesture(request).expect("plain plans");
        assert_no_writes(&vault, &before);
        let draft =
            encode_relation_draft(&sources, "z:target", None).expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert_eq!(prepared.relation_updates[0]["action"], "added");
        assert!(prepared.human.contains("would link to"));
        assert!(!prepared.write_plan.scan_paths.is_empty());
        assert!(prepared
            .changed_paths
            .iter()
            .any(|path| path.ends_with("a.md")));
        let _ = &prepared.warnings;
    }

    #[test]
    fn relabel_and_unchanged_match_capture() {
        let vault = Vault::new(plain_config());
        crate::native::capture::tests::describe_labels(
            &vault.path,
            &["follow-up of"],
        );
        vault.write(
            "a.md",
            concat!(
                "- [ ] #task Source ^source\n",
                "  - 🪢 **LINKS:** [[z#^target]]\n",
            ),
        );
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let sources = vec!["a:source".to_string()];
        let unchanged = prepare_relation_gesture(
            vault.request(&sources, "z:target", None, true, None),
        )
        .expect("unchanged");
        assert_eq!(unchanged.relation_updates[0]["action"], "unchanged");

        let relabel = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("follow-up of"),
            true,
            None,
        ))
        .expect("relabel");
        assert_eq!(relabel.relation_updates[0]["action"], "relabeled");
        assert_eq!(relabel.relation_updates[0]["label"], "follow-up of");
    }

    fn write_dependent_triple(vault: &Vault, same_note: bool) {
        if same_note {
            vault.write(
                "work.md",
                concat!(
                    "- [ ] #task Replacement [id:: target] ^target\n",
                    "- [ ] #task Source [id:: source] ^source\n",
                    "  - 🧱 **BLOCKS:** [[#^dependent]]\n",
                    "- [?] #task Dependent [dependsOn:: source] [id:: dependent] ^dependent\n",
                    "  - ⛓️ **DEPENDS ON:** [[#^source]]\n",
                ),
            );
        } else {
            vault.write(
                "a.md",
                "- [ ] #task Source [id:: source] ^source\n  - 🧱 **BLOCKS:** [[dependent#^dependent]]\n",
            );
            vault.write(
                "z.md",
                "- [ ] #task Replacement [id:: target] ^target\n",
            );
            vault.write(
                "dependent.md",
                "- [?] #task Dependent [dependsOn:: source] [id:: dependent] ^dependent\n  - ⛓️ **DEPENDS ON:** [[a#^source]]\n",
            );
        }
        vault.write("readonly.md", "A scanned note.\n");
    }

    #[test]
    fn moving_cancel_orders_target_dependent_source() {
        for same_note in [false, true] {
            let vault = Vault::new(moving_cancel_config());
            write_dependent_triple(&vault, same_note);
            let before = vault.snapshot();
            let (sources, target) = if same_note {
                (vec!["work:source".to_string()], "work:target")
            } else {
                (vec!["a:source".to_string()], "z:target")
            };
            let prepared = prepare_relation_gesture(vault.request(
                &sources,
                target,
                Some("superseded by"),
                true,
                None,
            ))
            .expect("moving cancel");
            assert_no_writes(&vault, &before);
            let draft =
                encode_relation_draft(&sources, target, Some("superseded by"))
                    .expect("encode");
            let (batch, pull_in) =
                capture_plan(&vault.path, &draft, true, None);
            assert_parity(&prepared, &batch, &pull_in);
            assert!(!prepared.relation_cancels.is_empty());
            let paths: Vec<&PathBuf> = prepared
                .write_plan
                .outputs
                .iter()
                .map(|output| &output.path)
                .collect();
            if same_note {
                assert_eq!(paths.len(), 1);
            } else {
                let target_at = paths
                    .iter()
                    .position(|path| path.ends_with("z.md"))
                    .expect("target");
                let dependent_at = paths
                    .iter()
                    .position(|path| path.ends_with("dependent.md"))
                    .expect("dependent");
                let source_at = paths
                    .iter()
                    .position(|path| path.ends_with("a.md"))
                    .expect("source");
                assert!(target_at < dependent_at && dependent_at < source_at);
            }
            assert!(
                prepared
                    .pull_in
                    .get("groups")
                    .and_then(Value::as_array)
                    .map(|groups| {
                        !groups.iter().any(|group| {
                            group
                                .get("rows")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .any(|row| {
                                    row.get("block_id")
                                        == Some(&json!("dependent"))
                                })
                        })
                    })
                    .unwrap_or(true),
                "moved dependent must not be offered: {}",
                prepared.pull_in
            );
        }
    }

    #[test]
    fn free_cancel_and_complete_match_capture() {
        let vault = Vault::new(free_cancel_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let sources = vec!["a:source".to_string()];
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("duplicate of"),
            true,
            None,
        ))
        .expect("free cancel");
        let draft =
            encode_relation_draft(&sources, "z:target", Some("duplicate of"))
                .expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert!(!prepared.relation_cancels.is_empty());

        let vault = Vault::new(free_complete_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("implemented by"),
            true,
            None,
        ))
        .expect("free complete");
        let draft =
            encode_relation_draft(&sources, "z:target", Some("implemented by"))
                .expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert!(!prepared.relation_completes.is_empty());
    }

    #[test]
    fn moving_complete_matches_capture() {
        let vault = Vault::new(moving_complete_config());
        write_dependent_triple(&vault, false);
        let sources = vec!["a:source".to_string()];
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("implemented by"),
            true,
            None,
        ))
        .expect("moving complete");
        let draft =
            encode_relation_draft(&sources, "z:target", Some("implemented by"))
                .expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert!(!prepared.relation_completes.is_empty());
    }

    #[test]
    fn merge_label_matches_capture() {
        let vault = Vault::new(merge_config());
        vault.write("source.md", "- [ ] #task Source ^src\n\t- source note\n");
        vault.write(
            "target.md",
            "- [ ] #task Target ^target\n\t- target note\n",
        );
        let sources = vec!["source:src".to_string()];
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "target:target",
            Some("merged into"),
            true,
            None,
        ))
        .expect("merge");
        let draft = encode_relation_draft(
            &sources,
            "target:target",
            Some("merged into"),
        )
        .expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert_eq!(prepared.merges[0]["outcome"], "merged");
        assert!(
            prepared.human.contains("merge") || !prepared.merges.is_empty()
        );
    }

    #[test]
    fn hidden_moving_label_still_applies_configured_effects() {
        let vault = Vault::new(moving_cancel_config());
        write_dependent_triple(&vault, false);
        let host = pref_journal::host_label();
        let journal = vault
            .path
            .join(".bob/relations")
            .join(format!("{host}.jsonl"));
        fs::create_dir_all(journal.parent().expect("journal dir"))
            .expect("create journal");
        fs::write(
            &journal,
            format!(
                "{{\"v\":1,\"ts\":\"2026-10-24T09:41:07Z\",\"host\":\"{host}\",\"kind\":\"relation_label.hide\",\"key\":\"superseded by\",\"name\":\"superseded by\",\"via\":\"test\"}}\n"
            ),
        )
        .expect("write hide event");
        let sources = vec!["a:source".to_string()];
        let draft =
            encode_relation_draft(&sources, "z:target", Some("superseded by"))
                .expect("encode");
        assert!(!draft.contains("||"));
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("superseded by"),
            true,
            None,
        ))
        .expect("hidden moving label");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
        assert!(!prepared.relation_cancels.is_empty());
    }

    #[test]
    fn already_closed_source_serializes_cancel_away() {
        let vault = Vault::new(free_cancel_config());
        vault.write("a.md", "- [-] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let sources = vec!["a:source".to_string()];
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("duplicate of"),
            true,
            None,
        ))
        .expect("already closed");
        assert!(
            prepared.relation_cancels.is_empty(),
            "already-closed cancels serialize away: {:?}",
            prepared.relation_cancels
        );
        let draft =
            encode_relation_draft(&sources, "z:target", Some("duplicate of"))
                .expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
    }

    #[test]
    fn multiple_sources_share_target_in_authored_order() {
        let vault = Vault::new(plain_config());
        vault.write("a.md", "- [ ] #task One ^one\n");
        vault.write("b.md", "- [ ] #task Two ^two\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let sources = vec!["a:one".to_string(), "b:two".to_string()];
        let prepared = prepare_relation_gesture(
            vault.request(&sources, "z:target", None, true, None),
        )
        .expect("multi source");
        assert_eq!(prepared.relation_updates.len(), 2);
        assert_eq!(prepared.relation_updates[0]["source"]["block_id"], "one");
        assert_eq!(prepared.relation_updates[1]["source"]["block_id"], "two");
        let draft =
            encode_relation_draft(&sources, "z:target", None).expect("encode");
        let (batch, pull_in) = capture_plan(&vault.path, &draft, true, None);
        assert_parity(&prepared, &batch, &pull_in);
    }

    fn offer_fixture() -> (Vault, Vec<String>) {
        let vault = Vault::new(free_complete_config());
        vault.write(
            "a.md",
            concat!(
                "- [ ] #task Source [id:: source] ^source\n",
                "- [?] #task Dependent [dependsOn:: source] [id:: dependent] ^dependent\n",
            ),
        );
        vault.write("z.md", "- [ ] #task Target ^target\n");
        vault.write(
            "day.md",
            concat!(
                "## Pomodoros\n",
                "- [ ] Morning 0900-1000\n",
                "  - [[a#^source]]\n",
            ),
        );
        (vault, vec!["a:source".to_string()])
    }

    fn pull_in_choice(prepared: &PreparedRelationGesture) -> Option<&str> {
        prepared.pull_in.get("choice").and_then(Value::as_str)
    }

    #[test]
    fn pull_in_matrix_matches_capture() {
        let (vault, sources) = offer_fixture();
        let omitted = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("implemented by"),
            true,
            None,
        ))
        .expect("omitted");
        assert!(
            omitted.pull_in["offer_count"].as_u64().unwrap_or(0) >= 1,
            "stayed dependent should be offered: {}",
            omitted.pull_in
        );
        assert_eq!(omitted.pull_in["picked_count"], 0);
        assert!(
            omitted.relation_completes.iter().any(|row| {
                row.pointer("/task_complete/unblocked/0/block_id")
                    == Some(&json!("dependent"))
            }),
            "stayed dependent should be offered: {:?}",
            omitted.relation_completes
        );

        let cases: &[Option<&str>] = &[
            None,
            Some("none"),
            Some("all"),
            Some("1"),
            Some("a.md#^dependent"),
            Some("1,a.md#^dependent"),
        ];
        for picks in cases {
            let prepared = prepare_relation_gesture(vault.request(
                &sources,
                "z:target",
                Some("implemented by"),
                true,
                *picks,
            ))
            .unwrap_or_else(|error| {
                panic!("pull-in {picks:?} failed: {}", error.message())
            });
            let draft = encode_relation_draft(
                &sources,
                "z:target",
                Some("implemented by"),
            )
            .expect("encode");
            let (batch, pull_in) =
                capture_plan(&vault.path, &draft, true, *picks);
            assert_parity(&prepared, &batch, &pull_in);
            match *picks {
                None | Some("none") => {
                    assert_eq!(prepared.pull_in["picked_count"], 0);
                }
                Some("all")
                | Some("1")
                | Some("a.md#^dependent")
                | Some("1,a.md#^dependent") => {
                    assert!(
                        prepared.pull_in["picked_count"].as_u64().unwrap_or(0)
                            >= 1,
                        "choice {:?} picked nothing: {}",
                        picks,
                        prepared.pull_in
                    );
                }
                _ => {}
            }
            let _ = pull_in_choice(&prepared);
        }

        let error = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("implemented by"),
            true,
            Some("999"),
        ))
        .expect_err("invalid numbered pick");
        match error {
            RelationGestureError::Capture(_) => {}
            other => panic!("expected capture error, got {other:?}"),
        }
        let error = prepare_relation_gesture(vault.request(
            &sources,
            "z:target",
            Some("implemented by"),
            true,
            Some("nope"),
        ))
        .expect_err("invalid key");
        match error {
            RelationGestureError::Capture(_) => {}
            other => panic!("expected capture error, got {other:?}"),
        }
    }

    #[test]
    fn mail_close_preview_succeeds_and_live_refuses() {
        let vault = Vault::with_now(
            "relations:\n  complete_labels:\n    - implemented by\n",
            MAIL_NOW,
        );
        vault.write("mail/2026/yogi.md", MAIL);
        vault.write(
            "job.md",
            "- [ ] #task Reply to Yogi screen [[mail/2026/yogi]] ^yogi\n",
        );
        vault.write("dev.md", "- [ ] #task Sell stocks now ^sell-now\n");
        let sources = vec!["job:yogi".to_string()];
        let before = vault.snapshot();
        let preview = prepare_relation_gesture(vault.request(
            &sources,
            "dev:sell-now",
            Some("implemented by"),
            true,
            None,
        ))
        .expect("mail-close preview");
        assert_no_writes(&vault, &before);
        assert!(!preview.relation_completes.is_empty());

        let error = prepare_relation_gesture(vault.request(
            &sources,
            "dev:sell-now",
            Some("implemented by"),
            false,
            None,
        ))
        .expect_err("live mail-close refuses");
        assert_eq!(error.code(), Some("mail_close_confirmation_required"));
        assert!(!error.is_retryable());
        assert_no_writes(&vault, &before);
    }

    #[test]
    fn stale_bytes_and_membership_refuse_retryably() {
        let vault = Vault::new(plain_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        vault.write("readonly.md", "scanned note\n");
        let sources = vec!["a:source".to_string()];
        let before = vault.snapshot();
        let mutated = vault.path.join("a.md");
        let error = prepare_after_plan(
            vault.request(&sources, "z:target", None, true, None),
            || {
                fs::write(&mutated, "- [ ] #task Source edited ^source\n")
                    .expect("mutate source");
            },
        )
        .expect_err("stale bytes");
        assert!(error.is_retryable());
        assert_eq!(error.code(), Some("vault_changed"));
        fs::write(&mutated, "- [ ] #task Source ^source\n")
            .expect("restore source");

        let extra = vault.path.join("extra.md");
        let error = prepare_after_plan(
            vault.request(&sources, "z:target", None, true, None),
            || {
                fs::write(&extra, "new note\n").expect("add membership");
            },
        )
        .expect_err("membership add");
        assert!(error.is_retryable());
        fs::remove_file(&extra).expect("remove extra");

        let readonly = vault.path.join("readonly.md");
        let error = prepare_after_plan(
            vault.request(&sources, "z:target", None, true, None),
            || {
                fs::remove_file(&readonly).expect("remove scanned");
            },
        )
        .expect_err("membership remove");
        assert!(error.is_retryable());
        assert_eq!(vault.snapshot().len(), before.len() - 1);
    }

    #[test]
    fn wiki_locator_round_trips_through_prepare() {
        let vault = Vault::new(plain_config());
        vault.write("a.md", "- [ ] #task Source ^source\n");
        vault.write("z.md", "- [ ] #task Target ^target\n");
        let sources = vec!["[[a#^source]]".to_string()];
        let prepared = prepare_relation_gesture(vault.request(
            &sources,
            "[[z#^target]]",
            None,
            true,
            None,
        ))
        .expect("wiki locators");
        assert_eq!(prepared.relation_updates[0]["action"], "added");
    }
}
