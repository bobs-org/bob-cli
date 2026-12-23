//! Line-owned clip sites for the task and ordinary-note planners.
//!
//! One effective-site iterator, one site planner around the shared
//! clipboard snapshot and reservations, and one assembler that splices each
//! site's rows after its anchor's complete authored subtree, or in place of
//! a slot. Every `%c` site of the parsed item plans here in draft order,
//! parent first, so the grammar needs no second placement engine.

use super::*;
use std::collections::{HashSet, VecDeque};

/// Which line of an item owns one clip site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipSiteOwner {
    /// The item's own line (`Fix thing %c`) or a `--clip` injection.
    Parent,
    /// An authored child line, keyed by its stable per-item source
    /// ordinal, so siblings with identical text stay distinct.
    Child { ordinal: usize },
}

/// One effective clip site of an item, in draft order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EffectiveClipSite {
    pub(super) owner: ClipSiteOwner,
    pub(super) request: ClipRequest,
    /// Indent units of the site's rows relative to the item's line. A child
    /// anchor's rows nest one level below it; a slot's rows take the slot's
    /// own level. Unused for the parent site, whose indent is the planner's
    /// existing clip indent.
    pub(super) row_units: usize,
}

/// One effective site plus its planned clipboard rows and files.
pub(super) struct PlannedClipSite {
    pub(super) site: EffectiveClipSite,
    pub(super) plan: capture_clip::ClipPlan,
    pub(super) source: capture_language::ClipSourceIdentity,
    pub(super) anchor: capture_language::ClipAnchor,
    pub(super) target: String,
}

impl PlannedClipSite {
    /// A planned site before [`attach_clip_site_wires`] names its place.
    fn unwired(site: EffectiveClipSite, plan: capture_clip::ClipPlan) -> Self {
        Self {
            site,
            plan,
            source: capture_language::ClipSourceIdentity {
                line: 0,
                start: 0,
                end: 0,
                ordinal: 0,
            },
            anchor: capture_language::ClipAnchor {
                line: 0,
                kind: capture_language::ClipAnchorKind::Note,
                text: String::new(),
            },
            target: String::new(),
        }
    }
}

/// Stable per-item ordinal of a child bullet: its parsed source ordinal,
/// or its draft position (the parent line is ordinal 0) when a structured
/// caller built the bullet without one.
pub(super) fn child_site_ordinal(
    index: usize,
    bullet: &AuthoredSubBullet,
) -> usize {
    bullet
        .source
        .as_ref()
        .map_or(index + 1, |source| source.ordinal)
}

/// Give every child clip site or slot a source identity before planning
/// clones or regroups the bullets, so assembly can always key a site by its
/// ordinal. Parsed bullets already carry one; this only fills gaps left by
/// structured callers.
pub(super) fn stamp_child_site_sources(sub_bullets: &mut [AuthoredSubBullet]) {
    for (index, bullet) in sub_bullets.iter_mut().enumerate() {
        if (bullet.clip.is_some() || bullet.slot) && bullet.source.is_none() {
            bullet.source = Some(capture_language::ClipSourceIdentity {
                line: 0,
                start: 0,
                end: 0,
                ordinal: index + 1,
            });
        }
    }
}

/// Every effective clip site of one item, in draft order: the parent line
/// first, then each child line that owns a `%c`. `--clip` injects a parent
/// request only when no line of the item has an explicit site.
pub(super) fn effective_clip_sites(
    parsed: &ParsedCaptureText,
    forced_clip: Option<&ClipRequest>,
) -> Vec<EffectiveClipSite> {
    let mut sites = Vec::new();
    let parent = match parsed.clip.clone() {
        Some(request) => Some(request),
        None if !parsed.has_clip_site() => forced_clip.cloned(),
        None => None,
    };
    if let Some(request) = parent {
        sites.push(EffectiveClipSite {
            owner: ClipSiteOwner::Parent,
            request,
            row_units: 1,
        });
    }
    for (index, bullet) in parsed.sub_bullets.iter().enumerate() {
        let Some(request) = bullet.clip.clone() else {
            continue;
        };
        let level = bullet.depth.indent_units();
        sites.push(EffectiveClipSite {
            owner: ClipSiteOwner::Child {
                ordinal: child_site_ordinal(index, bullet),
            },
            request,
            row_units: if bullet.slot { level } else { level + 1 },
        });
    }
    sites
}

/// Multi-note sites with row units relative to the note block each one
/// lands in. Every bullet of a note-less `@route+id` files as its own
/// block at the task's child level, so a site's rows drop the levels above
/// its block's root: the first level for plain notes, requirements, and
/// glued-drawer notes, and the nested level for a drawer bullet's header
/// and children (they file into that drawer). The parent site keeps the
/// clipboard-notes indent.
pub(super) fn multi_note_effective_clip_sites(
    parsed: &ParsedCaptureText,
    forced_clip: Option<&ClipRequest>,
    glued_drawer: bool,
) -> Vec<EffectiveClipSite> {
    let first = capture_language::AuthoredDepth::FIRST.level();
    let mut base_levels = vec![first; parsed.sub_bullets.len()];
    if !glued_drawer {
        for (start, end) in
            capture_language::drawer_bullet_groups(&parsed.sub_bullets)
        {
            let header = &parsed.sub_bullets[start];
            if header.drawer.is_some() && header.req.is_none() {
                base_levels[start..end]
                    .fill(capture_language::AuthoredDepth::NESTED.level());
            }
        }
    }
    effective_clip_sites(parsed, forced_clip)
        .into_iter()
        .map(|mut site| {
            if let ClipSiteOwner::Child { ordinal } = site.owner
                && let Some(index) =
                    parsed.sub_bullets.iter().enumerate().position(
                        |(index, bullet)| {
                            child_site_ordinal(index, bullet) == ordinal
                        },
                    )
            {
                site.row_units = site
                    .row_units
                    .saturating_sub(usize::from(base_levels[index]));
            }
            site
        })
        .collect()
}

/// Plan one clip site against the invocation's shared snapshot and
/// reservations. A saved clip never reads the clipboard, so `--no-clip`
/// leaves it alone. A live site under `--no-clip` reports `not_read` on a
/// dry run and refuses a real capture before any provider runs.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_one_clip(
    clip: &ClipRequest,
    indent: &str,
    style: capture_clip::ClipRowStyle,
    clip_snapshot: &mut ClipSnapshot,
    clip_reservations: &mut capture_clip::ClipReservations,
    bob_dir: &Path,
    now: chrono::NaiveDateTime,
    no_clip: bool,
    dry_run: bool,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<capture_clip::ClipPlan, CaptureError> {
    if let ClipSource::Pinned(name) = &clip.source {
        let plan = clip_snapshot
            .plan_pin(name, |pin| {
                capture_clip::plan_pin_with_reservations(
                    bob_dir,
                    pin,
                    clip.as_file,
                    now,
                    indent,
                    style,
                    clip_reservations,
                )
            })
            .map_err(|error| clip_pin_error(clip, error))?;
        append_clip_plan_warnings(&plan, warnings);
        return Ok(plan);
    }
    if no_clip {
        if dry_run {
            return Ok(capture_clip::ClipPlan::not_read(
                clip.count().unwrap_or(1),
            ));
        }
        return Err(CaptureError::usage_code(
            capture_language::clip_not_read_error(),
            "clip_not_read",
        ));
    }
    let plan = match read_capture_clipboard(clip_snapshot, clip)? {
        FanoutClipboardRead::Current(clipboard) => {
            if clip.source != ClipSource::Current {
                return Err(CaptureError::io(
                    "clipboard capture invariant failed: history clipboard read expected",
                ));
            }
            capture_clip::plan_with_reservations(
                bob_dir,
                &clipboard,
                now,
                indent,
                style,
                clip.as_file,
                clip_reservations,
            )
        }
        FanoutClipboardRead::History(clipboards) => {
            if clip.source == ClipSource::Current {
                return Err(CaptureError::io(
                    "clipboard capture invariant failed: current clipboard read expected",
                ));
            }
            capture_clip::plan_history_with_reservations(
                bob_dir,
                &clipboards,
                now,
                indent,
                style,
                clip.as_file,
                clip_reservations,
            )
        }
    }
    .map_err(clip_plan_error)?;
    append_clip_plan_warnings(&plan, warnings);
    Ok(plan)
}

/// Refuse the whole capture over one saved clip. The live clipboard may hold
/// anything by now, so it is never read instead.
fn clip_pin_error(
    clip: &ClipRequest,
    error: capture_clip::ClipPinError,
) -> CaptureError {
    let remedy = match error {
        // The clip is sound, so its refusal is the live clip's own.
        capture_clip::ClipPinError::Plan(error) => {
            return clip_plan_error(error);
        }
        capture_clip::ClipPinError::FileMark { saved_as_file } => format!(
            "Write `{}`",
            clip.clone().with_as_file(saved_as_file).token()
        ),
        _ => format!(
            "Copy again and replace the pin with `%c{}*`",
            if clip.as_file { "!" } else { "" }
        ),
    };
    CaptureError::io_code(
        format!("`{}` can't be used: {error}. {remedy}", clip.token()),
        "clip_pin_unavailable",
    )
}

/// The indent and escaping of one site's rows; see [`plan_clip_sites`].
fn site_row_layout(
    site: &EffectiveClipSite,
    parent_indent: &str,
    indent_unit: &str,
    child_prefix: &str,
) -> (String, capture_clip::ClipRowStyle) {
    match site.owner {
        ClipSiteOwner::Parent => (
            parent_indent.to_string(),
            capture_clip::ClipRowStyle::ParentLine,
        ),
        ClipSiteOwner::Child { .. } => (
            format!("{child_prefix}{}", indent_unit.repeat(site.row_units)),
            capture_clip::ClipRowStyle::NewAnchor,
        ),
    }
}

/// Plan every effective site of one item in draft order. The parent site
/// keeps the planner's existing indent; a child site or slot renders at
/// its own depth below the anchor and escapes a leading checkbox,
/// because it is a new anchor. `child_prefix` is prepended to
/// child-site indents when the item line itself is already nested (notebook
/// sub-notes).
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_clip_sites(
    sites: &[EffectiveClipSite],
    parent_indent: &str,
    indent_unit: &str,
    child_prefix: &str,
    clip_snapshot: &mut ClipSnapshot,
    clip_reservations: &mut capture_clip::ClipReservations,
    bob_dir: &Path,
    now: chrono::NaiveDateTime,
    no_clip: bool,
    dry_run: bool,
    warnings: &mut Vec<CaptureWarning>,
) -> Result<Vec<PlannedClipSite>, CaptureError> {
    let mut planned = Vec::with_capacity(sites.len());
    for site in sites {
        let (indent, style) =
            site_row_layout(site, parent_indent, indent_unit, child_prefix);
        let plan = plan_one_clip(
            &site.request,
            &indent,
            style,
            clip_snapshot,
            clip_reservations,
            bob_dir,
            now,
            no_clip,
            dry_run,
            warnings,
        )?;
        planned.push(PlannedClipSite::unwired(site.clone(), plan));
    }
    Ok(planned)
}

/// Fill each planned site's source identity, wire anchor, and display
/// target from the parsed item. Call after [`plan_clip_sites`] so JSON
/// `clips[]` and parse-span anchors share one model. Targets use the same
/// shared destination core as the `%` menu, keyed by the anchor.
pub(super) fn attach_clip_site_wires(
    sites: &mut [PlannedClipSite],
    parsed: &ParsedCaptureText,
    parent_line: usize,
    parent_start: usize,
    parent_end: usize,
) {
    for planned in sites {
        match planned.site.owner {
            ClipSiteOwner::Parent => {
                planned.source = capture_language::ClipSourceIdentity {
                    line: parent_line,
                    start: parent_start,
                    end: parent_end,
                    ordinal: 0,
                };
                planned.anchor = capture_language::ClipAnchor {
                    line: parent_line,
                    kind: capture_language::clip_placement::clip_anchor_kind_for_parent(
                        &parsed.kind,
                    ),
                    text: parsed.body.clone(),
                };
                planned.target = planner_parent_target(parsed);
            }
            ClipSiteOwner::Child { ordinal } => {
                let Some(bullet) =
                    parsed.sub_bullets.iter().enumerate().find_map(
                        |(index, bullet)| {
                            (child_site_ordinal(index, bullet) == ordinal)
                                .then_some(bullet)
                        },
                    )
                else {
                    continue;
                };
                let source = bullet.source.clone().unwrap_or(
                    capture_language::ClipSourceIdentity {
                        line: 0,
                        start: 0,
                        end: 0,
                        ordinal,
                    },
                );
                planned.source = source.clone();
                planned.anchor = capture_language::ClipAnchor {
                    line: source.line,
                    kind: capture_language::clip_placement::clip_anchor_kind_for_bullet(
                        bullet,
                    ),
                    text: bullet.body.clone(),
                };
                planned.target =
                    capture_language::clip_placement::bullet_clip_destination(
                        bullet,
                        capture_language::clip_placement::drawer_is_note_section_kind(
                            &parsed.kind,
                        ),
                        capture_language::clip_placement::is_project_note_kind(
                            &parsed.kind,
                        ),
                    );
            }
        }
    }
}

/// Parent `clips[].target` via the shared menu destination core.
fn planner_parent_target(parsed: &ParsedCaptureText) -> String {
    capture_language::clip_placement::clip_parent_target_for_kind(
        &parsed.kind,
        &parsed.body,
        parsed.route.as_deref(),
    )
}

/// Legacy `clip` plus per-site `clips[]` from one planned item. A single
/// site stays byte-identical; several sites concatenate lines in draft
/// order, dedupe attachments by saved path (first wins), keep
/// snippet/history/pinned only when every site shares that value, and leave
/// `entries` empty so the aggregate never impersonates a history clip.
/// Under `--no-clip` it covers the saved clips alone, or reports `not_read`
/// when every site is live.
pub(super) fn clip_site_outputs(
    sites: &[PlannedClipSite],
) -> (Option<capture_clip::ClipOutput>, Vec<output::ClipSiteJson>) {
    let clips = sites
        .iter()
        .map(|planned| output::ClipSiteJson {
            site: planned.source.ordinal,
            anchor: planned.anchor.clone(),
            target: planned.target.clone(),
            clip: planned.plan.output.clone(),
        })
        .collect();
    (aggregate_clip_output(sites), clips)
}

fn aggregate_clip_output(
    sites: &[PlannedClipSite],
) -> Option<capture_clip::ClipOutput> {
    match sites {
        [] => None,
        [one] => Some(one.plan.output.clone()),
        many => Some(aggregate_many_clip_outputs(
            many.iter().map(|site| &site.plan.output),
        )),
    }
}

fn aggregate_many_clip_outputs<'a>(
    outputs: impl Iterator<Item = &'a capture_clip::ClipOutput>,
) -> capture_clip::ClipOutput {
    let (outputs, not_read): (Vec<_>, Vec<_>) = outputs
        .partition(|output| output.status == capture_clip::ClipStatus::Read);
    if outputs.is_empty() {
        let count = not_read
            .iter()
            .filter_map(|output| output.count)
            .max()
            .unwrap_or(0);
        return capture_clip::ClipOutput::not_read(count);
    }
    let mut lines = Vec::new();
    let mut attachments = Vec::new();
    let mut seen_saved = HashSet::new();
    for output in &outputs {
        lines.extend(output.lines.iter().cloned());
        for attachment in &output.attachments {
            if seen_saved.insert(attachment.saved.clone()) {
                attachments.push(attachment.clone());
            }
        }
    }
    let mode = if outputs.iter().all(|output| output.mode == outputs[0].mode) {
        outputs[0].mode.clone()
    } else {
        capture_clip::ClipMode::Lines
    };
    let snippet: Option<String> =
        shared_option(outputs.iter().map(|output| output.snippet.as_ref()));
    // One shared file has one text; two files can still share a preview.
    let snippet_preview = snippet
        .is_some()
        .then(|| outputs[0].snippet_preview.clone())
        .flatten();
    capture_clip::ClipOutput {
        status: capture_clip::ClipStatus::Read,
        count: None,
        mode,
        lines,
        attachments,
        snippet,
        snippet_preview,
        entries: Vec::new(),
        history: shared_option(
            outputs.iter().map(|output| output.history.as_ref()),
        ),
        // A live site has no saved clip, whether or not it was read.
        pinned: shared_option(
            outputs
                .iter()
                .chain(&not_read)
                .map(|output| output.pinned.as_ref()),
        ),
    }
}

fn shared_option<'a, T: Clone + PartialEq + 'a>(
    values: impl Iterator<Item = Option<&'a T>>,
) -> Option<T> {
    let mut values = values;
    let first = values.next()?.cloned();
    if values.all(|value| value.cloned() == first) {
        first
    } else {
        None
    }
}

/// The parent-line site's rows, if the item has one.
pub(super) fn parent_site_lines(sites: &[PlannedClipSite]) -> &[String] {
    sites
        .iter()
        .find(|planned| planned.site.owner == ClipSiteOwner::Parent)
        .map_or(&[], |planned| planned.plan.output.lines.as_slice())
}

/// The planned clip plans in draft order, for persistence and output.
pub(super) fn into_clip_plans(
    sites: Vec<PlannedClipSite>,
) -> Vec<capture_clip::ClipPlan> {
    sites.into_iter().map(|planned| planned.plan).collect()
}

/// One assembled block row and its preview provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BlockRow {
    pub(super) text: String,
    pub(super) role: output::PreviewRowRole,
}

impl BlockRow {
    pub(super) fn new(
        text: impl Into<String>,
        role: output::PreviewRowRole,
    ) -> Self {
        Self {
            text: text.into(),
            role,
        }
    }
}

/// Rows from `lines`, all with `role`.
pub(super) fn rows_with_role(
    lines: &[String],
    role: output::PreviewRowRole,
) -> Vec<BlockRow> {
    lines
        .iter()
        .map(|line| BlockRow::new(line.clone(), role))
        .collect()
}

/// Assemble an item's child rows: each authored bullet through `render`,
/// each child site's clip rows right after its anchor's complete authored
/// subtree, and each slot's rows in the slot's own place. Parent-site rows
/// are not included; they follow every child, as they always have.
///
/// Drawer headers are `managed` (Bob writes the canonical title), other
/// bullets `authored`, clip rows `clip`. A child site with no anchor, or an
/// anchor whose site was not planned, is an invariant failure, never a
/// silent drop.
pub(super) fn assemble_child_rows(
    bullets: &[AuthoredSubBullet],
    sites: &[PlannedClipSite],
    render: impl Fn(&AuthoredSubBullet) -> String,
) -> Result<Vec<BlockRow>, CaptureError> {
    let sites = sites.iter().collect::<Vec<_>>();
    assemble_rows_with_sites(bullets, &sites, render)
}

/// The rows a new task or a note bullet with text gets below its own line, as
/// their writers assemble them, with tabs for indents. `rows_for` supplies
/// each site's rows, in draft order, for that site's indent and escaping.
pub(super) fn child_row_texts(
    parsed: &ParsedCaptureText,
    mut rows_for: impl FnMut(
        ClipSiteOwner,
        &str,
        capture_clip::ClipRowStyle,
    ) -> Vec<String>,
) -> Result<Vec<String>, CaptureError> {
    const INDENT: &str = "\t";
    let sites = effective_clip_sites(parsed, None)
        .into_iter()
        .map(|site| {
            let (indent, style) = site_row_layout(&site, INDENT, INDENT, "");
            let mut plan = capture_clip::ClipPlan::not_read(0);
            plan.output.lines = rows_for(site.owner, &indent, style);
            PlannedClipSite::unwired(site, plan)
        })
        .collect::<Vec<_>>();
    let mut rows =
        assemble_child_rows(&parsed.sub_bullets, &sites, |bullet| {
            authored_child_row(bullet, INDENT)
        })?
        .into_iter()
        .map(|row| row.text)
        .collect::<Vec<_>>();
    rows.extend_from_slice(parent_site_lines(&sites));
    Ok(rows)
}

/// One authored bullet of a new task or a note bullet, as written.
pub(super) fn authored_child_row(
    bullet: &AuthoredSubBullet,
    indent_unit: &str,
) -> String {
    format!(
        "{}- {}",
        indent_unit.repeat(bullet.depth.indent_units()),
        bullet.body
    )
}

/// The child sites owned by `bullets`, by stable source ordinal. Multi-note
/// items file each group as its own block, so each block assembles only
/// the sites its own lines carry.
pub(super) fn sites_owned_by<'a>(
    bullets: &[AuthoredSubBullet],
    sites: &'a [PlannedClipSite],
) -> Vec<&'a PlannedClipSite> {
    let ordinals = bullets
        .iter()
        .filter_map(|bullet| {
            bullet.source.as_ref().map(|source| source.ordinal)
        })
        .collect::<HashSet<_>>();
    sites
        .iter()
        .filter(|planned| {
            matches!(
                planned.site.owner,
                ClipSiteOwner::Child { ordinal } if ordinals.contains(&ordinal)
            )
        })
        .collect()
}

/// [`assemble_child_rows`] over an explicit subset of planned sites.
pub(super) fn assemble_rows_with_sites(
    bullets: &[AuthoredSubBullet],
    sites: &[&PlannedClipSite],
    render: impl Fn(&AuthoredSubBullet) -> String,
) -> Result<Vec<BlockRow>, CaptureError> {
    let mut placed = vec![false; sites.len()];
    let mut take_site = |ordinal: usize| -> Result<&[String], CaptureError> {
        let index = sites
            .iter()
            .position(|planned| {
                planned.site.owner == ClipSiteOwner::Child { ordinal }
            })
            .ok_or_else(|| {
                CaptureError::io(format!(
                    "clip placement invariant failed: the `%c` on child {ordinal} was not planned"
                ))
            })?;
        if std::mem::replace(&mut placed[index], true) {
            return Err(CaptureError::io(format!(
                "clip placement invariant failed: the `%c` on child {ordinal} was placed twice"
            )));
        }
        Ok(sites[index].plan.output.lines.as_slice())
    };
    let mut rows = Vec::new();
    // Anchors whose subtree is still open: (level, ordinal).
    let mut open: Vec<(u8, usize)> = Vec::new();
    for (index, bullet) in bullets.iter().enumerate() {
        let level = bullet.depth.level();
        while open
            .last()
            .is_some_and(|(open_level, _)| *open_level >= level)
        {
            let (_, ordinal) = open.pop().expect("open anchor");
            rows.extend(rows_with_role(
                take_site(ordinal)?,
                output::PreviewRowRole::Clip,
            ));
        }
        let ordinal = child_site_ordinal(index, bullet);
        if bullet.slot {
            if bullet.clip.is_none() {
                return Err(CaptureError::io(
                    "clip placement invariant failed: a slot carries no `%c`",
                ));
            }
            rows.extend(rows_with_role(
                take_site(ordinal)?,
                output::PreviewRowRole::Clip,
            ));
            continue;
        }
        let role = if bullet.drawer.is_some() {
            output::PreviewRowRole::Managed
        } else {
            output::PreviewRowRole::Authored
        };
        rows.push(BlockRow::new(render(bullet), role));
        if bullet.clip.is_some() {
            open.push((level, ordinal));
        }
    }
    while let Some((_, ordinal)) = open.pop() {
        rows.extend(rows_with_role(
            take_site(ordinal)?,
            output::PreviewRowRole::Clip,
        ));
    }
    for (planned, placed) in sites.iter().zip(&placed) {
        if let ClipSiteOwner::Child { ordinal } = planned.site.owner
            && !placed
        {
            return Err(CaptureError::io(format!(
                "clip placement invariant failed: the `%c` on child {ordinal} has no anchor in this block"
            )));
        }
    }
    Ok(rows)
}

/// Join assembled rows into the block text the writers insert.
pub(super) fn block_text(rows: &[BlockRow]) -> String {
    rows.iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Carry each row's provenance through the new-task canonicalization pass.
///
/// Canonicalization moves whole subtrees (requirements stay in their zone,
/// loose notes file into a `Notes` drawer, logs go last) and only adds
/// managed header rows. Rows are matched by their ancestor path of trimmed
/// texts, first exactly, then without a newly gained top-level drawer, then
/// by their own text. Identical text under different anchors therefore
/// keeps its own role; rows with identical paths keep their relative order.
pub(super) fn roles_after_reorder(
    before: &str,
    after: &str,
    source_roles: &[output::PreviewRowRole],
) -> Option<Vec<output::PreviewRowRole>> {
    let before_lines = before.split('\n').collect::<Vec<_>>();
    let after_lines = after.split('\n').collect::<Vec<_>>();
    if before_lines.len() != source_roles.len() || before_lines.is_empty() {
        return None;
    }
    let before_paths = row_paths(&before_lines);
    let after_paths = row_paths(&after_lines);
    let mut matched = vec![false; before_lines.len()];
    let mut roles: Vec<Option<output::PreviewRowRole>> =
        vec![None; after_lines.len()];
    // The item's own line never moves.
    matched[0] = true;
    roles[0] = Some(source_roles[0]);
    // (before key, after key) per pass: the full path; the after path
    // without a top-level drawer the row was filed into; the own text.
    type KeyOf = fn(&[String]) -> Option<&[String]>;
    let full: KeyOf = |path| (!path.is_empty()).then_some(path);
    let filed: KeyOf = |path| (path.len() > 1).then(|| &path[1..]);
    let own: KeyOf = |path| path.last().map(std::slice::from_ref);
    for (before_key, after_key) in [(full, full), (full, filed), (own, own)] {
        let mut queues: HashMap<&[String], VecDeque<usize>> = HashMap::new();
        for (index, path) in before_paths.iter().enumerate() {
            if !matched[index]
                && let Some(key) = before_key(path)
            {
                queues.entry(key).or_default().push_back(index);
            }
        }
        for (index, path) in after_paths.iter().enumerate() {
            if roles[index].is_some() {
                continue;
            }
            if let Some(source) = after_key(path)
                .and_then(|key| queues.get_mut(key))
                .and_then(VecDeque::pop_front)
            {
                matched[source] = true;
                roles[index] = Some(source_roles[source]);
            }
        }
    }
    Some(
        roles
            .into_iter()
            .map(|role| role.unwrap_or(output::PreviewRowRole::Managed))
            .collect(),
    )
}

/// Each row's ancestor path of trimmed texts below the item's own line
/// (which gets an empty path). Blank rows also get an empty path.
fn row_paths(lines: &[&str]) -> Vec<Vec<String>> {
    let depths = block_depths(lines, 0, 0..lines.len());
    let mut stack: Vec<(usize, String)> = Vec::new();
    lines
        .iter()
        .zip(depths)
        .enumerate()
        .map(|(index, (line, depth))| {
            let text = line.trim();
            if index == 0 || text.is_empty() {
                return Vec::new();
            }
            while stack.last().is_some_and(|(open, _)| *open >= depth) {
                stack.pop();
            }
            stack.push((depth, text.to_string()));
            stack.iter().map(|(_, text)| text.clone()).collect()
        })
        .collect()
}
