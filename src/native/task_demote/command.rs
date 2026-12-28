//! Preview and apply a demotion through the same filing path as task merge.

use std::{ffi::OsString, iter};

use clap::{Arg, ArgAction, Command};
use serde_json::{json, Value};

use super::{
    plan_task_demote, DemoteContext, DemotePlan, DemoteRequest, DemoteTarget,
};
use crate::native::{
    config, env as bob_env, note_tasks,
    style::Styler,
    task_command_shell::filing::{scan_vault, Filing},
    vault_links::NoteIndex,
};

const NAME: &str = "bob task demote";

pub(crate) fn build_cli() -> Command {
    Command::new(NAME)
        .about("Turn a task back into a requirement or a note")
        .long_about("Return an open task to the one [>] row that links to it. Use --into to choose its owner or --row to replace an exact link, including a plain note bullet.\n\nThe row keeps the task's words, notes and block ID. When a name is taken in another note, Bob numbers it and repairs links. Preview first to see which fields disappear, including priority, schedule and type. A task with a Pomodoro link on any day must stay a task.\n\nA live run locks the vault, syncs, checks the notes again before writing, commits the changed files and syncs again.")
        .after_help("Examples:\n  bob task demote -d db:empty-input             Preview the original row\n  bob task demote db:empty-input                Bring the requirement back\n  bob task demote db:empty-input -i db:ship     Choose its owner\n  bob task demote db:empty-input -R ideas:12    Replace the link on line 12\n  bob task demote -df json db:empty-input       Preview as JSON\n\nSee docs/task-demote.md for refusals and the JSON report.")
        .disable_help_flag(true)
        .arg(Arg::new("task").value_name("TASK").required(true).help("Open task as note:block-id or [[note#^block-id]]"))
        .arg(Arg::new("dry-run").long("dry-run").short('d').action(ArgAction::SetTrue).help("Preview the row, notes, links and dropped fields without locking, syncing or writing"))
        .arg(Arg::new("format").long("format").short('f').value_name("FORMAT").value_parser(["human", "json"]).default_value("human").help("Output format"))
        .arg(Arg::new("help").long("help").short('h').action(ArgAction::Help).help("Show help"))
        .arg(Arg::new("into").long("into").short('i').value_name("TASK").conflicts_with("row").help("Use this task's [>] row or append its last requirement"))
        .arg(Arg::new("offline").long("offline").short('o').action(ArgAction::SetTrue).help("Skip both syncs and commit locally"))
        .arg(Arg::new("retry-timeout").long("retry-timeout").short('r').value_name("SECONDS").value_parser(clap::value_parser!(u64)).default_value("60").help("Wait for the lock and retry concurrent edits for this long (0 fails fast)"))
        .arg(Arg::new("row").long("row").short('R').value_name("NOTE:LINE").help("Replace a requirement or bullet containing only a link to TASK (lines start at 1)"))
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let matches = match build_cli()
        .try_get_matches_from(iter::once(OsString::from(NAME)).chain(args))
    {
        Ok(matches) => matches,
        Err(error) => {
            let _ = error.print();
            return error.exit_code();
        }
    };
    let mut filing = Filing::new(&matches);
    let target = if let Some(owner) = matches.get_one::<String>("into") {
        DemoteTarget::Into(owner.clone())
    } else if let Some(row) = matches.get_one::<String>("row") {
        let Some(target) = parse_row(row) else {
            filing.error = Some((
                "usage".into(),
                "demote_row_invalid".into(),
                "--row needs NOTE:LINE with a line number starting at 1".into(),
            ));
            print_report(&filing, None, false);
            return 2;
        };
        target
    } else {
        DemoteTarget::Home
    };
    let request = DemoteRequest {
        task: matches
            .get_one::<String>("task")
            .expect("required task")
            .clone(),
        target,
    };
    let minute = bob_env::current_datetime();
    let mut merge_works = false;
    let plan = filing.run(
        "task-demote",
        |filing| {
            let scan = scan_vault(&filing.vault).map_err(|error| {
                ("plan".into(), "demote_scan_failed".into(), error)
            })?;
            let relations =
                config::load_relations_config(&config::config_path())
                    .unwrap_or_default();
            let context = DemoteContext {
                mentions_enabled: relations.linked_from_lines
                    && relations.linked_from_mentions,
                settings: &note_tasks::read_settings(&filing.vault),
                note_index: &NoteIndex::from_paths(
                    scan.snapshot.notes.keys().cloned(),
                ),
                config: &config::load_plan_config(&config::config_path())
                    .unwrap_or_default(),
                minute: Some(minute),
            };
            let mut plan = plan_task_demote(&scan.snapshot, &request, &context)
                .map_err(|error| {
                    merge_works = error.merge_works;
                    ("plan".into(), error.code.into(), error.message)
                })?;
            let (writes, settled) =
                filing.stage(scan, &plan.postimages, &plan.write_order)?;
            // Badges and lane headings can move both the owner and its new row.
            let final_line = |line: usize| {
                settled
                    .line(&plan.home.path, line - 1)
                    .map(|index| index + 1)
                    .ok_or_else(|| {
                        (
                            "plan".into(),
                            "write_plan_failed".into(),
                            format!(
                                "could not locate {}:{line} after regrouping",
                                plan.home.path.display()
                            ),
                        )
                    })
            };
            plan.home.line = final_line(plan.home.line)?;
            if let Some(owner) = &mut plan.home.owner {
                owner.line = final_line(owner.line)?;
            }
            Ok((plan, writes))
        },
        subject,
    );
    print_report(&filing, plan.as_ref(), merge_works);
    i32::from(filing.error.is_some())
}

fn parse_row(row: &str) -> Option<DemoteTarget> {
    let (note, line) = row.rsplit_once(':')?;
    let line = line.parse::<usize>().ok()?;
    (!note.trim().is_empty() && line > 0).then(|| DemoteTarget::Row {
        note: note.trim().into(),
        line,
    })
}

/// The loss guard checks this exact source against the still-live destination.
pub(crate) fn subject_prefix(path: &str, id: &str) -> String {
    format!("{NAME} {path}:^{id} into ")
}

fn subject(plan: &DemotePlan) -> String {
    format!(
        "{}{}:^{}",
        subject_prefix(&plan.task.path.to_string_lossy(), &plan.task.block_id),
        plan.home.path.display(),
        plan.home.block_id
    )
}

fn print_report(filing: &Filing, plan: Option<&DemotePlan>, merge_works: bool) {
    if filing.json {
        let mut document = filing.document();
        if let Some(plan) = plan {
            add_plan(&mut document, plan);
        }
        if filing.error.is_some() {
            document["error"]["merge_works"] = json!(merge_works);
        }
        println!("{document}");
        return;
    }
    let style = Styler::detect();
    if let Some(plan) = plan {
        let home = &plan.home;
        let verb = if filing.dry_run || filing.error.is_some() {
            "Plan"
        } else {
            "Demoted"
        };
        let owner = home
            .owner
            .as_ref()
            .map(|owner| format!(" under “{}”", owner.title))
            .unwrap_or_default();
        println!(
            "{}",
            style.bold(&format!(
                "{verb} ^{} → {}:{}{owner}",
                plan.task.block_id,
                home.path.display(),
                home.line
            ))
        );
        for row in &plan.rows {
            println!("  {row}");
        }
        println!(
            "  {} · {} · {} kept",
            count(plan.requirements, "nested requirement"),
            count(plan.notes, "note"),
            count(plan.links_kept, "link")
        );
        if plan.owner_notes_filed > 0 {
            println!(
                "  Filed {} in the owner's Notes drawer",
                count(plan.owner_notes_filed, "note")
            );
        }
        for part in &plan.dropped {
            println!(
                "  {} {} = {}",
                style.yellow("Drops"),
                part.name,
                part.value
            );
        }
        for rename in &plan.renamed_block_ids {
            println!("  ^{} → ^{}", rename.old_block_id, rename.new_block_id);
        }
        for file in &plan.repaired_files {
            println!(
                "  Repaired {} in {}",
                count(file.link_count, "link"),
                file.path.display()
            );
        }
    }
    filing.print_git_footer(&style);
    if let Some((stage, _, message)) = &filing.error {
        eprintln!("{} {stage}: {message}", style.red("✗"));
    }
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

pub(super) fn add_plan(document: &mut Value, plan: &DemotePlan) {
    document["task"] = json!(plan.task);
    document["home"] = json!(plan.home);
    document["rows"] = json!(plan.rows);
    document["requirements"] = json!(plan.requirements);
    document["notes"] = json!(plan.notes);
    document["links_kept"] = json!(plan.links_kept);
    document["dropped"] = json!(plan.dropped);
    document["owner_notes_filed"] = json!(plan.owner_notes_filed);
    document["renamed_block_ids"] = plan
        .renamed_block_ids
        .iter()
        .map(|item| {
            json!({
                "destination_path": item.path,
                "old_block_id": item.old_block_id,
                "new_block_id": item.new_block_id,
            })
        })
        .collect();
    document["repaired_files"] = plan
        .repaired_files
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "link_count": file.link_count,
                "dependency_token_count": file.dependency_token_count,
            })
        })
        .collect();
}
