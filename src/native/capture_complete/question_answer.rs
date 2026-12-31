//! Menus for the bullets that answer a question: `answer::`, `root::`,
//! `title::`, and `record:: no` beneath `!note:block-id`.
//!
//! They reuse the record menus' contexts and rows, so a client shows them
//! without new code. The rules are `docs/questions.md` §Answering in a draft.

use super::{
    engine::CompleteRequest,
    model::{
        CandidateContinuation, Candidates, CaptureCompleteResult,
        RecordCompletionMeta, RecordFieldCandidate, RecordValueCandidate,
        Replacement,
    },
    records::{
        bullet_key_probe, note_suggestions, query_matches, value_insert_text,
    },
};
use crate::native::{
    capture::route_label,
    capture_language::{
        self,
        question_answer::{answer_at, QuestionAnswer, NO_RECORD_VALUE},
        CompletionContext, RECORD_ASSIST_VERSION,
    },
    capture_links,
    questions::draft::QuestionInDraft,
    records::{
        root::ROOT_FIELD, schema::effective_description, FieldKind,
        RecordCatalog, RecordType,
    },
};

/// The field that closes the question without a record. It is no field of
/// the album.
const RECORD_FIELD: &str = "record";
const RECORD_KIND: &str = "choices";
const NO_RECORD_HELP: &str = "Close the question without a record.";

/// The menu at the caret, or `None` when the caret is not in an answer.
///
/// An answer is plain text, so nothing but a `[[` link completes in it.
pub(super) fn try_complete(
    request: &CompleteRequest<'_>,
) -> Option<CaptureCompleteResult> {
    let (raw_text, cursor) = (request.raw_text, request.cursor);
    let (target, answer) = answer_at(raw_text, cursor)?;
    let here = route_label(&target.note);
    if capture_links::draft_completion_field_at(raw_text, cursor, here)
        .is_some()
    {
        return None;
    }
    let mut question = QuestionInDraft::find(request.bob_dir, &target)?;
    let menu = root_menu(request, &answer, &question)
        .or_else(|| no_record_menu(request, &answer, &question))
        .or_else(|| field_menu(request, &answer, &mut question));
    Some(menu.unwrap_or_else(|| CaptureCompleteResult::empty(cursor)))
}

/// The roots to file under, while the caret is in the value of `root::`.
/// They are the rows of a record's root field, each typed as a note's name.
fn root_menu(
    request: &CompleteRequest<'_>,
    answer: &QuestionAnswer,
    question: &QuestionInDraft,
) -> Option<CaptureCompleteResult> {
    let root = answer.root.as_ref()?;
    let (start, end) = capture_language::edit_range_before_tail(
        request.raw_text,
        root.value_range,
        request.cursor,
    )?;
    let after_key = root.key_range.1 + "::".len();
    if request.cursor < after_key || request.cursor > end {
        return None;
    }
    let album = question.album()?;
    let field = album
        .field(ROOT_FIELD)
        .filter(|field| matches!(field.kind, FieldKind::Root))?;
    let query = request.raw_text.get(start..request.cursor).unwrap_or("");
    let mut catalog = RecordCatalog::new(request.bob_dir);
    let folder = catalog.folder(&album.dir);
    let rows = note_suggestions(request.bob_dir, field, folder, query)
        .into_iter()
        .map(|root| {
            let name = root.insert.trim_matches(['[', ']']);
            let replacement = value_insert_text(
                request.raw_text,
                &(start..end),
                name,
                None,
                "",
            );
            RecordValueCandidate {
                cursor_after: start + replacement.len(),
                replacement,
                value: root.insert,
                display: root.display,
                kind: field.kind.kind_name(),
                count: root.count,
                detail: root.detail,
                description: root.description,
                depth: root.depth,
                hue: root.hue,
                rule_effects: root.rule_effects,
                continuation: None,
            }
        })
        .collect();
    Some(CaptureCompleteResult {
        context: Some(CompletionContext::RecordValue),
        replacement: Replacement { start, end },
        candidates: Candidates::RecordValue(rows),
        query: Some(query.to_owned()),
        record: Some(meta(&album, Some(ROOT_FIELD))),
        ..CaptureCompleteResult::empty(request.cursor)
    })
}

/// The one value of `record::`, until it is written out.
fn no_record_menu(
    request: &CompleteRequest<'_>,
    answer: &QuestionAnswer,
    question: &QuestionInDraft,
) -> Option<CaptureCompleteResult> {
    let record = answer.record.as_ref()?;
    let (start, end) = capture_language::edit_range_before_tail(
        request.raw_text,
        record.value_range,
        request.cursor,
    )?;
    let after_key = record.key_range.1 + "::".len();
    if request.cursor < after_key || request.cursor > end {
        return None;
    }
    let query = request.raw_text.get(start..request.cursor).unwrap_or("");
    let taken = record.value == NO_RECORD_VALUE
        || answer.for_a_record().is_some()
        || question.answer().is_some_and(|(_, filed)| filed);
    if taken || !NO_RECORD_VALUE.starts_with(&query.to_lowercase()) {
        return None;
    }
    let replacement = value_insert_text(
        request.raw_text,
        &(start..end),
        NO_RECORD_VALUE,
        None,
        "",
    );
    let row = RecordValueCandidate {
        cursor_after: start + replacement.len(),
        replacement,
        value: NO_RECORD_VALUE.to_owned(),
        display: NO_RECORD_VALUE.to_owned(),
        kind: RECORD_KIND,
        count: None,
        detail: None,
        description: Some(NO_RECORD_HELP.to_owned()),
        depth: None,
        hue: None,
        rule_effects: Vec::new(),
        continuation: None,
    };
    Some(CaptureCompleteResult {
        context: Some(CompletionContext::RecordValue),
        replacement: Replacement { start, end },
        candidates: Candidates::RecordValue(vec![row]),
        query: Some(query.to_owned()),
        record: question.album().map(|album| RecordCompletionMeta {
            field: Some(RECORD_FIELD.to_owned()),
            field_description: Some(NO_RECORD_HELP.to_owned()),
            ..meta(&album, None)
        }),
        ..CaptureCompleteResult::empty(request.cursor)
    })
}

/// The fields the answer does not have yet, while a bullet is only a name.
fn field_menu(
    request: &CompleteRequest<'_>,
    answer: &QuestionAnswer,
    question: &mut QuestionInDraft,
) -> Option<CaptureCompleteResult> {
    let line = capture_language::split_physical_lines(request.raw_text)
        .into_iter()
        .find(|line| {
            line.start <= request.cursor && request.cursor <= line.end
        })?;
    let probe = bullet_key_probe(line, request.cursor)?;
    let (current, filed) = match question.answer() {
        Some((text, filed)) => (Some(text), filed),
        None => (None, false),
    };
    let unanswered = current.is_none();
    // Filing again leaves a record where it is.
    let task_root = (!filed).then(|| question.task_root()).flatten();
    // Only a record has a root and a title, and a record that exists stays.
    let declined = answer.declines();
    let keeps_record = filed || answer.for_a_record().is_some();
    let mut fields = vec![
        Field {
            key: "answer",
            label: "Answer",
            kind: "text",
            description: "What you found out, on one line.",
            typed: answer.answer.is_some(),
            // A question without a record needs no answer.
            required: unanswered && !declined,
            current,
        },
        Field {
            key: ROOT_FIELD,
            label: "Root",
            kind: "root",
            description: "The area or project the answer is filed under.",
            typed: declined || answer.root.is_some(),
            required: !filed && task_root.is_none(),
            current: task_root,
        },
        Field {
            key: "title",
            label: "Title",
            kind: "text",
            description: "Another name, when this one's file exists.",
            typed: declined || answer.title.is_some(),
            required: false,
            current: None,
        },
        Field {
            key: RECORD_FIELD,
            label: "Record",
            kind: RECORD_KIND,
            description: "`no` closes the question without a record.",
            typed: keeps_record || answer.record.is_some(),
            required: false,
            current: None,
        },
    ];
    // A stable sort, as record fields list required ones first.
    fields.sort_by_key(|field| !field.required);
    let rows: Vec<RecordFieldCandidate> = fields
        .into_iter()
        .filter(|field| {
            !field.typed
                && (query_matches(&probe.query, field.key)
                    || query_matches(&probe.query, field.label))
        })
        .map(|field| {
            let replacement = format!("{}:: ", field.key);
            let cursor_after = probe.replace.start + replacement.len();
            RecordFieldCandidate {
                replacement,
                key: field.key.to_owned(),
                label: field.label.to_owned(),
                kind: field.kind,
                description: Some(field.description.to_owned()),
                required: field.required,
                list: false,
                defaulted: false,
                current: field.current,
                cursor_after,
                continuation: CandidateContinuation {
                    cursor: cursor_after,
                    next_missing_field: false,
                    rewrite: false,
                },
            }
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(CaptureCompleteResult {
        context: Some(CompletionContext::RecordField),
        replacement: Replacement {
            start: probe.replace.start,
            end: probe.replace.end,
        },
        candidates: Candidates::RecordField(rows),
        query: Some(probe.query),
        record: question.album().map(|album| meta(&album, None)),
        ..CaptureCompleteResult::empty(request.cursor)
    })
}

/// One field of an answer, as its menu shows it.
struct Field {
    key: &'static str,
    label: &'static str,
    kind: &'static str,
    description: &'static str,
    /// The draft already has it, or has no use for it.
    typed: bool,
    required: bool,
    /// What the task says now.
    current: Option<String>,
}

fn meta(album: &RecordType, field: Option<&str>) -> RecordCompletionMeta {
    RecordCompletionMeta {
        record_type: album.id.clone(),
        dir: album.dir.clone(),
        label: album.label.clone(),
        emoji: album.emoji.clone(),
        field: field.map(str::to_owned),
        field_description: field
            .and_then(|key| album.field(key))
            .and_then(|field| {
                effective_description(field.description.as_deref())
            })
            .map(str::to_owned),
        title: None,
        current: None,
        assist_version: Some(RECORD_ASSIST_VERSION),
        edit: None,
    }
}
