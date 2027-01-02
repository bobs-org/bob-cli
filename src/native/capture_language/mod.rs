//! The capture grammar shared by `bob capture` and `bob capture-parse`.
//!
//! This module owns every position-agnostic classification rule for capture
//! text: draft-wide `@@` declarations, whitespace normalization, terminal
//! marker extraction, and `@token` routing. `capture/` layers execution
//! (files, clipboard, note mutation) on top of it, and `capture_parse.rs`
//! layers a span-aware, read-only editor view on the same functions. There
//! is exactly one grammar here; the editor path never re-implements token
//! classification.
//!
//! Fallible functions return `Result<T, String>` because this module has no
//! file I/O and therefore no use for `capture/`'s `CaptureError` kinds.
//! `capture/` wraps the returned message in `CaptureError::usage(...)`, so
//! the message text is the single source of truth for both callers.

mod alias_tip;
mod bare_name;
pub(crate) mod clip_placement;
mod close_log;
mod close_selection;
mod completion;
mod dependencies;
mod directive;
mod draft;
pub(crate) mod draft_refs;
mod drawer_bullet;
mod editor_classify;
mod editor_model;
mod editor_parse;
mod editor_pomodoro;
mod item;
mod line;
mod markers;
pub(crate) mod merge_in;
mod model;
mod move_bullet;
mod newline_edits;
pub(crate) mod notebook;
pub(crate) mod past;
pub(crate) mod place;
mod pomodoro_literal;
mod project_relationships;
mod project_tasks;
pub(crate) mod question_answer;
pub(crate) mod record;
pub(crate) mod record_ref;
mod relations;
pub(crate) mod req_bullets;
mod rewrite;
pub(crate) mod row_ids;
pub(crate) mod sase_block;
mod sase_expand;
pub(crate) mod section_bullet;
pub(crate) mod snooze;
pub(crate) mod spelling;
mod start_selection;
pub(crate) mod target_runs;
pub(crate) mod task_sources;
pub(crate) mod template;
pub(crate) mod todo_marks;
mod tokens;
pub(crate) mod transfer;
pub(crate) mod transfer_destination;
mod type_marker;

/// Revision of the capture grammar contract exposed to clients.
/// Revision 33 claims the terminal `z:<when>` snooze marker and the narrow
/// `@route:id!` snooze-drop spelling (previously literal task text or a
/// block-ID refusal); both parse cleanly and execution refuses them until
/// the mutation phase consumes them.
/// Revision 32 retires ALL-CAPS drawer structure; plain lines remain notes,
/// with a warning only when a container title matches a known drawer key.
/// Revision 31 claims a whole-draft `@route^id` as `task_goto` (previously
/// a complete empty-body `task` that execution refused as missing text).
/// Revision 30 admits whole-bold container drafts across task drawers,
/// project sections, notebook seeds, and record groups.
/// Revision 29 admits requirement bullets: checkbox bullets under a task or
/// requirement are requirements, nest beyond two levels beneath requirement
/// chains, report `req_marker` spans with a depth, and refuse `req_in_drawer`,
/// `req_parent`, `req_state`, and `req_depth`.
/// Revision 28 claims whole-draft `//query` as `note_goto` (previously
/// prose). Revision 27 adds the additive `record_field` need on record
/// items with keyless first-level bullets. Revision 26 adds notebook
/// section bullets (`- #Section` in a route-only `@nb` list or
/// `@parent^id@ %n` body). Revision 25 adds `@parent^id@ %n` notebook
/// creation. Revision 24 restores the established notebook span labels
/// with an additive `notebook` modifier. Revision 23 adds `#section^id`
/// on every route and notebook list, global, and forced destination
/// forms. Revision 22 makes sized `Nx` closes execute (see
/// `sized_pomodoro_close.md`); older clients parse the size as literal
/// task text.
/// Revision 35 moves schedule, priority, and snooze to line-owned `%s` /
/// `%p` / `%z` task directives; trailing `s:<N>`, `$<N>`, and `z:<when>`
/// retire with inline rewrites. Revision 34 admits child bullets under a
/// note-less existing-task link as notes, drawers, and requirements;
/// previously these links refused them.
/// Revision 36 adds the fresh task directives, which previously were
/// unknown.
/// Revision 37 adds the `%o` off-clock task directive, which writes `#off`
/// onto the new task its line creates; previously `%o` was an unknown
/// directive.
/// Revision 38 admits four-digit clock pins (`x=~HHMM` / `x=~HHMM+`) on
/// past recordings; three-or-more-digit suffixes were previously reserved.
/// Revision 39 admits all-link parent tails on past recordings and reports
/// their parsed existing-task lineup.
/// Revision 40 admits the inline Work Log star `x * <text>` (and the
/// incomplete `x *`) on close and past lines; previously a leading `*` was
/// a stray-marker error and a lone trailing one opened the Blocks picker.
/// Revision 41 scopes `%c` to its physical line: every line's clipboard
/// request files beneath its own anchor, and a bullet holding only `%c`
/// is a slot the clipboard rows replace; previously `%c` was item-wide
/// and every child site folded onto the parent line.
/// Revision 42 claimed whole-draft backslash queries for task_goto and
/// double-backslash queries for note_goto; slash queries were prose again,
/// and an empty-item-start slash aliased #.
/// Revision 43 restores whole-draft `/query` and `//query` Go To, with
/// `\query` and `\\query` as prose. The item-start alias keys are
/// rewrite-only: an empty item start's `.` types `@` and `\` types `#`;
/// `/` never aliases at a line start.
/// Revision 44 admits `+stem` record refs in record note text; previously
/// a `+` token there was `record_marker_unsupported`.
/// Revision 45 claims `record_ref` for `+` on record note text before
/// `task_parent`, gives `,` its own `record_ref` alias id, and stops the
/// task-type, `/`, and `=` relation menus from opening on record note text.
/// Revision 46 admits configured `@<digit><query>` route scopes in ordinary
/// local route slots. The editor reports `route_scope` with a route need;
/// strict capture refuses an unresolved scope rather than creating that
/// literal route.
/// Revision 47 claims first-level `- #selector` record section groups,
/// reports their selector spans and needs, and resolves or creates the
/// matching record H2; `/` aliases the section menu at that bullet start.
/// Grammar 48 makes exact record-ref stems at the token end open with no row
/// selected, and returns record-ref groups as a string label plus group key.
/// Grammar 49 adds the `%a` agent request task directive, which writes
/// `#agent` onto the new task its line creates (previously `%a` was an
/// unknown directive), and reserves the exact `#agent`, `#agent_plan`, and
/// `#agent_research` edge tags as task tags, never type markers. Capture
/// refuses the two retired spellings when they appear in a writable draft.
/// Grammar 50 replaces `%o` and `%a` with one `%o:<tag>` directive over the
/// task-tag catalog, written after the title in typed order. Bare `%o` and
/// `%o:` are incomplete (the editor needs `task_tag`; strict capture
/// refuses, bare `%o` with a `%o:off` rewrite), `%a` is a retired marker
/// that rewrites to `%o:agent`, and the `off_clock` / `agent_request` span
/// kinds become `task_tag_sigil` plus `task_tag`.
/// Grammar 51 admits marker-only `@route+id %o:<tag>` as a guarded,
/// tag-only edit of an open existing task; its parse mode is `task_tag`.
/// Grammar 52 adds opaque SASE recipe payloads to new tasks and explicit
/// `@route+id` edits, reports byte-accurate `sase_block_payload` spans, and
/// keeps those spans out of completion, rewrite, and route interpretation.
/// Grammar 53 retires the two legacy agent request tags and reserves them from
/// configuration and capture rewrites. It also lexes draft-local references
/// (`&-` / `&^id` plus the `*`, `~`, and `~~` forms), names standalone
/// blank-line tasks with a trailing `^id`, and reports `draft_ref` spans plus
/// the draft target table diagnostics; execution keeps refusing valid draft
/// refs until the planner phases land.
/// Grammar 54 lets configured machines own a SASE recipe through `%sase:name`;
/// machine spans and dry-run facts are emitted while payload bytes stay opaque.
/// Grammar 55 adds the `!` file modifier to `%c` and `%c<N>`: each clipboard
/// value's text is saved as a linked note, even when it names a file. The
/// order is count, then `!`; `%c!` was an unknown directive before.
/// Grammar 56 adds saved clips: `%c:<name>`, with an optional `!`, files the
/// clipboard values kept under that name and never reads the clipboard. Clip
/// spans gain `clip: {source, file, count?}`; `%c:<name>` was an unknown
/// directive before.
/// Grammar 57 adds a final `*` to `%c[N][!]`: an editor expands that site while
/// drafting, through `capture-rewrite --expand-clip`. Left in a draft it is
/// `clip.source: "pending"` and capture refuses it with `clip_not_expanded`;
/// `%c*` was an unknown directive before.
/// Grammar 58 lets a whole-item `!note:block-id` that names a question task
/// take bullets: `answer::`, `topic::`, `title::`, and plain details. One
/// capture then files the answer and finishes the question. Bullets under any
/// other task are still refused, as they all were before.
/// Grammar 59 lets an item that files notes on `@route+id` also carry
/// `%o:<tag>`, one recipe edit, or both. They edit that task, the item stays a
/// `sub_bullet`, and the capture result gains `task_edit`. Notes beside a tag
/// or recipe edit were refused before.
/// Grammar 60 retires the whole-draft `/query` and `//query` Go To claims:
/// both are ordinary capture text, and `capture-complete --goto` serves the
/// Go To rows for a plain query. The rewrite-only aliases now mean one thing
/// everywhere: an empty item start's `/` types `#` and `\` types `%`.
/// Grammar 61 lets a `>` transfer line claim its item before notebooks and
/// records do. An album, record, notebook, or prose destination is refused
/// by name; `@a+x > @album/record` used to file the whole line as a note in
/// the record. `\>` still keeps the line as text and now drops its backslash
/// in record and notebook text too.
/// Grammar 62 lets a `>` line merge into the notes that grammar 61 refused:
/// `@album/record`, `@notebook`, `@notebook+note`, `@prose#section`, and a
/// section of any of them. `@album/` is an unfinished line that needs a
/// `record`, and the transfer kinds gain `notebook` and `note_bullet`. After
/// `>`, a `/` opens an album's records and aliases `#` everywhere else.
/// Grammar 63 replaces the `topic::` bullet of an answered question by
/// `root::`, the area or root project it is filed under. The task's own root
/// needs no bullet, and `topic::` is refused as `invalid_question_answer`.
/// Grammar 64 keeps every line's meaning, but a capture that tags a task
/// `#agent` is refused as `agent_home_required` until the task has a block ID
/// and a home outside the inboxes.
/// Grammar 65 lets a trailing `^id` name the requirement or nested note it
/// ends, in task lists and new projects too, where it was refused as
/// `misplaced_project_task_id`. A lone `^` there is that row's own unfinished
/// ID instead of its task's, and a name that a line of the note or the draft
/// already ends in is refused as `block_id_in_use`.
/// Grammar 66 admits standalone indented `%sase:` and `%sase!` recipe lines
/// beneath a task's first line (equal to inline tails), changes
/// `expand_sase_directive` and `auto_apply.lead` to write that indented line,
/// and attaches a `Make recipe line` rewrite to refused child `- %sase:` bullets.
/// Grammar 67 accepts a typed `0` as an `x=` block count (`x=question0`,
/// `x=0question`, `x=0`): the session is recorded and takes no time. It was
/// `invalid_pomodoro_past` before.
/// Grammar 68 adds the bullet `record:: no` to an answered question, which
/// finishes it without a record. `record::no` was one of the answer's details
/// before, and `record:: no` was refused as an unknown field.
/// Grammar 69 reserves `auto` in the machine slot of a SASE tail, recipe
/// line or child fence. Capture resolves it to a configured name on save.
/// Grammar 70 lets note bullets nest as deep as they are indented, each at
/// most one level below the bullet above it. Only requirement chains could
/// pass two levels before. A deep `%c` or `%p` that earlier grammars dropped
/// is filed or refused.
pub(crate) const GRAMMAR_REVISION: u32 = 70;

#[cfg(test)]
mod tests;

pub(crate) use self::alias_tip::sigil_alias_tip_with;
pub(crate) use self::alias_tip::AliasStamp;
pub(crate) use self::alias_tip::SigilAliasTip;
pub(crate) use self::bare_name::can_spell_bare;
pub(crate) use self::bare_name::glued_named_start;
pub(crate) use self::bare_name::named_start_token;
pub(crate) use self::bare_name::start_name_spelling;
pub(crate) use self::bare_name::trailing_glued_timing;
pub(crate) use self::clip_placement::move_bullet_clip_error;
pub(crate) use self::clip_placement::project_parent_clip_error;
pub(crate) use self::clip_placement::task_minting_slot_error;
pub(crate) use self::close_log::assign_log_positions;
pub(crate) use self::close_log::lexical_worked_tasks_with_all;
pub(crate) use self::close_log::PositionalLogError;
pub(crate) use self::completion::caret_browse_route_at;
pub(crate) use self::completion::claimed_task_complete_tokens;
pub(crate) use self::completion::completion_field_at;
pub(crate) use self::completion::completion_field_at_with;
pub(crate) use self::completion::drawer_bullet_completion_at;
pub(crate) use self::completion::merge_in_completion_role;
pub(crate) use self::completion::notebook_section_bullet_completion_at;
pub(crate) use self::completion::past_segment_takes_no_time;
pub(crate) use self::completion::pomodoro_start_override_at;
pub(crate) use self::completion::project_task_block_id_detail;
pub(crate) use self::completion::project_task_move_detail;
pub(crate) use self::completion::relation_label_token_at;
pub(crate) use self::completion::row_id_prompt;
pub(crate) use self::completion::transfer_completion_role;
pub(crate) use self::completion::transfer_completion_sources;
pub(crate) use self::completion::work_log_completion_field_at;
pub(crate) use self::completion::CompletionContext;
pub(crate) use self::completion::CompletionField;
pub(crate) use self::completion::MergeInCompletionRole;
pub(crate) use self::completion::ProjectTaskMoveDetail;
pub(crate) use self::completion::TransferCompletionRole;
pub(crate) use self::dependencies::close_blocked_task_error;
pub(crate) use self::directive::classify_completion_token;
pub(crate) use self::directive::clip_not_expanded_error;
pub(crate) use self::directive::clip_not_read_error;
pub(crate) use self::directive::duplicate_task_family_message;
pub(crate) use self::directive::fresh_existing_task_error;
pub(crate) use self::directive::has_other_task_family_on_line;
#[cfg(test)]
pub(crate) use self::directive::incomplete_directive_error;
pub(crate) use self::directive::parse_clip_token;
pub(crate) use self::directive::registry as directive_registry;
pub(crate) use self::directive::task_directive_family;
pub(crate) use self::directive::CLIP_NOT_EXPANDED_CODE;
pub(crate) use self::directive::{
    duplicate_task_tag_message, edge_tag_teaching, malformed_task_tag_teaching,
    other_task_tag_names_on_line, task_tag_token, DirectiveSpec,
    TAG_CONFLICT_CODE, TASK_TAG_PREFIX,
};
pub(crate) use self::directive::{
    ClipToken, DirectiveKind, DirectiveOccurrence,
};
pub(crate) use self::draft::detect_list_header;
#[cfg(test)]
pub(crate) use self::draft::parse_capture_draft_line_owned;
#[cfg(test)]
pub(crate) use self::draft::parse_capture_draft_line_owned_with;
#[cfg(test)]
pub(crate) use self::draft::parse_capture_draft_with_options;
pub(crate) use self::draft::parse_capture_draft_with_options_coded;
#[cfg(test)]
pub(crate) use self::draft::parse_capture_text_line_owned;
#[cfg(test)]
pub(crate) use self::draft::parse_capture_text_with_options;
pub(crate) use self::draft::split_capture_draft;
#[cfg(test)]
pub(crate) use self::draft::split_capture_draft_with_sase_blocks;
pub(crate) use self::draft::split_physical_lines;
pub(crate) use self::draft::template_list_error;
pub(crate) use self::drawer_bullet::authored_level_groups;
pub(crate) use self::drawer_bullet::empty_drawer_bullet_error;
pub(crate) use self::drawer_bullet::first_level_groups as drawer_bullet_groups;
pub(crate) use self::drawer_bullet::multi_note_marker_message;
pub(crate) use self::drawer_bullet::multi_note_priority_error_for;
pub(crate) use self::drawer_bullet::multi_note_schedule_error_for;
pub(crate) use self::drawer_bullet::DrawerBulletTarget;
pub(crate) use self::editor_model::DependencyEntry;
pub(crate) use self::editor_model::DependencyTarget;
pub(crate) use self::editor_model::DependencyTargetKind;
pub(crate) use self::editor_model::Diagnostic;
pub(crate) use self::editor_model::DiagnosticRewrite;
pub(crate) use self::editor_model::EditorGlobalDestination;
pub(crate) use self::editor_model::EditorItemParse;
pub(crate) use self::editor_model::EditorMergeIn;
pub(crate) use self::editor_model::EditorMode;
pub(crate) use self::editor_model::EditorParse;
pub(crate) use self::editor_model::EditorTarget;
pub(crate) use self::editor_model::EditorTransfer;
pub(crate) use self::editor_model::EditorTransferDestinationKind;
pub(crate) use self::editor_model::EditorTransferItem;
pub(crate) use self::editor_model::Need;
pub(crate) use self::editor_model::RelationDirection;
pub(crate) use self::editor_model::RelationEntry;
pub(crate) use self::editor_model::RelationshipOwner;
pub(crate) use self::editor_model::Severity;
pub(crate) use self::editor_model::Span;
pub(crate) use self::editor_model::SpanKind;
pub(crate) use self::editor_parse::editor_draft_targets;
pub(crate) use self::editor_parse::editor_item_at;
pub(crate) use self::editor_parse::editor_item_at_with;
pub(crate) use self::editor_parse::editor_item_index_at;
pub(crate) use self::editor_parse::parse_for_editor;
pub(crate) use self::editor_parse::parse_for_editor_with;
pub(crate) use self::editor_parse::tokenize_line_with_spans;
pub(crate) use self::editor_pomodoro::cursor_in_close_log_text;
pub(crate) use self::item::{session_equals_token, EqualsToken};
pub(crate) use self::line::album_holds_no_tasks_error;
pub(crate) use self::line::bank_holds_no_tasks_error;
pub(crate) use self::line::is_bank_hub_route;
pub(crate) use self::line::is_vault_root_route;
pub(crate) use self::line::missing_text_error;
pub(crate) use self::line::normalize_task_text;
pub(crate) use self::line::notebook_holds_no_tasks_error;
pub(crate) use self::line::prose_holds_no_tasks_error;
pub(crate) use self::line::root_holds_no_tasks_error;
pub(crate) use self::line::selector_slug;
#[cfg(test)]
pub(crate) use self::markers::extract_terminal_markers;
pub(crate) use self::markers::is_route_token;
#[cfg(test)]
pub(crate) use self::markers::parse_priority_token;
#[cfg(test)]
pub(crate) use self::markers::parse_retired_priority_token;
#[cfg(test)]
pub(crate) use self::markers::parse_schedule_token;
pub(crate) use self::markers::unused_project_note_offer_pomodoro_error;
pub(crate) use self::markers::unused_project_note_pomodoro_error;
pub(crate) use self::markers::POMODORO_CLOSE_INTERNAL_BULLETS_ERROR;
pub(crate) use self::markers::POMODORO_START_FORCED_ERROR;
pub(crate) use self::model::close_selection_is_explicit;
pub(crate) use self::model::tokenize_with_spans;
pub(crate) use self::model::AuthoredDepth;
pub(crate) use self::model::AuthoredSubBullet;
pub(crate) use self::model::CaptureKind;
pub(crate) use self::model::CaptureParseOptions;
pub(crate) use self::model::ClipAnchor;
pub(crate) use self::model::ClipAnchorKind;
pub(crate) use self::model::ClipRequest;
pub(crate) use self::model::ClipSource;
pub(crate) use self::model::ClipSourceIdentity;
pub(crate) use self::model::CloseLogEntry;
pub(crate) use self::model::CloseLogOrigin;
pub(crate) use self::model::CloseSize;
pub(crate) use self::model::DrawerSelector;
pub(crate) use self::model::EditorParseOptions;
pub(crate) use self::model::FanoutContext;
pub(crate) use self::model::ListContext;
pub(crate) use self::model::ListKind;
pub(crate) use self::model::MergeInClause;
pub(crate) use self::model::MergeInSource as ParsedMergeInSource;
pub(crate) use self::model::MoveBullet;
pub(crate) use self::model::MoveChoiceBullet;
pub(crate) use self::model::MoveVia;
pub(crate) use self::model::ParsedCaptureDraft;
pub(crate) use self::model::ParsedCaptureItem;
pub(crate) use self::model::ParsedCaptureText;
pub(crate) use self::model::ParsedDependency;
pub(crate) use self::model::ParsedDependencyTarget;
pub(crate) use self::model::ParsedDependencyTargetKind;
pub(crate) use self::model::ParsedRelation;
pub(crate) use self::model::PastEdge;
pub(crate) use self::model::PastSegment;
pub(crate) use self::model::PastSegmentKind;
pub(crate) use self::model::PastStackPos;
pub(crate) use self::model::PomodoroAdjustSpec;
pub(crate) use self::model::PomodoroCloseSpec;
pub(crate) use self::model::PomodoroLinkSpelling;
pub(crate) use self::model::PomodoroMergeSpec;
pub(crate) use self::model::PomodoroPastSpec;
pub(crate) use self::model::PomodoroPastTaskLink;
pub(crate) use self::model::PomodoroShiftSpec;
pub(crate) use self::model::PomodoroSplitSpec;
pub(crate) use self::model::PomodoroStartSpec;
pub(crate) use self::model::ProjectNoteForm;
pub(crate) use self::model::ProjectTaskId;
pub(crate) use self::model::RawLine;
pub(crate) use self::model::RefParentSource;
pub(crate) use self::model::RouteScopeKind;
pub(crate) use self::model::SubBulletTarget;
pub(crate) use self::model::TaskTagIntent;
#[cfg(test)]
pub(crate) use self::model::TaskTagName;
pub(crate) use self::model::TaskToggleIntent;
pub(crate) use self::model::TemplateRowSummary;
pub(crate) use self::newline_edits::newline_edits;
pub(crate) use self::newline_edits::preferred_eol;
pub(crate) use self::newline_edits::NewlineEdit;
pub(crate) use self::notebook::{
    candidate_notebook_route, candidate_notebook_routes,
    discover_notebook_creates, notebook_section_ambiguous_message,
    notebook_section_near_miss_message, notebook_sections,
    resolve_notebook_section, staged_notebook_sections,
    DiscoveredNotebookCreate, NotebookRouteInfo, NotebookRoutePolicy,
    NotebookSectionResolution,
};
pub(crate) use self::pomodoro_literal::canonicalize_exact_name;
pub(crate) use self::project_tasks::{
    classify_project_row, split_leading_checkbox, ProjectRow,
};
pub(crate) use self::record::album_task_home_invalid_message;
pub(crate) use self::record::candidate_collection_routes;
pub(crate) use self::record::candidate_dirs;
pub(crate) use self::record::is_addressable_update_stem;
pub(crate) use self::record::record_section_target_at;
pub(crate) use self::record::AlbumRouteMeta;
pub(crate) use self::record::PerRouteDecision;
pub(crate) use self::record::RecordNoteIntent;
pub(crate) use self::record::RecordRoutePolicy;
pub(crate) use self::record::ALBUM_HOLDS_NO_TASKS_CODE;
pub(crate) use self::record::ALBUM_SCHEMA_INVALID_CODE;
pub(crate) use self::record::BANK_HOLDS_NO_TASKS_CODE;
pub(crate) use self::record::PROSE_HOLDS_NO_TASKS_CODE;
pub(crate) use self::record::RECORD_ASSIST_VERSION;
pub(crate) use self::record::RECORD_DISCOVERY_INCOMPLETE_CODE;
pub(crate) use self::record::ROOT_HOLDS_NO_TASKS_CODE;
pub(crate) use self::record_ref::record_completion_at;
pub(crate) use self::record_ref::RecordCompletionClaim;
pub(crate) use self::rewrite::apply_text_edits;
pub(crate) use self::rewrite::bullet_sigil_may_need_notebook_policy;
pub(crate) use self::rewrite::drawer_marker_may_need_notebook_policy;
pub(crate) use self::rewrite::record_sigil_may_need_album_policy;
pub(crate) use self::rewrite::req_marker_may_need_notebook_policy;
pub(crate) use self::rewrite::rewrite_draft;
pub(crate) use self::rewrite::rewrite_draft_with;
pub(crate) use self::rewrite::slash_route_may_need_album_policy;
pub(crate) use self::rewrite::unchanged_rewrite;
pub(crate) use self::rewrite::DraftRewrite;
pub(crate) use self::rewrite::RewritePolicies;
pub(crate) use self::rewrite::RewriteRule;
pub(crate) use self::rewrite::TextEdit;
pub(crate) use self::sase_block::{
    before_sase_tail, edit_range_before_tail, empty_sase_block_error,
    existing_task_sase_mix_error, mask_inline_tails, sase_machine_clear_error,
    SaseBlockIntent, SaseBlockSyntax, SaseMachine, INCOMPLETE_SASE_BLOCK_CODE,
    SASE_MACHINE_CLEAR_CODE, UNSUPPORTED_SASE_BLOCK_CODE,
};
pub(crate) use self::sase_expand::expand_sase_directive;
pub(crate) use self::sase_expand::open_before;
pub(crate) use self::sase_expand::prove_sase_directive_expansion;
pub(crate) use self::sase_expand::sase_shortcut_preflight;
pub(crate) use self::sase_expand::sase_sigil_preflight;
pub(crate) use self::sase_expand::space_sase_recipe;
#[cfg(test)]
pub(crate) use self::sase_expand::SaseDirectiveExpansion;
pub(crate) use self::sase_expand::{SaseAutoFill, StoredRecipeRequirement};
pub(crate) use self::tokens::is_block_id;
pub(crate) use self::tokens::is_pomodoro_selector_component;
pub(crate) use self::type_marker::completion_at_raw as task_type_completion_at;
pub(crate) use self::type_marker::not_applicable_error;
pub(crate) use self::type_marker::resolve_accepted_type_name;
pub(crate) use self::type_marker::resolve_exact_type_name;
pub(crate) use self::type_marker::scan_line;
pub(crate) use self::type_marker::unmatched_type_display;
pub(crate) use self::type_marker::ResolvedTypeName;
pub(crate) use self::type_marker::TypeMarkerOccurrence;
pub(crate) use self::type_marker::{replacement_for, TypeMarker};
