//! Grammar, findings, outline fields, and human list/outline output.

use std::path::Path;

use super::super::{
    format, render, scan, section_model, summary, ProseContext,
};
use crate::native::style::Styler;

const MARKER: &str = "---\ntype: [[article]]\n";

fn plan(text: &str) -> super::super::plan::ProsePlan {
    format(text, &ProseContext::new(Path::new("note.md")))
}

fn first_section_summary(text: &str) -> Option<summary::SectionSummary> {
    let document = scan::classify(text);
    let heading = document
        .lines
        .iter()
        .position(|line| {
            matches!(
                line.region,
                scan::Region::AtxHeading | scan::Region::SetextUnderline
            )
        })
        .expect("fixture has a heading");
    let body_start = heading + 1;
    summary::section_summary(&document.lines, body_start..document.lines.len())
}

fn coded_finding<'a>(
    plan: &'a super::super::plan::ProsePlan,
    code: &str,
) -> &'a super::super::findings::Finding {
    plan.findings
        .iter()
        .find(|item| item.code == code)
        .unwrap_or_else(|| panic!("missing {code}: {:?}", plan.findings))
}

#[test]
fn grammar_positives_atx_setext_crlf_bom_case_and_missing_space() {
    let atx = format!("{MARKER}---\n\n# Heading\n\n> [!summary] Dek\n");
    let summary = first_section_summary(&atx).expect("ATX summary");
    assert_eq!(summary.text, "Dek");
    assert_eq!(summary.line, 7);

    let setext =
        format!("{MARKER}---\n\nHeading\n---\n\n> [!summary] Setext\n");
    let summary = first_section_summary(&setext).expect("Setext summary");
    assert_eq!(summary.text, "Setext");

    let crlf = format!(
        "{}\r\n---\r\n\r\n# Heading\r\n\r\n> [!summary] CRLF\r\n",
        "---\r\ntype: [[article]]"
    );
    let summary = first_section_summary(&crlf).expect("CRLF summary");
    assert_eq!(summary.text, "CRLF");

    let bom = format!("\u{feff}{MARKER}---\n\n# Heading\n\n> [!summary] BOM\n");
    let summary = first_section_summary(&bom).expect("BOM summary");
    assert_eq!(summary.text, "BOM");

    let upper = format!("{MARKER}---\n\n# Heading\n\n> [!SUMMARY] Caps\n");
    let summary = first_section_summary(&upper).expect("uppercase type");
    assert_eq!(summary.text, "Caps");

    let glued = format!("{MARKER}---\n\n# Heading\n\n>[!summary] Glued\n");
    let summary = first_section_summary(&glued).expect("missing space after >");
    assert_eq!(summary.text, "Glued");
}

#[test]
fn grammar_negatives_body_lazy_metadata_fold_later_preamble_empty() {
    let body =
        format!("{MARKER}---\n\n# Heading\n\n> [!summary] Dek\n> body line\n");
    assert!(first_section_summary(&body).is_none());

    let lazy = format!("{MARKER}---\n\n# Heading\n\n> [!summary] Dek\nlazy\n");
    assert!(first_section_summary(&lazy).is_none());

    let metadata =
        format!("{MARKER}---\n\n# Heading\n\n> [!summary|section] Card\n");
    assert!(first_section_summary(&metadata).is_none());

    let fold = format!("{MARKER}---\n\n# Heading\n\n> [!summary]- Folded\n");
    assert!(first_section_summary(&fold).is_none());

    let later = format!(
        "{MARKER}---\n\n# Heading\n\nParagraph first.\n\n> [!summary] Later\n"
    );
    assert!(first_section_summary(&later).is_none());

    let preamble =
        format!("{MARKER}---\n\n> [!summary] Preamble\n\n# Heading\n");
    let plan = plan(&preamble);
    assert!(
        plan.outline.sections[0].summary.is_none(),
        "a preamble callout is not a section summary"
    );

    let empty = format!("{MARKER}---\n\n# Heading\n\n> [!summary]   \n");
    assert!(first_section_summary(&empty).is_none());
}

#[test]
fn findings_report_each_code_on_the_summary_line() {
    let missing = plan(&format!("{MARKER}---\n\n# Heading\n\nBody.\n"));
    let item = coded_finding(&missing, "summary-missing");
    assert_eq!(item.line, 1);
    assert_eq!(item.message, "prose note has no summary");

    let blank = plan(&format!(
        "{MARKER}summary: \"\"\n---\n\n# Heading\n\nBody.\n"
    ));
    let item = coded_finding(&blank, "summary-missing");
    assert_eq!(item.line, 3);

    let multiline = plan(&format!(
        "{MARKER}summary: \"one\\ntwo\"\n---\n\n# Heading\n\nBody.\n"
    ));
    let item = coded_finding(&multiline, "summary-multiline");
    assert_eq!(item.line, 3);
    assert_eq!(item.message, "summary spans more than one line");

    let long = "x".repeat(141);
    let long_note = plan(&format!(
        "{MARKER}summary: \"{long}\"\n---\n\n# Heading\n\nBody.\n"
    ));
    let item = coded_finding(&long_note, "summary-long");
    assert_eq!(item.line, 3);
    assert_eq!(item.message, "summary is over 140 characters");

    let long_section = plan(&format!(
        "{MARKER}summary: \"ok\"\n---\n\n# Heading\n\n> [!summary] {long}\n"
    ));
    let item = coded_finding(&long_section, "summary-long");
    assert_eq!(item.line, 8);
}

#[test]
fn outline_json_fields_and_summary_only_stub() {
    let text = format!(
        "{MARKER}summary: \"A one-line dek.\"\n---\n\n# Heading\n\n> [!summary] Section dek\n"
    );
    let plan = plan(&text);
    assert_eq!(plan.outline.summary.as_deref(), Some("A one-line dek."));
    let section = &plan.outline.sections[0];
    let summary = section.summary.as_ref().expect("section summary");
    assert_eq!(summary.text, "Section dek");
    assert_eq!(summary.line, 8);
    assert!(
        section.stub,
        "a section that holds only its summary is still to write"
    );
    assert!(section.words > 0, "word counts still include the summary");

    let json = serde_json::to_value(&plan.outline).unwrap();
    assert_eq!(json["summary"], "A one-line dek.");
    assert_eq!(json["sections"][0]["summary"]["text"], "Section dek");
    assert_eq!(json["sections"][0]["stub"], true);
}

#[test]
fn quoted_and_plain_frontmatter_summaries_decode() {
    let quoted = plan(&format!(
        "{MARKER}summary: \"Quoted dek.\"\n---\n\n# Heading\n"
    ));
    assert_eq!(quoted.outline.summary.as_deref(), Some("Quoted dek."));

    let plain =
        plan(&format!("{MARKER}summary: Plain dek.\n---\n\n# Heading\n"));
    assert_eq!(plain.outline.summary.as_deref(), Some("Plain dek."));
}

#[test]
fn human_list_and_outline_show_summaries() {
    let with = plan(&format!(
        "{MARKER}summary: \"Note dek.\"\n---\n\n# Heading\n\n> [!summary] Section dek\n"
    ));
    let without = plan(&format!("{MARKER}---\n\n# Heading\n\nBody.\n"));
    let styler = Styler::plain();
    let list = render::list_human_text(
        &[with.clone(), without.clone()],
        Path::new("/vault"),
        &styler,
    );
    assert!(list.contains("Note dek."), "{list}");
    assert!(list.contains("no summary"), "{list}");
    assert!(list.contains("missing a summary"), "{list}");

    let outline = render::outline_human_text(&with, &styler);
    assert!(outline.contains("Note dek."), "{outline}");
    assert!(outline.contains("Section dek"), "{outline}");
}

#[test]
fn section_model_exposes_host_section_summary() {
    let text = concat!(
        "---\ntype: [[area]]\n---\n",
        "## Child\n\n> [!summary] Host dek\n\nBody.\n"
    );
    let section = section_model::select_section(
        Path::new("area.md"),
        text,
        section_model::Selector::Section("Child"),
        |_| None,
    )
    .expect("eligible section");
    let summary = section.section_summary().expect("host section summary");
    assert_eq!(summary.text, "Host dek");
}
