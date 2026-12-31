//! A question finished in a capture draft: `!note:block-id`, with or without
//! bullets. The rules are `docs/questions.md` §Closing a question.
//!
//! The capture grammar never reads the vault, so [`question_policy_for_draft`]
//! tells it which tasks with bullets are questions. A task without them is
//! looked up by [`unfiled_question`]. Capture then files the answer with a
//! [`DraftFiling`], or marks it with a [`DraftDecline`], and finishes the
//! task in the same write.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde::Serialize;

use super::{
    cli::{questions_off, refuse_agent, refuse_agent_decline},
    close::FormError,
    decline::DeclinePlan,
    file::{
        plan_filing, FileAction, FileInput, Form, FormAnswer, Missing,
        RecordAction,
    },
    lookup::{QuestionLookup, QuestionState},
    vault::{Question, QuestionVault},
};
use crate::native::{
    agents::{
        requests::{self, Lane, ResolvedTask},
        store::AgentsError,
    },
    capture::StagedTextFile,
    capture_language::question_answer::{
        answer_targets, given, AnswerTarget, QuestionAnswer, QuestionPolicy,
        NO_RECORD_VALUE,
    },
    collect_done::trailing_block_id_in_line,
    host_catalog::ReadDependencies,
    note_tasks::{self, BlockIdLookup, NoteTaskSettings},
    notebooks::scan::link_destination,
    records::{
        context::{RecordContext, RecordKindResolution},
        RecordType,
    },
    task_answer::content::{read_answer, TaskAnswer},
    vault_links::NoteIndex,
};

/// Which `!note:block-id` tasks with bullets in `raw_text` are questions.
///
/// A draft without such an item reads nothing. A target that is no saved
/// question, for any reason, is left out, and capture refuses its bullets.
pub(crate) fn question_policy_for_draft(
    root: &Path,
    raw_text: &str,
) -> QuestionPolicy {
    let targets = answer_targets(raw_text);
    if targets.is_empty() {
        return QuestionPolicy::default();
    }
    let Some((mut questions, _)) = QuestionLookup::load_for_close(root) else {
        return QuestionPolicy::default();
    };
    let Ok(vault) = QuestionVault::open(root.to_path_buf()) else {
        return QuestionPolicy::default();
    };
    QuestionPolicy::new(targets.into_iter().filter(|target| {
        vault
            .resolve_question(&mut questions, &locator(target))
            .is_ok()
    }))
}

/// The locator of the open question `^block_id` in the note at `relative`
/// while it is not settled, and `None` for every other task.
///
/// Every `!note:block-id` of a draft asks this, so an ordinary task costs one
/// search of its note, and only a question is parsed.
pub(crate) fn unfiled_question(
    questions: &mut QuestionLookup,
    notes: &NoteIndex,
    settings: &NoteTaskSettings,
    root: &Path,
    relative: &Path,
    block_id: &str,
) -> Option<String> {
    let contents = fs::read_to_string(root.join(relative)).ok()?;
    let lines: Vec<&str> = contents.lines().collect();
    lines.iter().find(|line| {
        trailing_block_id_in_line(line).as_deref() == Some(block_id)
            && questions.is_question(relative, line)
    })?;
    let scan = note_tasks::scan(&contents, settings);
    let BlockIdLookup::Found(task) = scan.by_block_id(block_id) else {
        return None;
    };
    if Lane::of(task.status_symbol, task.status_type).is_closed() {
        return None;
    }
    let answer = read_answer(&lines, &scan, task.line_index);
    (!questions.state(notes, relative, &answer).is_settled())
        .then(|| requests::stable_key(relative, &scan, task, settings))
}

/// The question whose answer is being typed, for the menus of its bullets.
/// It reads the album's own note and folder, not the whole vault.
pub(crate) struct QuestionInDraft {
    root: PathBuf,
    questions: QuestionLookup,
    found: ResolvedTask,
}

impl QuestionInDraft {
    /// The saved question `target` names, or `None` for any other task.
    pub(crate) fn find(root: &Path, target: &AnswerTarget) -> Option<Self> {
        let (mut questions, _) = QuestionLookup::load_for_close(root)?;
        let vault = QuestionVault::open(root.to_path_buf()).ok()?;
        let found = vault
            .resolve_question(&mut questions, &locator(target))
            .ok()?;
        Some(Self {
            root: root.to_path_buf(),
            questions,
            found,
        })
    }

    /// The answer the task already has, and whether it is filed.
    pub(crate) fn answer(&self) -> Option<(String, bool)> {
        let lines: Vec<&str> = self.found.contents.lines().collect();
        let answer =
            read_answer(&lines, &self.found.scan, self.found.task.line_index);
        let state = self.questions.state(
            &self.found.note_index,
            &self.found.relative,
            &answer,
        );
        match answer {
            TaskAnswer::One(answer) if !answer.is_blank() => {
                Some((answer.text, state == QuestionState::Filed))
            }
            _ => None,
        }
    }

    /// The kind of record the album keeps, or `None` when it is broken.
    pub(crate) fn album(&self) -> Option<RecordType> {
        let album = self.questions.album();
        if album.is_empty() {
            return None;
        }
        match RecordContext::resolve_route_head(&self.root, album, None) {
            Ok(RecordKindResolution::Valid { kind, .. }) => {
                Some(kind.record_type().clone())
            }
            _ => None,
        }
    }

    /// The note name of the root the answer is filed under when nobody
    /// names one, or `None` when that root cannot be used.
    pub(crate) fn task_root(&mut self) -> Option<String> {
        let found = &self.found;
        let line = found.contents.lines().nth(found.task.line_index)?;
        let root = self
            .questions
            .task_root(
                &found.note_index,
                &found.relative,
                found.task.line_index + 1,
                line,
            )
            .ok()?;
        Some(link_destination(&found.note_index, &root.path))
    }
}

fn locator(target: &AnswerTarget) -> String {
    format!("{}:{}", target.note, target.block_id)
}

/// What one draft files, or what its question still needs.
pub(crate) struct DraftFiling {
    pub(super) locator: String,
    pub(super) form: Result<Form, FormError>,
    staged: Vec<StagedTextFile>,
    deps: ReadDependencies,
}

/// The answer one capture files with its close.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FiledInDraft {
    /// `filed`, `updated`, or `unchanged`, as `bob questions file` says.
    action: &'static str,
    form: Form,
    /// The change to the draft that closes the question without a record.
    decline_edit: Option<DraftEdit>,
}

/// The answer one capture marks as needing no record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DeclinedInDraft {
    /// `declined` or `unchanged`, as `bob questions decline` says.
    action: &'static str,
    /// The answer that stays on the task, or `None` when it has none.
    answer: Option<FormAnswer>,
}

/// The plan behind `- record:: no`.
pub(crate) struct DraftDecline {
    pub(crate) declined: DeclinedInDraft,
    pub(crate) staged: Option<StagedTextFile>,
    pub(crate) deps: ReadDependencies,
}

/// An answer that could not be filed, and the task it is for.
#[derive(Clone, Copy)]
pub(crate) struct UnfiledAnswer<'a> {
    pub(crate) filing: &'a DraftFiling,
    /// Vault-relative path of the task's note.
    pub(crate) note: &'a str,
    pub(crate) block_id: &'a str,
    /// The draft has bullets for it, so nothing may drop them in silence.
    pub(crate) typed: bool,
}

impl UnfiledAnswer<'_> {
    pub(super) fn is_for(&self, question: &Question) -> bool {
        self.note == question.note
            && Some(self.block_id) == question.block_id.as_deref()
    }
}

impl DraftFiling {
    /// Plan to file the bullets under `target`.
    pub(crate) fn typed(
        root: &Path,
        target: &AnswerTarget,
        answer: &QuestionAnswer,
        now: NaiveDateTime,
    ) -> Self {
        Self::plan(root, typed_input(target, answer), now)
    }

    /// Plan to file the answer the question at `locator` already has.
    pub(crate) fn untyped(
        root: &Path,
        locator: String,
        now: NaiveDateTime,
    ) -> Self {
        let input = FileInput {
            locator,
            ..FileInput::default()
        };
        Self::plan(root, input, now)
    }

    /// Plan the filing from the vault as it is on disk. It writes nothing.
    fn plan(root: &Path, input: FileInput, now: NaiveDateTime) -> Self {
        let filing = refuse_agent().and_then(|()| {
            let (vault, mut questions) = open(root)?;
            plan_filing(&vault, &mut questions, &input, now)
        });
        match filing {
            Ok(filing) => Self {
                locator: input.locator,
                form: Ok(filing.form),
                staged: filing.staged,
                deps: filing.deps,
            },
            Err(error) => Self::refused(input.locator, error),
        }
    }

    fn refused(locator: String, error: AgentsError) -> Self {
        Self {
            locator,
            form: Err(FormError::from(error)),
            staged: Vec::new(),
            deps: ReadDependencies::default(),
        }
    }

    /// The files to write with the close, and what must not have changed
    /// when they are written.
    pub(crate) fn take_writes(
        &mut self,
    ) -> (Vec<StagedTextFile>, ReadDependencies) {
        (
            std::mem::take(&mut self.staged),
            std::mem::take(&mut self.deps),
        )
    }

    /// What was filed, or `None` while something is missing or refused.
    /// Ask before [`Self::take_writes`].
    pub(crate) fn filed(&self) -> Option<FiledInDraft> {
        let form = self.form.as_ref().ok().filter(|form| form.ready)?;
        let action = FileAction::of(form, self.staged.is_empty());
        Some(FiledInDraft {
            action: action.as_str(),
            form: form.clone(),
            decline_edit: None,
        })
    }
}

fn typed_input(target: &AnswerTarget, answer: &QuestionAnswer) -> FileInput {
    FileInput {
        locator: locator(target),
        answer: given(&answer.answer).map(str::to_owned),
        details: answer.details.clone(),
        root: given(&answer.root).map(str::to_owned),
        title: given(&answer.title).map(str::to_owned),
        ..FileInput::default()
    }
}

fn open(root: &Path) -> Result<(QuestionVault, QuestionLookup), AgentsError> {
    let questions = QuestionLookup::load(root)
        .map_err(|message| AgentsError::refused("config_invalid", message))?
        .ok_or_else(questions_off)?;
    Ok((QuestionVault::open(root.to_path_buf())?, questions))
}

impl DraftDecline {
    /// Plan to close the question `target` without a record, from the vault
    /// as it is on disk. It writes nothing. A refusal comes back as a filing
    /// that cannot be made, so nothing is filed in its place.
    pub(crate) fn plan(
        root: &Path,
        target: &AnswerTarget,
        answer: &QuestionAnswer,
        now: NaiveDateTime,
    ) -> Result<Self, DraftFiling> {
        let input = typed_input(target, answer);
        Self::plan_input(root, &input, now)
            .map_err(|error| DraftFiling::refused(input.locator, error))
    }

    fn plan_input(
        root: &Path,
        input: &FileInput,
        now: NaiveDateTime,
    ) -> Result<Self, AgentsError> {
        refuse_agent_decline()?;
        let (vault, mut questions) = open(root)?;
        // A record that appears before the write is one this plan missed.
        let mut deps = ReadDependencies::default();
        let album = PathBuf::from(questions.album());
        let records = record_names(&root.join(&album));
        deps.insert_directory(album, Some("md"), records);
        let asked =
            vault.resolve_question_anywhere(&mut questions, &input.locator)?;
        let plan = DeclinePlan::of(vault, asked, &questions, input, now)?;
        let changed = plan.note_edit.is_some();
        Ok(Self {
            staged: changed.then(|| plan.staged()),
            declined: DeclinedInDraft {
                action: if changed { "declined" } else { "unchanged" },
                answer: plan.answer,
            },
            deps,
        })
    }
}

/// Whether the question at `locator` could close without a record, when no
/// form says so.
pub(super) fn can_decline(
    root: &Path,
    locator: String,
    now: NaiveDateTime,
) -> bool {
    let input = FileInput {
        locator,
        ..FileInput::default()
    };
    DraftDecline::plan_input(root, &input, now).is_ok()
}

/// The Markdown files in an album's folder. A missing folder has none, and
/// the write checks the names again.
fn record_names(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name())
        .filter(|name| Path::new(name).extension().is_some_and(|it| it == "md"))
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

impl Form {
    /// Whether the question has no record yet, so that it needs none.
    pub(super) fn can_decline(&self) -> bool {
        self.record.action == RecordAction::Create
    }
}

impl FiledInDraft {
    /// The line a person sees beneath the finished task.
    pub(crate) fn text(&self) -> String {
        let path = self.form.record.path.as_deref().unwrap_or_default();
        match self.action {
            "unchanged" => format!("already filed as {path}"),
            action => {
                let root = self.form.root.as_ref();
                let root = root.map_or("", |root| root.title.as_str());
                format!("{action} as {path} · {root}")
            }
        }
    }

    /// Offer to close the question at `note` and `block_id` without a record
    /// instead, when it has none and one of `items` can say so.
    pub(crate) fn offer_decline(
        &mut self,
        items: &[ClosingItem<'_>],
        note: &str,
        block_id: &str,
    ) {
        if self.form.can_decline() {
            self.decline_edit = DraftEdit::declining(items, note, block_id);
        }
    }
}

impl DeclinedInDraft {
    /// The line a person sees beneath the finished task.
    pub(crate) fn text(&self) -> &'static str {
        match self.answer {
            Some(_) => "stays on the task, without a record",
            None => "none, and no record",
        }
    }
}

/// The `!note:block-id` item that finishes a question.
pub(crate) struct ClosingItem<'a> {
    pub(crate) draft: &'a str,
    /// Where the item starts in `draft`.
    pub(crate) start: usize,
    /// Vault-relative path of the task's note.
    pub(crate) note: &'a str,
    pub(crate) block_id: &'a str,
    /// The task as typed, such as `!dev:pair`.
    pub(crate) raw: &'a str,
    pub(crate) answer: Option<&'a QuestionAnswer>,
}

/// One change to the draft: the bullets a question still needs, with the
/// caret in the first one to fill in, or the one that declines its record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DraftEdit {
    /// The bytes of the draft to replace.
    pub(crate) replacement_range: DraftRange,
    pub(crate) replacement: String,
    /// The caret, as a byte offset into the draft after the edit.
    pub(crate) cursor_after: usize,
    /// The same change for a person to type.
    #[serde(skip)]
    pub(super) help: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct DraftRange {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// One field that needs text, and where it goes.
struct Slot {
    range: DraftRange,
    text: String,
}

impl DraftEdit {
    /// The bullets of `item` that `form` misses. `None` when it misses none.
    pub(super) fn new(item: &ClosingItem<'_>, form: &Form) -> Option<Self> {
        let draft = item.draft;
        let unanswered = QuestionAnswer::default();
        let answer = item.answer.unwrap_or(&unanswered);
        let line_end = |at: usize| line_end(draft, at);
        let eol = eol_of(draft);
        let fields = [
            ("answer", &answer.answer),
            ("root", &answer.root),
            ("title", &answer.title),
        ];
        // New bullets go below the task, in the order of `fields`.
        let mut below = line_end(item.start);
        let mut slots = Vec::new();
        let mut help = format!("or add to the draft, under `{}`:", item.raw);
        for (key, field) in fields {
            let typed = field.as_ref();
            let start = typed.map(|field| field.value_range.0);
            let prefill = needed(form, key, given(field));
            if let Some(prefill) = &prefill {
                let hint = match prefill.as_str() {
                    "" => key.to_uppercase(),
                    text => text.trim_end().to_owned(),
                };
                help.push_str(&format!("\n    - {key}:: {hint}"));
                slots.push(match typed {
                    None => Slot {
                        range: DraftRange {
                            start: below,
                            end: below,
                        },
                        text: format!("{eol}- {key}:: {prefill}"),
                    },
                    Some(field) => {
                        let (start, end) = field.value_range;
                        let spaced = draft[..start].ends_with([' ', '\t']);
                        let space = if spaced { "" } else { " " };
                        Slot {
                            range: DraftRange { start, end },
                            text: format!("{space}{prefill}"),
                        }
                    }
                });
            }
            if let Some(start) = start {
                below = line_end(start);
            }
        }
        for hint in hints(form) {
            help.push_str(&format!("\n  {hint}"));
        }
        let caret_slot = slots.first()?.range.start;
        Self::compose(draft, slots, caret_slot, help)
    }

    /// The bullet that closes the question at `note` and `block_id` without
    /// a record. It takes the place of the blank fields, and every other
    /// line stays. `None` unless one item can say so: a draft answers one
    /// question, and a root or a title that somebody wrote is not dropped.
    pub(super) fn declining(
        items: &[ClosingItem<'_>],
        note: &str,
        block_id: &str,
    ) -> Option<Self> {
        let mut named = items
            .iter()
            .filter(|item| item.note == note && item.block_id == block_id);
        let (item, None) = (named.next()?, named.next()) else {
            return None;
        };
        let answers = items.iter().filter(|item| item.answer.is_some());
        if answers.count() > usize::from(item.answer.is_some()) {
            return None;
        }
        let draft = item.draft;
        let unanswered = QuestionAnswer::default();
        let answer = item.answer.unwrap_or(&unanswered);
        if answer.for_a_record().is_some() || given(&answer.record).is_some() {
            return None;
        }
        let above = match (&answer.answer, given(&answer.answer)) {
            (Some(field), Some(_)) => field.value_range.0,
            _ => item.start,
        };
        let below = line_end(draft, above);
        let bullet = format!("- record:: {NO_RECORD_VALUE}");
        let mut slots = vec![Slot {
            range: DraftRange {
                start: below,
                end: below,
            },
            text: format!("{}{bullet}", eol_of(draft)),
        }];
        let blank = answer.fields().into_iter();
        for field in blank.filter(|field| field.value.is_empty()) {
            let line = draft[..field.key_range.0].rfind('\n')?;
            slots.push(Slot {
                range: DraftRange {
                    start: line - usize::from(draft[..line].ends_with('\r')),
                    end: line_end(draft, field.key_range.0),
                },
                text: String::new(),
            });
        }
        let help = format!(
            "or close it without a record: add `{bullet}` under `{}`",
            item.raw
        );
        Self::compose(draft, slots, below, help)
    }

    /// One edit that fills every slot. The caret goes after the first slot
    /// that starts at `caret_slot`.
    fn compose(
        draft: &str,
        mut slots: Vec<Slot>,
        caret_slot: usize,
        help: String,
    ) -> Option<Self> {
        // A stable sort keeps bullets that go to one place in field order.
        slots.sort_by_key(|slot| slot.range.start);
        let range = DraftRange {
            start: slots.first()?.range.start,
            end: slots.iter().map(|slot| slot.range.end).max()?,
        };
        let mut replacement = String::new();
        let mut cursor_after = None;
        let mut at = range.start;
        for slot in &slots {
            replacement.push_str(&draft[at..slot.range.start]);
            replacement.push_str(&slot.text);
            at = slot.range.end;
            if slot.range.start == caret_slot && cursor_after.is_none() {
                cursor_after = Some(range.start + replacement.len());
            }
        }
        Some(Self {
            replacement_range: range,
            replacement,
            cursor_after: cursor_after?,
            help,
        })
    }
}

fn line_end(draft: &str, at: usize) -> usize {
    draft[at..]
        .find(['\r', '\n'])
        .map_or(draft.len(), |length| at + length)
}

fn eol_of(draft: &str) -> &'static str {
    match draft.contains("\r\n") {
        true => "\r\n",
        false => "\n",
    }
}

/// The text to put in the field `key`, or `None` when nothing is missing
/// there. It is blank when only the reader can know it.
fn needed(form: &Form, key: &str, typed: Option<&str>) -> Option<String> {
    let misses = |missing| form.missing.contains(&missing);
    match key {
        "answer" if misses(Missing::Answer) => Some(
            // The record says something else. It is the living copy, so its
            // text is the one to start from.
            form.difference
                .as_ref()
                .map(|difference| difference.record.clone())
                .unwrap_or_default(),
        ),
        "root" if misses(Missing::Root) => Some(String::new()),
        "title" if misses(Missing::Title) => {
            Some(typed.unwrap_or_default().to_owned())
        }
        _ => None,
    }
}

/// What a person needs to know to fill in the missing bullets.
fn hints(form: &Form) -> Vec<String> {
    let misses = |missing| form.missing.contains(&missing);
    let mut hints = Vec::new();
    if misses(Missing::Root)
        && let Some(problem) = &form.root_problem
    {
        hints.push(format!("root: {problem}"));
    }
    if misses(Missing::Title) {
        hints.push(match &form.record.taken_by {
            Some(taken) => format!(
                "title: another one, because {taken} has this one's filename"
            ),
            None => "title: one with letters or digits".to_owned(),
        });
    }
    hints
}
