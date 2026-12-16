//! The read-only `bob tags` catalog report.
//!
//! One source of truth: the same [`config::load_task_tags_config`] entry
//! point capture uses. Accelerators are catalog facts from
//! [`TaskTagCatalog::accelerator`]. A directory named `tags/` is a ctags
//! ignore, so this command lives in a single file.

use std::ffi::OsString;

use clap::{Arg, ArgAction, ArgMatches, Command as ClapCommand};
use serde::Serialize;

use crate::native::{
    config,
    config::TaskTagsConfig,
    pomodoro_homes::Hue,
    style::{pad_right, Styler},
    task_tags::{
        bob_owned_tags, is_reserved, BobOwnedTag, TaskTagCatalog, TaskTagEntry,
        TaskTagGroup,
    },
};

pub(crate) const SCHEMA_VERSION: u32 = 1;
const COMMAND_NAME: &str = "bob tags list";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TagsReport {
    pub(crate) schema_version: u32,
    pub(crate) source: &'static str,
    pub(crate) tags: Vec<TagRow>,
    pub(crate) deprecated: Vec<DeprecatedTag>,
    pub(crate) bob_owned: Vec<OwnedTag>,
    pub(crate) warnings: Vec<Warning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TagRow {
    pub(crate) name: String,
    pub(crate) tag: String,
    pub(crate) description: String,
    pub(crate) accelerator: Option<String>,
    pub(crate) origin: &'static str,
    pub(crate) group: Option<&'static str>,
    pub(crate) hue: Option<Hue>,
    pub(crate) listed: bool,
    pub(crate) reserved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DeprecatedTag {
    pub(crate) name: &'static str,
    pub(crate) tag: String,
    pub(crate) group: &'static str,
    pub(crate) rewrite: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OwnedTag {
    pub(crate) name: &'static str,
    pub(crate) tag: String,
    pub(crate) owner: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Warning {
    pub(crate) message: String,
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let format = OutputFormat::from_matches(&matches);
    let config = config::load_task_tags_config(&config::config_path());
    let report = build_report(&config);
    match format {
        OutputFormat::Json => match serde_json::to_string_pretty(&report) {
            Ok(json) => println!("{json}"),
            Err(error) => {
                eprintln!("{COMMAND_NAME}: failed to serialize JSON: {error}");
                return 1;
            }
        },
        OutputFormat::Text => print_text(&report),
    }
    0
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print() {
        // A closed pipe renders nothing: stay quiet instead of
        // reporting the failed render, but keep clap's own exit
        // code so a usage error never reports success.
        if print_error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!(
                "{COMMAND_NAME}: failed to print command-line error: {print_error}"
            );
        }
    }
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("List the task-tag catalog (default)")
        .long_about(
            "List the task tags `%o:` and the Task Card can write.\n\n\
The catalog is the same vocabulary capture loads from `capture.tags`, \
or Bob's built-in default when that key is absent. The report is \
read-only: it never writes the vault. Bare `bob tags` runs this \
command.\n\n\
Listed rows carry each tag's accelerator, hue, group, and description. \
Reserved built-ins the list leaves out still parse; they appear \
unlisted. Bob-owned tags, including the deprecated clock spellings, \
are never catalog names.",
        )
        .after_help(
            "Examples:\n  \
bob tags\n  \
bob tags list\n  \
bob tags -f json\n  \
bob tags list -f text\n\n\
Environment:\n  \
BOB_CONFIG_FILE         Exact Bob config file; defaults to ~/.config/bob/config.yml\n  \
NO_COLOR                  Disable colored output\n\n\
Exit codes:\n  \
0  list\n  \
2  usage error\n\n\
See docs/capture.md#tags for the tag catalog contract.",
        )
        .disable_help_flag(true)
        .arg(format_arg())
        .arg(help_arg())
}

fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["text", "json"])
        .default_value("text")
        .help("Output format: text or json")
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
    Text,
    Json,
}

impl OutputFormat {
    fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("text")
        {
            "json" => Self::Json,
            _ => Self::Text,
        }
    }
}

pub(crate) fn build_report(config: &TaskTagsConfig) -> TagsReport {
    let catalog = &config.catalog;
    let tags = catalog
        .entries()
        .iter()
        .map(|entry| tag_row(catalog, entry))
        .collect();
    let mut deprecated = Vec::new();
    let mut bob_owned = Vec::new();
    for owned in bob_owned_tags() {
        match owned.rewrite {
            Some(rewrite) => deprecated.push(deprecated_tag(owned, rewrite)),
            None => bob_owned.push(owned_tag(owned)),
        }
    }
    TagsReport {
        schema_version: SCHEMA_VERSION,
        source: if config.key_present {
            "config"
        } else {
            "builtin"
        },
        tags,
        deprecated,
        bob_owned,
        warnings: config
            .warnings
            .iter()
            .map(|message| Warning {
                message: message.clone(),
            })
            .collect(),
    }
}

fn tag_row(catalog: &TaskTagCatalog, entry: &TaskTagEntry) -> TagRow {
    TagRow {
        name: entry.name.clone(),
        tag: entry.tag.clone(),
        description: entry.description.clone(),
        accelerator: catalog.accelerator(entry),
        origin: entry.origin.as_str(),
        group: entry.group.map(TaskTagGroup::as_str),
        hue: entry.hue,
        listed: entry.listed,
        reserved: is_reserved(&entry.name),
    }
}

fn deprecated_tag(owned: &BobOwnedTag, rewrite: &'static str) -> DeprecatedTag {
    DeprecatedTag {
        name: owned.name,
        tag: format!("#{}", owned.name),
        group: TaskTagGroup::Clock.as_str(),
        rewrite,
    }
}

fn owned_tag(owned: &BobOwnedTag) -> OwnedTag {
    OwnedTag {
        name: owned.name,
        tag: format!("#{}", owned.name),
        owner: owned.owner,
    }
}

pub(crate) fn print_text(report: &TagsReport) {
    let styler = Styler::detect();
    let listed: Vec<&TagRow> =
        report.tags.iter().filter(|row| row.listed).collect();
    let unlisted: Vec<&TagRow> =
        report.tags.iter().filter(|row| !row.listed).collect();
    if listed.is_empty() {
        println!("No listed tags.");
    } else {
        print_listed_table(&styler, &listed);
    }
    if !unlisted.is_empty() {
        if !listed.is_empty() {
            println!();
        }
        println!("Also parses:");
        let names = unlisted
            .iter()
            .map(|row| styler.dim(&row.tag))
            .collect::<Vec<_>>()
            .join("  ");
        println!("  {names}");
    }
    for warning in &report.warnings {
        println!("{}  {}", styler.warning_prefix(), warning.message);
    }
}

fn print_listed_table(styler: &Styler, listed: &[&TagRow]) {
    let accel_width = listed
        .iter()
        .map(|row| row.accelerator.as_deref().unwrap_or("").chars().count())
        .max()
        .unwrap_or(0)
        .max(1);
    let tag_width = listed
        .iter()
        .map(|row| row.tag.chars().count())
        .max()
        .unwrap_or(0);
    let group_width = listed
        .iter()
        .map(|row| row.group.unwrap_or("").chars().count())
        .max()
        .unwrap_or(0);
    for row in listed {
        let accelerator =
            pad_right(row.accelerator.as_deref().unwrap_or(""), accel_width);
        let accelerator = if row.accelerator.is_some() {
            styler.cyan(&accelerator)
        } else {
            accelerator
        };
        let tag = pad_right(&row.tag, tag_width);
        let tag = match row.hue {
            Some(hue) => styler.xterm256(hue.xterm(), &tag),
            None => styler.dim(&tag),
        };
        let group = pad_right(row.group.unwrap_or(""), group_width);
        let group = if row.group.is_some() {
            styler.dim(&group)
        } else {
            group
        };
        println!("  {accelerator}  {tag}  {group}  {}", row.description);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::task_tags::TaskTagCatalog;

    #[test]
    fn default_format_is_text() {
        let matches = build_cli()
            .try_get_matches_from([COMMAND_NAME])
            .expect("default matches");
        assert_eq!(OutputFormat::from_matches(&matches), OutputFormat::Text);
    }

    #[test]
    fn builtin_report_lists_six_rows_and_splits_owned_tags() {
        let report = build_report(&TaskTagsConfig::default());
        assert_eq!(report.schema_version, 1);
        assert_eq!(report.source, "builtin");
        assert_eq!(
            report
                .tags
                .iter()
                .map(|row| {
                    (
                        row.name.as_str(),
                        row.accelerator.as_deref(),
                        row.listed,
                        row.reserved,
                        row.group,
                        row.hue.map(Hue::name),
                    )
                })
                .collect::<Vec<_>>(),
            [
                (
                    "agent",
                    Some("a"),
                    true,
                    true,
                    Some("agent"),
                    Some("violet")
                ),
                (
                    "agent_plan",
                    Some("p"),
                    true,
                    true,
                    Some("agent"),
                    Some("violet"),
                ),
                (
                    "agent_research",
                    Some("r"),
                    true,
                    true,
                    Some("agent"),
                    Some("violet"),
                ),
                ("off", Some("of"), true, true, Some("clock"), None),
                ("on", None, true, true, Some("clock"), Some("green")),
                ("hide", Some("h"), true, false, None, None),
            ]
        );
        assert_eq!(
            report
                .deprecated
                .iter()
                .map(|row| (row.name, row.tag.as_str(), row.group, row.rewrite))
                .collect::<Vec<_>>(),
            [
                ("offclock", "#offclock", "clock", "off"),
                ("off-clock", "#off-clock", "clock", "off"),
                ("untracked", "#untracked", "clock", "off"),
            ]
        );
        assert_eq!(
            report
                .bob_owned
                .iter()
                .map(|row| row.name)
                .collect::<Vec<_>>(),
            [
                "task",
                "prj",
                "prj_is_blocked",
                "ref",
                "chapter",
                "awaiting_reply",
                "unacked",
                "now",
            ]
        );
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn empty_configured_catalog_lists_nothing_and_keeps_reserved() {
        let report = build_report(&TaskTagsConfig {
            catalog: TaskTagCatalog::configured(Vec::new()),
            warnings: vec!["capture.tags: demo".into()],
            key_present: true,
        });
        assert_eq!(report.source, "config");
        assert!(report.tags.iter().all(|row| !row.listed));
        assert_eq!(
            report
                .tags
                .iter()
                .map(|row| (row.name.as_str(), row.accelerator.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("agent", None),
                ("agent_plan", None),
                ("agent_research", None),
                ("off", None),
                ("on", None),
            ]
        );
        assert_eq!(report.warnings[0].message, "capture.tags: demo");
    }
}
