//! The answer bullets of a whole-item `!note:block-id`.
//!
//! One item answers a question task and finishes it:
//!
//! ```text
//! !sase_bob:pair-gateway
//! - answer:: Run the pair command on athena.
//! - topic:: sase
//! - Pairing is per device.
//! ```
//!
//! Only a question takes bullets, and only the vault knows which tasks are
//! questions. Callers look the tasks of [`answer_targets`] up and pass the
//! questions among them as a [`QuestionPolicy`]. Every other item keeps the
//! refusal of [`super::tokens::claim_bang_item`], so nothing changes for it.
//! The rules are `docs/questions.md` §Answering in a draft.

use std::collections::HashSet;

use super::{
    dependencies::{scan_bang_token, DependencyRef, ScannedDependency},
    draft::{classify_authored_line_capped, AuthoredLineClass, TWO_LEVEL_CAP},
    model::{AuthoredDepth, CaptureItem},
    record::{parse_record_field, RecordFieldInput},
};

pub(crate) const INVALID_QUESTION_ANSWER: &str = "invalid_question_answer";

/// The `!note:block-id` tasks of one draft that are questions, keyed as the
/// draft spells them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct QuestionPolicy {
    questions: HashSet<AnswerTarget>,
}

/// The task one item with bullets names, as typed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AnswerTarget {
    pub(crate) note: String,
    pub(crate) block_id: String,
}

impl QuestionPolicy {
    pub(crate) fn new(
        questions: impl IntoIterator<Item = AnswerTarget>,
    ) -> Self {
        Self {
            questions: questions.into_iter().collect(),
        }
    }

    fn holds(&self, dependency: &DependencyRef) -> bool {
        self.questions.contains(&AnswerTarget::of(dependency))
    }
}

impl AnswerTarget {
    fn of(dependency: &DependencyRef) -> Self {
        Self {
            note: dependency.note.clone(),
            block_id: dependency.block_id.clone(),
        }
    }
}

/// What the bullets say. A blank field counts as not given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct QuestionAnswer {
    pub(crate) answer: Option<RecordFieldInput>,
    pub(crate) topic: Option<RecordFieldInput>,
    pub(crate) title: Option<RecordFieldInput>,
    /// Plain bullets, in order.
    pub(crate) details: Vec<String>,
}

/// The topic a `topic::` value names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypedTopic {
    /// A topic's key or label, or the label of a new one.
    pub(crate) name: String,
    /// The new topic's sentence.
    pub(crate) description: Option<String>,
}

/// One bullet that cannot be part of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnswerProblem {
    pub(crate) message: String,
    pub(crate) range: (usize, usize),
}

/// A question item with everything its bullets say.
pub(super) struct AnswerClaim {
    pub(super) dependency: DependencyRef,
    pub(super) answer: QuestionAnswer,
    pub(super) problems: Vec<AnswerProblem>,
}

impl QuestionAnswer {
    /// The given fields, in source order.
    pub(super) fn fields(&self) -> Vec<&RecordFieldInput> {
        let mut fields: Vec<&RecordFieldInput> =
            [&self.answer, &self.topic, &self.title]
                .into_iter()
                .flatten()
                .collect();
        fields.sort_by_key(|field| field.key_range);
        fields
    }

    /// The topic, or `None` when it is blank or not given.
    pub(crate) fn typed_topic(&self) -> Option<TypedTopic> {
        let value = given(&self.topic)?;
        // `classify` already refused a quote that is not closed.
        Some(typed_topic(value).unwrap_or_else(|_| TypedTopic {
            name: value.to_owned(),
            description: None,
        }))
    }
}

/// A field's text, or `None` when it is blank or not given.
pub(crate) fn given(field: &Option<RecordFieldInput>) -> Option<&str> {
    field
        .as_ref()
        .map(|field| field.value.as_str())
        .filter(|value| !value.is_empty())
}

/// Read `"Gateway" — Pairing devices with SASE` as a new topic and its
/// sentence. Anything without a leading quote is one existing topic.
fn typed_topic(value: &str) -> Result<TypedTopic, &'static str> {
    let is_quote = |ch: char| matches!(ch, '"' | '“' | '”');
    let Some(quoted) = value.strip_prefix(is_quote) else {
        return Ok(TypedTopic {
            name: value.to_owned(),
            description: None,
        });
    };
    const SHAPE: &str = "write a new topic as `- topic:: \"Name\" — What it \
                         covers.`";
    let (name, rest) = quoted.split_once(is_quote).ok_or(SHAPE)?;
    if name.trim().is_empty() {
        return Err(SHAPE);
    }
    let rest = rest.trim();
    let sentence = ["—", "–", "--", "-"]
        .iter()
        .find_map(|dash| rest.strip_prefix(dash))
        .map(str::trim);
    match sentence {
        None if !rest.is_empty() => Err(SHAPE),
        sentence => Ok(TypedTopic {
            name: name.trim().to_owned(),
            description: sentence
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
        }),
    }
}

/// A complete `!note:block-id` alone on its line with lines below it.
fn bang_with_bullets(item: &CaptureItem<'_>) -> Option<DependencyRef> {
    let (parent, children) = item.lines.split_first()?;
    let text = parent.raw.text;
    let token = text.trim();
    if item.list.is_some()
        || !token.starts_with('!')
        || matches!(token.as_bytes().get(1), Some(b'[' | b'!'))
        || children.iter().all(|line| line.raw.text.trim().is_empty())
    {
        return None;
    }
    let base = parent.raw.start + (text.len() - text.trim_start().len());
    match scan_bang_token(token, base) {
        ScannedDependency::Complete(dependency)
            if dependency.end == base + token.len() =>
        {
            Some(dependency)
        }
        _ => None,
    }
}

/// Every task of `raw_text` that a bullet would answer, for a caller to look
/// up. A draft without one costs a scan of its text.
pub(crate) fn answer_targets(raw_text: &str) -> Vec<AnswerTarget> {
    if !raw_text.lines().any(|line| line.trim().starts_with('!')) {
        return Vec::new();
    }
    super::draft::split_capture_draft(raw_text)
        .items
        .iter()
        .filter_map(|item| Some(AnswerTarget::of(&bang_with_bullets(item)?)))
        .collect()
}

/// Whether `at` sits in a bullet beneath a complete `!note:block-id`. Those
/// bullets are the answer's own words, so no typing assist changes them.
/// Lexical only: beneath any other task they are refused anyway.
pub(crate) fn in_answer_bullets(raw_text: &str, at: usize) -> bool {
    let before = raw_text.get(..at).unwrap_or(raw_text);
    if !before.lines().any(|line| line.trim().starts_with('!')) {
        return false;
    }
    super::draft::split_capture_draft(raw_text)
        .items
        .iter()
        .find(|item| item.start <= at && at <= item.end)
        .is_some_and(|item| {
            item.lines.first().is_some_and(|line| at > line.raw.end)
                && bang_with_bullets(item).is_some()
        })
}

/// The answer whose bullets hold the caret at `cursor`, for a menu. Lexical
/// only: the caller asks the vault whether the task is a question.
pub(crate) fn answer_at(
    raw_text: &str,
    cursor: usize,
) -> Option<(AnswerTarget, QuestionAnswer)> {
    if !in_answer_bullets(raw_text, cursor) {
        return None;
    }
    let draft = super::draft::split_capture_draft(raw_text);
    let item = draft
        .items
        .iter()
        .find(|item| item.start <= cursor && cursor <= item.end)?;
    let dependency = bang_with_bullets(item)?;
    let target = AnswerTarget::of(&dependency);
    Some((target, read(item, dependency).answer))
}

/// Read a question item's bullets, or `None` for every other item.
pub(super) fn claim(
    item: &CaptureItem<'_>,
    policy: Option<&QuestionPolicy>,
) -> Option<AnswerClaim> {
    let policy = policy?;
    let dependency = bang_with_bullets(item)?;
    policy.holds(&dependency).then(|| read(item, dependency))
}

fn read(item: &CaptureItem<'_>, dependency: DependencyRef) -> AnswerClaim {
    let mut answer = QuestionAnswer::default();
    let mut problems = Vec::new();
    for line in item.lines.iter().skip(1) {
        let whole_line = (line.raw.start, line.raw.end);
        let mut refuse = |message: String, range: (usize, usize)| {
            problems.push(AnswerProblem { message, range });
        };
        let bullet =
            match classify_authored_line_capped(line.raw, TWO_LEVEL_CAP) {
                AuthoredLineClass::EmptyOrPlaceholder => continue,
                AuthoredLineClass::Item(bullet) => bullet,
                AuthoredLineClass::Invalid => {
                    refuse(
                        "an answer takes only `- ` bullets; start this line \
                         with `- `"
                            .to_owned(),
                        whole_line,
                    );
                    continue;
                }
            };
        if bullet.depth != AuthoredDepth::FIRST {
            refuse(
                "an answer takes one level of bullets; remove this line's \
                 indent"
                    .to_owned(),
                whole_line,
            );
            continue;
        }
        let Some(field) = parse_record_field(bullet.body, bullet.body_start)
        else {
            answer.details.push(bullet.body.trim().to_owned());
            continue;
        };
        let slot = match field.key.to_ascii_lowercase().as_str() {
            "answer" => &mut answer.answer,
            "topic" => &mut answer.topic,
            "title" => &mut answer.title,
            // `std::fs` is prose. `topc:: sase` is a misspelled field.
            _ if is_glued(bullet.body) => {
                answer.details.push(bullet.body.trim().to_owned());
                continue;
            }
            _ => {
                refuse(
                    format!(
                        "an answer has no `{}::` field; use `answer::`, \
                         `topic::`, or `title::`",
                        field.key
                    ),
                    field.key_range,
                );
                continue;
            }
        };
        if slot.is_some() {
            refuse(
                format!("`{}::` is written twice; keep one", field.key),
                field.key_range,
            );
            continue;
        }
        *slot = Some(field);
    }
    if let Some(topic) = &answer.topic
        && let Err(message) = typed_topic(&topic.value)
    {
        problems.push(AnswerProblem {
            message: message.to_owned(),
            range: topic.value_range,
        });
    }
    // The clipboard is not read for an answer, so a `%c` would be filed as
    // those two letters.
    for directive in super::directive::collect_item(item) {
        if directive.clip_request().is_some() {
            let range = (directive.span().start, directive.span().end);
            problems.push(AnswerProblem {
                message: "an answer takes no `%c`; paste the text".to_owned(),
                range,
            });
        }
    }
    problems.sort_by_key(|problem| problem.range);
    AnswerClaim {
        dependency,
        answer,
        problems,
    }
}

/// Whether text follows the first `::` without a space.
fn is_glued(body: &str) -> bool {
    body.split_once("::")
        .and_then(|(_, rest)| rest.chars().next())
        .is_some_and(|next| !next.is_whitespace())
}

/// Refuse a second answered question: one write files one record.
pub(super) fn second_answer_error(first_line: usize) -> String {
    format!(
        "a draft answers one question, and the item on line {first_line} \
         already does; capture this one on its own"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_topic_is_new_and_takes_a_sentence() {
        let topic = |name: &str, description: Option<&str>| {
            Ok(TypedTopic {
                name: name.to_owned(),
                description: description.map(str::to_owned),
            })
        };
        for (value, wanted) in [
            ("sase", topic("sase", None)),
            ("📎 Gateway", topic("📎 Gateway", None)),
            ("\"Gateway\"", topic("Gateway", None)),
            ("\"Gateway\" — ", topic("Gateway", None)),
            (
                "\"Gateway\" — Pairing — and more.",
                topic("Gateway", Some("Pairing — and more.")),
            ),
            ("“Gateway” - Pairing.", topic("Gateway", Some("Pairing."))),
            (
                "\"Gateway\" -- Pairing.",
                topic("Gateway", Some("Pairing.")),
            ),
        ] {
            assert_eq!(typed_topic(value), wanted, "{value}");
        }
        for value in ["\"Gateway", "\"\" — Pairing", "\"Gateway\" Pairing"] {
            assert!(typed_topic(value).is_err(), "{value}");
        }
    }

    #[test]
    fn only_a_whole_task_with_bullets_is_looked_up() {
        let targets = |raw: &str| {
            answer_targets(raw)
                .into_iter()
                .map(|target| (target.note, target.block_id))
                .collect::<Vec<_>>()
        };
        for raw in [
            "",
            "Buy milk\n- !dev:port",
            "!dev:port",
            "!dev:port\n",
            "!dev\n- a",
            "!dev:port more\n- a",
            "![[dev#^port]]\n- a",
            "!!dev:port\n- a",
        ] {
            assert_eq!(targets(raw), [], "{raw:?}");
        }
        assert_eq!(
            targets("!dev:port\n- a\n\n!\"My note\":b\r\n- c"),
            [
                ("dev".to_owned(), "port".to_owned()),
                ("My note".to_owned(), "b".to_owned()),
            ]
        );
    }

    #[test]
    fn the_task_line_is_not_part_of_the_answer() {
        let raw = "!dev:port\n- answer:: a\n\nBuy milk";
        let bullets = 10..=22;
        for at in 0..=raw.len() {
            assert_eq!(
                in_answer_bullets(raw, at),
                bullets.contains(&at),
                "{at}"
            );
        }
    }
}
