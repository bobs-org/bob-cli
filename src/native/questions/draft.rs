//! A question finished in a capture draft: `!note:block-id`, with or without
//! bullets. The rules are `docs/questions.md` §Closing a question.
//!
//! The capture grammar never reads the vault, so [`question_policy_for_draft`]
//! tells it which tasks with bullets are questions. A task without them is
//! looked up by [`unfiled_question`]. Capture then files the answer with a
//! [`DraftFiling`] and finishes the task in the same write.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::NaiveDateTime;
use serde::Serialize;

use super::{
    album::{choice_area_link, ranked_topics},
    cli::{questions_off, refuse_agent},
    close::FormError,
    file::{plan_filing, topic_keys, FileAction, FileInput, Form, Missing},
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
    },
    collect_done::trailing_block_id_in_line,
    host_catalog::ReadDependencies,
    note_tasks::{self, BlockIdLookup, NoteTaskSettings},
    projects::wikilink_path_target,
    records::{
        context::{RecordContext, RecordKindResolution},
        RecordCatalog, RecordType,
    },
    task_answer::content::{read_answer, TaskAnswer},
    vault_links::{LinkResolution, NoteIndex},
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
/// while its answer is not filed, and `None` for every other task.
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
    (questions.state(notes, relative, &answer) != QuestionState::Filed)
        .then(|| requests::stable_key(relative, &scan, task, settings))
}

/// The question whose answer is being typed, for the menus of its bullets.
/// It reads the album's own note and folder, not the whole vault.
pub(crate) struct QuestionInDraft {
    root: PathBuf,
    questions: QuestionLookup,
    found: ResolvedTask,
}

/// One topic an answer can go under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TopicChoice {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) description: Option<String>,
    /// How many answers are filed under it.
    pub(crate) records: usize,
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

    /// The topics of `album`, in the order the filing form lists them.
    pub(crate) fn topics(&mut self, album: &RecordType) -> Vec<TopicChoice> {
        let home = self.questions.nearest_area(&self.found.relative);
        let mut catalog = RecordCatalog::new(&self.root);
        ranked_topics(album, catalog.folder(&album.dir), None, |choice| {
            let area =
                choice_area_link(choice).and_then(wikilink_path_target).map(
                    |area| self.found.note_index.resolve_detailed(None, &area),
                );
            let area = area.as_ref().and_then(LinkResolution::path);
            (None, area.is_some() && area == home.as_deref())
        })
        .into_iter()
        .map(|topic| TopicChoice {
            key: topic.key,
            label: topic.label,
            description: topic.description,
            records: topic.records,
        })
        .collect()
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
        let topic = answer.typed_topic();
        let input = FileInput {
            locator: locator(target),
            answer: given(&answer.answer).map(str::to_owned),
            details: answer.details.clone(),
            topic: topic.as_ref().map(|topic| topic.name.clone()),
            topic_description: topic.and_then(|topic| topic.description),
            title: given(&answer.title).map(str::to_owned),
            expect: None,
        };
        Self::plan(root, input, now)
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
            let mut questions = QuestionLookup::load(root)
                .map_err(|message| {
                    AgentsError::refused("config_invalid", message)
                })?
                .ok_or_else(questions_off)?;
            let vault = QuestionVault::open(root.to_path_buf())?;
            plan_filing(&vault, &mut questions, &input, now)
        });
        match filing {
            Ok(filing) => Self {
                locator: input.locator,
                form: Ok(filing.form),
                staged: filing.staged,
                deps: filing.deps,
            },
            Err(error) => Self {
                locator: input.locator,
                form: Err(FormError::from(error)),
                staged: Vec::new(),
                deps: ReadDependencies::default(),
            },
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
        })
    }
}

impl FiledInDraft {
    /// The line a person sees beneath the finished task.
    pub(crate) fn text(&self) -> String {
        let path = self.form.record.path.as_deref().unwrap_or_default();
        match self.action {
            "unchanged" => format!("already filed as {path}"),
            action => {
                let topic = self.form.topic.as_ref();
                let topic = topic.map_or("", |topic| topic.label.as_str());
                format!("{action} as {path} · {topic}")
            }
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

/// One change to the draft that gives a question what it still needs. Bob
/// writes the bullets, and the caret goes to the first one to fill in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DraftEdit {
    /// The bytes of the draft to replace.
    pub(crate) replacement_range: DraftRange,
    pub(crate) replacement: String,
    /// The caret, as a byte offset into the draft after the edit.
    pub(crate) cursor_after: usize,
    /// The same bullets for a person to type, and what to write in them.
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
        let line_end = |at: usize| {
            draft[at..]
                .find(['\r', '\n'])
                .map_or(draft.len(), |length| at + length)
        };
        let eol = if draft.contains("\r\n") { "\r\n" } else { "\n" };
        let fields = [
            ("answer", &answer.answer),
            ("topic", &answer.topic),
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
        let caret_slot = slots.first()?.range.start;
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
        for hint in hints(form) {
            help.push_str(&format!("\n  {hint}"));
        }
        Some(Self {
            replacement_range: range,
            replacement,
            cursor_after: cursor_after?,
            help,
        })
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
        "topic" if misses(Missing::Topic) => Some(
            form.topics
                .iter()
                .find(|topic| topic.default)
                .map(|topic| topic.key.clone())
                .unwrap_or_default(),
        ),
        "topic" if misses(Missing::TopicDescription) => {
            // Quotes mark a new topic. The sentence follows them.
            let name = typed.unwrap_or_default().replace('"', "");
            let name = name.trim_end_matches(['—', '–', '-', ' ']).trim();
            Some(format!("\"{name}\" — "))
        }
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
    if misses(Missing::Topic) || misses(Missing::TopicDescription) {
        let new = match form.new_topic.allowed {
            true => ", or a new one as \"Name\" — What it covers.",
            false => "",
        };
        hints.push(format!("topics: {}{new}", topic_keys(&form.topics)));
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
