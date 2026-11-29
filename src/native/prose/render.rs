//! Human and JSON output for `bob prose`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use similar::{ChangeTag, TextDiff};

use super::findings::Severity;
use super::inbound;
use super::plan::{ProsePlan, ProseStatus};
use crate::native::style::{pad_right, truncate, Styler};
use crate::native::vault_links::NoteIndex;

pub(crate) fn format_json(plans: Vec<ProsePlan>) {
    println!("{}", json_line(&super::response(plans)));
}

pub(crate) fn list_json(plans: Vec<ProsePlan>) {
    let mut value = serde_json::to_value(super::response(plans))
        .expect("prose response serializes");
    if let Some(notes) = value["notes"].as_array_mut() {
        for note in notes {
            if let Some(fields) = note.as_object_mut() {
                fields.remove("edits");
            }
        }
    }
    println!("{value}");
}

pub(crate) fn outline_json(plan: &ProsePlan) {
    println!(
        "{}",
        serde_json::to_string(&plan.outline).unwrap_or_default()
    );
}

pub(crate) fn adopt_human(
    plan: &ProsePlan,
    source: &str,
    styler: &Styler,
    write: bool,
) {
    match plan.status {
        ProseStatus::Skipped | ProseStatus::Error => {
            let message = plan
                .reason
                .as_ref()
                .map(|reason| reason.message.as_str())
                .unwrap_or("note could not be adopted");
            eprintln!("bob prose: {}: {message}", display_path(&plan.path));
        }
        ProseStatus::Unchanged => {
            println!(
                "{} {} · {}",
                styler.green("✓"),
                display_path(&plan.path),
                plan.notice
            );
        }
        ProseStatus::Changed if write => {
            let detail = plan
                .notice
                .strip_prefix("Adopted as a prose note")
                .unwrap_or(&plan.notice)
                .trim_start_matches([' ', '·']);
            let line = if detail.is_empty() {
                display_path(&plan.path)
            } else {
                format!("{} · {detail}", display_path(&plan.path))
            };
            println!("{} {}", styler.green("✓"), line);
            print_findings(plan, styler);
        }
        ProseStatus::Changed => {
            println!("{}", styler.cyan(&plan.notice));
            print_diff(plan, source, styler);
            println!("{}", styler.cyan("Numbers replaced"));
            if plan.replaced.is_empty() {
                println!("  {}", styler.dim("none"));
            } else {
                for item in &plan.replaced {
                    let original = source_line(source, item.line);
                    println!(
                        "  {} {} {}",
                        original,
                        styler.dim("→"),
                        item.number
                    );
                }
            }
            print_findings(plan, styler);
            println!("{}", styler.dim("Preview only · rerun with -w to write"));
        }
    }
}

fn source_line(source: &str, line: usize) -> &str {
    source.lines().nth(line.saturating_sub(1)).unwrap_or("")
}

pub(crate) fn format_human(
    plans: &[ProsePlan],
    sources: &[String],
    root: &Path,
    index: &NoteIndex,
    styler: &Styler,
    check: bool,
    dry_run: bool,
) {
    for (plan_index, plan) in plans.iter().enumerate() {
        match plan.status {
            ProseStatus::Changed => {
                if dry_run {
                    print_diff(
                        plan,
                        sources
                            .get(plan_index)
                            .map(String::as_str)
                            .unwrap_or_default(),
                        styler,
                    );
                } else if check {
                    println!(
                        "{} {} · needs formatting",
                        styler.yellow("●"),
                        display_path(&plan.path)
                    );
                } else {
                    let detail = plan
                        .notice
                        .strip_prefix("Prose note formatted")
                        .unwrap_or(&plan.notice)
                        .trim_start_matches([' ', '·']);
                    let line = if detail.is_empty() {
                        display_path(&plan.path).to_string()
                    } else {
                        format!("{} · {detail}", display_path(&plan.path))
                    };
                    println!("{} {}", styler.green("✓"), line);
                }
                print_findings(plan, styler);
            }
            ProseStatus::Unchanged => {
                if plan.notice == "Section numbers unchanged" {
                    println!(
                        "{} {} · unchanged",
                        styler.green("✓"),
                        display_path(&plan.path)
                    );
                }
            }
            ProseStatus::Skipped | ProseStatus::Error => {
                let message = plan
                    .reason
                    .as_ref()
                    .map(|reason| reason.message.as_str())
                    .unwrap_or("prose note could not be formatted");
                eprintln!("bob prose: {}: {message}", display_path(&plan.path));
            }
        }
    }
    if dry_run {
        print_inbound_diffs(plans, root, index, styler);
    }
}

pub(crate) fn list_human(
    plans: &[ProsePlan],
    root: &std::path::Path,
    styler: &Styler,
) {
    print!("{}", list_human_text(plans, root, styler));
}

pub(super) fn list_human_text(
    plans: &[ProsePlan],
    root: &std::path::Path,
    styler: &Styler,
) -> String {
    let total = plans.len();
    let mut out = format!(
        "{} {} {}\n",
        styler.cyan("Prose notes"),
        styler.separator(),
        format!("{total} · {}", display_root(root))
    );

    let rows = plans
        .iter()
        .map(|plan| {
            let state = list_state(plan);
            (
                display_path(&plan.path),
                plan.outline.sections.len().to_string(),
                plan.outline.words.to_string(),
                plan.outline
                    .sections
                    .iter()
                    .filter(|section| section.stub)
                    .count()
                    .to_string(),
                plan.findings.len().to_string(),
                state,
            )
        })
        .collect::<Vec<_>>();
    let prose_width = rows
        .iter()
        .map(|row| row.0.chars().count())
        .max()
        .unwrap_or(10)
        .max(10);
    let state_width = rows
        .iter()
        .map(|row| row.5.chars().count())
        .max()
        .unwrap_or(5)
        .max(5);
    out.push_str(&format!(
        "{}  {}  {}  {}  {}  STATE\n",
        pad_right("PROSE NOTE", prose_width),
        pad_right("SECTIONS", 8),
        pad_right("WORDS", 5),
        pad_right("TODO", 4),
        pad_right("FINDINGS", 8)
    ));
    for (plan, row) in plans.iter().zip(&rows) {
        let row_line = format!(
            "{}  {}  {}  {}  {}  {}",
            pad_right(&row.0, prose_width),
            pad_right(&row.1, 8),
            pad_right(&row.2, 5),
            pad_right(&row.3, 4),
            pad_right(&row.4, 8),
            pad_right(&row.5, state_width)
        );
        let table_width = row_line.chars().count();
        out.push_str(&row_line);
        out.push('\n');
        match plan.outline.summary.as_deref() {
            Some(text) => {
                let width = table_width.saturating_sub(2);
                out.push_str("  ");
                out.push_str(&styler.dim(&truncate(text, width)));
                out.push('\n');
            }
            None => {
                out.push_str("  ");
                out.push_str(&styler.yellow("no summary"));
                out.push('\n');
            }
        }
    }
    let needs_format = plans
        .iter()
        .filter(|plan| matches!(plan.status, ProseStatus::Changed))
        .count();
    let missing = plans
        .iter()
        .filter(|plan| plan.outline.summary.is_none())
        .count();
    let mut footer = format!(
        "{} · {needs_format} {} formatting",
        plural_count(total, "prose note", "prose notes"),
        if needs_format == 1 { "needs" } else { "need" }
    );
    if missing > 0 {
        footer.push_str(&format!(" · {missing} missing a summary"));
    }
    out.push_str(&styler.dim(&footer));
    out.push('\n');
    out
}

pub(crate) fn outline_human(plan: &ProsePlan, styler: &Styler) {
    print!("{}", outline_human_text(plan, styler));
}

pub(super) fn outline_human_text(plan: &ProsePlan, styler: &Styler) -> String {
    let sections = &plan.outline.sections;
    let stubs = sections.iter().filter(|section| section.stub).count();
    let mut out = format!(
        "{} {} {} words · {} sections · {} TODO\n",
        styler.cyan(&plan.outline.title),
        styler.dim("· prose note ·"),
        plan.outline.words,
        sections.len(),
        stubs
    );
    if let Some(summary) = &plan.outline.summary {
        out.push_str("  ");
        out.push_str(&styler.dim(summary));
        out.push('\n');
    }

    let number_width = sections
        .iter()
        .map(|section| section.number.as_deref().unwrap_or("¶").chars().count())
        .max()
        .unwrap_or(1)
        .max(4);
    let word_width = sections
        .iter()
        .map(|section| section.words.to_string().len())
        .max()
        .unwrap_or(1)
        .max(3);
    out.push_str(&format!(
        "  {}  Preamble  {} w\n",
        styler.dim("¶"),
        pad_left(&plan.outline.preamble.words.to_string(), word_width)
    ));

    for section in sections {
        let indentation = "  ".repeat(section.depth.saturating_sub(1));
        let mut number = section.number.as_deref().unwrap_or("·").to_string();
        if section.stale {
            number.push('•');
        }
        let number = pad_right(&number, number_width);
        let title = if section.stub {
            styler.yellow(&section.title)
        } else {
            section.title.clone()
        };
        let words = if section.stub {
            styler.yellow("TODO")
        } else {
            format!("{} w", pad_left(&section.words.to_string(), word_width))
        };
        out.push_str(&format!(
            "  {indentation}{}  {title}  {words}\n",
            styler.dim(&number)
        ));
        if let Some(summary) = &section.summary {
            let title_column = 2 + indentation.len() + number_width + 2;
            out.push_str(&" ".repeat(title_column));
            out.push_str(&styler.dim(&summary.text));
            out.push('\n');
        }
    }
    if sections.iter().any(|section| section.stale) {
        out.push_str(&styler.dim("• section numbers need formatting"));
        out.push('\n');
    }
    out
}

fn json_line(response: &super::plan::ProsePlanResponse) -> String {
    serde_json::to_string(response).unwrap_or_else(|_| {
        "{\"schema_version\":1,\"notes\":[],\"summary\":{\"articles\":0,\"changed\":0,\"unchanged\":0,\"skipped\":0,\"errors\":1}}".to_string()
    })
}

fn list_state(plan: &ProsePlan) -> String {
    match plan.status {
        ProseStatus::Changed => "● needs format".to_string(),
        ProseStatus::Unchanged => "✓ formatted".to_string(),
        ProseStatus::Skipped | ProseStatus::Error => {
            let message = plan
                .reason
                .as_ref()
                .map(|reason| reason.message.as_str())
                .unwrap_or("cannot format");
            format!("skipped: {message}")
        }
    }
}

fn print_findings(plan: &ProsePlan, styler: &Styler) {
    for finding in &plan.findings {
        let prefix = match finding.severity {
            Severity::Warning => styler.warning_prefix(),
            Severity::Info => styler.dim("i"),
        };
        println!(
            "  {} {}:{} · {} ({})",
            prefix,
            display_path(&plan.path),
            finding.line,
            finding.message,
            finding.hint
        );
    }
}

fn plural_count(count: usize, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{count} {noun}")
}

fn print_inbound_diffs(
    plans: &[ProsePlan],
    root: &Path,
    index: &NoteIndex,
    styler: &Styler,
) {
    let mut seen = BTreeSet::new();
    for plan in plans {
        for inbound in &plan.inbound {
            if !seen.insert(inbound.path.clone()) {
                continue;
            }
            let absolute = root.join(&inbound.path);
            let Ok(source) = fs::read_to_string(&absolute) else {
                continue;
            };
            let rewritten =
                inbound::rewritten_file(&source, &inbound.path, plans, index);
            if rewritten == source {
                continue;
            }
            print_text_diff(&inbound.path, &source, &rewritten, styler);
        }
    }
}

fn print_diff(plan: &ProsePlan, source: &str, styler: &Styler) {
    let Some(formatted) = plan.formatted.as_deref() else {
        return;
    };
    print_text_diff(&plan.path, source, formatted, styler);
}

fn print_text_diff(
    path: &Path,
    source: &str,
    formatted: &str,
    styler: &Styler,
) {
    println!(
        "{}",
        styler.dim(&format!("--- a/{}", display_file_path(path)))
    );
    println!(
        "{}",
        styler.dim(&format!("+++ b/{}", display_file_path(path)))
    );
    let diff = TextDiff::from_lines(source, formatted);
    let mut unified = diff.unified_diff();
    unified.context_radius(3);
    for hunk in unified.iter_hunks() {
        println!("{}", styler.dim(&hunk.header().to_string()));
        for change in hunk.iter_changes() {
            let tag = match change.tag() {
                ChangeTag::Insert => "+",
                ChangeTag::Delete => "-",
                ChangeTag::Equal => " ",
            };
            let line = format!(
                "{tag}{}",
                change.value().trim_end_matches(['\r', '\n'])
            );
            let line = match change.tag() {
                ChangeTag::Insert => styler.green(&line),
                ChangeTag::Delete => styler.red(&line),
                ChangeTag::Equal => line,
            };
            println!("{line}");
        }
    }
}

fn display_path(path: &std::path::Path) -> String {
    path.with_extension("").to_string_lossy().replace('\\', "/")
}

fn display_file_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn display_root(root: &Path) -> String {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from)
    else {
        return root.display().to_string();
    };
    if root == home {
        "~".to_owned()
    } else if let Ok(relative) = root.strip_prefix(&home) {
        format!("~/{}", relative.display())
    } else {
        root.display().to_string()
    }
}

fn pad_left(value: &str, width: usize) -> String {
    format!(
        "{}{}",
        " ".repeat(width.saturating_sub(value.chars().count())),
        value
    )
}
