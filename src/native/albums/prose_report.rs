//! What a bound album reports: the beat plan, its findings, and its JSON.
//!
//! This is the only prose-album module that reads the vault, and it reads
//! one file: the bound note. An unbound album returns before any work.

use std::{fs, path::Path};

use serde_json::{json, Value};

use super::{
    grouping::GroupingRecord,
    prose_binding::{ProseBlock, PREAMBLE},
    prose_plan::{
        build_plan, AnchorBeat, Beat, BeatCounts, Notice, PlanInput,
        PlanSection, ProsePlan, SectionMatch,
    },
    registry::AlbumEntry,
    AlbumDeclaration, AlbumFinding, AlbumIssueSeverity, OutlineStatus,
};
use crate::native::{
    notebooks::snapshot::display_slash,
    prose::{self, PostOutline},
    records::{
        choice_outline::ChoiceOutline,
        schema::{FieldKind, RecordChoice},
    },
};

/// Titles named in a summary finding before it says how many more there are.
const NAMED: usize = 5;

/// One bound album, ready or held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProseProjection {
    /// Vault-relative path of the bound note, when the link resolves.
    pub(crate) note: Option<String>,
    pub(crate) note_title: Option<String>,
    pub(crate) section_field: String,
    /// `None` while the binding is held.
    pub(crate) plan: Option<ProsePlan>,
    pub(crate) findings: Vec<AlbumFinding>,
    pub(crate) io_errors: Vec<String>,
}

/// Plan the album's beats against its note. `None` for an unbound album.
pub(crate) fn project_prose(
    entry: &AlbumEntry,
    members: &[GroupingRecord],
    vault_root: &Path,
) -> Option<ProseProjection> {
    let declaration = &entry.declaration;
    let block = declaration.prose.as_ref()?;
    let binding = entry.prose.as_ref()?;
    let mut projection = ProseProjection {
        note: binding.note.as_deref().map(display_slash),
        note_title: None,
        section_field: block.section_field.clone(),
        plan: None,
        findings: Vec::new(),
        io_errors: Vec::new(),
    };
    let (true, Some(note), Some(record_type), Some(outline)) = (
        binding.ready,
        binding.note.as_deref(),
        declaration.record_type.as_ref(),
        section_outline(declaration, &block.section_field),
    ) else {
        return Some(projection);
    };
    let text = match fs::read_to_string(vault_root.join(note)) {
        Ok(text) => text,
        Err(error) => {
            projection.io_errors.push(format!(
                "{}: failed to read file: {error}",
                display_slash(note)
            ));
            return Some(projection);
        }
    };
    let post = prose::post_outline(&text);
    let plan = build_plan(&PlanInput {
        fields: &record_type.fields,
        section_field: &block.section_field,
        outline: &outline,
        exceptions: &block.sections,
        records: members,
        post: &post,
    });
    projection.note_title = Some(note_title(&post, note));
    projection.findings = plan_findings(declaration, block, note, &plan);
    projection.plan = Some(plan);
    Some(projection)
}

/// The section field as a tree. A flat or held outline reads flat in
/// declared order, as it does for walks and the index.
fn section_outline(
    declaration: &AlbumDeclaration,
    key: &str,
) -> Option<ChoiceOutline> {
    if let Some(OutlineStatus::Outlined(outline)) =
        declaration.outlines.get(key)
    {
        return Some(outline.clone());
    }
    let field = declaration.record_type.as_ref()?.field(key)?;
    let FieldKind::Choices(choices) = &field.kind else {
        return None;
    };
    let flat = choices
        .iter()
        .map(|choice| RecordChoice {
            parent: None,
            ..choice.clone()
        })
        .collect::<Vec<_>>();
    ChoiceOutline::build(key, &flat, false).ok()
}

fn note_title(post: &PostOutline, note: &Path) -> String {
    post.title.clone().unwrap_or_else(|| {
        note.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned()
    })
}

/// Findings for `bob albums check` and `bob records check`. What breaks a
/// beat's place is a warning; a drifting draft is only info.
fn plan_findings(
    declaration: &AlbumDeclaration,
    block: &ProseBlock,
    note: &Path,
    plan: &ProsePlan,
) -> Vec<AlbumFinding> {
    let mut findings = plan
        .attention
        .iter()
        .map(notice_finding)
        .collect::<Vec<_>>();
    let note = display_slash(note);
    let mut info = |code, path: &str, line_number, key_path, message| {
        findings.push(AlbumFinding {
            code,
            severity: AlbumIssueSeverity::Info,
            path: path.to_owned(),
            line_number,
            key_path,
            message,
            suggestions: Vec::new(),
        });
    };

    let missing = plan
        .sections
        .iter()
        .filter(|section| section.heading == SectionMatch::Missing)
        .map(|section| section.label.as_str())
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        info(
            "album_prose_heading_missing",
            &declaration.path,
            block.line,
            Some("prose.sections".to_owned()),
            format!(
                "{note} has no heading for {}; add the heading, or set prose.sections to `{PREAMBLE}` or another heading's words",
                named(&missing)
            ),
        );
    }
    for section in &plan.sections {
        let SectionMatch::Matched { line, repeats, .. } = &section.heading
        else {
            continue;
        };
        let Some(repeat) = repeats.first() else {
            continue;
        };
        let others = repeats
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        info(
            "album_prose_heading_duplicate",
            &note,
            Some(*repeat),
            None,
            format!(
                "“{}” matches the headings on lines {line} and {others}; bob uses line {line}, so reword the others",
                section.label
            ),
        );
    }
    let uncued = plan
        .active_beats()
        .filter(|beat| beat.cue.is_none())
        .map(|beat| beat.title.as_str())
        .collect::<Vec<_>>();
    if !uncued.is_empty() {
        info(
            "album_prose_placement_missing",
            &declaration.path,
            None,
            None,
            format!(
                "{} of {} beats in this draft have no placement: {}; add one line saying what each does there",
                uncued.len(),
                plan.counts.active,
                named(&uncued)
            ),
        );
    }
    findings
}

fn notice_finding(notice: &Notice) -> AlbumFinding {
    AlbumFinding {
        code: notice.code.check_code(),
        severity: AlbumIssueSeverity::Warning,
        path: notice.path.clone(),
        line_number: None,
        key_path: Some(notice.field.clone()),
        message: format!("{}; {}", notice.message, notice.fix),
        suggestions: Vec::new(),
    }
}

/// `“A”, “B” and 3 more`.
fn named(titles: &[&str]) -> String {
    let shown = titles
        .iter()
        .take(NAMED)
        .map(|title| format!("“{title}”"))
        .collect::<Vec<_>>()
        .join(", ");
    match titles.len().saturating_sub(NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

impl ProseProjection {
    /// The `albums[].prose` object. `fingerprint` maps a record path to the
    /// fingerprint a guarded update expects, or `None` when the record
    /// can't be read.
    pub(crate) fn to_json(
        &self,
        fingerprint: &dyn Fn(&str) -> Option<String>,
    ) -> Value {
        let mut prose = json!({
            "note": self.note,
            "note_title": self.note_title,
            "section_field": self.section_field,
            "state": if self.plan.is_some() { "ready" } else { "held" },
        });
        let Some(plan) = &self.plan else {
            return prose;
        };
        let row = |beat: &Beat| beat_json(beat, fingerprint);
        // Off the tree, a row's position no longer says where it belongs.
        let stray = |beat: &Beat| {
            let mut value = row(beat);
            value["section"] = json!(beat.section);
            value["host"] = json!(beat.host);
            value
        };
        let strays =
            |beats: &[Beat]| beats.iter().map(stray).collect::<Vec<_>>();
        prose["counts"] = counts_json(plan.counts);
        prose["sections"] = plan
            .sections
            .iter()
            .map(|section| section_json(section, &row, &strays))
            .collect();
        prose["unsectioned"] = json!(strays(&plan.unsectioned));
        prose["parked"] = json!({
            "seed": strays(&plan.parked.seed),
            "later": strays(&plan.parked.later),
            "cut": strays(&plan.parked.cut),
            "other": strays(&plan.parked.other),
        });
        prose["attention"] = plan
            .attention
            .iter()
            .map(|notice| {
                json!({
                    "code": notice.code.as_str(),
                    "stem": notice.stem,
                    "field": notice.field,
                    "message": notice.message,
                    "fix": notice.fix,
                })
            })
            .collect();
        prose
    }
}

fn counts_json(counts: BeatCounts) -> Value {
    json!({ "placed": counts.placed, "active": counts.active })
}

fn section_json(
    section: &PlanSection,
    row: &dyn Fn(&Beat) -> Value,
    strays: &dyn Fn(&[Beat]) -> Vec<Value>,
) -> Value {
    let anchor = |anchor: &AnchorBeat| {
        let mut value = row(&anchor.beat);
        value["folds"] = anchor.folds.iter().map(row).collect();
        value
    };
    let heading = match &section.heading {
        SectionMatch::Matched { line, text, .. } => {
            json!({ "state": "matched", "text": text, "line": line })
        }
        SectionMatch::Preamble { line } => {
            json!({ "state": PREAMBLE, "text": null, "line": line })
        }
        SectionMatch::Missing => {
            json!({ "state": "missing", "text": null, "line": null })
        }
    };
    json!({
        "value": section.value,
        "label": section.label,
        "depth": section.depth,
        "heading": heading,
        "placed": section.counts.placed,
        "active": section.counts.active,
        "anchors": section.anchors.iter().map(anchor).collect::<Vec<_>>(),
        "loose": strays(&section.loose),
    })
}

fn beat_json(
    beat: &Beat,
    fingerprint: &dyn Fn(&str) -> Option<String>,
) -> Value {
    json!({
        "stem": beat.stem,
        "path": beat.path,
        "title": beat.title,
        "status": beat.status,
        "role": beat.role.map(|role| role.as_str()),
        "order": beat.order.map(number_json),
        "cue": beat.cue,
        "lead": beat.lead,
        "fingerprint": fingerprint(&beat.path),
    })
}

/// Whole numbers print without a decimal point.
fn number_json(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        json!(number as i64)
    } else {
        json!(number)
    }
}
