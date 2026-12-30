//! Read-only `bob walks`: s/t/w/a/b attention and the Gmail task counts, as
//! human output or JSON.
//!
//! The contract lives in `docs/walks.md`. Exit 0 whenever the report
//! prints, including unavailable families. Nonzero only for clap
//! usage errors or an unusable vault root.

use std::{ffi::OsString, iter, path::PathBuf};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde_json::json;

use super::super::{env as bob_env, style::Styler};
use super::{build_report, gmail, FamilyReport, VaultError, WalkReport};

const COMMAND_NAME: &str = "bob walks";

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    let format = OutputFormat::from_matches(&matches);
    let bob_dir = bob_dir_from_matches(&matches);
    match build_report(&bob_dir) {
        Ok(report) => {
            match format {
                OutputFormat::Human => {
                    let styler = Styler::detect();
                    print!("{}", human_report(&report, &styler));
                }
                OutputFormat::Json => {
                    println!("{}", report.to_json());
                }
            }
            0
        }
        Err(error) => print_vault_error(&error, format),
    }
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    exit_code
}

fn print_vault_error(error: &VaultError, format: OutputFormat) -> i32 {
    let message = error.message();
    match format {
        OutputFormat::Human => {
            eprintln!("{COMMAND_NAME}: {message}");
        }
        OutputFormat::Json => {
            println!("{}", json!({ "ok": false, "error": message }));
        }
    }
    1
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Show which bracket walks need attention: s review, t Today, w lanes, a agents, b bank; and count Gmail tasks")
        .long_about(
            "Show which bracket walks need attention. The report has one \
            row per family: s (any review row ]s can land on), t (today's \
            plan links over cap, exactly when the TODAY badge is red), \
            w (lanes over cap), a (open tasks whose agent waits on you), and \
            b (waiting bank rows). Each family is computed on its own, so a \
            failure in one still reports the others.\n\n\
            t follows the saved link budget, not the length of the Today \
            walk. With no daily note or no Pomodoros section for today it is \
            unavailable.\n\n\
            a counts tasks, not agents: each open #task whose own line links \
            an agent in needs_you, failed, review, or review_thin counts \
            once. A run you sent back for changes no longer counts.\n\n\
            The last line, ✉, is not a walk. It counts the email tasks \
            behind Obsidian's envelope: the ones that are new or have a \
            reply, and the ones that are due again. See \
            docs/mail-link-marks.md for what counts.\n\n\
            In JSON, t and a are the top-level today_walk and agent_walk \
            objects, the envelope is gmail_tasks, and the walks array stays \
            s, w, b. link_marks lists the links in today's ledger whose task \
            was unblocked today or frees others when it closes.\n\n\
            The command is read-only: it never stamps a task, never \
            walks a queue, and never writes the vault. See docs/walks.md \
            for the predicates, labels, and JSON schema.",
        )
        .after_help(
            "Examples:\n  bob walks\n  bob walks -f json\n  bob walks -b ~/bob -f json\n\nEnvironment:\n  BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  BOB_DAY_FILE              Daily note override; otherwise <bob-dir>/YYYY/YYYYMMDD.md\n  BOB_DIR                   Bob vault root when --bob-dir is omitted\n  BOB_NOW                   Local datetime override for today's date\n  NO_COLOR                  Disable colored output",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Human,
    Json,
}

impl OutputFormat {
    fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("human")
        {
            "json" => Self::Json,
            _ => Self::Human,
        }
    }
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

pub(crate) fn human_report(report: &WalkReport, styler: &Styler) -> String {
    let [review, lanes, bank] = &report.walks;
    let mut output = String::new();
    for family in [review, &report.today_walk, lanes, &report.agent_walk, bank]
    {
        output.push_str(&human_line(family, styler));
        output.push('\n');
    }
    output.push_str(&gmail_line(&report.gmail_tasks, styler));
    output.push('\n');
    output
}

/// The envelope's line: red when anything is new or replied, orange when
/// tasks are only due again.
fn gmail_line(
    tasks: &Result<gmail::Counts, String>,
    styler: &Styler,
) -> String {
    let counts = match tasks {
        Ok(counts) => counts,
        Err(reason) => return unavailable_line("✉", reason, styler),
    };
    let tier = match (&counts.news, &counts.due) {
        (Some(_), _) => "gmail",
        (None, Some(_)) => "rotten",
        (None, None) => {
            return format!("✉ {}", styler.dim("· Email clear"));
        }
    };
    let labels: Vec<&str> = [&counts.news, &counts.due]
        .into_iter()
        .flatten()
        .map(|pill| pill.label.as_str())
        .collect();
    let bullet = attention_bullet(styler, tier);
    format!("✉ {bullet} {}", labels.join(" · "))
}

fn unavailable_line(letter: &str, reason: &str, styler: &Styler) -> String {
    let text = styler.dim(&format!("? unavailable — {reason}"));
    format!("{letter} {text}")
}

fn human_line(family: &FamilyReport, styler: &Styler) -> String {
    let letter = family.family;
    if !family.available {
        let reason = family.reason.as_deref().unwrap_or("unavailable");
        return unavailable_line(letter, reason, styler);
    }
    if family.attention {
        let bullet = attention_bullet(styler, family.tier.unwrap_or(""));
        let label = family.label.as_deref().unwrap_or("");
        format!("{letter} {bullet} {label}")
    } else {
        format!(
            "{letter} {}",
            styler.dim(&format!("· {}", calm_text(family.family)))
        )
    }
}

fn calm_text(family: &str) -> &'static str {
    match family {
        "s" => "Review clear",
        "t" => "Today within limit",
        "w" => "Lanes within limits",
        "a" => "Agents clear",
        "b" => "Bank clear",
        _ => "clear",
    }
}

fn attention_bullet(styler: &Styler, tier: &str) -> String {
    let code = match tier {
        "pre" | "ref" | "post" => "36;1",
        "gmail" | "new" | "over" | "failed" => "31;1",
        // `needs_you` is the walk's accent hue, Obsidian's default purple.
        "projects" | "recurring" | "needs_you" => "35;1",
        "pending" | "waiting" => "33;1",
        "next" | "review" => "32;1",
        // The blue of a REVIEW row's checkbox. TICKLER shares it.
        "in_review" | "tickler" => "34;1",
        "rotten" => "38;5;208;1",
        _ => "1",
    };
    styler.paint(code, "●")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{plan_budget::PlanMeter, walks::today_from_meter};

    #[test]
    fn today_reuses_the_red_over_bullet_and_honors_plain_output() {
        let meter = |count| PlanMeter {
            count,
            cap: 10,
            over: count > 10,
            off_clock: 0,
        };
        let over = today_from_meter(&meter(12));
        assert_eq!(
            human_line(&over, &Styler::colored()),
            "t \u{1b}[31;1m●\u{1b}[0m Today: 12/10 links · 2 over limit"
        );
        assert_eq!(
            human_line(&over, &Styler::plain()),
            "t ● Today: 12/10 links · 2 over limit"
        );
        assert_eq!(
            human_line(&today_from_meter(&meter(10)), &Styler::plain()),
            "t · Today within limit"
        );
    }

    #[test]
    fn each_review_group_and_agent_tier_has_its_hue() {
        for (tier, code) in [
            ("pre", "36;1"),
            ("ref", "36;1"),
            ("in_review", "34;1"),
            ("needs_you", "35;1"),
            ("failed", "31;1"),
            ("review", "32;1"),
        ] {
            assert_eq!(
                attention_bullet(&Styler::colored(), tier),
                format!("\u{1b}[{code}m●\u{1b}[0m")
            );
        }
        assert_eq!(calm_text("a"), "Agents clear");
    }
}
