//! One pure clip placement resolver behind every `%c` surface.
//!
//! The item parser (`item.rs`), the editor parser (`editor_parse.rs`), the
//! `%` completion menu (`capture_complete/directives.rs`), and the planner
//! backstop (`capture/plan.rs`) all ask this module the same question:
//! does today's grammar accept `%c` here, and if not, what coded,
//! personalized sentence explains why?
//!
//! This phase encodes **today's** rules exactly (grammar 40, item-wide
//! `%c`). Grammar 41 will keep this entry shape and return per-site anchors;
//! callers already build the descriptor instead of re-deriving the rule.

use super::editor_model::DiagnosticRewrite;
use super::model::{CaptureKind, SubBulletTarget};

/// One accepted clip site. Grammar 40 keeps `%c` item-wide, so an accepted
/// item carries exactly one site on its parent line. Grammar 41 will add
/// per-line anchors without changing this type's callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipSitePlacement {
    /// Where the clip lands, in Bob's display words.
    pub(crate) target_label: String,
}

/// A coded, optionally personalized `%c` refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipRefusal {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) rewrite: Option<DiagnosticRewrite>,
}

impl ClipRefusal {
    pub(crate) fn new(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            rewrite: None,
        }
    }

    pub(crate) fn with_rewrite(
        code: &'static str,
        message: String,
        rewrite: DiagnosticRewrite,
    ) -> Self {
        Self {
            code,
            message,
            rewrite: Some(rewrite),
        }
    }
}

/// Everything the resolver needs. Both `item.rs` and `editor_parse.rs`
/// build this instead of re-deriving the rule, so the four surfaces cannot
/// drift.
#[derive(Debug, Clone)]
pub(crate) struct ClipDescriptor<'a> {
    pub(crate) kind: &'a CaptureKind,
    /// Parent-line body text (trimmed), for personalized copy.
    pub(crate) parent_body: &'a str,
    /// Lower-cased route, when the item names one, for personalized copy.
    pub(crate) route: Option<&'a str>,
    /// Raw parent-line text (untrimmed), used only for rewrite labels.
    pub(crate) parent_raw: &'a str,
    pub(crate) has_clip: bool,
    /// Whether the item carries any authored child bullets.
    pub(crate) has_sub_bullets: bool,
    /// Whether any first-level bullet exists (the multi-note shape).
    pub(crate) has_first_level_bullet: bool,
    pub(crate) scheduled_offset: Option<u64>,
    pub(crate) priority_level: Option<u64>,
    pub(crate) fresh_present: bool,
    pub(crate) off_clock_present: bool,
    /// Draft carries a `%t` template.
    pub(crate) is_template: bool,
    /// `--clip` was passed for this item.
    pub(crate) forced_clip: bool,
    /// Existing-task snooze shape (`@route:id %z…` with empty body).
    pub(crate) is_existing_snooze: bool,
    /// Relationship-only owner without task text.
    pub(crate) is_relationship_only: bool,
}

fn display_route(route: Option<&str>) -> &str {
    route.unwrap_or("this task")
}

fn short_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.len() > 48 {
        format!("{}…", trimmed.chars().take(47).collect::<String>())
    } else {
        trimmed.to_string()
    }
}

/// Personalized multi-note `%c` copy. The `%c` multi-note refusal is
/// transitional (phase `clip-existing-tasks` lifts it), so keep it short,
/// non-lossy, and never suggest dropping typed bullets.
pub(crate) fn multi_note_clip_message(
    route: Option<&str>,
    _parent_body: &str,
) -> String {
    let route_text = display_route(route);
    format!(
        "`%c` decorates a single note: put the note on the `{route_text}` line to clip it (`{route_text} Call Morgan %c`)"
    )
}

/// Human destination label for an accepted clip, in the `%n` style.
pub(crate) fn clip_target_label(
    kind: &CaptureKind,
    route: Option<&str>,
    parent_body: &str,
) -> String {
    let body = short_body(parent_body);
    match kind {
        CaptureKind::SubBullet { .. } if body.is_empty() => {
            format!("notes on {}", display_route(route))
        }
        CaptureKind::SubBullet { .. } => {
            format!("notes on {}", display_route(route))
        }
        CaptureKind::Task
        | CaptureKind::TaskWithBlockId { .. }
        | CaptureKind::Bullet { .. } => {
            if body.is_empty() {
                "under this task".to_string()
            } else {
                format!("under “{body}”")
            }
        }
        _ => {
            if body.is_empty() {
                "under this task".to_string()
            } else {
                format!("under “{body}”")
            }
        }
    }
}

/// Resolve one item's `%c` against today's rules.
///
/// Returns `Ok` with zero sites when the item carries no clip, `Ok` with one
/// parent-line site when today's grammar accepts it, and `Err` with a coded
/// refusal otherwise. Refusals happen before any clipboard provider runs.
pub(crate) fn resolve_clip(
    descriptor: &ClipDescriptor<'_>,
) -> Result<Vec<ClipSitePlacement>, ClipRefusal> {
    let d = descriptor;
    if !d.has_clip && !d.forced_clip {
        return Ok(Vec::new());
    }
    // Templates repeat once per row; `%c` would repeat with them.
    if d.is_template {
        return Err(ClipRefusal::new(
            "template_clipboard",
            "a template can't capture the clipboard: `%c` would repeat once per row".to_string(),
        ));
    }
    // Record notes refuse task clipboard modifiers before any read.
    if matches!(
        d.kind,
        CaptureKind::RecordNote { .. } | CaptureKind::RecordUpdate { .. }
    ) {
        return Err(ClipRefusal::new(
            "record_marker_unsupported",
            "record notes do not support task clipboard modifiers; remove `--clip` or `%c`".to_string(),
        ));
    }
    // Notebook creation carries its own coded refusal.
    if matches!(d.kind, CaptureKind::ProjectNote { .. }) {
        // ProjectNote here covers `@parent^id@ %n` notebook creation only
        // when the caller marks it so; the project-note `%c` refusal below
        // is the grammar-40 answer for project notes. Notebook creation
        // is distinguished by the caller passing parent_raw with `%n`.
        if d.parent_raw.contains("%n") {
            return Err(ClipRefusal::new(
                "notebook_create_unsupported",
                "notebook creation cannot be combined with %c".to_string(),
            ));
        }
    }
    // Existing-task snooze takes no clipboard.
    if d.is_existing_snooze {
        return Err(ClipRefusal::new(
            "invalid_snooze",
            super::snooze::snooze_existing_clip_error(),
        ));
    }
    // Relationship-only owners need task text first.
    if d.is_relationship_only {
        return Err(ClipRefusal::new(
            "relationship_needs_text",
            super::dependencies::relationship_needs_text_error(
                "%c",
                d.parent_raw.trim(),
                &[],
            ),
        ));
    }
    // Permanent grammar-40 refusals: lines that write no block.
    match d.kind {
        CaptureKind::PomodoroLink { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_link",
                "Pomodoro link capture cannot be combined with %c".to_string(),
            ));
        }
        CaptureKind::PomodoroAdjust { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_adjust",
                "Pomodoro adjustment `+N`/`-N` cannot be combined with %c; capture the adjustment alone".to_string(),
            ));
        }
        CaptureKind::PomodoroShift { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_shift",
                "Pomodoro shift `++N`/`--N` cannot be combined with %c; capture the shift alone".to_string(),
            ));
        }
        CaptureKind::PomodoroSplit { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_split",
                "Pomodoro split `=/` cannot be combined with %c; capture the split alone".to_string(),
            ));
        }
        CaptureKind::PomodoroMerge { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_merge",
                "Pomodoro merge `=*` cannot be combined with %c; capture the merge alone".to_string(),
            ));
        }
        CaptureKind::PomodoroClose { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_close",
                "Pomodoro close `x` cannot be combined with %c; capture the close alone".to_string(),
            ));
        }
        CaptureKind::PomodoroPast { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_past",
                "Pomodoro past `x=` cannot be combined with %c; capture the past alone".to_string(),
            ));
        }
        CaptureKind::PomodoroStart { .. } => {
            return Err(ClipRefusal::new(
                "invalid_pomodoro_start",
                "Pomodoro start `=<X>` cannot be combined with %c; capture the start alone".to_string(),
            ));
        }
        CaptureKind::TaskComplete { .. } => {
            // `!route:block-id %c` splits deterministically into a clip
            // item plus the completion.
            let rewrite = split_completion_rewrite(d.parent_raw);
            let refusal = ClipRefusal::new(
                "invalid_task_complete",
                "task complete cannot be combined with %c".to_string(),
            );
            if let Some(rewrite) = rewrite {
                return Err(ClipRefusal::with_rewrite(
                    refusal.code,
                    refusal.message,
                    rewrite,
                ));
            }
            return Err(refusal);
        }
        CaptureKind::ProjectNote { .. } => {
            return Err(ClipRefusal::new(
                "invalid_project_note",
                "project-note capture cannot be combined with %c".to_string(),
            ));
        }
        CaptureKind::TaskToggle { .. } => {
            return Err(ClipRefusal::new(
                "unsupported_explicit_toggle",
                "a task toggle takes no `%c`; capture the clipboard as its own item".to_string(),
            ));
        }
        CaptureKind::Transfer { .. } => {
            return Err(ClipRefusal::new(
                "invalid_transfer",
                "a transfer takes no `%c`; capture the clipboard as its own item".to_string(),
            ));
        }
        CaptureKind::NotePull { .. } => {
            let route = display_route(d.route);
            return Err(ClipRefusal::new(
                "note_pull_clip_unsupported",
                format!(
                    "`@{route}` pulls that note's tasks, so it takes no `%c`: put `%c` on each bullet that should clip"
                ),
            ));
        }
        CaptureKind::Ref { .. } => {
            return Err(ClipRefusal::new(
                "ref_clip_unsupported",
                "a reference capture takes no `%c`; capture the clipboard as its own item".to_string(),
            ));
        }
        _ => {}
    }
    // Multi-note form: a note-less `@route+id` with first-level bullets
    // refuses every item-wide single-note marker, including `%c`.
    if matches!(d.kind, CaptureKind::SubBullet { .. })
        && d.parent_body.trim().is_empty()
        && d.has_first_level_bullet
    {
        if d.scheduled_offset.is_some() {
            let offset = d.scheduled_offset.unwrap_or(1);
            return Err(ClipRefusal::new(
                "multi_note_marker",
                super::drawer_bullet::multi_note_schedule_error_for(
                    d.route, offset,
                ),
            ));
        }
        if d.priority_level.is_some() {
            let level = d.priority_level.unwrap_or(1);
            return Err(ClipRefusal::new(
                "multi_note_marker",
                super::drawer_bullet::multi_note_priority_error_for(
                    d.route, level,
                ),
            ));
        }
        // `%c` (or `--clip`) on the multi-note form refuses; the
        // clipboard-notes form (no bullets) stays accepted below.
        if d.has_clip || d.forced_clip {
            return Err(ClipRefusal::new(
                "multi_note_marker",
                multi_note_clip_message(d.route, d.parent_body),
            ));
        }
        if d.fresh_present || d.off_clock_present {
            return Err(ClipRefusal::new(
                "multi_note_marker",
                multi_note_clip_message(d.route, d.parent_body),
            ));
        }
    }
    // Notebook notes accept `%c` today (stripped and filed item-wide until
    // grammar 41); notebook creation already refused above.
    Ok(vec![ClipSitePlacement {
        target_label: clip_target_label(d.kind, d.route, d.parent_body),
    }])
}

/// Deterministic split rewrite for `!route:block-id %c`: the clip becomes
/// its own item above the completion.
fn split_completion_rewrite(parent_raw: &str) -> Option<DiagnosticRewrite> {
    let trimmed = parent_raw.trim();
    if !trimmed.starts_with('!') {
        return None;
    }
    let completion = trimmed.to_string();
    Some(DiagnosticRewrite {
        start: 0,
        end: parent_raw.len(),
        replacement: format!("%c\n\n{completion}"),
        label: "Split into two items".to_string(),
    })
}

/// Typed code lookup for `%c` refusal copy. Replaces the old
/// `code_for_message` substring match so copy edits cannot break codes.
pub(crate) fn code_for_clip_message(message: &str) -> Option<&'static str> {
    if message == "Pomodoro link capture cannot be combined with %c" {
        Some("invalid_pomodoro_link")
    } else if message.starts_with("Pomodoro adjustment `+N`") {
        Some("invalid_pomodoro_adjust")
    } else if message.starts_with("Pomodoro shift `++N`") {
        Some("invalid_pomodoro_shift")
    } else if message.starts_with("Pomodoro split `=/`") {
        Some("invalid_pomodoro_split")
    } else if message.starts_with("Pomodoro merge `=*`") {
        Some("invalid_pomodoro_merge")
    } else if message.starts_with("Pomodoro close `x` cannot be combined with %c") {
        Some("invalid_pomodoro_close")
    } else if message.starts_with("Pomodoro past `x=` cannot be combined with %c") {
        Some("invalid_pomodoro_past")
    } else if message.starts_with("Pomodoro start `=<X>`") {
        Some("invalid_pomodoro_start")
    } else if message == "task complete cannot be combined with %c" {
        Some("invalid_task_complete")
    } else if message == "project-note capture cannot be combined with %c" {
        Some("invalid_project_note")
    } else if message.contains("decorates a single note: put the note on the") {
        Some("multi_note_marker")
    } else if message == "a template can't capture the clipboard: `%c` would repeat once per row" {
        Some("template_clipboard")
    } else if message == "record notes do not support task clipboard modifiers; remove `--clip` or `%c`" {
        Some("record_marker_unsupported")
    } else if message == super::snooze::snooze_existing_clip_error() {
        Some("invalid_snooze")
    } else {
        None
    }
}

/// Whether a `SubBullet` target is a plain block ID (clipboard-notes
/// eligible) as opposed to a named/start form.
pub(crate) fn is_plain_block_target(kind: &CaptureKind) -> bool {
    match kind {
        CaptureKind::SubBullet { target, .. } => {
            matches!(target, SubBulletTarget::BlockId(_))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor_for(
        kind: CaptureKind,
    ) -> (CaptureKind, ClipDescriptor<'static>) {
        // Helper is unused directly; tests build descriptors inline to
        // keep lifetimes explicit.
        unreachable!()
    }

    #[test]
    fn incompatible_kinds_report_typed_codes() {
        let kinds: Vec<(CaptureKind, &'static str)> = vec![
            (
                CaptureKind::PomodoroLink {
                    block_id: "x".to_string(),
                    pomodoro_name: None,
                    pomodoro_name_is_literal: false,
                    start: None,
                    close: None,
                    spelling: super::super::model::PomodoroLinkSpelling::At,
                },
                "invalid_pomodoro_link",
            ),
            (
                CaptureKind::TaskComplete {
                    raw: "!a:b".to_string(),
                    note: "a".to_string(),
                    block_id: "b".to_string(),
                    quoted: false,
                },
                "invalid_task_complete",
            ),
        ];
        for (kind, code) in kinds {
            let descriptor = ClipDescriptor {
                kind: &kind,
                parent_body: "",
                route: None,
                parent_raw: "",
                has_clip: true,
                has_sub_bullets: false,
                has_first_level_bullet: false,
                scheduled_offset: None,
                priority_level: None,
                fresh_present: false,
                off_clock_present: false,
                is_template: false,
                forced_clip: false,
                is_existing_snooze: false,
                is_relationship_only: false,
            };
            let refusal = resolve_clip(&descriptor).expect_err("must refuse");
            assert_eq!(refusal.code, code);
            assert_eq!(code_for_clip_message(&refusal.message), Some(code));
        }
        let _ = descriptor_for;
    }

    #[test]
    fn multi_note_clip_names_route() {
        let kind = CaptureKind::SubBullet {
            target: SubBulletTarget::BlockId("id".to_string()),
            section: None,
        };
        let descriptor = ClipDescriptor {
            kind: &kind,
            parent_body: "",
            route: Some("cash"),
            parent_raw: "@cash+id %c",
            has_clip: true,
            has_sub_bullets: true,
            has_first_level_bullet: true,
            scheduled_offset: None,
            priority_level: None,
            fresh_present: false,
            off_clock_present: false,
            is_template: false,
            forced_clip: false,
            is_existing_snooze: false,
            is_relationship_only: false,
        };
        let refusal = resolve_clip(&descriptor).expect_err("must refuse");
        assert_eq!(refusal.code, "multi_note_marker");
        assert!(
            refusal.message.contains("cash"),
            "message: {}",
            refusal.message
        );
        assert!(
            !refusal.message.contains("@foo+bar"),
            "message: {}",
            refusal.message
        );
    }
}
