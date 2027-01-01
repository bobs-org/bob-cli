use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsString,
    fs,
    io::{self, IsTerminal, Read, Write},
    iter,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use chrono::{Datelike, Days, NaiveDate};
use clap::{
    builder::OsStringValueParser, error::ErrorKind, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::json;

use super::{
    capture_clip, capture_drawers, capture_language,
    capture_language::{
        is_block_id, unused_project_note_offer_pomodoro_error,
        unused_project_note_pomodoro_error, AuthoredSubBullet, CaptureKind,
        CaptureParseOptions, ClipRequest, ClipSource, DrawerSelector,
        ListContext, ListKind, ParsedCaptureItem, ParsedCaptureText,
        ParsedDependencyTarget, ParsedDependencyTargetKind, ParsedRelation,
        PomodoroAdjustSpec, PomodoroCloseSpec, PomodoroMergeSpec,
        PomodoroShiftSpec, PomodoroSplitSpec, PomodoroStartSpec,
        ProjectNoteForm, RelationDirection, SubBulletTarget, TaskToggleIntent,
        POMODORO_CLOSE_INTERNAL_BULLETS_ERROR, POMODORO_START_FORCED_ERROR,
    },
    capture_pomodoro_close, capture_pomodoro_start, capture_pomodoros,
    capture_project_note, capture_schedule_log, capture_task_toggle,
    capture_templates, collect_done, config, env as bob_env, markdown,
    note_tasks,
    note_tasks::{BlockIdLookup, RefLookup},
    ob, plan_budget, pomodoro,
    projects::{
        frontmatter_is_area, frontmatter_is_project, frontmatter_value,
        parse_frontmatter, ProjectStatus,
    },
    ref_jobs,
    style::Styler,
    task_block_layout, task_status_groups,
    url_routing::{self, RefIntent, UrlIntent, UrlRoutingPolicy},
    vault_links,
};

pub(crate) use super::capture_language::is_route_token;

const COMMAND_NAME: &str = "bob capture";
pub(crate) const INBOX_FILE: &str = "mac_inbox.md";

mod agent_links;
mod agent_needs;
mod agent_todos;
mod agent_waits;
mod attachments;
mod batch;
mod batch_move;
mod block_diff;
mod blocked_tasks;
mod blocks_mirror;
mod budget;
pub(crate) mod cli;
mod clip_blocks;
pub(crate) mod clip_expand;
mod clip_sites;
mod close_after;
mod commit;
mod confirm_command;
mod copy_text;

#[cfg(test)]
pub(crate) fn test_fail_rename_at(target: Option<&Path>) {
    commit::RENAME_FAIL_TARGET.with(|slot| {
        *slot.borrow_mut() = target.map(Path::to_path_buf);
    });
}

/// Run `edits` one by one, each between the planning and the write of one
/// capture on this thread.
#[cfg(test)]
pub(crate) fn test_edit_before_commit(edits: Vec<Box<dyn FnOnce()>>) {
    commit::EDITS_BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = edits.into());
}
mod dependencies;
mod dependency_drop;
mod ensure_next;
mod event_conflict;
mod existing_task_link;
pub(crate) mod gap_note;
mod idea_home;
mod idea_pairs;
mod inbox_route;
mod jump;
mod keep_moving_net;
mod label_facts;
mod link_guard;
mod machine;
mod mail_close;
mod meet_event_run;
mod merge_in;
mod merge_in_pending;
pub(crate) mod move_choice;
pub(crate) mod move_consequence;
mod note_graph_facts;
mod note_pull;
pub(crate) mod notebook_bullets;
mod notebook_create;
mod notebook_note;
pub(crate) mod notebook_place;
mod offer_verdicts;
mod open_notes;
mod output;
mod own_draft;
mod plan;
pub(crate) use plan::route_holds_no_tasks;
pub(crate) use plan::route_is_prose_note;
pub(crate) use plan::scheduled_date_string;
mod pomodoro_adjust;
mod pomodoro_blocks;
mod pomodoro_close;
mod pomodoro_insert;
mod pomodoro_link;
mod pomodoro_merge;
pub(super) mod pomodoro_past;
mod pomodoro_split;
mod pomodoro_start;
pub(crate) mod pomodoro_timeline;
mod preview_marks;
mod project_deps;
mod project_note;
mod project_rows;
mod pull_in;
mod pull_in_copy;
mod question_answer;
mod question_close;
mod record_note;
mod relation_gesture;
mod relation_sources;
mod relations;
mod relations_cancel;
mod relations_close;
mod relations_complete;
mod relations_dependents;
mod relations_mentions;
mod relations_merge;
mod relations_mirror;
mod req_choice;
mod req_close;
mod req_placement;
pub(crate) mod request_context;
mod row_links;
pub(crate) mod sections;
pub(crate) mod shell_guard;
mod snooze;
mod start_output;
mod sub_bullet;
mod task_blocks;
mod task_complete;
mod task_theme;
mod task_toggle;
#[cfg(test)]
mod tests;
mod todo_rows;
pub(crate) mod took;
mod transfer;
mod transfer_pending;
mod unresolved_links;

use agent_links::TaggedTask;
use agent_todos::*;
use batch::*;
use block_diff::*;
use blocked_tasks::*;
use blocks_mirror::*;
use budget::*;
use cli::*;
use clip_sites::*;
use commit::*;
use confirm_command::*;
use dependencies::*;
use dependency_drop::*;
use ensure_next::*;
use event_conflict::*;
use inbox_route::*;
use link_guard::*;
use mail_close::*;
use meet_event_run::*;
use note_pull::*;
use open_notes::*;
use output::*;
use plan::*;
use pomodoro_adjust::*;
use pomodoro_blocks::*;
use pomodoro_close::*;
use pomodoro_insert::*;
use pomodoro_link::*;
use pomodoro_merge::*;
use pomodoro_split::*;
use pomodoro_start::*;
use preview_marks::*;
use project_deps::*;
use project_note::*;
use project_rows::*;
use pull_in::*;
use question_answer::*;
use question_close::*;
use record_note::*;
use relations::*;
use relations_cancel::*;
use relations_close::*;
use relations_complete::*;
use relations_mentions::*;
use relations_mirror::*;
use row_links::*;
use sections::*;
use start_output::*;
use sub_bullet::*;
use task_blocks::*;
use task_complete::*;
use task_theme::*;
use task_toggle::*;
use todo_rows::*;

pub(crate) use agent_needs::tags_agent;

/// Render a proved clip-free item with the actual new-task child writer.
pub(crate) fn draft_child_rows(
    parsed: &capture_language::ParsedCaptureText,
) -> Result<Vec<String>, CaptureError> {
    debug_assert!(!parsed.has_clip_site());
    clip_sites::child_row_texts(parsed, |_, _, _| Vec::new())
}
pub(crate) use batch::{CaptureBatchPlanner, StagedTextFile};
pub(crate) use block_diff::block_depths;
pub(crate) use close_after::prepare_close_after;
pub(crate) use commit::{
    changed_after_planning, read_failed, validate_target_parent,
    write_staged_files, write_staged_files_guarded,
};
pub(crate) use existing_task_link::{
    link_existing_task, list_today_link_pomodoros, today_error_code,
    ExistingTaskLinkOutcome, TodayPomodoroRow,
};
pub(crate) use inbox_route::pair_task_lines;
pub(crate) use meet_event_run::{
    bare_start_final_interval_with, bare_start_interval_with,
    compute_event_run_with, is_meet_name, latest_closed_end_pub,
    unnamed_start_target, unnamed_start_target_with,
};
pub(crate) use output::{CaptureError, CaptureFailureKind, Placement};
pub(crate) use own_draft::{capture_draft, CapturedDraft};
pub(crate) use plan::{format_task_line, inbox_route, route_label};
pub(crate) use pomodoro_adjust::{
    adjustment_duration_for_range, clock_stamp, format_adjusted_range,
    normalize_minutes, parse_adjustment_range, session_clock, set_ledger_clock,
    splice_adjusted_range, AdjustRange, ClockKind, ClockStamp, SessionClock,
};
pub(crate) use pomodoro_insert::{
    insertion_text_preserving_line_endings, select_default_pomodoro_line,
    DefaultPomodoroBranch, DefaultPomodoroSelection,
};
pub(crate) use relation_gesture::{
    prepare_relation_gesture, PreparedRelationGesture, RelationGestureError,
    RelationGestureRequest,
};
pub(crate) use row_links::row_born_open;
pub(crate) use sections::{
    append_h2_at_end, document_line_ending, empty_section_insertion_text,
    h2_tasks_body_start, insert_at, insert_task_line, line_spans,
    non_tasks_section_headings, section_completion_rows, LineSpan,
    SectionHeading,
};
pub(crate) use sub_bullet::{
    dominant_indent_unit, first_child_indentation,
    first_direct_managed_log_line, first_direct_managed_log_start,
    first_direct_schedule_log_start, leading_spaces_or_tabs_len,
    leading_whitespace, list_item_body, list_marker_len,
    nearest_shallower_list_item_parent, parse_managed_task_log_marker,
    ManagedTaskLogKind, MANAGED_TASK_LOG_LABELS,
};
pub(crate) use task_theme::CaptureTaskThemeContext;

/// Apply the shared lineup clock rule to a named Pomodoro against staged
/// task-note edits. This lets `capture-pomodoro-name` preview and write the
/// same post-image without maintaining a second clock resolver.
pub(crate) fn restamp_named_pomodoro_clock(
    bob_dir: &Path,
    day_file: &Path,
    day_relative: &Path,
    day_contents: String,
    entry_line: usize,
    task_postimages: &[(PathBuf, String)],
    now: chrono::NaiveDateTime,
) -> Result<String, CaptureError> {
    let mut planner = CaptureBatchPlanner::default();
    planner.stage(day_file, day_contents)?;
    for (path, postimage) in task_postimages {
        planner.stage(path, postimage.clone())?;
    }
    let mut warnings = Vec::new();
    meet_event_run::restamp_session_clock(
        &mut planner,
        bob_dir,
        day_file,
        day_relative,
        entry_line,
        now,
        false,
        &mut warnings,
    )?;
    planner.read_existing(day_file)
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    if let Some(hit) = super::capture_flag_guard::find_unknown_flag(
        &args,
        &super::capture_flag_guard::capture_spec(),
    ) {
        return reject_unknown_flag(hit, &mut command);
    }
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    if matches.get_flag("expand") {
        return expand_capture(&matches, output_format);
    }
    if shell_guard::stdout_is_redirect_target().is_some() {
        return print_capture_error(
            CaptureError::usage_code(
                shell_guard::SHELL_ATE_TRANSFER_ARROW_MESSAGE,
                shell_guard::SHELL_ATE_TRANSFER_ARROW_CODE,
            ),
            output_format,
        );
    }
    let request = match CaptureRequest::from_matches(&matches) {
        Ok(request) => request,
        Err(error) => return print_capture_error(error, output_format),
    };
    if request.argv
        && let Some(message) =
            shell_guard::expanded_tilde_message(&request.raw_text)
    {
        return print_capture_error(
            CaptureError::usage_code(
                message,
                shell_guard::SHELL_EXPANDED_TILDE_CODE,
            ),
            output_format,
        );
    }
    if request.argv && shell_guard::stdin_is_redirect_target().is_some() {
        return print_capture_error(
            CaptureError::usage_code(
                shell_guard::SHELL_ATE_MERGE_IN_ARROW_MESSAGE,
                shell_guard::SHELL_ATE_MERGE_IN_ARROW_CODE,
            ),
            output_format,
        );
    }

    let pending_request = request.clone();
    match capture(request) {
        Ok(result) => {
            print_success(&result, output_format);
            0
        }
        Err(mut error) => {
            if output_format == OutputFormat::Json {
                transfer_pending::attach(&mut error, &pending_request);
                merge_in_pending::attach(&mut error, &pending_request);
            }
            print_capture_error(error, output_format)
        }
    }
}

/// Reject an unknown alphabetic option found where TEXT would begin: exit 2
/// with clap's unexpected-argument wording, or the JSON error envelope when
/// `--format json` preceded the flag. Nothing is written.
fn reject_unknown_flag(
    hit: super::capture_flag_guard::GuardHit,
    command: &mut ClapCommand,
) -> i32 {
    let message =
        super::capture_flag_guard::unexpected_argument_message(&hit.flag);
    if hit.format_json {
        return print_capture_error(
            CaptureError::usage(message),
            OutputFormat::Json,
        );
    }
    print_clap_error(command.error(ErrorKind::UnknownArgument, message))
}

#[derive(Serialize)]
struct CaptureExpansionOutput {
    ok: bool,
    expanded: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<capture_language::template::TemplateSummary>,
}

fn expand_capture(matches: &ArgMatches, output_format: OutputFormat) -> i32 {
    if let Err(error) = validated_template_origin(matches) {
        return print_capture_error(error, output_format);
    }
    let raw = match raw_text_from_matches(matches) {
        Ok(raw) => raw,
        Err(error) => return print_capture_error(error, output_format),
    };
    // Template field masking must resolve against the effective vault, not
    // the default: `--bob-dir`/`-b` wins over `BOB_DIR`, so a record route in
    // another vault keeps its opaque field values during expansion.
    let record_policy = super::capture_record::record_policy_for_draft(
        &cli::bob_dir_from_matches(matches),
        &raw,
    );
    let template_analysis = capture_language::template::analyze_for_capture(
        &raw,
        Some(&record_policy),
    );
    let expansion = match capture_language::template::expand_with_analysis(
        &raw,
        &template_analysis,
    ) {
        Ok(expansion) => expansion,
        Err(issue) => {
            return print_capture_error(
                CaptureError::usage_code(issue.message(), issue.code()),
                output_format,
            );
        }
    };
    let (expanded, template) = match expansion {
        Some(expansion) => (expansion.text, Some(expansion.summary)),
        None => (raw, None),
    };
    match output_format {
        OutputFormat::Human => match io::stdout()
            .lock()
            .write_all(expanded.as_bytes())
        {
            Ok(()) => 0,
            Err(error) => {
                // A reader that closed the pipe got what it asked for:
                // end quietly instead of reporting the failed write.
                if error.kind() == io::ErrorKind::BrokenPipe {
                    return 0;
                }
                eprintln!("{COMMAND_NAME}: failed to write expansion: {error}");
                1
            }
        },
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string(&CaptureExpansionOutput {
                    ok: true,
                    expanded,
                    template,
                })
                .expect("serialize capture expansion")
            );
            0
        }
    }
}

/// Load the URL routing policy for `capture`. `-R` disables routing;
/// a config error warns and disables it too (a bare URL then simply
/// stays a task). A `capture: false` toggle disables it silently.
fn load_capture_routing(no_ref: bool) -> Option<UrlRoutingPolicy> {
    if no_ref {
        return None;
    }
    match UrlRoutingPolicy::load() {
        Ok(policy) => policy.capture.then_some(policy),
        Err(error) => {
            eprintln!("{COMMAND_NAME}: warning: URL routing is off: {error}");
            None
        }
    }
}

fn capture(mut request: CaptureRequest) -> Result<CaptureResult, CaptureError> {
    // Hold the request caches for the whole capture, including the
    // planner and the budget's before/after close vaults. Nested
    // `plan_capture_batch` scopes keep these facts; drop clears them
    // so a later resolve on this thread cannot reuse them.
    let _request_scope = request_context::RequestScope::enter();
    let routing = load_capture_routing(request.no_ref);
    let (batch, pull_in) = plan_with_pull_in(&mut request, routing.as_ref())?;
    capture_finish(request, batch, pull_in)
}

#[cfg(test)]
fn capture_with_sase_blocks(
    mut request: CaptureRequest,
) -> Result<CaptureResult, CaptureError> {
    let _request_scope = request_context::RequestScope::enter();
    let routing = load_capture_routing(request.no_ref);
    let (batch, pull_in) =
        pull_in::plan_with_pull_in_using(&mut request, |req| {
            plan_capture_batch_with_sase_blocks(req, routing.as_ref())
        })?;
    capture_finish(request, batch, pull_in)
}

/// Refuse a write set that adds an `#agent` family tag or edits a task-owned
/// `sase` block while an agent runs this capture.
fn refuse_agent_requests(
    batch: &PlannedCaptureBatch,
    task_settings: &note_tasks::NoteTaskSettings,
) -> Result<(), CaptureError> {
    crate::native::agent_tags::refuse_added_for_agent_with_settings(
        batch
            .text_files
            .iter()
            .filter(|file| {
                crate::native::agent_tags::is_markdown_path(&file.target)
            })
            .map(|file| {
                (file.original_target.as_str(), file.updated_target.as_str())
            }),
        task_settings,
    )
    .map_err(|message| {
        CaptureError::usage_code(
            message,
            crate::native::agent_tags::AGENT_REQUEST_REFUSED,
        )
    })
}

fn capture_finish(
    request: CaptureRequest,
    mut batch: PlannedCaptureBatch,
    pull_in: PullInJson,
) -> Result<CaptureResult, CaptureError> {
    if let Some(expected) = request.expect_clip_sha256.as_deref() {
        let actual = batch.clip_sha256.as_deref();
        if actual.is_none_or(|actual| !expected.eq_ignore_ascii_case(actual)) {
            return Err(CaptureError::usage_code(
                "clipboard changed after preview",
                "clip_changed",
            ));
        }
    }
    if request.require_inbox_route_choice
        && batch
            .inbox_route
            .candidates
            .iter()
            .any(|candidate| candidate.answer.is_none())
    {
        return Err(CaptureError::inbox_route_choice_required(
            &batch.inbox_route,
            &batch.move_choice,
        ));
    }
    if !request.dry_run
        && let Some(report) = batch.mail_close.as_ref()
    {
        refuse_unconfirmed(&request, report)?;
    }
    append_plan_budget(&request, &mut batch)?;
    let theme_refs = append_theme_refs(&request, &mut batch);
    append_unconfigured_theme_warnings(&request, &mut batch);
    let open_notes = build_open_notes(&request.bob_dir, &batch);
    let jump = match batch.req_jump.as_ref() {
        Some(target) if target.requirement.is_some() => {
            req_placement::build_req_capture_jump(
                &request.bob_dir,
                &batch,
                target,
                &batch.req_owners,
                &batch.req_write_plan,
            )?
            .map(|(json, _)| json)
        }
        _ => jump::build_capture_jump(
            &request.bob_dir,
            &batch,
            request.jump_offer.as_deref(),
        ),
    };
    let follow = gap_note::apply_follow(&mut batch, &request);
    let gap_note_written = gap_note::stage_gap_note(&mut batch, &request)?;
    gap_note::stage_empty_bullets(
        &mut batch,
        &request,
        follow.after_day.as_ref(),
    );
    let (gap_note_json, gap_note_warnings) = gap_note::finish_gap_note(
        &batch,
        &request,
        gap_note_written,
        follow.moves,
        follow.warnings,
    );
    let copy_text_json = if request.copy_text {
        Some(copy_text::prepare(&request, &batch)?)
    } else {
        None
    };
    // Agents cannot request agents: refuse a write set that adds an
    // `#agent` family tag or edits a task-owned `sase` block while
    // `agent.name_env` names an agent. Dry runs refuse too, so a preview
    // never shows a write the commit would refuse.
    let task_settings =
        crate::native::task_status_hooks::read_tasks_settings(&request.bob_dir);
    refuse_agent_requests(&batch, &task_settings)?;
    // Before the TODO question: answering that one cannot help a draft that
    // is refused here.
    let question_close = gate_question_closes(&request, &batch)?;
    if question_close.is_none() && batch.template.is_none() {
        batch.questions.offer_decline(&request.raw_text);
    }
    let agent_todo = gate_agent_todos(&request, &mut batch)?;
    let agent_starts = agent_waits::find_agent_starts(&request, &mut batch);
    let cancels_project = batch.items.iter().any(|item| {
        item.result.relation_cancels.iter().any(|cancel| {
            cancel.effect == RelationCancelEffect::Cancelled
                && cancel.source.block_id == "prj"
        })
    }) || batch
        .offer_closes
        .iter()
        .any(|close| close.outcome == "cancelled" && close.block_id == "prj");
    let mut project_cascades = Vec::new();
    let mut project_settle_warning = None;
    if !request.dry_run {
        let project_lock = if cancels_project {
            match ob::acquire_lock_waiting(
                std::time::Duration::from_secs(60),
                || {
                    eprintln!(
                        "{COMMAND_NAME}: waiting for vault maintenance lock…"
                    )
                },
            ) {
                Ok(lock) => Some(lock),
                Err(error) => {
                    project_settle_warning = Some(format!(
                        "project cancellation was saved but lifecycle settling could not acquire the vault lock ({error}); run bob projects sync"
                    ));
                    None
                }
            }
        } else {
            None
        };
        commit_capture_batch(&mut batch, &request.bob_dir)?;
        batch.warnings.extend(agent_links::remember(
            &request.bob_dir,
            &batch.agent_links,
        ));
        if cancels_project && let Some(_lock) = project_lock {
            let settled =
                crate::native::projects::sync_engine::settle_lifecycles(
                    &request.bob_dir,
                    &ob::child_env(),
                );
            project_cascades =
                crate::native::projects::sync_engine::project_cascades(
                    &settled,
                );
            if !settled.ok() {
                project_settle_warning = Some(
                    "project cancellation was saved but lifecycle settling did not finish; run bob projects sync".into(),
                );
            }
        }
        let pending_gmail_urls: std::collections::HashSet<_> = batch
            .items
            .iter()
            .flat_map(|item| &item.result.gmail)
            .filter(|preview| matches!(preview.verdict, "decoded" | "search"))
            .map(|preview| preview.url.as_str())
            .collect();
        let gmail_notes: Vec<_> = if pending_gmail_urls.is_empty() {
            Vec::new()
        } else {
            batch
                .text_files
                .iter()
                .filter(|file| {
                    crate::native::gmail::ids::find_gmail_urls(
                        &file.updated_target,
                    )
                    .iter()
                    .any(|found| {
                        pending_gmail_urls.contains(found.url.as_str())
                    })
                })
                .map(|file| file.target.clone())
                .collect()
        };
        if !gmail_notes.is_empty()
            && let Err(error) = crate::native::gmail::worker::kick(
                &request.bob_dir,
                &gmail_notes,
            )
        {
            eprintln!("{COMMAND_NAME}: warning: {error}; run bob gmail link on the captured notes");
        }

        if !batch.staged_jobs.is_empty()
            && let Err(error) = ref_jobs::kick()
        {
            eprintln!(
                "{COMMAND_NAME}: warning: could not start the clip worker ({error}); run bob ref jobs run"
            );
        }
    }
    let mut hide_failures = Vec::new();
    let mut origin_failures = Vec::new();
    if !request.dry_run {
        hide_failures =
            append_committed_relation_label_hides(&batch, &request.bob_dir);
        origin_failures = attachments::append_committed_attachment_origins(
            &batch,
            &request.bob_dir,
        );
    }
    let mut result = CaptureResult::from_items(
        batch.items.into_iter().map(|item| item.result).collect(),
        batch.global_destination,
        batch.template,
        batch.template_rows,
        batch.warnings,
        batch.plan_budget,
        batch.pomodoro_blocks,
        batch.task_blocks,
        batch.section_blocks,
        open_notes,
        jump,
        pull_in,
        batch.offer_closes,
        batch.req_outcomes,
        batch.inbox_route,
        batch.move_choice,
        batch.type_agreement,
        batch.album_files,
        batch.walk_files,
    );
    result.close_after = batch.close_after;
    result.mail_close = batch.mail_close;
    result.question_close = question_close;
    result.agent_starts = agent_starts;
    result.question_filed = batch.questions.filed;
    result.question_declined = batch.questions.declined;
    result.agent_todo = agent_todo;
    result.agent_handoff = agent_links::AgentHandoffJson::new(
        &batch.agent_needs,
        &batch.agent_links,
        request.dry_run,
    );
    result.clip_sha256 = batch.clip_sha256;
    result.agent = batch.agent.map(Into::into);
    result.gap_note = gap_note_json;
    if let Some(copy_text_json) = copy_text_json {
        result.copy_text = copy_text_json;
    }
    result.warnings.extend(gap_note_warnings);
    result.warnings.extend(hide_failures);
    result.warnings.extend(origin_failures);
    result.project_cascades = project_cascades;
    if let Some(warning) = project_settle_warning {
        result.warnings.push(CaptureWarning::Text(warning));
    }
    result.theme_refs = theme_refs;
    let has_template = result.template.is_some();
    save_template_shelf(&request, has_template, &mut result);
    Ok(result)
}

/// Best-effort shelf save after a successful real template capture. Never
/// fails the capture: failures set `template.not_saved` and print one
/// stderr warning. Dry runs, forced destinations, and saving-off leave the
/// store untouched and the JSON/human output byte-identical.
fn save_template_shelf(
    request: &CaptureRequest,
    has_template: bool,
    out: &mut CaptureResult,
) {
    if !has_template || request.dry_run {
        return;
    }
    if request.forced_route.is_some()
        || request.forced_section.is_some()
        || request.forced_sub_bullet_target.is_some()
        || request.forced_drawer.is_some()
        || !request.forced_destination_flags.is_empty()
    {
        return;
    }
    let cap = match config::load_capture_config(&config::config_path()) {
        Ok(config) => config.max_saved_templates(),
        Err(error) => {
            let message = match error {
                config::ConfigError::Read(message)
                | config::ConfigError::Invalid(message) => message,
            };
            eprintln!("{COMMAND_NAME}: warning: {message}; using 36");
            config::DEFAULT_MAX_SAVED_TEMPLATES
        }
    };
    if cap == 0 {
        return;
    }
    let Some(canonical) =
        capture_templates::store::canonical_template_text(&request.raw_text)
    else {
        return;
    };
    let now = capture_templates::store::now_timestamp();
    let origin = request.template_origin.as_deref();
    match capture_templates::store::save_template_text(
        &canonical, origin, cap, &now,
    ) {
        Ok(saved) => {
            for warning in &saved.warnings {
                eprintln!("{COMMAND_NAME}: warning: {warning}");
            }
            out.template_origin = request.template_origin.clone();
            out.template_saved = Some(TemplateSavedJson {
                id: saved.id,
                status: saved.status.as_str(),
            });
        }
        Err(error) => {
            let reason = error.reason();
            eprintln!("{COMMAND_NAME}: warning: template not saved: {reason}");
            out.template_not_saved = Some(reason);
        }
    }
}
