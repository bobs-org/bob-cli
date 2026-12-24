//! What `bob gkeep pull` prints: every note, in one of a few groups.

use super::{
    batch, not_archived, shell_quote_clip_url, stage_report, style,
    truncate_title, ArchiveStatus, ArchiveStatuses, ClipOutcome, ClipSet,
    CreatedIntake, Outcome, PlanAction, PlannedNote, PullArgs, RouteHint,
    Styler,
};
use crate::native::{
    gkeep::{
        model::note_ref,
        plan::NoteState,
        render::display_title,
        route::NoteRoute,
        stage::{AgentTask, Progress},
    },
    url_routing::Verdict,
};

/// What became of a note. The groups print in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// Its content went into the vault.
    Imported,
    /// An earlier run put it there.
    InVault,
    /// An agent works on it, or did.
    WithAgent,
    /// It was handed over, and no agent will start.
    NoAgent,
    Left,
}

impl Group {
    const ALL: [Self; 5] = [
        Self::Imported,
        Self::InVault,
        Self::WithAgent,
        Self::NoAgent,
        Self::Left,
    ];

    fn heading(self, args: &PullArgs, count: usize) -> String {
        let why = match self {
            Self::Imported if args.dry_run => return "Would import".into(),
            Self::Imported => return "Imported".into(),
            Self::Left if args.dry_run => return "Would stay in Keep".into(),
            Self::Left => return "Left in Keep".into(),
            Self::InVault => "already in the vault",
            Self::WithAgent if count == 1 => "an agent already has it",
            Self::WithAgent => "an agent already has these",
            Self::NoAgent => "no agent started",
        };
        let what = match (args.no_archive, args.dry_run) {
            (true, true) => "Would not import",
            (true, false) => "Not imported",
            (false, true) => "Would archive, not import",
            (false, false) => "Archived, not imported",
        };
        format!("{what} · {why}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Glyph {
    Done,
    Quiet,
    Warn,
    Failed,
    Queued,
    Agent,
    Attention,
}

impl Glyph {
    fn paint(self, styler: &Styler) -> String {
        match self {
            Self::Done => styler.green("✓"),
            Self::Quiet => styler.dim("·"),
            Self::Warn => styler.yellow("!"),
            Self::Failed => styler.red("✗"),
            Self::Queued => "⏳".to_string(),
            Self::Agent => "🤖".to_string(),
            Self::Attention => "⚠️".to_string(),
        }
    }

    /// The columns it takes: an emoji is two wide.
    fn width(self) -> usize {
        match self {
            Self::Done | Self::Quiet | Self::Warn | Self::Failed => 1,
            Self::Queued | Self::Agent | Self::Attention => 2,
        }
    }
}

/// One note in the report.
struct Row {
    group: Group,
    glyph: Glyph,
    title: String,
    detail: String,
}

impl Row {
    fn left(glyph: Glyph, title: String, detail: impl Into<String>) -> Self {
        Self {
            group: Group::Left,
            glyph,
            title,
            detail: detail.into(),
        }
    }

    /// How wide the row is in front of its detail.
    fn lead(&self) -> usize {
        self.glyph.width() + 1 + style::display_width(&self.title)
    }
}

pub(super) fn print_dry_run(args: &PullArgs, outcome: &Outcome) -> i32 {
    let is_json = args.format.is_json();
    let plan = &outcome.plan;
    let pictures = &outcome.pictures;
    let styler = Styler::detect();
    // A held note fails the preview as it would fail the pull, so `-d`
    // answers whether downloads work.
    let held = plan
        .notes
        .iter()
        .filter_map(|planned| Some((planned, pictures.hold(planned)?)))
        .collect::<Vec<_>>();
    let exit_code = i32::from(!held.is_empty());
    if args.quiet {
        for (planned, hold) in &held {
            eprintln!("bob gkeep pull: {}: {}", planned.note.id, hold.detail());
        }
        if !is_json || held.is_empty() {
            return exit_code;
        }
    }
    let statuses = ArchiveStatuses::new();
    if is_json {
        let report = super::json_pull_report(
            args,
            outcome,
            &statuses,
            held.is_empty(),
            None,
        );
        println!("{report}");
        return exit_code;
    }
    if nothing_to_say(outcome) {
        print_nothing_to_pull(outcome, true, &styler);
        return 0;
    }
    println!("[dry-run] {}", headline(outcome));
    print_groups(args, outcome, &statuses, &styler);
    // The items come grouped by destination.
    for items in outcome.written.chunk_by(|a, b| a.dest == b.dest) {
        println!();
        println!("Markdown to insert under ## Tasks in {}:", items[0].dest);
        for line in batch::joined_markdown(items).lines() {
            println!("{}", styler.dim(&format!("│ {line}")));
        }
    }
    println!();
    let would_clip = outcome.clips.reports.len();
    if would_clip > 0 {
        println!(
            "{would_clip} link{} would be clipped into the reading queue",
            if would_clip == 1 { "" } else { "s" },
        );
    }
    let count = |wanted: fn(PlanAction) -> bool| {
        plan.notes
            .iter()
            .filter(|planned| wanted(planned.action))
            .count()
    };
    let archived = if args.no_archive {
        0
    } else {
        count(PlanAction::is_work) - held.len()
    };
    let prefix = if held.is_empty() {
        styler.green("✓")
    } else {
        styler.warning_prefix()
    };
    let stay = in_keep(outcome) - archived;
    println!(
        "[dry-run] {prefix} would import {} · archive {archived} · leave {stay} in Keep",
        count(PlanAction::is_import) - held.len(),
    );
    hint_held_notes(held.len());
    exit_code
}

pub(super) fn print(
    args: &PullArgs,
    outcome: &Outcome,
    statuses: &ArchiveStatuses,
    ok: bool,
) {
    let styler = Styler::detect();
    if ok && nothing_to_say(outcome) {
        print_nothing_to_pull(outcome, false, &styler);
        return;
    }
    println!("{}", headline(outcome));
    print_groups(args, outcome, statuses, &styler);
    println!();
    let archived = statuses
        .values()
        .filter(|(status, _)| status.is_success())
        .count();
    let prefix = if ok {
        styler.green("✓")
    } else {
        styler.warning_prefix()
    };
    let written = &outcome.written;
    let mut summary = format!(
        "{prefix} {} imported{}",
        written.len(),
        outcome
            .pictures
            .summary_suffix(written.iter().map(|item| &item.note)),
    );
    let clipped = outcome.clips.clipped();
    if clipped > 0 {
        summary.push_str(&format!(" · {clipped} clipped"));
    }
    summary.push_str(&format!(" · {archived} archived"));
    let left = in_keep(outcome).saturating_sub(archived);
    if left > 0 {
        summary.push_str(&format!(" · {left} left in Keep"));
    }
    if let Some(sha) = &outcome.commit {
        let short: String = sha.chars().take(7).collect();
        summary.push_str(&format!(" · vault commit {short}"));
    }
    println!("{summary}");
    let held = outcome
        .plan
        .notes
        .iter()
        .filter(|planned| outcome.pictures.hold(planned).is_some());
    hint_held_notes(held.count());
    // Changed notes get the documented next-pull hint on stderr.
    let changed = statuses
        .values()
        .filter(|(status, _)| *status == ArchiveStatus::Changed)
        .count();
    if changed > 0 {
        eprintln!(
            "warning {changed} note{} changed while pulling; {} in Keep and the next pull adds the revision",
            if changed == 1 { "" } else { "s" },
            if changed == 1 { "it stays" } else { "they stay" },
        );
    }
}

/// How many of the planned notes were in the Keep inbox when it was read.
fn in_keep(outcome: &Outcome) -> usize {
    let notes = outcome.plan.notes.iter();
    notes
        .filter(|item| item.state != NoteState::Archived)
        .count()
}

/// Whether every note stays in Keep for a reason that is no news.
fn nothing_to_say(outcome: &Outcome) -> bool {
    let mut notes = outcome.plan.notes.iter();
    notes.all(|planned| planned.action == PlanAction::Skip)
}

/// The report for a pull with nothing to do, ` · 2 pinned stays in Keep`
/// included.
fn print_nothing_to_pull(outcome: &Outcome, dry_run: bool, styler: &Styler) {
    let pinned = outcome
        .plan
        .notes
        .iter()
        .filter(|item| matches!(item.state, NoteState::Pinned))
        .count();
    let mut line = format!(
        "{} nothing to pull · Keep inbox is clear",
        styler.success_prefix(dry_run)
    );
    if pinned > 0 {
        line.push_str(&format!(" · {pinned} pinned stays in Keep"));
    }
    println!("{line}");
}

/// `Google Keep → 2 to import · 2 already with an agent · 1 waiting`.
fn headline(outcome: &Outcome) -> String {
    let plan = &outcome.plan;
    // A note that was edited since its agent started is imported, so it is
    // not counted twice.
    let mut agents = plan.summary.agents.clone();
    let mut imports = 0;
    for planned in &plan.notes {
        if !planned.action.is_import() {
            continue;
        }
        imports += 1;
        match planned.state {
            NoteState::Launched => agents.launched -= 1,
            NoteState::Refused => agents.refused -= 1,
            NoteState::Withdrawn => agents.withdrawn -= 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if imports > 0 {
        parts.push(format!("{imports} to import"));
    }
    if plan.summary.pending > 0 {
        parts.push(format!("{} already in the vault", plan.summary.pending));
    }
    if parts.is_empty() {
        parts.push("nothing to import".to_string());
    }
    parts.extend(stage_report::counts(&agents));
    format!("Google Keep → {}", parts.join(" · "))
}

fn print_groups(
    args: &PullArgs,
    outcome: &Outcome,
    statuses: &ArchiveStatuses,
    styler: &Styler,
) {
    let rows: Vec<Row> = outcome
        .plan
        .notes
        .iter()
        .filter(|planned| planned.state != NoteState::Archived)
        .map(|planned| row(args, outcome, planned, statuses, styler))
        .collect();
    // The details line up across all groups.
    let width = rows.iter().map(Row::lead).max().unwrap_or(0);
    for group in Group::ALL {
        let members: Vec<&Row> =
            rows.iter().filter(|row| row.group == group).collect();
        if members.is_empty() {
            continue;
        }
        println!();
        println!("{}", styler.bold(&group.heading(args, members.len())));
        for row in members {
            let pad = " ".repeat(width - row.lead());
            let line = format!(
                "  {} {}{pad}   {}",
                row.glyph.paint(styler),
                row.title,
                row.detail
            );
            println!("{}", line.trim_end());
        }
    }
    let stuck = outcome.plan.stuck(outcome.marks, outcome.started_at);
    if let Some(line) = stage_report::overdue(stuck) {
        println!();
        println!("  {}", styler.yellow(&line));
    }
    if let Some(line) = way_out(outcome) {
        println!("  {}", styler.dim(&line));
    }
}

/// How to import a note that no agent will get the way it is.
fn way_out(outcome: &Outcome) -> Option<String> {
    let stays = |planned: &&PlannedNote| {
        matches!(planned.state, NoteState::Problem | NoteState::Held)
            || planned.is_stuck(outcome.marks, outcome.started_at)
    };
    let stays: Vec<&PlannedNote> =
        outcome.plan.notes.iter().filter(stays).collect();
    let (name, it) = match stays.as_slice() {
        [] => return None,
        [only] => (note_ref(&only.note.id), "it"),
        _ => ("REF".to_string(), "one"),
    };
    Some(format!(
        "`bob gkeep pull -i {name}` imports {it} as an ordinary task"
    ))
}

fn row(
    args: &PullArgs,
    outcome: &Outcome,
    planned: &PlannedNote,
    statuses: &ArchiveStatuses,
    styler: &Styler,
) -> Row {
    let title = outcome.title(planned);
    let left = |glyph, detail: String| Row::left(glyph, title.clone(), detail);
    match planned.action {
        PlanAction::Skip => {
            let reason = planned.skip_reason.as_deref().unwrap_or("skipped");
            left(Glyph::Quiet, styler.dim(reason))
        }
        PlanAction::Leave => {
            let (glyph, detail) = left_for_agent(outcome, planned, styler);
            left(glyph, detail)
        }
        PlanAction::ArchiveOnly => {
            archive_row(args, outcome, planned, statuses, styler)
        }
        // URL-only rows lead with the display URL, not the note title.
        PlanAction::CreateRef if args.dry_run => Row {
            group: Group::Imported,
            glyph: Glyph::Quiet,
            title: truncate_title(&report_display(planned)),
            detail: dry_ref_detail(planned, &outcome.clips, args),
        },
        PlanAction::CreateRef => ref_row(args, outcome, planned, statuses),
        PlanAction::Write | PlanAction::WriteRevision => {
            if let Some(hold) = outcome.pictures.hold(planned) {
                return left(Glyph::Warn, hold.row());
            }
            let id = planned.note.id.as_str();
            if !args.dry_run && !outcome.is_written(id) {
                return left(Glyph::Failed, outcome.not_written(id));
            }
            let (glyph, archive) = archive_part(args, id, statuses);
            Row {
                group: Group::Imported,
                glyph,
                title,
                detail: format!("{} · {archive}", outcome.filed(planned)),
            }
        }
    }
}

/// Why a note for an agent stays where it is.
fn left_for_agent(
    outcome: &Outcome,
    planned: &PlannedNote,
    styler: &Styler,
) -> (Glyph, String) {
    let id = &planned.note.id;
    match (
        planned.state,
        outcome.routes.of(id),
        outcome.stages.task(id),
    ) {
        (NoteState::Queued, _, Some(AgentTask { handoff, .. })) => (
            Glyph::Queued,
            stage_report::queued(handoff, outcome.started_at),
        ),
        (NoteState::Problem, NoteRoute::Problem(problem), _) => (
            Glyph::Attention,
            format!("{} · {}", problem.title, problem.hint),
        ),
        (NoteState::Held, ..) => (Glyph::Quiet, stage_report::HELD.to_string()),
        _ => (Glyph::Quiet, styler.dim(stage_report::NOT_TAKEN)),
    }
}

/// The row of a note whose content was in the vault before this run.
fn archive_row(
    args: &PullArgs,
    outcome: &Outcome,
    planned: &PlannedNote,
    statuses: &ArchiveStatuses,
    styler: &Styler,
) -> Row {
    let id = planned.note.id.as_str();
    let title = outcome.title(planned);
    if let Some(refused) = refusal(id, statuses) {
        return Row::left(Glyph::Failed, title, refused);
    }
    let Some(task) = outcome.stages.task(id) else {
        let (glyph, detail) = archive_part(args, id, statuses);
        return Row {
            group: Group::InVault,
            glyph,
            title,
            detail,
        };
    };
    let (group, glyph, what) = match &task.progress {
        Progress::Launched(launch) => (
            Group::WithAgent,
            Glyph::Agent,
            stage_report::started(launch),
        ),
        Progress::Refused { reason, fix } => (
            Group::NoAgent,
            Glyph::Attention,
            styler.yellow(&stage_report::refused(reason, fix.as_deref())),
        ),
        Progress::Withdrawn(withdrawal) => (
            Group::NoAgent,
            Glyph::Quiet,
            withdrawal.describe().1.to_string(),
        ),
        // A pull leaves these alone.
        Progress::Queued => (
            Group::Left,
            Glyph::Queued,
            stage_report::queued(&task.handoff, outcome.started_at),
        ),
    };
    let link = styler.cyan(&stage_report::task_link(&task.note, &task.handoff));
    Row {
        group,
        glyph,
        title,
        detail: format!("{what} · {link}"),
    }
}

/// Why the note with this Keep id is still in Keep although it was due.
fn refusal(id: &str, statuses: &ArchiveStatuses) -> Option<String> {
    let (status, detail) = statuses.get(id)?;
    not_archived(*status, detail.as_deref())
}

/// The end of a filed note's row: what happened to it in Keep.
fn archive_part(
    args: &PullArgs,
    id: &str,
    statuses: &ArchiveStatuses,
) -> (Glyph, String) {
    let status = statuses.get(id).map(|(status, _)| *status);
    let done = if args.dry_run {
        Glyph::Quiet
    } else {
        Glyph::Done
    };
    if let Some(refused) = refusal(id, statuses) {
        // An edit during the pull is routine; the next pull adds it.
        let glyph = match status {
            Some(ArchiveStatus::Changed) => Glyph::Warn,
            _ => Glyph::Failed,
        };
        return (glyph, refused);
    }
    if args.no_archive {
        return (done, "left in Keep (--no-archive)".to_string());
    }
    let text = match status {
        _ if args.dry_run => "would archive",
        Some(ArchiveStatus::AlreadyArchived) => "already archived",
        Some(_) => "archived",
        None => "archiving skipped",
    };
    (done, text.to_string())
}

/// Name the way past pictures that keep failing to download.
fn hint_held_notes(held: usize) {
    if held > 0 {
        eprintln!(
            "warning {held} note{} in Keep until the images download; `bob gkeep pull -I` writes {} without them",
            if held == 1 { " stays" } else { "s stay" },
            if held == 1 { "it" } else { "them" },
        );
    }
}

/// The dry-run detail for a URL-only note: the offline verdict for
/// library hits, else the would-clip line, always naming the
/// selected/planned parent.
fn dry_ref_detail(
    planned: &PlannedNote,
    clips: &ClipSet,
    args: &PullArgs,
) -> String {
    let archive_suffix = if args.no_archive {
        " · left in Keep (--no-archive)"
    } else {
        " · would archive"
    };
    let Some(report) = clips.for_id(&planned.note.id) else {
        return format!("would clip → reading queue{archive_suffix}");
    };
    let parent = report.parent.as_str();
    if planned.titled_video_candidate {
        return format!(
            "Check video title → {parent} · otherwise task{archive_suffix}"
        );
    }
    let ClipOutcome::WouldClip { verdict } = &report.outcome else {
        return format!("would clip → {parent}");
    };
    match verdict.verdict {
        Verdict::InLibrary => {
            let title = verdict.title.as_deref().unwrap_or("untitled");
            match verdict.reading_state.as_deref() {
                Some(state) => format!(
                    "already in library: {title} ({state}) → {parent}{archive_suffix}"
                ),
                None => {
                    format!(
                        "already in library: {title} → {parent}{archive_suffix}"
                    )
                }
            }
        }
        Verdict::InIntake => {
            let path = verdict.path.as_deref().unwrap_or("intake");
            format!("already queued · {path} → {parent}{archive_suffix}")
        }
        Verdict::Legacy => {
            let path = verdict.path.as_deref().unwrap_or("library");
            format!(
                "in your library as a legacy note ({path}) · a fresh copy would be clipped → {parent}{archive_suffix}"
            )
        }
        Verdict::Unknown => {
            let message = verdict.message.as_deref().unwrap_or("unreadable");
            format!(
                "would clip → {parent} · library check unavailable: {message}{archive_suffix}"
            )
        }
        Verdict::NotFound => {
            format!("would clip → {parent}{archive_suffix}")
        }
    }
}

/// Display URL for a planned ref note without a clip report.
fn report_display(planned: &PlannedNote) -> String {
    planned
        .ref_intent
        .as_ref()
        .map(|intent| intent.display.clone())
        .unwrap_or_else(|| display_title(&planned.note))
}

/// The row of a URL-only note: the display URL, the clip outcome, and the
/// archive suffix.
fn ref_row(
    args: &PullArgs,
    outcome: &Outcome,
    planned: &PlannedNote,
    statuses: &ArchiveStatuses,
) -> Row {
    let id = planned.note.id.as_str();
    let display = truncate_title(&report_display(planned));
    let suffix = if args.no_archive {
        " · left in Keep (--no-archive)".to_string()
    } else {
        match statuses.get(id) {
            Some((status, detail)) => {
                let refused = not_archived(*status, detail.as_deref());
                format!(" · {}", refused.as_deref().unwrap_or("archived"))
            }
            None => " · archiving skipped".to_string(),
        }
    };
    // Why the task that replaces a clip is not in the vault.
    let unwritten = (!outcome.is_written(id)).then(|| outcome.not_written(id));
    let filed = format!(
        " → {}{}",
        outcome.destination(planned),
        outcome.remark(planned)
    );
    let Some(report) = outcome.clips.for_id(id) else {
        return Row::left(Glyph::Quiet, display, "clip skipped");
    };
    let parent = report.parent.as_str();
    let listen_suffix = if report.intent.listen {
        " · Listen"
    } else {
        ""
    };
    let podcast_listen =
        report.intent.listen && report.intent.route_hint == RouteHint::Podcast;
    let audiobook_listen = report.intent.listen
        && report.intent.route_hint == RouteHint::Audiobook;
    let video_listen =
        report.intent.listen && report.intent.route_hint == RouteHint::Video;
    let already_audio_listen =
        podcast_listen || audiobook_listen || video_listen;
    let no_listen_hint = if already_audio_listen {
        let hint = if audiobook_listen {
            crate::native::highlights_ref::audible::listen_ignored_hint()
        } else if video_listen {
            crate::native::highlights_ref::youtube::listen_ignored_hint()
                .to_string()
        } else {
            crate::native::highlights_ref::spotify::SpotifyEpisode::listen_ignored_hint(
                &report.intent.cleaned,
            )
        };
        format!(" · {hint}")
    } else if report.intent.listen {
        match &report.outcome {
            ClipOutcome::AlreadyInLibrary { .. }
            | ClipOutcome::AlreadyQueued { .. } => format!(
                " · no new listen job was queued · to attach audio run: bob ref create {} -P {parent} -L",
                shell_quote_clip_url(&report.intent.cleaned),
            ),
            _ => String::new(),
        }
    } else {
        String::new()
    };
    let listed = format!("{display}{listen_suffix}");
    let imported = |title: String, detail: String| Row {
        group: Group::Imported,
        glyph: Glyph::Done,
        title,
        detail,
    };
    match &report.outcome {
        ClipOutcome::Created {
            pdf, note, intake, ..
        } => {
            let audio_suffix = if already_audio_listen {
                no_listen_hint.as_str()
            } else if report.intent.listen {
                " · companion audio requested"
            } else {
                ""
            };
            let detail = match intake {
                CreatedIntake::Ingested { .. } => {
                    let note = note.as_deref().unwrap_or("ref note");
                    format!("filed → {pdf} → {note}")
                }
                CreatedIntake::Queued { reason, detail } => {
                    if reason == "incomplete" {
                        let detail = if detail.is_empty() {
                            "stopped after moving into lib/".to_string()
                        } else {
                            detail.clone()
                        };
                        format!(
                            "incomplete → {pdf} (stopped after moving into lib/; bob ref scan finishes it: {detail})"
                        )
                    } else {
                        let queued = if detail.is_empty() {
                            reason.clone()
                        } else {
                            format!("{reason}: {detail}")
                        };
                        format!("queued → {pdf} ({queued})")
                    }
                }
            };
            imported(
                listed,
                format!("{detail} → {parent}{audio_suffix}{suffix}"),
            )
        }
        ClipOutcome::AlreadyInLibrary { note } => imported(
            listed,
            format!(
                "already in library · {note} → {parent}{no_listen_hint}{suffix}"
            ),
        ),
        ClipOutcome::AlreadyQueued { pdf } => imported(
            listed,
            format!(
                "already queued · {pdf} → {parent}{no_listen_hint}{suffix}"
            ),
        ),
        ClipOutcome::FailedRetryable { kind, .. } => Row::left(
            Glyph::Warn,
            display,
            format!("clip failed ({kind}) · left in Keep for the next pull"),
        ),
        ClipOutcome::FailedPermanent { kind, .. } => {
            if let Some(unwritten) = unwritten {
                let detail = format!("clip failed ({kind}) · {unwritten}");
                return Row::left(Glyph::Failed, display, detail);
            }
            imported(
                display,
                format!(
                    "clip failed ({kind}) · written as a task with a ⚠️ note{filed}{suffix}"
                ),
            )
        }
        ClipOutcome::TitleMismatch => {
            if let Some(unwritten) = unwritten {
                let detail = format!("title mismatch · {unwritten}");
                return Row::left(Glyph::Failed, display, detail);
            }
            imported(
                display,
                format!("title mismatch · written as a task{filed}{suffix}"),
            )
        }
        ClipOutcome::RepeatTimestamp { note, seconds, .. } => {
            if let Some(unwritten) = unwritten {
                let detail = format!("repeat timestamp · {unwritten}");
                return Row::left(Glyph::Failed, listed, detail);
            }
            let stamp =
                crate::native::highlights_ref::youtube::format_timestamp(
                    *seconds,
                );
            imported(
                listed,
                format!(
                    "repeat timestamp ({stamp}) · task linked to {note}{filed}{no_listen_hint}{suffix}"
                ),
            )
        }
        ClipOutcome::WouldClip { .. } => {
            Row::left(Glyph::Quiet, listed, format!("would clip → {parent}"))
        }
    }
}
