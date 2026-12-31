//! Alphabetical option and subcommand help listings.

use crate::support::*;

#[test]
fn ref_attach_source_help_lists_options_alphabetically_and_explains_adoption() {
    let output = bob_command()
        .args(["ref", "attach-source", "--help"])
        .output()
        .expect("run bob ref attach-source --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Adopt or attach verified Markdown sources")
            && help.contains("Adoption runs first")
            && help.contains("With no --search, only adoption runs")
            && help.contains(
                "bob ref attach-source -d  # adopt orphan saved sources"
            ),
        "expected attach-source adoption help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-h, --help",
            "-r, --ref-dir",
            "-s, --search",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture")
        .arg("--help")
        .output()
        .expect("run bob capture --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains(
            "Capture one or more tasks, bullets, record notes, or notebook notes into the Bob Obsidian vault"
        ),
        "expected capture long help:\n{help}"
    );
    assert!(
        help.contains("Append a `%s` or `%s<N>` directive")
            && help.contains("bob capture buy milk %s")
            && help.contains("bob capture buy milk %s2 @groceries"),
        "expected capture schedule help:\n{help}"
    );
    assert!(
        help.contains("@<route>:<block-id>")
            && help.contains("bob capture '@dev:foobar'")
            && help.contains("bob capture '@dev:foobar#bugs'")
            && help.contains("BOB_DAY_FILE"),
        "expected Pomodoro-linked capture help:\n{help}"
    );
    assert!(
        help.contains("BOB_CLIPBOARD_CMD")
            && help.contains("BOB_CLIPBOARD_HISTORY_CMD")
            && help.contains("%c")
            && help.contains("%c<N>")
            && help.contains("--clip")
            && help.contains("--no-clip")
            && help.contains("'%c1' is equivalent to '%c'")
            && help.contains("bob capture research links %c3")
            && help.contains("Force a parent-line %c read")
            && help
                .contains("Never read the clipboard, even when %c is written")
            && help.contains("flat unordered Markdown")
            && help.contains("source list markers removed")
            && !help.contains("%<nonnumeric header>")
            && !help.contains("bare '%' renders as '**CLIP:**'"),
        "expected clipboard capture help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-A, --agent-todos",
            "-b, --bob-dir",
            "-X, --cancel-offer",
            "-k, --carry",
            "-c, --clip",
            "-x, --complete-offer",
            "-D, --drawer",
            "-d, --dry-run",
            "-E, --expand",
            "-f, --format",
            "-g, --gap-note",
            "-h, --help",
            "-i, --inbox-route",
            "-j, --jump-offer",
            "-C, --mail-close",
            "-m, --move-in",
            "-n, --no-clip",
            "-R, --no-ref",
            "-p, --pull-in",
            "-r, --route",
            "-s, --section",
            "-t, --task",
            "-T, --took",
        ],
    );
    assert!(
        help.contains("-j, --jump-offer <N|KEY>")
            && help.contains(
                "Focus this offer or requirement after the capture (any verdict); one pick"
            )
            && help.contains("-E, --expand")
            && help.contains("before vault access or planning")
            && help
                .contains("all other capture options are accepted and ignored"),
        "expected capture expansion help:\n{help}"
    );
    assert!(
        !help.contains("--require-pull-in-choice"),
        "hidden --require-pull-in-choice must stay out of help:\n{help}"
    );
    assert!(
        !help.contains("--req-choice"),
        "hidden --req-choice must stay out of help:\n{help}"
    );
    assert!(
        !help.contains("--refuse-override"),
        "hidden --refuse-override must stay out of help:\n{help}"
    );
    assert!(
        help.contains("@<route>+<block-id>")
            && help.contains("@<route>+<block-id>#<drawer>")
            && help.contains("bob capture '@cash+goog-exit'")
            && help.contains("bob capture 'Postgres 17 minimum @foo+bar#notes'")
            && help.contains("--drawer NOTES")
            && help.contains("first drawer or trailing")
            && help.contains("Reopen Log")
            && help.contains("@<route>^<block-id>")
            && help.contains("bob capture '@dev^foobar'")
            && help.contains("@@<route>")
            && !help.contains("@@<route>+<block-id>")
            && help.contains("printf '@@foo\\nFirst task\\n\\nSecond task @bar\\n'")
            && !help.contains("--task-ref"),
        "expected public sub-bullet and ID-only help without hidden task ref:\n{help}"
    );
    assert!(
        help.contains("Append `&note:block-id`")
            && help.contains("bare `^note:id`")
            && help.contains("A `+` or `+query` token")
            && help.contains("bob capture '&foo:bar @body+excercise'")
            && help.contains("bob capture '^body:excercise &foo:bar'")
            && help.contains("A Done or Canceled owner cannot block"),
        "expected existing-owner relationship help:\n{help}"
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn task_status_hooks_help_lists_options_alphabetically() {
    let output = bob_command()
        .args(["task", "reconcile"])
        .arg("--help")
        .output()
        .expect("run bob task reconcile --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Make the current Pomodoro ledger the source of truth")
            && help.contains("BOB_DAY_FILE")
            && help.contains("bob task reconcile --dry-run"),
        "expected bob task reconcile long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-h, --help",
            "-r, --retry-timeout",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_complete_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-complete")
        .arg("--help")
        .output()
        .expect("run bob capture-complete --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("cursor-aware completion candidates")
            && help.contains("drawer")
            && help.contains("capture-drawers")
            && help.contains("creates_pomodoro")
            && help.contains("creates the named placeholder later"),
        "expected capture-complete long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-a, --all-tasks",
            "-b, --bob-dir",
            "-C, --closed-tasks",
            "-c, --cursor",
            "-f, --format",
            "-g, --goto",
            "-h, --help",
            "-L, --links-only",
            "-n, --next-missing-field",
            "-F, --record-field",
            "-S, --source-note",
            "-T, --task-links",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_split_help_lists_options_alphabetically() {
    let output = bob_command()
        .args(["capture-split", "--help"])
        .output()
        .expect("run bob capture-split --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Read-only: it never writes the vault"),
        "expected capture-split long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-c, --cursor",
            "-f, --format",
            "-h, --help",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_sections_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-sections")
        .arg("--help")
        .output()
        .expect("run bob capture-sections --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Missing notes are not errors"),
        "expected capture-sections long help:\n{help}"
    );
    assert_text_order(
        &help,
        &["-b, --bob-dir", "-f, --format", "-h, --help", "-r, --route"],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_task_id_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-task-id")
        .arg("--help")
        .output()
        .expect("run bob capture-task-id --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Assign a user-authored Obsidian block ID"),
        "expected capture-task-id long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-a, --allow-closed",
            "-i, --block-id",
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-h, --help",
            "-n, --note-path",
            "-r, --route",
            "-t, --task-ref",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_draft_help_lists_options_alphabetically() {
    let output = bob_command()
        .args(["capture-draft", "--help"])
        .output()
        .unwrap();
    assert_success(&output);
    let help = stdout(&output);
    assert!(help.contains("one-based") && help.contains("stdin"));
    assert_text_order(
        &help,
        &[
            "-a, --at",
            "-b, --bob-dir",
            "-f, --format",
            "-h, --help",
            "-l, --line",
            "-n, --note",
            "-t, --task-ref",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_drawers_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-drawers")
        .arg("--help")
        .output()
        .expect("run bob capture-drawers --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Task drawers are direct-child whole-bold titles.")
            && help.contains("Exactly one of -i/--block-id or -t/--task-ref")
            && help.contains("successful empty list"),
        "expected capture-drawers long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-i, --block-id",
            "-b, --bob-dir",
            "-f, --format",
            "-h, --help",
            "-r, --route",
            "-t, --task-ref",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_tasks_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-tasks")
        .arg("--help")
        .output()
        .expect("run bob capture-tasks --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Missing notes are not errors"),
        "expected capture-tasks long help:\n{help}"
    );
    assert_text_order(
        &help,
        &["-b, --bob-dir", "-f, --format", "-h, --help", "-r, --route"],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn freshness_help_hides_the_seed_subcommand() {
    let output = bob_command()
        .arg("freshness")
        .arg("--help")
        .output()
        .expect("run bob freshness --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Walk the tiered freshness review queue")
            && help.contains(
                "hidden `seed` subcommand stamped the one-time cutover"
            )
            && !help.lines().any(|line| line.starts_with("  seed ")),
        "expected freshness long help:\n{help}"
    );
    assert!(help.lines().any(|line| line.starts_with("  list ")));
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn default_subcommands_are_labeled_in_help() {
    let cases: &[(&[&str], &str)] = &[
        (&["completion", "--help"], "status"),
        (&["freshness", "--help"], "list"),
        (&["gkeep", "--help"], "list"),
        (&["plugins", "--help"], "list"),
        (&["vault-sync", "--help"], "run"),
    ];

    for (args, default_member) in cases {
        let output = bob_command()
            .args(*args)
            .output()
            .unwrap_or_else(|error| panic!("run bob {args:?}: {error}"));
        assert_success(&output);
        let labeled = stdout(&output).lines().any(|line| {
            line.split_whitespace().next() == Some(default_member)
                && line.contains("(default)")
        });
        assert!(
            labeled,
            "default member `{default_member}` is not labeled for {args:?}:\n{}",
            format_output(&output)
        );
    }
}

#[test]
fn freshness_list_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("freshness")
        .arg("list")
        .arg("--help")
        .output()
        .expect("run bob freshness list --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("List the tiered freshness review queue")
            && help.contains("--limit"),
        "expected freshness list long help:\n{help}"
    );
    assert_text_order(
        &help,
        &["-b, --bob-dir", "-f, --format", "-h, --help", "-l, --limit"],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn freshness_seed_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("freshness")
        .arg("seed")
        .arg("--help")
        .output()
        .expect("run bob freshness seed --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Stamp the one-time freshness cutover seed")
            && help.contains("--dry-run")
            && help.contains("--force"),
        "expected freshness seed long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-F, --force",
            "-f, --format",
            "-h, --help",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_targets_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-targets")
        .arg("--help")
        .output()
        .expect("run bob capture-targets --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("always pins mac_inbox first as the default"),
        "expected capture-targets long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-f, --format",
            "-h, --help",
            "-v, --verbose",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_parse_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-parse")
        .arg("--help")
        .output()
        .expect("run bob capture-parse --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("lexical and read-only")
            && help.contains("theme catalog")
            && help.contains("@route+id#")
            && help.contains("drawer")
            && help.contains("pomodoro_name")
            && help.contains("@foo+bar#notes"),
        "expected capture-parse long help:\n{help}"
    );
    assert_text_order(&help, &["-f, --format", "-h, --help"]);
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_pomodoro_name_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-pomodoro-name")
        .arg("--help")
        .output()
        .expect("run bob capture-pomodoro-name --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("canonical ALL-CAPS name")
            && help.contains("named-but-untypeable")
            && help.contains("same-directory temporary file"),
        "expected capture-pomodoro-name long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-h, --help",
            "-n, --name",
            "-p, --pomodoro-ref",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_pomodoros_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-pomodoros")
        .arg("--help")
        .output()
        .expect("run bob capture-pomodoros --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Pomodoro entries from today's Bob daily note")
            && help.contains("successful empty list with a warning"),
        "expected capture-pomodoros long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-a, --all",
            "-b, --bob-dir",
            "-f, --format",
            "-h, --help",
            "-t, --tasks",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_lexicon_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-lexicon")
        .arg("--help")
        .output()
        .expect("run bob capture-lexicon --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("lowercase prose words")
            && help.contains("schema_version 1")
            && help.contains("BOB_DIR")
            && help.contains("BOB_MAX_THREADS"),
        "expected capture-lexicon long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-f, --format",
            "-h, --help",
            "-m, --min-notes",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_related_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-related")
        .arg("--help")
        .output()
        .expect("run bob capture-related --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("List existing tasks that each new task in a capture")
            && help.contains("--query evaluation harness")
            && help.contains("schema_version 1")
            && help.contains("BOB_NOW")
            && help.contains("DRAFT"),
        "expected capture-related long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --days",
            "-e, --exclude",
            "-f, --format",
            "-h, --help",
            "-l, --limit",
            "-q, --query",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn capture_rewrite_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("capture-rewrite")
        .arg("--help")
        .output()
        .expect("run bob capture-rewrite --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("two bounded vault reads")
            && help.contains("absorb")
            && help.contains("switch")
            && help.contains("--cursor")
            && help.contains("no-op"),
        "expected capture-rewrite long help:\n{help}"
    );
    assert_text_order(&help, &["-c, --cursor", "-f, --format", "-h, --help"]);
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn dataview_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("query")
        .arg("--help")
        .output()
        .expect("run bob query --help");

    assert_success(&output);
    let help = stdout(&output);
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir ",
            "-e, --engine ",
            "-f, --format ",
            "-h, --help",
            "-o, --origin ",
            "-q, --query ",
            "-Q, --query-file ",
            "-s, --source ",
            "-S, --strict-paths",
            "-t, --tasks ",
            "-T, --tasks-file ",
            "-n, --tasks-note ",
            "-v, --vault ",
        ],
    );
    assert!(
        help.contains(
            "Run Dataview source expressions, Dataview DQL, or Obsidian Tasks"
        ) && help.contains("whole-note block execution")
            && help
                .contains("bob query --tasks-note dash.md --format markdown")
            && help.contains("Run every Tasks code block in a vault note"),
        "expected complete Tasks query help:\n{help}"
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn projects_help_lists_subcommands_and_options() {
    let output = bob_command()
        .arg("projects")
        .arg("--help")
        .output()
        .expect("run bob projects --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Manage Bob project notes")
            && help.contains("scheduled: YYYY-MM-DD")
            && help.contains("\n  list ")
            && help.contains("\n  sync "),
        "expected projects help to list subcommands:\n{help}"
    );
    assert_text_order(&help, &["\n  list ", "\n  sync "]);
    assert_stdout_has_no_ansi(&output);

    let output = bob_command()
        .arg("projects")
        .arg("list")
        .arg("--help")
        .output()
        .expect("run bob projects list --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("-b, --bob-dir")
            && help.contains("-f, --format <FORMAT>")
            && help.contains("human or json"),
        "expected bob-dir and output-format options in list help:\n{help}"
    );
    assert_text_order(&help, &["\n  -b, --bob-dir", "\n  -f, --format"]);
    assert_stdout_has_no_ansi(&output);

    let output = bob_command()
        .arg("projects")
        .arg("sync")
        .arg("--help")
        .output()
        .expect("run bob projects sync --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("-b, --bob-dir")
            && help.contains("-d, --dry-run")
            && help.contains("Future dates")
            && help.contains("[scheduled:: YYYY-MM-DD]")
            && help.contains("hoisted")
            && help.contains("bob task reconcile")
            && help.contains("Invalid dates"),
        "expected sync short and long options:\n{help}"
    );
    assert_text_order(&help, &["-b, --bob-dir", "-d, --dry-run"]);
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn records_help_lists_subcommands_and_options_alphabetically() {
    let output = bob_command()
        .arg("records")
        .arg("--help")
        .output()
        .expect("run bob records --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains(
            "List, inspect, check, create, update, and tidy Record Notes",
        ) && help.contains("Bare `bob records` runs the read-only list")
            && help.contains("(default)")
            && help.contains("\n  check ")
            && help.contains("\n  list ")
            && help.contains("\n  new ")
            && help.contains("\n  show ")
            && help.contains("\n  tidy ")
            && help.contains("\n  update ")
            && !help.contains("\n  init "),
        "expected records help and default command:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "\n  check ",
            "\n  list ",
            "\n  new ",
            "\n  show ",
            "\n  tidy ",
            "\n  update ",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn records_init_is_hidden_but_direct_invocation_teaches_album_create() {
    let output = bob_command()
        .args(["records", "init", "restaurant"])
        .output()
        .expect("run retired records init");

    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(format_output(&output).contains("bob albums create"));
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn records_new_help_lists_options_alphabetically() {
    let output = bob_command()
        .args(["records", "new", "--help"])
        .output()
        .expect("run bob records new --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Plan and create a single Record Note")
            && help.contains("Missing required fields are refused")
            && help.contains("bob records new restaurant 'Ramen Nagi'"),
        "expected records new help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-h, --help",
            "-n, --note",
            "-o, --open",
            "-s, --set",
            "-S, --stem",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn records_update_help_lists_options_alphabetically() {
    let output = bob_command()
        .args(["records", "update", "--help"])
        .output()
        .expect("run bob records update --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Resolve an existing record by TYPE and STEM")
            && help.contains("only the supplied YAML value spans")
            && help.contains("bob records update restaurant ninja_sushi"),
        "expected records update help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-h, --help",
            "-n, --note",
            "-o, --open",
            "-s, --set",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn plugins_help_lists_subcommand_and_options() {
    let output = bob_command()
        .arg("plugins")
        .arg("--help")
        .output()
        .expect("run bob plugins --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Manage Bryan's custom Bob Obsidian plugins")
            && help.contains("\n  list ")
            && help.contains("-n, --no-pull"),
        "expected plugins help to describe the list subcommand:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-f, --format",
            "-n, --no-pull",
            "-r, --repo",
        ],
    );
    assert_stdout_has_no_ansi(&output);

    let output = bob_command()
        .arg("plugins")
        .arg("list")
        .arg("--help")
        .output()
        .expect("run bob plugins list --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("-b, --bob-dir")
            && help.contains("-f, --format")
            && help.contains("-n, --no-pull")
            && help.contains("-r, --repo"),
        "expected list short and long options:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-f, --format",
            "-n, --no-pull",
            "-r, --repo",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn plugins_sync_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("plugins")
        .arg("sync")
        .arg("--help")
        .output()
        .expect("run bob plugins sync --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Deploy Bob plugins"),
        "expected a sync description:\n{help}"
    );
    assert!(
        help.contains("-B, --backup-dir")
            && help.contains("-b, --bob-dir")
            && help.contains("-d, --dry-run")
            && help.contains("-F, --force")
            && help.contains("-f, --format")
            && help.contains("-n, --no-pull")
            && help.contains("-p, --plugin")
            && help.contains("-r, --repo"),
        "expected sync short and long options:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-B, --backup-dir",
            "-b, --bob-dir",
            "-d, --dry-run",
            "-F, --force",
            "-f, --format",
            "-n, --no-pull",
            "-p, --plugin",
            "-r, --repo",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn highlights_ref_help_lists_subcommands_alphabetically() {
    let output = bob_command()
        .arg("highlights")
        .arg("--help")
        .output()
        .expect("run bob highlights --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        !help.contains("\n  clip "),
        "clip must not be listed as a subcommand:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "\n  create ",
            "\n  doctor ",
            "\n  marker ",
            "\n  scan ",
            "\n  sync ",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn highlights_create_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("--help")
        .output()
        .expect("run bob highlights create --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Arguments:")
            && help.contains("<TARGET>...")
            && help.contains("Several URLs:")
            && help.contains("one reference takes at most 20 URLs")
            && help.contains("for several URLs, the words their slugs share")
            && help.contains("tokio-internals-part-1")
            && help.contains("URL1 URL2 URL3 -N spotify_bg_agents"),
        "expected variadic TARGET and collection help in Arguments section:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-g, --agent",
            "-u, --agent-url",
            "-A, --author",
            "-a, --audio",
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --force",
            "-H, --html",
            "-i, --include-id",
            "-j, --json",
            "-k, --keep-intake",
            "-L, --listen",
            "-l, --lib-dir",
            "-N, --name",
            "-n, --no-audio",
            "-o, --output",
            "-P, --parent",
            "-p, --published",
            "-r, --ref-dir",
            "-R, --relate-to",
            "-s, --status",
            "-T, --title",
            "-t, --ref-type",
            "-x, --xlib-dir",
        ],
    );
    assert!(
        !help.contains("--research-root"),
        "obsolete research-root option must not be advertised:\n{help}"
    );
    assert!(
        help.contains("Complete path for the generated PDF")
            && help.contains(
                "with several URLs, its filename is the reference name"
            )
            && help.contains("`--output` cannot be combined with `--ref-type`"),
        "expected --output contract in help:\n{help}"
    );
    assert!(
        help.contains("Vault notes:")
            && help.contains("-C, --closed")
            && help.contains("-M, --plain")
            && help.contains("-S, --section")
            && help.contains("-U, --show-hidden")
            && help.contains("default ref type notes")
            && help.contains("source_note")
            && help.contains("earlier snapshot")
            && help.contains("BOB_HIGHLIGHTS_KEEP_WORKDIR=1"),
        "expected vault-note create options and workflow in help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-C, --closed",
            "-M, --plain",
            "-S, --section",
            "-U, --show-hidden",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn highlights_clip_alias_help_matches_create_help() {
    let create = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("--help")
        .output()
        .expect("run bob highlights create --help");
    let clip = bob_command()
        .arg("highlights")
        .arg("clip")
        .arg("--help")
        .output()
        .expect("run bob highlights clip --help");

    assert_success(&create);
    assert_success(&clip);
    assert_eq!(
        stdout(&clip),
        stdout(&create),
        "clip alias --help must be byte-identical to create --help"
    );
    assert!(
        !stdout(&clip).contains("bob ref clip")
            && !stdout(&clip).contains("\n  clip "),
        "alias help must print only the canonical path:\n{}",
        stdout(&clip)
    );
}

#[test]
fn highlights_ref_sync_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("highlights")
        .arg("sync")
        .arg("--help")
        .output()
        .expect("run bob highlights sync --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("Arguments:") && help.contains("<PDF>"),
        "expected PDF positional argument in Arguments section:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-d, --dry-run",
            "-l, --lib-dir",
            "-p, --prefer",
            "-r, --ref-dir",
            "-w, --write-pdf",
            "-x, --xlib-dir",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn highlights_ref_scan_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("--help")
        .output()
        .expect("run bob ref scan --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("-w, --write-pdfs"),
        "expected short and long write-pdfs flag in scan help:\n{help}"
    );
    assert!(
        help.contains("-a, --attended")
            && help.contains(
                "Treat this as a scan you started: never hold marker writes because Highlights is in use"
            ),
        "expected attended scan flag help:\n{help}"
    );
    assert!(
        help.contains(
            "Output format: human (default) or json, a one-line machine-readable report"
        ) && help.contains("bob ref scan -w -f json"),
        "expected the json format flag and example in scan help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-a, --attended",
            "-b, --bob-dir",
            "-d, --dry-run",
            "-f, --format",
            "-j, --jobs",
            "-l, --lib-dir",
            "-r, --ref-dir",
            "-v, --verbose",
            "-w, --write-pdfs",
            "-x, --xlib-dir",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn highlights_ref_scan_json_verbose_is_usage_error() {
    let output = bob_command()
        .arg("highlights")
        .arg("scan")
        .arg("-f")
        .arg("json")
        .arg("-v")
        .output()
        .expect("run bob scan -f json -v");

    assert_eq!(
        output.status.code(),
        Some(2),
        "json with verbose must be a usage error:\n{}",
        format_output(&output)
    );
    assert!(
        !stdout(&output).contains('{'),
        "a usage error carries no JSON on stdout:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("--format")
            && stderr(&output).contains("--verbose"),
        "the usage error names both flags:\n{}",
        format_output(&output)
    );
}

#[test]
fn completion_help_lists_subcommands_and_options_alphabetically() {
    let output = bob_command()
        .arg("completion")
        .arg("--help")
        .output()
        .expect("run bob completion --help");

    assert_success(&output);
    let help = stdout(&output);
    assert_text_order(
        &help,
        &[
            "install    Install or refresh",
            "status     Show installed adapters",
            "uninstall  Remove completion adapters",
            "zsh        Print the zsh completion adapter",
        ],
    );
    assert_text_order(&help, &["-j, --json", "-v, --verify", "-h, --help"]);

    let install = bob_command()
        .args(["completion", "install", "--help"])
        .output()
        .expect("run bob completion install --help");

    assert_success(&install);
    assert_text_order(
        &stdout(&install),
        &[
            "-d, --dry-run",
            "-f, --force",
            "-n, --no-verify",
            "-q, --quiet",
            "-t, --target",
            "-h, --help",
        ],
    );
    assert_stdout_has_no_ansi(&install);
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn ready_help_lists_options_alphabetically() {
    let output = bob_command()
        .arg("ready")
        .arg("--help")
        .output()
        .expect("run bob ready --help");

    assert_success(&output);
    let help = stdout(&output);
    assert!(
        help.contains("per-note cap") && help.contains("[NOTE]"),
        "expected ready long help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-a, --all",
            "-b, --bob-dir",
            "-n, --cap",
            "-c, --check",
            "-f, --format",
            "-h, --help",
        ],
    );
    assert_stdout_has_no_ansi(&output);
}

#[test]
fn stats_help_lists_options_alphabetically() {
    let overview = bob_command()
        .args(["stats", "overview", "--help"])
        .output()
        .expect("run bob stats overview --help");
    assert_success(&overview);
    let help = stdout(&overview);
    assert!(
        help.contains("weekly glance") && help.contains("docs/stats.md"),
        "expected stats overview help:\n{help}"
    );
    assert_text_order(
        &help,
        &[
            "-b, --bob-dir",
            "-c, --compare",
            "-f, --format",
            "-g, --group",
            "-h, --help",
            "-k, --clock",
            "-o, --offset",
            "-r, --range",
        ],
    );
    assert!(
        help.contains("[possible values: worked, off-clock, total]"),
        "expected canonical clock values only:\n{help}"
    );
    assert!(!help.contains("untracked"), "aliases stay hidden:\n{help}");
    assert_stdout_has_no_ansi(&overview);

    let show = bob_command()
        .args(["stats", "show", "--help"])
        .output()
        .expect("run bob stats show --help");
    assert_success(&show);
    let show_help = stdout(&show);
    assert_text_order(
        &show_help,
        &[
            "-a, --all",
            "-b, --bob-dir",
            "-c, --compare",
            "-f, --format",
            "-g, --group",
            "-h, --help",
            "-k, --clock",
            "-o, --offset",
            "-r, --range",
        ],
    );
    assert!(show_help.contains("[METRIC]"));
    assert!(
        show_help.contains("[possible values: worked, off-clock, total]"),
        "expected canonical clock values only:\n{show_help}"
    );

    let collect = bob_command()
        .args(["stats", "collect", "--help"])
        .output()
        .expect("run bob stats collect --help");
    assert_success(&collect);
    assert_text_order(
        &stdout(&collect),
        &[
            "-b, --bob-dir",
            "-f, --format",
            "-h, --help",
            "-n, --dry-run",
            "-r, --range",
            "-R, --replace",
        ],
    );

    let metrics = bob_command()
        .args(["stats", "metrics", "--help"])
        .output()
        .expect("run bob stats metrics --help");
    assert_success(&metrics);
    assert_text_order(
        &stdout(&metrics),
        &["-b, --bob-dir", "-f, --format", "-h, --help"],
    );
}
