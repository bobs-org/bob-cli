use clap::{Arg, ArgAction, Command as ClapCommand};

use crate::native::highlights_ref::{bob_dir_arg, ref_dir_arg};

pub(crate) fn command() -> ClapCommand {
    ClapCommand::new("reparent")
        .about("Move a reading task or a book's project under another parent")
        .long_about("Move one or more references under an eligible area, open project, or inbox. A live reading task moves with its reference and Bob repairs the managed embed and parent projection in one guarded transaction. A book reference re-parents the book project note and both parents' ## Projects catalogs; the reference note's parent: stays on the book project. Inbox cannot host a book project. Frontmatter-owned references update only parent:. Use --dry-run to preview without locking, syncing, probing Git, or writing; --offline skips both sync cycles while retaining the guarded local commit.")
        .override_usage("bob ref reparent [OPTIONS] <REF> <PARENT>\n       bob ref reparent [OPTIONS] -P <PARENT> <REF>...")
        .arg(
            Arg::new("items")
                .value_name("REF")
                .num_args(0..)
                .value_parser(clap::value_parser!(String))
                .help("Reference locator(s), and the parent in single form"),
        )
        .arg(bob_dir_arg())
        .arg(
            Arg::new("dry-run")
                .long("dry-run")
                .short('d')
                .action(ArgAction::SetTrue)
                .help("Plan and print only; do not lock, sync, or write"),
        )
        .arg(
            Arg::new("follow-ups")
                .long("follow-ups")
                .short('F')
                .action(ArgAction::SetTrue)
                .help("Move open annotation follow-ups in the same source note"),
        )
        .arg(
            Arg::new("format")
                .long("format")
                .short('f')
                .value_name("FORMAT")
                .value_parser(["human", "json"])
                .default_value("human")
                .help("Output format: human or machine-readable JSON"),
        )
        .arg(
            Arg::new("offline")
                .long("offline")
                .short('o')
                .action(ArgAction::SetTrue)
                .help("Skip both vault sync cycles; commit locally"),
        )
        .arg(
            Arg::new("parent")
                .long("parent")
                .short('P')
                .value_name("PARENT")
                .value_parser(clap::value_parser!(String))
                .help("Batch form: parent for every REF positional"),
        )
        .arg(ref_dir_arg())
        .after_help("REF accepts an exact note path, stem, id, URL, arXiv ID, DOI, or exact title. Resolution is exact; misses and ambiguities include candidates. Follow-ups stay in place unless -F is set, and only open #task follow-ups in the selected reading task's source note can move. Follow-ups of an archived owner stay even with -F. Annotation follow-ups of a book stay on the reference note even with -F. Moved open roots receive Bob's canonical freshness stamp. Closed-v1, legacy, and zorg references change only parent:; a closed-v1 PDF marker follows on the next scan. A closed archived reading task under done/ moves into the destination parent's archive under its close-month heading. An open archived task is refused. A book reparent moves the book_<id> project, not the ^prj line; bob task move still refuses ^prj. Online writes require -b/--bob-dir and BOB_DIR to identify the same vault.\n\nExamples:\n  bob ref reparent ref/papers/example.md sase_blog -d\n  bob ref reparent ref/papers/example.md sase_blog\n  bob ref reparent -P sase_blog ref/papers/a.md ref/papers/b.md -F")
}

pub(crate) fn items(matches: &clap::ArgMatches) -> Vec<String> {
    matches
        .get_many::<String>("items")
        .map(|values| values.cloned().collect())
        .unwrap_or_default()
}
