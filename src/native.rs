use std::ffi::{OsStr, OsString};

const ALWAYS_EXCLUDED_NOTE_DIRECTORY_NAMES: &[&str] = &[
    ".bob",
    ".git",
    ".obsidian",
    "_conflicts",
    "_generated",
    "_templates",
];

pub(crate) fn is_always_excluded_note_directory_name(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        ALWAYS_EXCLUDED_NOTE_DIRECTORY_NAMES.contains(&name)
    })
}

pub(crate) mod agent_instructions;
pub(crate) mod agent_log;
pub(crate) mod agent_producer;
pub(crate) mod agent_signature;
pub(crate) mod agent_tags;
pub(crate) mod agents;
pub(crate) mod albums;
pub(crate) mod areas;
pub(crate) mod attachments;
pub(crate) mod bank;
mod block_ids_in_use;
mod block_links;
pub(crate) mod books;
mod capture;
mod capture_active_tasks;
mod capture_block_ids;
mod capture_caret_goto;
mod capture_clip;
mod capture_completable_tasks;
mod capture_complete;
mod capture_dependency_tasks;
mod capture_draft;
mod capture_drawers;
mod capture_editor_policies;
mod capture_flag_guard;
mod capture_language;
mod capture_lexicon;
mod capture_link_tasks;
mod capture_links;
pub(crate) mod capture_notebooks;
mod capture_parse;
mod capture_pomodoro_close;
mod capture_pomodoro_name;
pub(crate) mod capture_pomodoro_start;
mod capture_pomodoros;
mod capture_pomodoros_agenda;
mod capture_project_note;
pub(crate) mod capture_record;
mod capture_related;
mod capture_rewrite;
mod capture_schedule_log;
mod capture_sections;
mod capture_shape;
mod capture_split;
mod capture_targets;
mod capture_task_id;
mod capture_task_toggle;
mod capture_task_wikilinks;
mod capture_tasks;
mod capture_templates;
mod capture_work_log;
pub(crate) mod catalog;
mod clipboard_status;
mod clock_tags;
mod collect_done;
pub(crate) mod completion;
mod config;
mod conflict_journal;
pub(crate) mod conflicts;
mod copy_template;
mod daily_headline;
mod dataview;
// Day-span engine for bob-cli-s8; consumed by clock-pin-fills (s8.3),
// stats-gap-time, and agenda-gap-time. Production callers land in later
// phases; tests are the only caller until then.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod day_span;
mod dependent_moves;
pub(crate) mod desktop_notify;
pub(crate) mod done_archive;
pub(crate) mod env;
mod event_task;
mod prose;
// The write-once version store behind prose snapshots and note snapshots.
pub(crate) mod kept_versions;
// The executor phase (bob-cli-at.3) will connect this primitive to PDF writes.
#[allow(dead_code)]
pub(crate) mod file_coordination;
mod freshness;
pub(crate) mod gap_notes;
mod gcal;
pub(crate) mod intentions;
// Consumer: the Gmail renderer phases bob-cli-hg.3.1.2–.4 consume this pure model.
mod darwin_notify;
mod gkeep;
pub(crate) mod gmail;
pub(crate) mod google;
mod highlights_ref;
pub(crate) mod host_catalog;
pub(crate) mod host_paths;
pub(crate) mod human_bytes;
mod idea_notes;
mod lane_facts;
mod ledger_place;
mod log_history;
mod markdown;
pub(crate) mod note_stamp;
mod sase_opener;
mod task_log_stamp;
// Meeting layers land independently; only the agenda surface has a production
// caller so far, so the remaining layers stay warning-free behind this gate
// (finer `cfg_attr` gates inside `meetings` take over as phases wire up).
#[allow(dead_code, unused_imports)]
pub(crate) mod meetings;
mod nightly;
pub(crate) mod note_catalog;
mod note_queue;
mod note_ready;
mod note_tasks;
pub(crate) mod notebooks;
mod notify;
mod ob;
pub(crate) mod parent_notes;
pub(crate) mod periods;
mod plan_budget;
mod plugins;
mod pomodoro;
mod pomodoro_homes;
mod pomodoro_themes;
mod pref_journal;
mod project_dependencies;
// Pure project cancellation cascade and restore planner; the following
// projects phases wire these plans into sync and explicit gestures.
#[cfg_attr(not(test), allow(dead_code))]
mod project_cancel;
mod projects;
pub(crate) mod props;
pub(crate) mod questions;
mod randomize;
mod randomize_plan;
pub(crate) mod records;
mod ref_jobs;
pub(crate) mod ref_library;
pub(crate) mod ref_residence;
pub(crate) mod ref_tasks;
mod relation_labels;
// Requirement birth minutes (`docs/task-instants.md` §Requirements): the
// req-mode resolver, placer, write gate, and reference helper. The req
// forest and the semantic req text read the resolver; reader and writer
// phases wire the rest, so tests are its only other caller until then.
#[cfg_attr(not(test), allow(dead_code))]
mod req_instants;
mod request_scope;
mod rerun_line;
mod reserved_tags;
mod saved_note;
// Row-model contracts for bob-cli-q5.1.1 (row-model phase). Production
// wiring (mutation planners, CLI, readers) lands in later phases of the
// same child epic; tests are the only caller until then.
pub(crate) mod snapshots;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod snooze;
pub(crate) mod spelling;
mod spinner;
mod stats;
pub(crate) mod style;
mod subprocess_runner;
mod tags;
mod task_agent_ids;
mod tick;
// Shared cancel-label policy and pure effect engine.
// Later epic phases connect these primitives to explicit relation gestures.
#[cfg_attr(not(test), allow(dead_code))]
mod task_cancel;
// The layout module's req writers (drop, restore, toggle, insert) and tidy
// planner are consumed by later epic phases; tests are their only caller
// until then.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod task_block_layout;
// Pure role model for task-block list lines. Nothing consumes it in
// production yet (Mac parity is the follow-up); tests are the only caller.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod task_anatomy;
mod task_answer;
mod task_children;
mod task_close_fields;
pub(crate) mod task_command_shell;
mod task_complete;
mod task_demote;
pub(crate) mod task_dependencies;
mod task_drawer_rename;
mod task_fields;
// Task birth and close minute resolver and placement helper
// (`docs/task-instants.md`). Freshness placement reads its key constants;
// writer phases call the resolver and helper later, so tests are their
// only caller until then.
#[cfg_attr(not(test), allow(dead_code))]
mod task_instants;
// Pure line contract consumed by the Task Card JavaScript twin in the
// navigation-hotkeys repository; Rust vectors are its canonical source.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod task_line_tags;
pub(crate) mod task_link_marks;
mod task_locator;
mod task_merge;
mod task_move;
pub(crate) mod task_recur;
mod task_relate;
pub(crate) mod task_relations;
// Later epic phases (reader-hardening, block-layout, close-engine) build on
// the requirement recognizer; tests are its only consumer until then.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod task_reqs;
mod task_root;
pub(crate) mod task_settle;
pub(crate) mod task_split;
mod task_status_groups;
mod task_status_hooks;
pub(crate) mod task_status_hooks_write;
mod task_tag_policy;
pub(crate) mod task_tags;
mod task_templates;
mod task_text_escape;
mod task_theme;
mod task_tidy;
pub(crate) mod task_todos;
mod task_warning_row;
mod templater;
#[cfg(test)]
pub(crate) mod test_dir;
#[cfg(test)]
pub(crate) mod test_stub;
pub(crate) mod url_routing;
mod vault_block_merge;
pub(crate) mod vault_cache;
mod vault_clobber;
mod vault_emptied;
pub(crate) mod vault_git;
mod vault_links;
mod vault_merge_audit;
mod vault_rewrite;
pub(crate) mod vault_root;
mod vault_sync;
pub(crate) use vault_sync::{
    LARGE_FILE_LIMIT_BYTES as VAULT_SYNC_LARGE_FILE_LIMIT_BYTES,
    LARGE_FILE_WARNING_BYTES as VAULT_SYNC_LARGE_FILE_WARNING_BYTES,
};
mod vault_task_loss;
mod walks;
pub(crate) mod worker_threads;
pub(crate) mod writer_pin;
pub(crate) mod yaml_spans;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeCommand {
    Prose,
    AgentsAccept,
    AgentsAnchor,
    AgentsBind,
    AgentsCapacity,
    AgentsDrop,
    AgentsList,
    AgentsPlace,
    AgentsRedo,
    AgentsRefuse,
    AgentsRequests,
    AgentsRelink,
    AgentsShow,
    AgentsToday,
    AgentsUpdate,
    AlbumsCheck,
    AlbumsCreate,
    AlbumsList,
    AlbumsSync,
    AlbumsTidy,
    AlbumsUpdate,
    AreasCheck,
    AreasList,
    AreasSync,
    IdeasCheck,
    IdeasDisable,
    IdeasEnable,
    IdeasList,
    IdeasSync,
    AttachmentsImport,
    AttachmentsOrigin,
    AudibleSearch,
    BankAck,
    BankCheck,
    BankConfig,
    BankEnsure,
    BankFlag,
    BankImport,
    BankList,
    BankReport,
    BankSubscriptions,
    Capture,
    CaptureComplete,
    CaptureDraft,
    CaptureLexicon,
    CaptureParse,
    CapturePomodoroName,
    CapturePomodoros,
    CaptureRelated,
    CaptureRewrite,
    CaptureSections,
    CaptureSplit,
    CaptureTargets,
    CaptureTaskId,
    CaptureDrawers,
    CaptureTasks,
    CaptureTemplatesClear,
    CaptureTemplatesDelete,
    CaptureTemplatesList,
    CaptureTemplatesSave,
    CaptureTemplatesShow,
    ClipboardStatus,
    Completion,
    ConflictsList,
    ConflictsResolve,
    ConflictsUndo,
    Freshness,
    GapsCheck,
    GapsList,
    GapsNote,
    GapsOffer,
    GapsSync,
    Gcal,
    Gkeep,
    Gmail,
    LogsList,
    Query,
    Highlights,
    MoveDoneTasks,
    TaskCloseAfter,
    TaskDemote,
    TaskMerge,
    TaskMove,
    TaskRelate,
    TaskRenameDrawer,
    TaskRestore,
    TaskSplit,
    TaskTidy,
    Nightly,
    Tick,
    NotebooksCheck,
    NotebooksCreate,
    NotebooksList,
    NotebooksSync,
    NoteReady,
    Notify,
    PeriodsBrief,
    PeriodsDraft,
    PeriodsEnsure,
    PeriodsList,
    PeriodsMigrate,
    PeriodsShow,
    PeriodsUpdate,
    Plan,
    Plugins,
    Pomodoro,
    Projects,
    QuestionsAnswer,
    QuestionsCheck,
    QuestionsDecline,
    QuestionsFile,
    QuestionsList,
    SnoozeAdd,
    SnoozeDrop,
    SnoozeList,
    SnoozeWake,
    PropsShow,
    PropsUpdate,
    Randomize,
    Stats,
    StatsCollect,
    StatsMetrics,
    StatsShow,
    TagsList,
    TaskStatusHooks,
    TemplatesAdd,
    TemplatesCheck,
    TemplatesList,
    TemplatesShow,
    ThemesColor,
    ThemesHide,
    ThemesList,
    ThemesMigrate,
    ThemesRename,
    ThemesSplit,
    ThemesSuggest,
    ThemesUnhide,
    RelationsDescribe,
    RelationsHide,
    RelationsList,
    RelationsRename,
    RelationsUnhide,
    RecordsCheck,
    RecordsInit,
    RecordsList,
    RecordsNew,
    RecordsReorder,
    RecordsShow,
    RecordsTidy,
    RecordsUpdate,
    SnapshotsCheck,
    SnapshotsDiff,
    SnapshotsKeep,
    SnapshotsList,
    SnapshotsRecover,
    SnapshotsShow,
    TmuxPomodoro,
    VaultSync,
    Walks,
}

pub(crate) fn command_for_script(
    script_command: &str,
) -> Option<NativeCommand> {
    match script_command {
        "bob_pomodoro" => Some(NativeCommand::Pomodoro),
        "bob_notify" => Some(NativeCommand::Notify),
        "tmux_bob_pomodoro" => Some(NativeCommand::TmuxPomodoro),
        _ => None,
    }
}

pub(crate) fn run(command: NativeCommand, args: Vec<OsString>) -> i32 {
    match command {
        NativeCommand::Prose => prose::run(args),
        NativeCommand::AgentsAccept => agents::accept_cli::run_accept(args),
        NativeCommand::AgentsAnchor => agents::anchor_cli::run_anchor(args),
        NativeCommand::AgentsBind => agents::bind_cli::run_bind(args),
        NativeCommand::AgentsCapacity => {
            agents::capacity::cli::run_capacity(args)
        }
        NativeCommand::AgentsDrop => agents::drop_cli::run_drop(args),
        NativeCommand::AgentsList => agents::cli::run_list(args),
        NativeCommand::AgentsPlace => agents::place_cli::run_place(args),
        NativeCommand::AgentsRedo => agents::redo_cli::run_redo(args),
        NativeCommand::AgentsRefuse => agents::refuse_cli::run_refuse(args),
        NativeCommand::AgentsRequests => {
            agents::requests_cli::run_requests(args)
        }
        NativeCommand::AgentsRelink => agents::cli::run_relink(args),
        NativeCommand::AgentsShow => agents::cli::run_show(args),
        NativeCommand::AgentsToday => agents::today_cli::run_today(args),
        NativeCommand::AgentsUpdate => agents::cli::run_update(args),
        NativeCommand::AlbumsCheck => albums::cli::run_check(args),
        NativeCommand::AlbumsCreate => albums::cli::run_create(args),
        NativeCommand::AlbumsList => albums::cli::run_list(args),
        NativeCommand::AlbumsSync => albums::cli::run_sync(args),
        NativeCommand::AlbumsTidy => albums::tidy::run_tidy(args),
        NativeCommand::AlbumsUpdate => albums::cli::run_update(args),
        NativeCommand::AreasCheck => areas::cli::run_check(args),
        NativeCommand::AreasList => areas::cli::run_list(args),
        NativeCommand::AreasSync => areas::cli::run_sync(args),
        NativeCommand::IdeasCheck => idea_notes::run_check(args),
        NativeCommand::IdeasDisable => idea_notes::run_disable(args),
        NativeCommand::IdeasEnable => idea_notes::run_enable(args),
        NativeCommand::IdeasList => idea_notes::run_list(args),
        NativeCommand::IdeasSync => idea_notes::run_sync(args),
        NativeCommand::AttachmentsImport => attachments::run_import(args),
        NativeCommand::AttachmentsOrigin => attachments::run_origin(args),
        NativeCommand::AudibleSearch => highlights_ref::audible_cli::run(args),
        NativeCommand::BankAck => bank::cli::run_ack(args),
        NativeCommand::BankCheck => bank::cli::run_check(args),
        NativeCommand::BankConfig => bank::cli::run_config(args),
        NativeCommand::BankEnsure => bank::cli::run_ensure(args),
        NativeCommand::BankFlag => bank::cli::run_flag(args),
        NativeCommand::BankImport => bank::cli::run_import(args),
        NativeCommand::BankList => bank::cli::run_list(args),
        NativeCommand::BankReport => bank::cli::run_report(args),
        NativeCommand::BankSubscriptions => bank::cli::run_subscriptions(args),
        NativeCommand::Capture => capture::run(args),
        NativeCommand::CaptureComplete => capture_complete::run(args),
        NativeCommand::CaptureLexicon => capture_lexicon::run(args),
        NativeCommand::CaptureParse => capture_parse::run(args),
        NativeCommand::CapturePomodoroName => capture_pomodoro_name::run(args),
        NativeCommand::CapturePomodoros => capture_pomodoros::run(args),
        NativeCommand::CaptureRelated => capture_related::run(args),
        NativeCommand::CaptureRewrite => capture_rewrite::run(args),
        NativeCommand::CaptureSections => capture_sections::run(args),
        NativeCommand::CaptureSplit => capture_split::run(args),
        NativeCommand::CaptureTargets => capture_targets::run(args),
        NativeCommand::CaptureTaskId => capture_task_id::run(args),
        NativeCommand::CaptureDraft => capture_draft::run(args),
        NativeCommand::CaptureDrawers => capture_drawers::run(args),
        NativeCommand::CaptureTasks => capture_tasks::run(args),
        NativeCommand::CaptureTemplatesClear => {
            capture_templates::command::run_clear(args)
        }
        NativeCommand::CaptureTemplatesDelete => {
            capture_templates::command::run_delete(args)
        }
        NativeCommand::CaptureTemplatesList => {
            capture_templates::command::run_list(args)
        }
        NativeCommand::CaptureTemplatesSave => {
            capture_templates::command::run_save(args)
        }
        NativeCommand::CaptureTemplatesShow => {
            capture_templates::command::run_show(args)
        }
        NativeCommand::ClipboardStatus => clipboard_status::run(args),
        NativeCommand::Completion => completion::run(args),
        NativeCommand::ConflictsList => conflicts::cli::run_list(args),
        NativeCommand::ConflictsResolve => conflicts::cli::run_resolve(args),
        NativeCommand::ConflictsUndo => conflicts::cli::run_undo(args),
        NativeCommand::Freshness => freshness::cli::run(args),
        NativeCommand::GapsCheck => gap_notes::cli::run_check(args),
        NativeCommand::GapsList => gap_notes::cli::run_list(args),
        NativeCommand::GapsNote => gap_notes::cli::run_note(args),
        NativeCommand::GapsOffer => gap_notes::cli::run_offer(args),
        NativeCommand::GapsSync => gap_notes::cli::run_sync(args),
        NativeCommand::Gcal => gcal::run(args),
        NativeCommand::Gkeep => gkeep::run(args),
        NativeCommand::Gmail => gmail::run(args),
        NativeCommand::LogsList => log_history::run(args),
        NativeCommand::Query => dataview::run(args),
        NativeCommand::Highlights => highlights_ref::run(args),
        NativeCommand::MoveDoneTasks => collect_done::run(args),
        NativeCommand::TaskCloseAfter => task_relate::run_close_after(args),
        NativeCommand::TaskDemote => task_demote::run(args),
        NativeCommand::TaskMerge => task_merge::run(args),
        NativeCommand::TaskMove => task_move::run(args),
        NativeCommand::TaskRelate => task_relate::run(args),
        NativeCommand::TaskRenameDrawer => task_drawer_rename::run(args),
        NativeCommand::TaskRestore => task_move::run_restore(args),
        NativeCommand::TaskSplit => task_split::run(args),
        NativeCommand::TaskTidy => task_tidy::run(args),
        NativeCommand::Nightly => nightly::run(args),
        NativeCommand::Tick => tick::run(args),
        NativeCommand::NotebooksCheck => notebooks::cli::run_check(args),
        NativeCommand::NotebooksCreate => notebooks::cli::run_create(args),
        NativeCommand::NotebooksList => notebooks::cli::run_list(args),
        NativeCommand::NotebooksSync => notebooks::cli::run_sync(args),
        NativeCommand::NoteReady => note_ready::cli::run(args),
        NativeCommand::Notify => notify::run(args),
        NativeCommand::PeriodsBrief => periods::brief::run(args),
        NativeCommand::PeriodsDraft => periods::draft::run(args),
        NativeCommand::PeriodsEnsure => periods::ensure::run(args),
        NativeCommand::PeriodsList => periods::list::run(args),
        NativeCommand::PeriodsMigrate => periods::migrate::run(args),
        NativeCommand::PeriodsShow => periods::report::run(args),
        NativeCommand::PeriodsUpdate => periods::update::run(args),
        NativeCommand::Plan => plan_budget::cli::run(args),
        NativeCommand::Plugins => plugins::run(args),
        NativeCommand::Pomodoro => pomodoro::run(args),
        NativeCommand::Projects => projects::run(args),
        NativeCommand::SnoozeAdd => snooze::cli::run_add(args),
        NativeCommand::SnoozeDrop => snooze::cli::run_drop(args),
        NativeCommand::SnoozeList => snooze::cli::run_list(args),
        NativeCommand::SnoozeWake => snooze::cli::run_wake(args),
        NativeCommand::QuestionsAnswer => questions::cli::run_answer(args),
        NativeCommand::QuestionsCheck => questions::cli::run_check(args),
        NativeCommand::QuestionsDecline => questions::cli::run_decline(args),
        NativeCommand::QuestionsFile => questions::cli::run_file(args),
        NativeCommand::QuestionsList => questions::cli::run_list(args),
        NativeCommand::PropsShow => props::cli::run_show(args),
        NativeCommand::PropsUpdate => props::cli::run_update(args),
        NativeCommand::Randomize => randomize::run(args),
        NativeCommand::Stats => stats::cli::run_overview(args),
        NativeCommand::StatsCollect => stats::collect::cli::run(args),
        NativeCommand::StatsMetrics => stats::cli::run_metrics(args),
        NativeCommand::StatsShow => stats::cli::run_show(args),
        NativeCommand::TagsList => tags::run(args),
        NativeCommand::TaskStatusHooks => task_status_hooks::run(args),
        NativeCommand::TemplatesAdd => task_templates::run_add(args),
        NativeCommand::TemplatesCheck => task_templates::run_check(args),
        NativeCommand::TemplatesList => task_templates::run_list(args),
        NativeCommand::TemplatesShow => task_templates::run_show(args),
        NativeCommand::RelationsDescribe => relation_labels::run_describe(args),
        NativeCommand::RelationsHide => relation_labels::run_hide(args),
        NativeCommand::RelationsList => relation_labels::run_list(args),
        NativeCommand::RelationsRename => relation_labels::run_rename(args),
        NativeCommand::RelationsUnhide => relation_labels::run_unhide(args),
        NativeCommand::RecordsCheck => records::cli::run_check(args),
        NativeCommand::RecordsInit => records::cli::run_init(args),
        NativeCommand::RecordsList => records::cli::run_list(args),
        NativeCommand::RecordsNew => records::cli::run_new(args),
        NativeCommand::RecordsReorder => records::cli::run_reorder(args),
        NativeCommand::RecordsShow => records::cli::run_show(args),
        NativeCommand::RecordsTidy => records::tidy::run_tidy(args),
        NativeCommand::RecordsUpdate => records::cli::run_update(args),
        NativeCommand::SnapshotsCheck => snapshots::run_check(args),
        NativeCommand::SnapshotsDiff => snapshots::run_diff(args),
        NativeCommand::SnapshotsKeep => snapshots::run_keep(args),
        NativeCommand::SnapshotsList => snapshots::run_list(args),
        NativeCommand::SnapshotsRecover => snapshots::run_recover(args),
        NativeCommand::SnapshotsShow => snapshots::run_show(args),
        NativeCommand::ThemesColor => pomodoro_themes::run_color(args),
        NativeCommand::ThemesHide => pomodoro_themes::run_hide(args),
        NativeCommand::ThemesList => pomodoro_themes::run_list(args),
        NativeCommand::ThemesMigrate => pomodoro_themes::run_migrate(args),
        NativeCommand::ThemesRename => pomodoro_themes::run_rename(args),
        NativeCommand::ThemesSplit => pomodoro_themes::run_split(args),
        NativeCommand::ThemesSuggest => pomodoro_themes::suggest_cli::run(args),
        NativeCommand::ThemesUnhide => pomodoro_themes::run_unhide(args),
        NativeCommand::TmuxPomodoro => pomodoro::run_tmux(args),
        NativeCommand::VaultSync => vault_sync::run(args),
        NativeCommand::Walks => walks::cli::run(args),
    }
}

pub(crate) fn validate_day_timezone() -> Result<(), config::ConfigError> {
    config::load_day_timezone(&config::config_path()).map(|_| ())
}

pub(crate) fn validate_vault_root_file() -> Result<(), config::ConfigError> {
    vault_root::init_from_config()
}

pub(crate) fn day_timezone(
) -> Result<Option<chrono_tz::Tz>, config::ConfigError> {
    config::load_day_timezone(&config::config_path())
}

pub(crate) fn pomodoro_status() -> Result<Option<String>, pomodoro::Error> {
    pomodoro::status_from_env()
}
