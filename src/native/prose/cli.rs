//! Public CLI for formatting and inspecting prose notes.

use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    iter,
    path::PathBuf,
};

use clap::{
    builder::OsStringValueParser, error::ErrorKind, Arg, ArgAction, ArgGroup,
    ArgMatches, Command as ClapCommand,
};

use super::{
    adopt, cues, format, format_with_section_numbers, inbound, render, vault,
    ProseContext, ProseStatus,
};
use crate::native::{env as bob_env, saved_note, style::Styler};

const COMMAND_NAME: &str = "bob prose";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Human,
    Json,
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    match matches.subcommand() {
        Some(("adopt", sub_matches)) => run_adopt(sub_matches),
        Some(("align", sub_matches)) => run_align(sub_matches),
        Some(("cues", sub_matches)) => run_cues(sub_matches),
        Some(("diff", sub_matches)) => run_diff(sub_matches),
        Some(("extract", sub_matches)) => {
            super::convert::extract::run_extract(sub_matches)
        }
        Some(("format", sub_matches)) => run_format(sub_matches),
        Some(("inline", sub_matches)) => {
            super::convert::inline::run_inline(sub_matches)
        }
        Some(("list", sub_matches)) => run_list(sub_matches),
        Some(("outline", sub_matches)) => run_outline(sub_matches),
        Some(("snapshot", sub_matches)) => run_snapshot(sub_matches),
        Some(("snapshots", sub_matches)) => run_snapshots(sub_matches),
        Some((name, _)) => {
            eprintln!("{COMMAND_NAME}: unknown subcommand: {name}");
            2
        }
        None => run_list(&matches),
    }
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Format, inspect, extract, and inline prose notes")
        .long_about(
            "Format, inspect, extract, and inline prose notes (frontmatter type: \"[[prose]]\").\n\n\
             Every `bob prose` command reads or rewrites prose notes. `[[article]]` \
             notes still count. bob owns their section numbers (1. / 1.1 / 1.1.1) \
             and layout; formatting never changes a word. `extract` moves an authored \
             heading section into a prose note, and `inline` folds it back through its \
             unique link stub. Both preview before writing. `cues` shows the beats an album \
             feeds a note, in story order, and `align` lines that album's sections up \
             with the note's headings, writing only the album. `snapshot` keeps a note's exact text as \
             a version and prints a Highlights reading copy from those bytes; \
             `snapshots` reads that history, and `diff` compares versions by section. \
             Bare `bob prose` runs the read-only `list` command.",
        )
        .after_help(
            "Examples:\n  bob prose                                      List prose notes\n  bob prose adopt blog                          Preview adopting a note\n  bob prose align blog                          Line the album's sections up with the headings\n  bob prose cues blog                           Beats its album feeds it, in order\n  bob prose diff blog                           Compare the latest version to the live note\n  bob prose extract job_2026 -s \"Why I left Google?\"  Preview extracting a section\n  bob prose inline job_2026_why_i_left_google    Preview inlining it\n  bob prose format blog                         Format one prose note\n  bob prose outline blog                        Numbered outline with word counts\n  bob prose snapshot blog                       Preview keeping and printing a reading copy\n  bob prose snapshot blog -w                    Keep and print the text\n  bob prose snapshot blog -m -w                 Keep the text only\n  bob prose snapshot blog -r                    Preview recovery from vault Git\n\nSee docs/prose.md for the rules and JSON contract.",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .args_conflicts_with_subcommands(true)
        .subcommand_required(false)
        .subcommand(adopt_command())
        .subcommand(align_command())
        .subcommand(cues_command())
        .subcommand(diff_command())
        .subcommand(extract_command())
        .subcommand(format_command())
        .subcommand(inline_command())
        .subcommand(list_command())
        .subcommand(outline_command())
        .subcommand(snapshot_command())
        .subcommand(snapshots_command())
}

fn adopt_command() -> ClapCommand {
    ClapCommand::new("adopt")
        .about("Mark a note as a prose note; preview unless --write")
        .long_about(
            "Insert type: \"[[prose]]\" and plan the first format. \
             Previews by default with a diff and the numbers it will \
             replace. Pass --write to apply the change, or --stdin to \
             print a JSON plan for a buffer without writing.",
        )
        .after_help(
            "Examples:\n  bob prose adopt blog\n  bob prose adopt -S \"Why this piece exists\" -w blog\n  cat blog.md | bob prose adopt -s blog -f json",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(stdin_arg().conflicts_with("write"))
        .arg(summary_arg())
        .arg(write_arg())
        .arg(note_arg_with_help(
            false,
            "Vault-relative Markdown path or unique note stem",
        ))
}

fn align_command() -> ClapCommand {
    ClapCommand::new("align")
        .about("Line an album's sections up with its note's headings; preview unless --write")
        .long_about(
            "Compare the section choices of the album bound to NOTE with the note's \
             headings, and propose album edits that make them agree: a heading no \
             section claims becomes a new section, a lone renamed heading relabels its \
             section, and stale prose.sections entries are dropped. Sections without a \
             heading are left alone unless you choose otherwise; reordering the sections \
             to follow the headings is offered but never the default. NOTE is the prose \
             note or its album. Previews by default; pass --write to apply every chosen \
             action through one guarded `bob albums update`. The note itself is never \
             written, and a run with nothing to change writes nothing.",
        )
        .after_help(
            "Examples:\n  bob prose align blog                          Preview the plan\n  bob prose align blog -w                       Apply the defaults\n  bob prose align blog -a h24=skip -w           Keep one heading out\n  bob prose align blog -a p:future=map -w       Map instead of renaming\n  bob prose align blog -d h12='The timing.' -w  Describe a new section\n  bob prose align blog -s 3 -f json             Only section 3 and below\n\nEach item has an ID: h<line> for a heading, p:<key> for a rename pair,\nc:<key> for a section without a heading, x:<key> for a prose.sections\nentry, and s:structure for order and nesting. The preview lists each\nitem's actions, its default first. -e takes the `expect` token from a\n-f json preview, so a write applies exactly what was previewed.\nSee docs/records.md#aligning-sections-with-headings for every action.\n\nExit codes:\n  0 aligned, previewed, or applied\n  1 the album write failed while running (lock, Git, or sync)\n  2 no album feeds NOTE, its binding is held, a stale token, or a refusal",
        )
        .arg(align_action_arg())
        .arg(bob_dir_arg())
        .arg(align_describe_arg())
        .arg(align_expect_arg())
        .arg(format_arg())
        .arg(align_section_arg())
        .arg(align_write_arg())
        .arg(note_arg_with_help(
            false,
            "Prose-note path or stem, or the stem of the album bound to it",
        ))
}

fn cues_command() -> ClapCommand {
    ClapCommand::new("cues")
        .about("Show the beats an album feeds a prose note, in story order")
        .long_about(
            "Show the plan of the prose album bound to NOTE: each section as its heading \
             reads in the note, its anchors (⚓) with their lead, and its folds (📎) with \
             their cue. Placed beats are ticked and dim. Records outside this draft are \
             counted on the Parked line, and every problem is listed with its fix. \
             -s/--section narrows all of it to one section and its subsections. \
             This command is read-only.",
        )
        .after_help(
            "Examples:\n  bob prose cues blog\n  bob prose cues blog -s 3.2\n  bob prose cues blog -s memory -f json\n\nJSON is the same object as `albums[].prose` in `bob albums list -f json`.\nSee docs/records.md#prose-albums for how an album is bound to a note.\n\nExit codes:\n  0 plan printed\n  1 plan printed, but a record of the album can't be read\n  2 no album feeds NOTE, its binding is held, or no section matches",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(cues_section_arg())
        .arg(note_arg(false))
}

fn extract_command() -> ClapCommand {
    ClapCommand::new("extract")
        .about("Move a section into a new prose note, leaving a link stub")
        .long_about(
            "Extract one heading section from an area, project, or prose note \
             into a new prose note, leaving a link stub. Previews by default \
             with a unified diff per file; pass --write to apply through one \
             verified commit. Online writes need -b/--bob-dir and BOB_DIR to \
             resolve to the same vault; a mismatch refuses before locks or sync.",
        )
        .after_help(
            "Examples:\n  bob prose extract job_2026 -s \"Why I left Google?\"\n  bob prose extract job_2026 -l 31 -f json\n  bob prose extract job_2026 -s Intro -S \"Why I left\" -n custom_stem -w -o\n\nExit codes:\n  0 preview or write\n  2 refusal, usage error, or write failure",
        )
        .group(
            ArgGroup::new("selector")
                .args(["section", "line"])
                .required(true)
                .multiple(false),
        )
        .arg(bob_dir_arg())
        .arg(expect_arg())
        .arg(format_arg())
        .arg(line_arg())
        .arg(name_arg())
        .arg(offline_arg())
        .arg(section_arg())
        .arg(summary_arg())
        .arg(extract_write_arg())
        .arg(note_arg_with_help(
            false,
            "Vault-relative Markdown path or unique note stem to extract from",
        ))
}

fn inline_command() -> ClapCommand {
    ClapCommand::new("inline")
        .about("Fold a prose note back into its parent section")
        .long_about(
            "Inline a prose note into the unique section in its parent that links to it. \
             The note must have no child notes, unsupported frontmatter, or conflicting \
             heading or block identities. Previews by default with a unified diff per \
             file; pass --write to apply through one verified commit. Online writes need \
             -b/--bob-dir and BOB_DIR to resolve to the same vault; a mismatch refuses \
             before locks or sync.",
        )
        .after_help(
            "Examples:\n  bob prose inline job_2026_why_i_left_google\n  bob prose inline letter_to_maya -w -o -f json\n\nExit codes:\n  0 preview or write\n  2 refusal, usage error, or write failure",
        )
        .arg(bob_dir_arg())
        .arg(expect_arg())
        .arg(format_arg())
        .arg(offline_arg())
        .arg(inline_write_arg())
        .arg(note_arg_with_help(
            false,
            "Vault-relative prose-note path or unique note stem to inline",
        ))
}

fn format_command() -> ClapCommand {
    ClapCommand::new("format")
        .about("Number sections and tidy layout in prose notes")
        .long_about(
            "Format one or more prose notes. Writes by default; use --check \
             to report whether any note would change, --dry-run to show a \
             unified diff, --stdin to print a plan for text from stdin \
             without writing, or --section-numbers on|off to update numbering \
             and format in one transaction.",
        )
        .after_help(
            "Examples:\n  bob prose format blog\n  bob prose format -n off blog\n  bob prose format -a -c\n  bob prose format -d blog\n  cat blog.md | bob prose format -s blog -n off -f json",
        )
        .group(
            ArgGroup::new("target")
                .args(["note", "all"])
                .required(true)
                .multiple(false),
        )
        .arg(all_arg())
        .arg(bob_dir_arg())
        .arg(check_arg())
        .arg(dry_run_arg())
        .arg(format_arg())
        .arg(section_numbers_arg())
        .arg(stdin_arg())
        .arg(note_arg(true))
}

fn list_command() -> ClapCommand {
    ClapCommand::new("list")
        .about("List prose notes with sections, TODO stubs, and findings")
        .after_help(
            "Examples:\n  bob prose list\n  bob prose list -f json\n  bob prose list -b ~/bob",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
}

fn outline_command() -> ClapCommand {
    ClapCommand::new("outline")
        .about("Print a prose note's numbered section outline")
        .after_help(
            "Examples:\n  bob prose outline blog\n  bob prose outline blog -f json",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(note_arg(false))
}

fn diff_command() -> ClapCommand {
    ClapCommand::new("diff")
        .about("Compare prose versions, grouped by section")
        .long_about(
            "Compare two texts of NOTE, grouped by section, at word level. \
             Default is the latest kept version against the live note. FROM and TO \
             accept vN, latest, or a stable version id. --stdin compares FROM \
             against this buffer instead of the saved note. Section identity uses \
             heading words, so bob's own numbering is never a change. A moved \
             section is moved, not deleted and added. This command is read-only.",
        )
        .after_help(
            "Examples:\n  bob prose diff blog\n  bob prose diff blog v2\n  bob prose diff blog v1 v3\n  cat draft.md | bob prose diff blog v2 -s -f json\n\nExit codes:\n  0 comparison printed\n  2 unknown note/version, damaged or missing text, or usage error",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(diff_stdin_arg())
        .arg(note_arg(false))
        .arg(
            Arg::new("from")
                .value_name("FROM")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .help("Version to compare from (vN, latest, or id); default latest"),
        )
        .arg(
            Arg::new("to")
                .value_name("TO")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .help("Version to compare to; default the live note")
                .conflicts_with("stdin"),
        )
}

fn snapshot_command() -> ClapCommand {
    ClapCommand::new("snapshot")
        .about("Keep a prose note's text as a version; preview unless --write")
        .long_about(
            "Keep NOTE's exact Markdown bytes as a write-once version under \
             .bob/prose-snapshots. Bob never writes into the note. Previews by \
             default; pass --write to keep the text. By default Bob also prints \
             a Highlights reading copy from those archived bytes and files its \
             reference and reading task. --markdown-only keeps just the text. \
             A version counts as kept only \
             once it has been read back, and is then committed to vault Git when \
             vault sync isn't running. Text that the latest version already holds \
             writes nothing and names that version. Use --again to print another \
             copy of unchanged text, --snapshot to retry a saved version, and \
             --parent to choose the reading task's home. --recover walks vault Git \
             for reading copies whose text was never kept and archives each exact \
             hash match at that copy's own time.",
        )
        .after_help(
            "Examples:\n  bob prose snapshot blog                            Preview a reading copy\n  bob prose snapshot blog -w                         Keep and print the text\n  bob prose snapshot blog -m -w                      Keep Markdown only\n  bob prose snapshot blog -l \"before the cut\" -w      Label the version\n  bob prose snapshot blog -s v3 -w                   Retry a saved version\n  bob prose snapshot blog -P sase -w                 Choose the task's home\n  bob prose snapshot blog -r                         Preview recovering old reading copies\n  bob prose snapshots blog                           Read the history\n\nExit codes:\n  0 filed, queued, already complete, recovered, or previewed\n  1 the version is kept but its reading copy failed or is busy\n  2 nothing was kept: a refusal, usage error, or archive/write failure",
        )
        .arg(snapshot_again_arg())
        .arg(bob_dir_arg())
        .arg(snapshot_expect_arg())
        .arg(format_arg())
        .arg(label_arg())
        .arg(markdown_only_arg())
        .arg(snapshot_parent_arg())
        .arg(recover_arg())
        .arg(snapshot_version_arg())
        .arg(snapshot_write_arg())
        .arg(note_arg(false))
}

fn snapshots_command() -> ClapCommand {
    ClapCommand::new("snapshots")
        .about("Read prose snapshot history")
        .long_about(
            "List kept prose versions and the reading copies printed from them. \
             Pass NOTE to show one prose note, or omit it to list all notes. \
             --print writes a kept version's exact Markdown bytes to stdout.",
        )
        .after_help(
            "Examples:\n  bob prose snapshots\n  bob prose snapshots sase_blog_contents\n  bob prose snapshots sase_blog_contents --print v2 > draft.md\n  bob prose snapshots sase_blog_contents -f json\n\nExit codes:\n  0 history listed or text printed\n  2 unknown note/version, damaged text, or usage error",
        )
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(
            Arg::new("print")
                .short('p')
                .long("print")
                .value_name("VERSION")
                .help("Write one kept version's exact Markdown bytes"),
        )
        .arg(
            Arg::new("note")
                .value_name("NOTE")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .value_hint(clap::ValueHint::Other)
                .help("Vault-relative prose-note path or unique note stem"),
        )
}

fn align_action_arg() -> Arg {
    Arg::new("action")
        .short('a')
        .long("action")
        .value_name("ID=ACTION")
        .action(ArgAction::Append)
        .value_parser(assignment)
        .help("Choose another of an item's actions; repeatable")
}

fn align_describe_arg() -> Arg {
    Arg::new("describe")
        .short('d')
        .long("describe")
        .value_name("ID=TEXT")
        .action(ArgAction::Append)
        .value_parser(assignment)
        .help("Describe the section an item adds; empty TEXT for none; repeatable")
}

fn align_expect_arg() -> Arg {
    Arg::new("expect")
        .short('e')
        .long("expect")
        .value_name("TOKEN")
        .requires("write")
        .help("Refuse with align_stale unless the note and album match this preview token")
}

fn align_section_arg() -> Arg {
    Arg::new("section")
        .short('s')
        .long("section")
        .value_name("SECTION")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .help("Only this section and its subsections: its number, heading words, or choice key")
}

fn align_write_arg() -> Arg {
    Arg::new("write")
        .short('w')
        .long("write")
        .action(ArgAction::SetTrue)
        .help(
            "Apply the chosen actions to the album; preview without this flag",
        )
}

/// `ID=VALUE`, split at the first `=`.
fn assignment(raw: &str) -> Result<(String, String), String> {
    match raw.split_once('=') {
        Some((id, value)) if !id.trim().is_empty() => {
            Ok((id.trim().to_owned(), value.to_owned()))
        }
        _ => Err(format!("{raw:?} is not ID=VALUE")),
    }
}

fn all_arg() -> Arg {
    Arg::new("all")
        .short('a')
        .long("all")
        .action(ArgAction::SetTrue)
        .help("Format every prose note in the vault")
}

fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .short('b')
        .long("bob-dir")
        .value_name("PATH")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

fn check_arg() -> Arg {
    Arg::new("check")
        .short('c')
        .long("check")
        .action(ArgAction::SetTrue)
        .help("Exit 1 if any prose note would change; write nothing")
}

fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .short('d')
        .long("dry-run")
        .action(ArgAction::SetTrue)
        .conflicts_with("check")
        .help("Print a colored unified diff without writing")
}

fn format_arg() -> Arg {
    Arg::new("format")
        .short('f')
        .long("format")
        .value_name("FORMAT")
        .default_value("human")
        .value_parser(["human", "json"])
        .help("Output format: human or json")
}

fn section_numbers_arg() -> Arg {
    Arg::new("section-numbers")
        .short('n')
        .long("section-numbers")
        .value_name("STATE")
        .value_parser(["on", "off"])
        .conflicts_with("all")
        .conflicts_with("check")
        .help("Set section numbering on or off and format in one write")
}

fn stdin_arg() -> Arg {
    Arg::new("stdin")
        .short('s')
        .long("stdin")
        .action(ArgAction::SetTrue)
        .help("Read the named note's text from stdin; print a plan and never write")
}

fn expect_arg() -> Arg {
    Arg::new("expect")
        .short('e')
        .long("expect")
        .value_name("FINGERPRINT")
        .help("Refuse with plan-changed when the replanned fingerprint differs; write nothing")
}

fn snapshot_expect_arg() -> Arg {
    Arg::new("expect")
        .short('e')
        .long("expect")
        .value_name("SHA256")
        .help("Refuse unless the note's bytes on disk have this SHA-256; write nothing")
}

fn label_arg() -> Arg {
    Arg::new("label")
        .short('l')
        .long("label")
        .value_name("TEXT")
        .help("One-line label for the version; it can't be changed later")
}

fn markdown_only_arg() -> Arg {
    Arg::new("markdown-only")
        .short('m')
        .long("markdown-only")
        .action(ArgAction::SetTrue)
        .conflicts_with("again")
        .conflicts_with("parent")
        .conflicts_with("snapshot")
        .help("Keep the text only: no PDF, reference note, or task")
        .conflicts_with("recover")
}

fn recover_arg() -> Arg {
    Arg::new("recover")
        .short('r')
        .long("recover")
        .action(ArgAction::SetTrue)
        .help("Keep git bytes that match reading copies with no saved text")
        .conflicts_with_all([
            "again",
            "expect",
            "label",
            "markdown-only",
            "parent",
            "snapshot",
        ])
}

fn diff_stdin_arg() -> Arg {
    Arg::new("stdin")
        .short('s')
        .long("stdin")
        .action(ArgAction::SetTrue)
        .help("Compare FROM against this buffer instead of the saved note")
}

fn snapshot_again_arg() -> Arg {
    Arg::new("again")
        .short('a')
        .long("again")
        .action(ArgAction::SetTrue)
        .help("Print another reading copy when the text is unchanged")
}

fn snapshot_parent_arg() -> Arg {
    Arg::new("parent")
        .short('P')
        .long("parent")
        .value_name("NOTE")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .help("Choose the area or project that owns the reading task")
}

fn snapshot_version_arg() -> Arg {
    Arg::new("snapshot")
        .short('s')
        .long("snapshot")
        .value_name("VERSION")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .help("Print a version already kept; useful for retry")
}

fn snapshot_write_arg() -> Arg {
    Arg::new("write")
        .short('w')
        .long("write")
        .action(ArgAction::SetTrue)
        .help("Keep the version; preview without this flag")
}

fn line_arg() -> Arg {
    Arg::new("line")
        .short('l')
        .long("line")
        .value_name("LINE")
        .value_parser(clap::value_parser!(usize))
        .help("1-based line inside the section to extract")
}

fn name_arg() -> Arg {
    Arg::new("name")
        .short('n')
        .long("name")
        .value_name("STEM")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .help("Override the derived prose-note stem")
}

fn offline_arg() -> Arg {
    Arg::new("offline")
        .short('o')
        .long("offline")
        .action(ArgAction::SetTrue)
        .help("Commit locally; skip vault sync before and after")
}

fn section_arg() -> Arg {
    Arg::new("section")
        .short('s')
        .long("section")
        .value_name("IDENTITY")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .help("Heading identity or nested Parent#Child path to extract")
}

fn cues_section_arg() -> Arg {
    Arg::new("section")
        .short('s')
        .long("section")
        .value_name("SECTION")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .help("Only this section and its subsections: its number in the note, heading words, or choice key")
}

fn summary_arg() -> Arg {
    Arg::new("summary")
        .short('S')
        .long("summary")
        .value_name("SUMMARY")
        .help("One-line summary for the prose note's `summary:` (extract: replaces a section summary)")
}

fn extract_write_arg() -> Arg {
    Arg::new("write")
        .short('w')
        .long("write")
        .action(ArgAction::SetTrue)
        .help("Write the extraction through one verified commit; preview without this flag")
}

fn inline_write_arg() -> Arg {
    Arg::new("write")
        .short('w')
        .long("write")
        .action(ArgAction::SetTrue)
        .help("Write the inline through one verified commit; preview without this flag")
}

fn write_arg() -> Arg {
    Arg::new("write")
        .short('w')
        .long("write")
        .action(ArgAction::SetTrue)
        .help("Write the adopted prose note; preview without this flag")
}

fn note_arg(multiple: bool) -> Arg {
    note_arg_with_help(
        multiple,
        "Vault-relative prose-note path or unique note stem",
    )
}

fn note_arg_with_help(multiple: bool, help: &'static str) -> Arg {
    let arg = Arg::new("note")
        .value_name("NOTE")
        .value_parser(clap::builder::NonEmptyStringValueParser::new())
        .value_hint(clap::ValueHint::Other)
        .help(help);
    if multiple {
        arg.num_args(1..)
    } else {
        arg.num_args(1).required(true)
    }
}

fn run_adopt(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let write = matches.get_flag("write");
    let from_stdin = matches.get_flag("stdin");
    let output_format = output_format(matches);
    let note = matches
        .get_one::<String>("note")
        .expect("adopt requires NOTE");
    let summary = matches.get_one::<String>("summary").map(String::as_str);

    if from_stdin && write {
        return usage_error(
            adopt_command(),
            "--stdin never writes and cannot be combined with --write",
        );
    }

    let path = match vault::resolve_note(&bob_dir, note) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("{COMMAND_NAME}: {message}");
            return 2;
        }
    };
    let source = if from_stdin {
        let mut text = String::new();
        if let Err(error) = io::stdin().read_to_string(&mut text) {
            eprintln!("{COMMAND_NAME}: read stdin: {error}");
            return 2;
        }
        text
    } else {
        match fs::read_to_string(bob_dir.join(&path)) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("{COMMAND_NAME}: read {}: {error}", path.display());
                return 2;
            }
        }
    };

    let mut plans = vec![adopt(&source, &ProseContext::new(&path), summary)];
    let index = match inbound::attach(&bob_dir, &mut plans, from_stdin) {
        Ok(index) => index,
        Err(error) => return print_vault_error(error),
    };
    if write
        && !from_stdin
        && plans.first().is_some_and(|plan| {
            plan.status == ProseStatus::Changed
                && plan
                    .formatted
                    .as_deref()
                    .or(Some(source.as_str()))
                    .is_some_and(|text| {
                        super::summary::read_note_summary(text)
                            .display()
                            .is_none()
                    })
        })
    {
        let sha256 = plans[0].sha256.clone();
        plans[0] = super::plan::ProsePlan::skipped(
            &path,
            sha256,
            super::plan::Refusal {
                code: "summary-required".to_string(),
                message: "A prose note needs a one-line summary".to_string(),
            },
        );
    }
    let plan_failed = plans.iter().any(|plan| {
        matches!(plan.status, ProseStatus::Skipped | ProseStatus::Error)
    });

    if !plan_failed && write && !from_stdin {
        if let Err(message) = vault::preflight_plans(&bob_dir, &mut plans) {
            if output_format == OutputFormat::Json {
                render::format_json(plans);
            }
            eprintln!("{COMMAND_NAME}: {message}");
            return 2;
        }
        if plans.iter().all(|plan| plan.status == ProseStatus::Changed) {
            inbound::fold_into_formatted(
                &mut plans,
                std::slice::from_ref(&source),
                &index,
            );
            if let Err(message) = vault::write_plans(&bob_dir, &mut plans) {
                if output_format == OutputFormat::Json {
                    render::format_json(plans);
                }
                eprintln!("{COMMAND_NAME}: {message}");
                return 2;
            }
            for reason in inbound::write_others(&bob_dir, &plans, &index) {
                eprintln!("{COMMAND_NAME}: {reason}");
            }
        }
    }

    match output_format {
        OutputFormat::Json => render::format_json(plans.clone()),
        OutputFormat::Human => {
            render::adopt_human(&plans[0], &source, &Styler::detect(), write)
        }
    }

    let plan_failed = plans.iter().any(|plan| {
        matches!(plan.status, ProseStatus::Skipped | ProseStatus::Error)
    });
    if plan_failed {
        2
    } else {
        0
    }
}

fn run_align(matches: &ArgMatches) -> i32 {
    let pairs = |id: &str| {
        matches
            .get_many::<(String, String)>(id)
            .map(|values| values.cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    super::align::run(&super::align::Request {
        bob_dir: &bob_dir_from_matches(matches),
        note: matches
            .get_one::<String>("note")
            .expect("align requires NOTE"),
        actions: pairs("action"),
        describe: pairs("describe"),
        expect: matches.get_one::<String>("expect").map(String::as_str),
        section: matches.get_one::<String>("section").map(String::as_str),
        write: matches.get_flag("write"),
        json: output_format(matches) == OutputFormat::Json,
    })
}

fn run_cues(matches: &ArgMatches) -> i32 {
    cues::run(
        &bob_dir_from_matches(matches),
        matches
            .get_one::<String>("note")
            .expect("cues requires NOTE"),
        matches.get_one::<String>("section").map(String::as_str),
        output_format(matches) == OutputFormat::Json,
    )
}

fn run_format(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let all = matches.get_flag("all");
    let check = matches.get_flag("check");
    let dry_run = matches.get_flag("dry-run");
    let from_stdin = matches.get_flag("stdin");
    let section_numbers = matches
        .get_one::<String>("section-numbers")
        .map(|state| state == "on");
    let output_format = output_format(matches);
    let requested = matches
        .get_many::<String>("note")
        .map(|values| values.cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    if from_stdin && (all || requested.len() != 1) {
        return usage_error(
            format_command(),
            "--stdin requires exactly one NOTE and cannot be used with --all",
        );
    }
    if from_stdin && dry_run {
        return usage_error(
            format_command(),
            "--stdin already prints a non-writing plan and cannot be combined with --dry-run",
        );
    }

    let (sources, paths) = if all {
        let prose = match vault::discover_prose(&bob_dir) {
            Ok(prose) => prose,
            Err(error) => return print_vault_error(error),
        };
        (
            prose
                .iter()
                .map(|prose| prose.text.clone())
                .collect::<Vec<_>>(),
            prose
                .into_iter()
                .map(|prose| prose.path)
                .collect::<Vec<_>>(),
        )
    } else {
        let mut sources = Vec::with_capacity(requested.len());
        let mut paths = Vec::with_capacity(requested.len());
        for note in &requested {
            let path = match vault::resolve_note(&bob_dir, note) {
                Ok(path) => path,
                Err(message) => {
                    eprintln!("{COMMAND_NAME}: {message}");
                    return 2;
                }
            };
            let text = if from_stdin {
                let mut text = String::new();
                if let Err(error) = io::stdin().read_to_string(&mut text) {
                    eprintln!("{COMMAND_NAME}: read stdin: {error}");
                    return 2;
                }
                text
            } else {
                match saved_note::read_to_string(&bob_dir.join(&path)) {
                    Ok(text) => text,
                    Err(error) => {
                        eprintln!(
                            "{COMMAND_NAME}: read {}: {error}",
                            path.display()
                        );
                        return 2;
                    }
                }
            };
            paths.push(path);
            sources.push(text);
        }
        (sources, paths)
    };

    let mut plans = sources
        .iter()
        .zip(&paths)
        .map(|(source, path)| {
            let context = ProseContext::new(path);
            match section_numbers {
                Some(enabled) => {
                    format_with_section_numbers(source, &context, enabled)
                }
                None => format(source, &context),
            }
        })
        .collect::<Vec<_>>();
    if let Err(message) = attach_snapshot_data(&bob_dir, &mut plans, &sources) {
        eprintln!("{COMMAND_NAME}: {message}");
        return 2;
    }
    let index = match inbound::attach(&bob_dir, &mut plans, all || from_stdin) {
        Ok(index) => index,
        Err(error) => return print_vault_error(error),
    };
    if !check && !dry_run && !from_stdin {
        if let Err(message) = vault::preflight_plans(&bob_dir, &mut plans) {
            if output_format == OutputFormat::Json {
                render::format_json(plans);
            }
            eprintln!("{COMMAND_NAME}: {message}");
            return 2;
        }
        inbound::fold_into_formatted(&mut plans, &sources, &index);
        if let Err(message) = vault::write_plans(&bob_dir, &mut plans) {
            if output_format == OutputFormat::Json {
                render::format_json(plans);
            }
            eprintln!("{COMMAND_NAME}: {message}");
            return 2;
        }
        for reason in inbound::write_others(&bob_dir, &plans, &index) {
            eprintln!("{COMMAND_NAME}: {reason}");
        }
    }

    let plan_failed = plans.iter().any(|plan| {
        matches!(plan.status, ProseStatus::Skipped | ProseStatus::Error)
    });
    match output_format {
        OutputFormat::Json => render::format_json(plans.clone()),
        OutputFormat::Human => render::format_human(
            &plans,
            &sources,
            &bob_dir,
            &index,
            &Styler::detect(),
            check,
            dry_run,
        ),
    }

    if plan_failed {
        return 2;
    }
    if check
        && plans
            .iter()
            .any(|plan| matches!(plan.status, ProseStatus::Changed))
    {
        return 1;
    }
    0
}

fn run_list(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let prose = match vault::discover_prose(&bob_dir) {
        Ok(prose) => prose,
        Err(error) => return print_vault_error(error),
    };
    let plans = prose
        .iter()
        .map(|prose| format(&prose.text, &ProseContext::new(&prose.path)))
        .collect::<Vec<_>>();
    match output_format(matches) {
        OutputFormat::Human => {
            render::list_human(&plans, &bob_dir, &Styler::detect());
        }
        OutputFormat::Json => render::list_json(plans),
    }
    0
}

fn run_outline(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let note = matches
        .get_one::<String>("note")
        .expect("outline requires NOTE");
    let path = match vault::resolve_note(&bob_dir, note) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("{COMMAND_NAME}: {message}");
            return 2;
        }
    };
    let source = match saved_note::read_to_string(&bob_dir.join(&path)) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{COMMAND_NAME}: read {}: {error}", path.display());
            return 2;
        }
    };
    let mut plan = format(&source, &ProseContext::new(&path));
    if !matches!(plan.status, ProseStatus::Skipped | ProseStatus::Error) {
        match super::snapshots::data_for_plan(
            &bob_dir,
            &path,
            &source,
            &plan.sha256,
            plan.outline.words,
        ) {
            Ok(data) => plan.outline.snapshots = data,
            Err(message) => {
                eprintln!("{COMMAND_NAME}: {message}");
                return 2;
            }
        }
    }
    if matches!(plan.status, ProseStatus::Skipped | ProseStatus::Error) {
        if output_format(matches) == OutputFormat::Json {
            render::outline_json(&plan);
        }
        let message = plan
            .reason
            .as_ref()
            .map(|reason| reason.message.as_str())
            .unwrap_or("prose note could not be formatted");
        eprintln!("{COMMAND_NAME}: {}: {message}", path.display());
        return 2;
    }
    match output_format(matches) {
        OutputFormat::Human => render::outline_human(&plan, &Styler::detect()),
        OutputFormat::Json => render::outline_json(&plan),
    }
    0
}

fn attach_snapshot_data(
    bob_dir: &std::path::Path,
    plans: &mut [super::plan::ProsePlan],
    sources: &[String],
) -> Result<(), String> {
    for (plan, source) in plans.iter_mut().zip(sources) {
        if matches!(plan.status, ProseStatus::Skipped | ProseStatus::Error) {
            continue;
        }
        plan.outline.snapshots = super::snapshots::data_for_plan(
            bob_dir,
            &plan.path,
            source,
            &plan.sha256,
            plan.outline.words,
        )?;
    }
    Ok(())
}

fn run_diff(matches: &ArgMatches) -> i32 {
    super::diff::run(&super::diff::Request {
        bob_dir: &bob_dir_from_matches(matches),
        note: matches
            .get_one::<String>("note")
            .expect("diff requires NOTE"),
        from: matches.get_one::<String>("from").map(String::as_str),
        to: matches.get_one::<String>("to").map(String::as_str),
        stdin: matches.get_flag("stdin"),
        json: output_format(matches) == OutputFormat::Json,
    })
}

fn run_snapshot(matches: &ArgMatches) -> i32 {
    if matches.get_flag("recover") {
        return super::recover::run(&super::recover::Request {
            bob_dir: &bob_dir_from_matches(matches),
            note: matches
                .get_one::<String>("note")
                .expect("snapshot requires NOTE"),
            write: matches.get_flag("write"),
            json: output_format(matches) == OutputFormat::Json,
        });
    }
    super::snapshot_write::run(&super::snapshot_write::Request {
        bob_dir: &bob_dir_from_matches(matches),
        note: matches
            .get_one::<String>("note")
            .expect("snapshot requires NOTE"),
        label: matches.get_one::<String>("label").map(String::as_str),
        markdown_only: matches.get_flag("markdown-only"),
        again: matches.get_flag("again"),
        parent: matches.get_one::<String>("parent").map(String::as_str),
        snapshot: matches.get_one::<String>("snapshot").map(String::as_str),
        expect: matches.get_one::<String>("expect").map(String::as_str),
        write: matches.get_flag("write"),
        json: output_format(matches) == OutputFormat::Json,
    })
}

#[derive(serde::Serialize)]
struct SnapshotsJson {
    schema_version: u8,
    command: &'static str,
    notes: Vec<super::snapshots::SnapshotHistory>,
}

fn run_snapshots(matches: &ArgMatches) -> i32 {
    let bob_dir = bob_dir_from_matches(matches);
    let requested_note = matches.get_one::<String>("note");
    let histories = if let Some(note) = requested_note {
        let path = match vault::resolve_note(&bob_dir, note) {
            Ok(path) => path,
            Err(message) => {
                eprintln!("{COMMAND_NAME}: {message}");
                return 2;
            }
        };
        let text = match saved_note::read_to_string(&bob_dir.join(&path)) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("{COMMAND_NAME}: read {}: {error}", path.display());
                return 2;
            }
        };
        match super::snapshots::history_for_note(&bob_dir, &path, &text) {
            Ok(history) => vec![history],
            Err(message) => {
                eprintln!("{COMMAND_NAME}: {message}");
                return 2;
            }
        }
    } else {
        match super::snapshots::histories(&bob_dir) {
            Ok(histories) => histories
                .into_iter()
                .filter(|history| !history.versions.is_empty())
                .collect(),
            Err(message) => {
                eprintln!("{COMMAND_NAME}: {message}");
                return 2;
            }
        }
    };

    if let Some(selector) = matches.get_one::<String>("print") {
        let mut hits = histories
            .iter()
            .flat_map(|history| {
                if selector == "latest" {
                    history
                        .versions
                        .iter()
                        .rev()
                        .find(|version| version.is_snapshot)
                        .into_iter()
                        .map(move |version| (history.note.as_str(), version))
                        .collect::<Vec<_>>()
                } else {
                    history
                        .versions
                        .iter()
                        .filter(move |version| {
                            selector_matches(selector, version)
                        })
                        .map(move |version| (history.note.as_str(), version))
                        .collect::<Vec<_>>()
                }
            })
            .collect::<Vec<_>>();
        if selector == "latest" && requested_note.is_none() && hits.len() > 1 {
            eprintln!("{COMMAND_NAME}: latest is ambiguous without NOTE");
            return 2;
        }
        if hits.len() != 1 {
            eprintln!("{COMMAND_NAME}: {selector:?} does not select exactly one history row");
            return 2;
        }
        let (_, version) = hits.pop().expect("one matching snapshot");
        if version.text != super::snapshots::TextState::Kept {
            eprintln!(
                "{COMMAND_NAME}: {} has no verified saved text ({})",
                version.id,
                match version.text {
                    super::snapshots::TextState::Damaged => "damaged",
                    super::snapshots::TextState::NotKept => "text not kept",
                    super::snapshots::TextState::Kept => "text kept",
                }
            );
            return 2;
        }
        let Some(bytes) = &version.bytes else {
            eprintln!(
                "{COMMAND_NAME}: {} has no readable saved text",
                version.id
            );
            return 2;
        };
        return match io::stdout().write_all(bytes) {
            Ok(()) => 0,
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => 0,
            Err(error) => {
                eprintln!("{COMMAND_NAME}: write snapshot text: {error}");
                2
            }
        };
    }

    match output_format(matches) {
        OutputFormat::Json => println!(
            "{}",
            serde_json::to_string(&SnapshotsJson {
                schema_version: 1,
                command: "prose.snapshots",
                notes: histories,
            })
            .unwrap_or_else(|_| "{\"schema_version\":1,\"command\":\"prose.snapshots\",\"notes\":[]}".to_string())
        ),
        OutputFormat::Human => {
            for history in histories {
                println!("{}", history.note);
                for version in history.versions {
                    let words = version.words.map(|words| format!(" · {words} words")).unwrap_or_default();
                    let label = version.label.as_deref().map(|label| format!(" · {label}")).unwrap_or_default();
                    let state = match version.text {
                        super::snapshots::TextState::Kept => "text kept",
                        super::snapshots::TextState::Damaged => "damaged",
                        super::snapshots::TextState::NotKept => "text not kept",
                    };
                    println!("  v{} · {}{}{} · {state}", version.ordinal, version.captured, label, words);
                    if let Some(reference) = version.reference {
                        println!("    {reference}");
                    }
                    for reading in version.readings {
                        println!("    reading: {}", reading.path);
                    }
                    match version.pending {
                        Some(super::snapshots::PendingReading::Queued) => {
                            println!("    reading: waiting to file on this host");
                        }
                        Some(super::snapshots::PendingReading::Elsewhere) => {
                            println!("    reading: made on another host, not here yet");
                        }
                        None => {}
                    }
                }
            }
        }
    }
    0
}

fn selector_matches(
    selector: &str,
    version: &super::snapshots::SnapshotVersion,
) -> bool {
    selector == version.id || selector == format!("v{}", version.ordinal)
}

fn output_format(matches: &ArgMatches) -> OutputFormat {
    match matches
        .get_one::<String>("format")
        .map(String::as_str)
        .unwrap_or("human")
    {
        "json" => OutputFormat::Json,
        _ => OutputFormat::Human,
    }
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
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

fn usage_error(mut command: ClapCommand, message: &str) -> i32 {
    let error = command.error(ErrorKind::ArgumentConflict, message.to_string());
    print_clap_error(error)
}

fn print_vault_error(error: vault::VaultError) -> i32 {
    eprintln!("{COMMAND_NAME}: {error}");
    1
}
