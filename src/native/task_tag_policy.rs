//! Task-tag capture policy: the shared resolver behind `%o:<tag>`.
//!
//! `capture-parse`, completion's disabled rows, `capture --dry-run`, and
//! commit ask the same questions in the same order: was a name typed, is it
//! in the catalog, is this a new-task line, and does it repeat or conflict
//! with a tag the line already carries. The lexer stays in
//! `capture_language::directive` and the line layer asks the first two
//! questions there; this module owns the shape refusals, the line-tag
//! conflicts, and one message table for all of them. Shape mapping lives in
//! the directive-neutral `capture_shape` helper alongside the `%f` policy.

use crate::native::capture_language::{
    CaptureKind, EditorItemParse, EditorMode, ParsedCaptureText, SpanKind,
    SubBulletTarget, TaskTagIntent,
};
use crate::native::capture_shape::{
    shape_of_editor, shape_of_kind, CaptureShape,
};
use crate::native::task_tags::{
    BobOwnedTag, TaskTagCatalog, TaskTagEntry, TaskTagGroup, OFF,
};
use crate::native::{agent_tags, clock_tags};

/// Pure shape refusal: reject every writer that does not create exactly one
/// ordinary new task on the owning line, plus the new-project refusal. An
/// explicit `@route+id` target is the exception: it takes the tag alone or
/// beside the notes the item files on it.
/// Returns the refusal message, naming what the item actually writes. Has
/// no scope check: recurring, PRE/POST, hidden, and daily-note
/// destinations all accept task tags, because a tag is valid on any task
/// line.
pub(crate) fn reject_shape(
    parsed: &ParsedCaptureText,
    token: &str,
    tag: &TaskTagEntry,
) -> Option<String> {
    // This kind is built only after the explicit plus-target and
    // marker-only proof in `resolve_sub_bullet_kind`.
    if matches!(parsed.kind, CaptureKind::TaskTag { .. })
        || files_notes_on_existing_task(parsed)
    {
        return None;
    }
    let shape = shape_of_kind(&parsed.kind, parsed.body.trim().is_empty());
    refuse_shape(shape, token, Some(tag))
}

/// Whether a strict item files notes on an explicit `@route+id` target: its
/// typed tags then go on that task, not on the note.
pub(crate) fn files_notes_on_existing_task(parsed: &ParsedCaptureText) -> bool {
    parsed.route.is_some()
        && matches!(
            parsed.kind,
            CaptureKind::SubBullet {
                target: SubBulletTarget::BlockId(_),
                ..
            }
        )
        && (!parsed.body.trim().is_empty()
            || !parsed.sub_bullets.is_empty()
            || parsed.has_clip_site())
}

/// The completion probe has editor semantics rather than a strict capture
/// value. Keep its shape copy in this shared policy so it cannot drift from
/// the writer's refusal wording. `tag` is `None` for the Stage-1 Tag row,
/// which names no tag yet.
pub(crate) fn reject_editor_shape(
    item: &EditorItemParse,
    token: &str,
    tag: Option<&TaskTagEntry>,
) -> Option<String> {
    // A recipe on an existing task shares its item with `agent` alone.
    if item.edits_existing_recipe()
        && tag.is_some_and(|tag| tag.name != crate::native::task_tags::AGENT)
    {
        return Some(
            crate::native::capture_language::existing_task_sase_mix_error(),
        );
    }
    if existing_task_tag_item_eligible(item)
        || existing_task_notes_item_eligible(item)
        || item.mode == EditorMode::TaskSaseBlock
    {
        return None;
    }
    let Some(shape) = shape_of_editor(item.mode, item.body.trim().is_empty())
    else {
        return Some(
            "complete the task marker before adding a tag".to_string(),
        );
    };
    refuse_shape(shape, token, tag)
}

/// Structural proof that an editor item is a marker-only explicit-plus
/// existing-task tag edit. Backs both [`reject_editor_shape`] (so the TAGS
/// menu stays enabled) and `auto_apply::task_tag_lands` (so a unique match
/// may expand). The same forbidden-span / clean-item guard applies in
/// [`EditorMode::TaskTag`] and [`EditorMode::TaskToggle`].
pub(crate) fn existing_task_tag_item_eligible(item: &EditorItemParse) -> bool {
    if item.route.is_none()
        || item.block_id.is_none()
        || !item.dependencies.is_empty()
        || !item.blocked_tasks.is_empty()
        || !item.relations.is_empty()
        || !item.body.trim().is_empty()
        || !item.sub_bullets.is_empty()
        || item.spans.iter().any(|span| {
            matches!(
                span.kind,
                SpanKind::TaskToggleExplicitToggle
                    | SpanKind::Schedule
                    | SpanKind::Priority
                    | SpanKind::Snooze
                    | SpanKind::Fresh
                    | SpanKind::TaskType
                    | SpanKind::Directive
                    | SpanKind::PomodoroStart
                    | SpanKind::PomodoroClose
                    | SpanKind::Drawer
            )
        })
    {
        return false;
    }
    match item.mode {
        EditorMode::TaskTag => item
            .targets
            .iter()
            .all(|target| target.mode == EditorMode::TaskTag),
        EditorMode::TaskToggle => {
            if !item
                .targets
                .iter()
                .all(|target| target.mode == EditorMode::TaskToggle)
            {
                return false;
            }
            let plus_target =
                item.local_destination_markers.iter().any(|marker| {
                    marker.text.contains('+')
                        && !marker.text.contains('!')
                        && marker.section.is_none()
                        && marker.block_id.as_deref()
                            == item.block_id.as_deref()
                });
            existing_target_tag_eligible(
                item.route.is_some(),
                item.block_id.is_some(),
                plus_target,
                item.body.trim().is_empty(),
                item.sub_bullets.is_empty(),
                false,
            )
        }
        _ => false,
    }
}

/// Editor twin of [`files_notes_on_existing_task`]: an item that files notes
/// on explicit `@route+id` targets and holds none of the markers `%o` never
/// shares an item with. The typed tags go on those tasks, so nothing in the
/// notes can repeat or conflict with them.
pub(crate) fn existing_task_notes_item_eligible(
    item: &EditorItemParse,
) -> bool {
    item.route.is_some()
        && item.files_notes()
        && item.has_plus_target()
        && !item.has_span(|kind| {
            matches!(
                kind,
                SpanKind::TaskToggleExplicitToggle
                    | SpanKind::Snooze
                    | SpanKind::Fresh
                    | SpanKind::PomodoroStart
                    | SpanKind::PomodoroClose
            )
        })
}

/// Why a complete existing-task item refuses its typed tags, or `None` when
/// the target takes them.
pub(crate) fn existing_task_refusal(
    item: &EditorItemParse,
    token: &str,
) -> Option<String> {
    let refusal = reject_editor_shape(item, token, None)?;
    Some(if item.names_plus_target() {
        existing_task_tag_mix_error()
    } else {
        refusal
    })
}

/// Shared structural proof used by strict parsing and the editor's
/// token-removed completion probe.
pub(crate) fn existing_target_tag_eligible(
    resolved_route: bool,
    resolved_block_id: bool,
    explicit_plus: bool,
    empty_parent: bool,
    empty_children: bool,
    has_other_directives: bool,
) -> bool {
    resolved_route
        && resolved_block_id
        && explicit_plus
        && empty_parent
        && empty_children
        && !has_other_directives
}

pub(crate) fn existing_task_tag_mix_error() -> String {
    "`%o:<tag>` on `@route+id` shares its item only with a SASE edit and notes for that task (a drawer, `#type`, or `&`/`*`/`~` link needs those notes) — put anything else in a separate capture item".to_string()
}

/// Existing-task refusal copy: a task-tag directive creates, never edits.
pub(crate) fn existing_task_error(
    token: &str,
    tag: Option<&TaskTagEntry>,
) -> String {
    format!(
        "`{token}` {}; this item edits an existing task — press `g` on its Task Card (or edit the line) to add {}",
        tags_a_new_task(tag),
        tag_text(tag)
    )
}

/// The existing-task refusal for the first typed of `tags`, or `None` when
/// no tag was typed.
pub(crate) fn first_existing_task_error(
    tags: &[TaskTagIntent],
    catalog: &TaskTagCatalog,
) -> Option<String> {
    tags.iter().find_map(|intent| {
        intent
            .entry(catalog)
            .map(|tag| existing_task_error(&intent.token(), Some(tag)))
    })
}

/// Child-line refusal copy: a task-tag directive tags the task its own
/// line writes.
pub(crate) fn child_line_error(token: &str) -> String {
    format!(
        "`{token}` tags the task its own line writes — put it on the task's line"
    )
}

/// Refusal copy for a `%o:<name>` naming a tag Bob's own writers own. The
/// deprecated clock spellings also name the tag to write instead.
pub(crate) fn bob_owned_error(token: &str, owned: &BobOwnedTag) -> String {
    match owned.rewrite {
        Some(rewrite) => format!(
            "`{token}` names a deprecated tag — {}; write `%o:{rewrite}`",
            owned.owner
        ),
        None => format!(
            "`{token}` names a tag Bob owns — {}, so capture never writes it",
            owned.owner
        ),
    }
}

/// Refusal copy for a `%o:<name>` the catalog does not list: the near
/// names when there are any, else the listed catalog.
pub(crate) fn not_configured_error(
    token: &str,
    near: &[&str],
    catalog: &TaskTagCatalog,
) -> String {
    if near.is_empty() {
        let listed = catalog
            .entries()
            .iter()
            .filter(|entry| entry.listed)
            .map(|entry| entry.tag.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "`{token}` is not a configured tag — the tags are {listed}"
        );
    }
    let near = near
        .iter()
        .map(|name| format!("`%o:{name}`"))
        .collect::<Vec<_>>()
        .join(" or ");
    format!("`{token}` is not a configured tag — did you mean {near}?")
}

/// Two typed tags from one conflict group on a line: a task holds at most
/// one clock tag and one agent mode.
pub(crate) fn group_conflict_error(
    token: &str,
    earlier: &str,
    group: TaskTagGroup,
) -> String {
    format!(
        "`{token}` and `{earlier}` are both {} tags — keep one",
        group.as_str()
    )
}

/// A typed tag clashing with a tag the owning line already carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TagLineConflict {
    pub(crate) message: String,
    pub(crate) code: &'static str,
}

/// Duplicate and conflict check against the owning line's writable text,
/// read the way the vault reads it (code spans and Markdown links
/// ignored): `clock_tags::line_clock_tag` for the clock group,
/// `agent_tags::line_tags` for the agent group, and the shared
/// boundary-aware tag reader for ungrouped tags. The same tag is a
/// `duplicate_capture_marker`; another tag from the same group is a
/// `tag_conflict`.
pub(crate) fn line_conflict(
    token: &str,
    tag: &TaskTagEntry,
    body: &str,
) -> Option<TagLineConflict> {
    match tag.group {
        Some(TaskTagGroup::Clock) => {
            let writes_off = tag.name == OFF;
            match clock_tags::line_clock_tag(body) {
                clock_tags::ClockTag::None => None,
                clock_tags::ClockTag::Off { deprecated } if writes_off => {
                    let found = deprecated
                        .first()
                        .map_or(clock_tags::OFF_TAG, |tag| tag.as_str());
                    Some(duplicate(token, tag, found))
                }
                clock_tags::ClockTag::On if !writes_off => {
                    Some(duplicate(token, tag, clock_tags::ON_TAG))
                }
                // The other clock tag, or both (`#on` wins the vault read).
                line => Some(TagLineConflict {
                    message: clock_conflict_error(token, tag, &line),
                    code: crate::native::capture_language::TAG_CONFLICT_CODE,
                }),
            }
        }
        Some(TaskTagGroup::Agent) => {
            let (start, end, _) =
                agent_tags::line_tag_spans(body).into_iter().next()?;
            let found = &body[start..end];
            if found.eq_ignore_ascii_case(&tag.tag) {
                Some(duplicate(token, tag, found))
            } else {
                Some(TagLineConflict {
                    message: format!(
                        "`{token}` writes `{}`, but this line already has the agent tag `{found}` — keep one",
                        tag.tag
                    ),
                    code: crate::native::capture_language::TAG_CONFLICT_CODE,
                })
            }
        }
        None => clock_tags::line_tag_spelling(body, &tag.tag)
            .map(|found| duplicate(token, tag, found)),
    }
}

fn duplicate(token: &str, tag: &TaskTagEntry, found: &str) -> TagLineConflict {
    TagLineConflict {
        message: format!(
            "`{token}` writes `{}`, but this line already has `{found}` — keep one",
            tag.tag
        ),
        code: "duplicate_capture_marker",
    }
}

/// Clock-group conflict copy. It names the off spelling the line typed
/// (a deprecated `#untracked` stays `#untracked`), the way the duplicate
/// copy does.
fn clock_conflict_error(
    token: &str,
    tag: &TaskTagEntry,
    line: &clock_tags::ClockTag,
) -> String {
    if tag.name == OFF {
        return format!(
            "`{token}` makes this task off-clock, but `{}` keeps it on the clock — keep one",
            clock_tags::ON_TAG
        );
    }
    let found = match line {
        clock_tags::ClockTag::Off { deprecated }
        | clock_tags::ClockTag::Conflict { deprecated } => deprecated
            .first()
            .map_or(clock_tags::OFF_TAG, String::as_str),
        clock_tags::ClockTag::None | clock_tags::ClockTag::On => {
            clock_tags::OFF_TAG
        }
    };
    format!(
        "`{token}` keeps this task on the clock, but `{found}` makes it off-clock — keep one"
    )
}

fn refuse_shape(
    shape: CaptureShape,
    token: &str,
    tag: Option<&TaskTagEntry>,
) -> Option<String> {
    let writes = match shape {
        CaptureShape::NewTask => return None,
        CaptureShape::ExistingTask => {
            return Some(existing_task_error(token, tag));
        }
        CaptureShape::Project => project_hint(tag),
        CaptureShape::SubBullet => format!(
            "files under an existing task — press `g` on its Task Card (or edit the line) to add {}",
            tag_text(tag)
        ),
        CaptureShape::Bullet => "files a note bullet, not a task".to_string(),
        CaptureShape::Transfer => {
            "moves tasks, it does not create one".to_string()
        }
        CaptureShape::Reference => "files a reference, not a task".to_string(),
        CaptureShape::Record => "writes a record, not a task".to_string(),
        CaptureShape::Note => "writes a note, not a task".to_string(),
        CaptureShape::NotePull => {
            "pulls tasks, it does not create one".to_string()
        }
    };
    Some(format!(
        "`{token}` {}; this item {writes}",
        tags_a_new_task(tag)
    ))
}

/// What a task-tag directive does, for refusal copy.
fn tags_a_new_task(tag: Option<&TaskTagEntry>) -> String {
    match tag {
        Some(tag) if tag.name == OFF => "tags a new task off-clock".to_string(),
        Some(tag) => format!("tags a new task {}", tag.tag),
        None => "tags a new task".to_string(),
    }
}

/// The tag a refusal tells the user to add by hand.
fn tag_text(tag: Option<&TaskTagEntry>) -> &str {
    tag.map_or("the tag", |tag| tag.tag.as_str())
}

/// The new-project refusal tail: where the tag belongs instead.
fn project_hint(tag: Option<&TaskTagEntry>) -> String {
    match tag {
        Some(tag) if tag.name == OFF => "creates a project — set `offclock: true` in the new project note to default its tasks off-clock".to_string(),
        tag => format!(
            "creates a project — add {} to a task in the new project note",
            tag_text(tag)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::capture_language::{
        self, EditorMode, TaskTagName, TAG_CONFLICT_CODE,
    };
    use crate::native::task_tags::{bob_owned_tag, AGENT};

    fn editor_item(
        raw: &str,
    ) -> crate::native::capture_language::EditorItemParse {
        capture_language::parse_for_editor(raw)
            .items
            .into_iter()
            .next()
            .expect("item")
    }

    fn entry(name: &str) -> &'static TaskTagEntry {
        TaskTagCatalog::builtin_ref()
            .lookup(name)
            .expect("built-in")
    }

    const SHAPES: [CaptureShape; 9] = [
        CaptureShape::ExistingTask,
        CaptureShape::Project,
        CaptureShape::SubBullet,
        CaptureShape::Bullet,
        CaptureShape::Transfer,
        CaptureShape::Reference,
        CaptureShape::Record,
        CaptureShape::Note,
        CaptureShape::NotePull,
    ];

    /// `%o:off` copy, one entry per shape in [`SHAPES`].
    const PERCENT_O_OFF: [&str; 9] = [
        "`%o:off` tags a new task off-clock; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #off",
        "`%o:off` tags a new task off-clock; this item creates a project — set `offclock: true` in the new project note to default its tasks off-clock",
        "`%o:off` tags a new task off-clock; this item files under an existing task — press `g` on its Task Card (or edit the line) to add #off",
        "`%o:off` tags a new task off-clock; this item files a note bullet, not a task",
        "`%o:off` tags a new task off-clock; this item moves tasks, it does not create one",
        "`%o:off` tags a new task off-clock; this item files a reference, not a task",
        "`%o:off` tags a new task off-clock; this item writes a record, not a task",
        "`%o:off` tags a new task off-clock; this item writes a note, not a task",
        "`%o:off` tags a new task off-clock; this item pulls tasks, it does not create one",
    ];

    /// `%o:agent` copy, one entry per shape in [`SHAPES`].
    const PERCENT_O_AGENT: [&str; 9] = [
        "`%o:agent` tags a new task #agent; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #agent",
        "`%o:agent` tags a new task #agent; this item creates a project — add #agent to a task in the new project note",
        "`%o:agent` tags a new task #agent; this item files under an existing task — press `g` on its Task Card (or edit the line) to add #agent",
        "`%o:agent` tags a new task #agent; this item files a note bullet, not a task",
        "`%o:agent` tags a new task #agent; this item moves tasks, it does not create one",
        "`%o:agent` tags a new task #agent; this item files a reference, not a task",
        "`%o:agent` tags a new task #agent; this item writes a record, not a task",
        "`%o:agent` tags a new task #agent; this item writes a note, not a task",
        "`%o:agent` tags a new task #agent; this item pulls tasks, it does not create one",
    ];

    #[test]
    fn only_new_tasks_take_task_tags() {
        let off = entry(OFF);
        let agent = entry(AGENT);
        assert_eq!(
            refuse_shape(CaptureShape::NewTask, "%o:off", Some(off)),
            None
        );
        assert_eq!(refuse_shape(CaptureShape::NewTask, "%o:", None), None);
        for (index, shape) in SHAPES.into_iter().enumerate() {
            assert_eq!(
                refuse_shape(shape, "%o:off", Some(off)).as_deref(),
                Some(PERCENT_O_OFF[index])
            );
            assert_eq!(
                refuse_shape(shape, "%o:agent", Some(agent)).as_deref(),
                Some(PERCENT_O_AGENT[index])
            );
        }
        // The Stage-1 Tag row names no tag yet.
        assert_eq!(
            refuse_shape(CaptureShape::ExistingTask, "%o:", None).as_deref(),
            Some(
                "`%o:` tags a new task; this item edits an existing task — press `g` on its Task Card (or edit the line) to add the tag"
            )
        );
        assert_eq!(
            refuse_shape(CaptureShape::Project, "%o:", None).as_deref(),
            Some(
                "`%o:` tags a new task; this item creates a project — add the tag to a task in the new project note"
            )
        );
        assert_eq!(
            existing_task_error("%o:hide", Some(entry("hide"))),
            "`%o:hide` tags a new task #hide; this item edits an existing task — press `g` on its Task Card (or edit the line) to add #hide"
        );
    }

    #[test]
    fn existing_task_refusal_reports_the_first_typed_tag() {
        let intent =
            |name: &str| TaskTagIntent::new(TaskTagName::new(name), None);
        let catalog = TaskTagCatalog::builtin_ref();
        assert_eq!(first_existing_task_error(&[], catalog), None);
        assert_eq!(
            first_existing_task_error(&[intent(AGENT), intent(OFF)], catalog)
                .as_deref(),
            Some(PERCENT_O_AGENT[0])
        );
        assert_eq!(
            first_existing_task_error(&[intent(OFF), intent(AGENT)], catalog)
                .as_deref(),
            Some(PERCENT_O_OFF[0])
        );
    }

    #[test]
    fn resolver_copy_names_owners_near_names_and_groups() {
        let catalog = TaskTagCatalog::builtin_ref();
        assert_eq!(
            bob_owned_error("%o:ref", &bob_owned_tag("ref").expect("owned")),
            "`%o:ref` names a tag Bob owns — Bob writes `#ref` on reference tasks, so capture never writes it"
        );
        assert_eq!(
            bob_owned_error(
                "%o:offclock",
                &bob_owned_tag("offclock").expect("owned")
            ),
            "`%o:offclock` names a deprecated tag — `#offclock` is a deprecated spelling of `#off`; write `%o:off`"
        );
        assert_eq!(
            not_configured_error("%o:agnet", &["agent"], catalog),
            "`%o:agnet` is not a configured tag — did you mean `%o:agent`?"
        );
        assert_eq!(
            not_configured_error("%o:of", &["off", "on"], catalog),
            "`%o:of` is not a configured tag — did you mean `%o:off` or `%o:on`?"
        );
        assert_eq!(
            not_configured_error("%o:zzz", &[], catalog),
            "`%o:zzz` is not a configured tag — the tags are #agent, #off, #on, #hide"
        );
        assert_eq!(
            group_conflict_error("%o:on", "%o:off", TaskTagGroup::Clock),
            "`%o:on` and `%o:off` are both clock tags — keep one"
        );
    }

    #[test]
    fn line_conflicts_read_the_line_like_the_vault() {
        let off = entry(OFF);
        let on = entry("on");
        let agent = entry(AGENT);
        let hide = entry("hide");
        assert_eq!(
            child_line_error("%o:off"),
            "`%o:off` tags the task its own line writes — put it on the task's line"
        );
        let conflict = |tag, body| line_conflict("%o:off", tag, body);
        assert_eq!(conflict(off, "Fix it"), None);
        assert_eq!(
            conflict(off, "Fix it #off"),
            Some(TagLineConflict {
                message: "`%o:off` writes `#off`, but this line already has `#off` — keep one".to_string(),
                code: "duplicate_capture_marker",
            })
        );
        assert_eq!(
            conflict(off, "Fix it #offclock").map(|found| found.message),
            Some(
                "`%o:off` writes `#off`, but this line already has `#offclock` — keep one"
                    .to_string()
            )
        );
        let on_conflict = Some(TagLineConflict {
            message: "`%o:off` makes this task off-clock, but `#on` keeps it on the clock — keep one".to_string(),
            code: TAG_CONFLICT_CODE,
        });
        assert_eq!(conflict(off, "Fix it #on"), on_conflict);
        assert_eq!(conflict(off, "Fix it #on #off"), on_conflict);
        assert_eq!(conflict(off, "Fix it `#on`"), None);
        assert_eq!(
            line_conflict("%o:on", on, "Fix it #off"),
            Some(TagLineConflict {
                message: "`%o:on` keeps this task on the clock, but `#off` makes it off-clock — keep one".to_string(),
                code: TAG_CONFLICT_CODE,
            })
        );
        // A deprecated off spelling is named as typed, like the duplicate
        // copy names it.
        assert_eq!(
            line_conflict("%o:on", on, "Fix it #untracked"),
            Some(TagLineConflict {
                message: "`%o:on` keeps this task on the clock, but `#untracked` makes it off-clock — keep one".to_string(),
                code: TAG_CONFLICT_CODE,
            })
        );
        assert_eq!(line_conflict("%o:agent", agent, "Fix it #off"), None);
        assert_eq!(
            line_conflict("%o:agent", agent, "Fix it #Agent."),
            Some(TagLineConflict {
                message: "`%o:agent` writes `#agent`, but this line already has `#Agent` — keep one".to_string(),
                code: "duplicate_capture_marker",
            })
        );
        assert_eq!(
            line_conflict("%o:agent", agent, "Fix it #Agent_Plan."),
            Some(TagLineConflict {
                message: "`%o:agent` writes `#agent`, but this line already has the agent tag `#Agent_Plan` — keep one".to_string(),
                code: TAG_CONFLICT_CODE,
            })
        );
        assert_eq!(line_conflict("%o:agent", agent, "Fix it `#agent`"), None);
        // Ungrouped tags conflict only with themselves, read boundary-aware.
        assert_eq!(
            line_conflict("%o:hide", hide, "Fix #hide it"),
            Some(TagLineConflict {
                message: "`%o:hide` writes `#hide`, but this line already has `#hide` — keep one".to_string(),
                code: "duplicate_capture_marker",
            })
        );
        for body in [
            "Fix #hidden it",
            "Fix #hide/x it",
            "Fix `#hide` it",
            "see [x #hide](https://example.com)",
            "page#hide",
        ] {
            assert_eq!(line_conflict("%o:hide", hide, body), None, "{body}");
        }
    }

    #[test]
    fn existing_task_tag_item_eligible_accepts_clean_plus_targets() {
        for raw in [
            "@jobs+later",
            "@jobs+later %o:h",
            "@jobs+later %o:off",
            "@jobs+a @jobs+b",
            "@jobs+a @jobs+b %o:h",
            "@jobs+a @jobs+b %o:off",
        ] {
            let item = editor_item(raw);
            assert!(
                existing_task_tag_item_eligible(&item),
                "{raw:?}: mode={:?} targets={:?}",
                item.mode,
                item.targets
                    .iter()
                    .map(|target| target.mode)
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(
            editor_item("@jobs+later %o:h").mode,
            EditorMode::TaskToggle
        );
        assert_eq!(editor_item("@jobs+later %o:off").mode, EditorMode::TaskTag);
        assert_eq!(
            editor_item("@jobs+a @jobs+b %o:off").mode,
            EditorMode::TaskTag
        );
    }

    #[test]
    fn existing_task_tag_item_eligible_rejects_mixed_and_forbidden_shapes() {
        for raw in [
            "@jobs+a @jobs+b! %o:off",
            "@jobs+a @jobs+b#Notes",
            "@jobs:later %o:h",
            "@jobs+later! %o:h",
            "@jobs+later note %o:h",
            "@jobs+later %o:h\n- child",
            "@jobs+later %s1 %o:h",
            "@jobs+later #FIX %o:h",
            "@jobs+later #Notes %o:h",
        ] {
            assert!(
                !existing_task_tag_item_eligible(&editor_item(raw)),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn notes_items_take_a_tag_only_on_explicit_plus_targets() {
        for raw in [
            "@jobs+later note",
            "note about #hide @jobs+later",
            "@jobs+later\n- child",
            "@jobs+later#Notes\n- child",
            "@jobs+later %c",
            "@jobs+later #FIX\n- child",
            "@jobs+later &other:dep\n- child",
            "@jobs+a @jobs+b\n- child",
        ] {
            let item = editor_item(raw);
            assert!(existing_task_notes_item_eligible(&item), "{raw:?}");
            assert_eq!(
                reject_editor_shape(&item, "%o:hide", Some(entry("hide"))),
                None,
                "{raw:?}"
            );
            let end = raw.find('\n').unwrap_or(raw.len());
            let tagged = format!("{} %o:hide{}", &raw[..end], &raw[end..]);
            let item = editor_item(&tagged);
            assert!(item.diagnostics.is_empty(), "{tagged:?}: {item:?}");
        }
        for raw in [
            "@jobs+later",
            "@jobs+later#Notes",
            "@jobs:later\n- child",
            "^jobs:later\n- child",
            "@jobs+later!\n- child",
            "@jobs+a @jobs+b!\n- child",
            "@jobs+later %z:2d\n- child",
            "@jobs+later %f\n- child",
            "@jobs New task\n- child",
        ] {
            assert!(
                !existing_task_notes_item_eligible(&editor_item(raw)),
                "{raw:?}"
            );
        }
        // A recipe on an existing task leaves room for `agent` alone.
        for raw in ["@jobs+later %sase: #x", "@jobs+later %sase!\n- child"] {
            let item = editor_item(raw);
            assert_eq!(
                reject_editor_shape(&item, "%o:agent", Some(entry(AGENT))),
                None,
                "{raw:?}"
            );
            assert_eq!(
                reject_editor_shape(&item, "%o:hide", Some(entry("hide"))),
                Some(capture_language::existing_task_sase_mix_error()),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn the_editor_reports_a_tag_no_existing_task_action_takes() {
        for (raw, mixed) in [
            ("@jobs+later! %o:hide", true),
            ("@jobs+later &other:dep %o:hide", true),
            ("@jobs+later #FIX %o:hide", true),
            ("@jobs+later %f %o:hide\n- child", true),
            ("@jobs:later %o:hide", false),
            ("^jobs:later %o:hide\n- child", false),
        ] {
            let item = editor_item(raw);
            let error = item
                .diagnostics
                .iter()
                .find(|found| found.code == "task_tag_not_applicable")
                .unwrap_or_else(|| panic!("{raw:?}: {item:?}"));
            assert_eq!(
                error.message == existing_task_tag_mix_error(),
                mixed,
                "{raw:?}: {}",
                error.message
            );
            let (start, end) = error.range.expect("range");
            assert_eq!(&raw[start..end], "hide");
        }
        // An unfinished item is not judged yet.
        for raw in ["@jobs+later#Notes %o:hide", "@jobs+ %o:hide"] {
            assert!(
                !editor_item(raw)
                    .diagnostics
                    .iter()
                    .any(|found| found.code == "task_tag_not_applicable"),
                "{raw:?}"
            );
        }
    }
}
