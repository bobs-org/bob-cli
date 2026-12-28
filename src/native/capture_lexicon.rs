//! Read-only vault lexicon for capture spellcheck (`bob capture-lexicon`).
//!
//! Scans ordinary Markdown notes in parallel using the same vault reader as
//! `bob stats`, skips YAML frontmatter and fenced code blocks, splits each
//! remaining line through [`crate::native::spelling::line_words`], folds words
//! to lowercase NFC, and returns every unique word found in at least
//! `--min-notes` notes (default 3).

use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsString,
    fs, io, iter,
    path::{Path, PathBuf},
};

use clap::{
    builder::OsStringValueParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;
use serde_json::json;
use unicode_normalization::UnicodeNormalization;

use super::{
    env as bob_env, markdown, spelling,
    stats::index::{collect_vault_markdown_paths, fold_markdown_parallel},
    style::Styler,
    task_todos::mask::Comment,
};

const COMMAND_NAME: &str = "bob capture-lexicon";
const SCHEMA_VERSION: u32 = 1;
const DEFAULT_MIN_NOTES: usize = 3;

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let matches = match command.try_get_matches_from_mut(
        iter::once(OsString::from(COMMAND_NAME)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };

    let output_format = OutputFormat::from_matches(&matches);
    let request = match CaptureLexiconRequest::from_matches(&matches) {
        Ok(request) => request,
        Err(error) => return print_error(error, output_format),
    };

    match scan_capture_lexicon(&request.bob_dir, request.min_notes) {
        Ok(scan) => {
            for warning in &scan.warnings {
                eprintln!("{COMMAND_NAME}: warning: {warning}");
            }
            print_success(&scan.result, output_format);
            0
        }
        Err(error) => print_error(error, output_format),
    }
}

fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print() {
        // A closed pipe renders nothing: stay quiet instead of
        // reporting the failed render, but keep clap's own exit
        // code so a usage error never reports success.
        if print_error.kind() != io::ErrorKind::BrokenPipe {
            eprintln!(
                "{COMMAND_NAME}: failed to print command-line error: {print_error}"
            );
        }
    }
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("List words used across the vault for spellcheck")
        .long_about(
            "List lowercase prose words that appear in at least N Markdown \
notes in the Bob vault.\n\n\
The command is read-only and never writes the vault or a cache. It scans \
ordinary Markdown notes in parallel (including done/), skipping \
dot-directories, _conflicts, _generated, _templates, generated album tracks, \
YAML frontmatter, and fenced code blocks. Each line is split with the same \
word rules and inline mask that `bob capture-parse` uses for \
`spelling.words`. Unreadable notes are skipped with a warning on stderr.\n\n\
JSON output uses schema_version 1 with ok, schema_version, min_notes, count, \
and sorted unique words.",
        )
        .after_help(
            "Examples:\n  \
bob capture-lexicon\n  \
bob capture-lexicon -f json\n  \
bob capture-lexicon -m 5 -f json\n  \
bob capture-lexicon -b ~/bob -f json\n\n\
Environment:\n  \
BOB_DIR                   Bob vault root when --bob-dir is omitted\n  \
BOB_MAX_THREADS           Cap parallel vault-scan worker threads",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(format_arg())
        .arg(help_arg())
        .arg(min_notes_arg())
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

fn min_notes_arg() -> Arg {
    Arg::new("min-notes")
        .long("min-notes")
        .short('m')
        .value_name("N")
        .value_parser(clap::value_parser!(usize))
        .default_value("3")
        .help("Minimum number of notes a word must appear in")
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaptureLexiconRequest {
    bob_dir: PathBuf,
    min_notes: usize,
}

impl CaptureLexiconRequest {
    fn from_matches(matches: &ArgMatches) -> Result<Self, CaptureLexiconError> {
        let min_notes = *matches
            .get_one::<usize>("min-notes")
            .unwrap_or(&DEFAULT_MIN_NOTES);
        if min_notes == 0 {
            return Err(CaptureLexiconError::usage(
                "--min-notes must be at least 1",
            ));
        }
        Ok(Self {
            bob_dir: bob_dir_from_matches(matches),
            min_notes,
        })
    }
}

fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct CaptureLexiconResult {
    ok: bool,
    schema_version: u32,
    min_notes: usize,
    count: usize,
    words: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaptureLexiconScan {
    result: CaptureLexiconResult,
    warnings: Vec<String>,
}

#[derive(Default)]
struct WorkerState {
    /// Maps folded word -> (note_count_in_this_worker, last_note_seq_seen).
    counts: HashMap<String, (usize, usize)>,
    note_seq: usize,
    scratch: String,
    warnings: Vec<(usize, String)>,
}

fn scan_capture_lexicon(
    bob_dir: &Path,
    min_notes: usize,
) -> Result<CaptureLexiconScan, CaptureLexiconError> {
    scan_capture_lexicon_with(bob_dir, min_notes, &|path| {
        fs::read_to_string(path)
    })
}

fn scan_capture_lexicon_with<F>(
    bob_dir: &Path,
    min_notes: usize,
    reader: &F,
) -> Result<CaptureLexiconScan, CaptureLexiconError>
where
    F: Fn(&Path) -> io::Result<String> + Sync,
{
    // Probe the vault root first so a missing or unreadable vault directory
    // fails cleanly instead of looking like an empty vault.
    fs::read_dir(bob_dir).map_err(|error| {
        CaptureLexiconError::io(format!("read {}: {error}", bob_dir.display()))
    })?;

    let mut warnings = Vec::new();
    let paths = collect_vault_markdown_paths(bob_dir, &mut |message| {
        warnings.push(format!("skipping unreadable entry: {message}"));
        Ok::<(), CaptureLexiconError>(())
    })?;

    let worker_states = fold_markdown_parallel(
        bob_dir,
        &paths,
        reader,
        WorkerState::default,
        |state, index, relative, contents| match contents {
            Ok(text) => {
                state.note_seq += 1;
                let seq = state.note_seq;
                record_note_words(
                    &text,
                    seq,
                    &mut state.counts,
                    &mut state.scratch,
                );
            }
            Err(error) => {
                state.warnings.push((
                    index,
                    format!(
                        "skipping unreadable note {}: {error}",
                        relative.display()
                    ),
                ));
            }
        },
    );

    let mut total_counts: HashMap<String, usize> = HashMap::new();
    let mut read_warnings: Vec<(usize, String)> = Vec::new();
    for state in worker_states {
        read_warnings.extend(state.warnings);
        for (word, (count, _)) in state.counts {
            *total_counts.entry(word).or_insert(0) += count;
        }
    }
    read_warnings.sort_by_key(|(index, _)| *index);
    warnings.extend(read_warnings.into_iter().map(|(_, message)| message));

    let mut words: Vec<String> = total_counts
        .into_iter()
        .filter(|(_, count)| *count >= min_notes)
        .map(|(word, _)| word)
        .collect();
    words.sort();

    let count = words.len();
    Ok(CaptureLexiconScan {
        result: CaptureLexiconResult {
            ok: true,
            schema_version: SCHEMA_VERSION,
            min_notes,
            count,
            words,
        },
        warnings,
    })
}

/// Extract the unique folded prose words of one note and bump each word's
/// note count at most once for `note_seq`.
fn record_note_words(
    contents: &str,
    note_seq: usize,
    counts: &mut HashMap<String, (usize, usize)>,
    scratch: &mut String,
) {
    let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let body_start = markdown::strictly_closed_frontmatter_end(&lines)
        .map_or(0, |end| end + 1);
    let fenced = if contents.contains("```") || contents.contains("~~~") {
        markdown::fenced_lines(&lines, body_start..lines.len())
    } else {
        BTreeSet::new()
    };

    let mut comment = Comment::default();
    for (index, raw) in lines.iter().enumerate().skip(body_start) {
        if fenced.contains(&index) {
            continue;
        }
        let line = markdown::split_line_ending(raw).0;
        for range in spelling::line_words(line, &mut comment, true) {
            fold_word_into(&line[range], scratch);
            if let Some((count, last_seq)) = counts.get_mut(scratch.as_str()) {
                if *last_seq != note_seq {
                    *count += 1;
                    *last_seq = note_seq;
                }
            } else {
                counts.insert(scratch.clone(), (1, note_seq));
            }
        }
    }
}

/// Fold a word to canonical lowercase NFC. ASCII takes a fast path without
/// running Unicode normalization.
fn fold_word_into(raw: &str, out: &mut String) {
    out.clear();
    if raw.is_ascii() {
        out.extend(raw.bytes().map(|byte| byte.to_ascii_lowercase() as char));
    } else {
        out.extend(raw.to_lowercase().nfc());
    }
}

fn print_success(result: &CaptureLexiconResult, output_format: OutputFormat) {
    match output_format {
        OutputFormat::Human => print_human_success(result),
        OutputFormat::Json => println!("{}", success_json(result)),
    }
}

fn print_human_success(result: &CaptureLexiconResult) {
    let styler = Styler::detect();
    let threshold = format!(
        "{}+ {}",
        result.min_notes,
        plural(result.min_notes, "note", "notes")
    );
    println!(
        "Capture lexicon {} {}",
        styler.separator(),
        styler.cyan(&threshold)
    );
    println!();

    if result.words.is_empty() {
        println!(
            "  {}",
            styler.dim(&format!(
                "No words found in at least {} {}.",
                result.min_notes,
                plural(result.min_notes, "note", "notes")
            ))
        );
    } else {
        for word in &result.words {
            println!("  {word}");
        }
    }

    println!();
    println!("{} {}", result.count, plural(result.count, "word", "words"));
}

fn plural<'a>(count: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if count == 1 {
        singular
    } else {
        plural
    }
}

fn success_json(result: &CaptureLexiconResult) -> String {
    serde_json::to_string(result).expect("serialize capture-lexicon result")
}

fn print_error(error: CaptureLexiconError, output_format: OutputFormat) -> i32 {
    match output_format {
        OutputFormat::Human => eprintln!("{COMMAND_NAME}: {}", error.message),
        OutputFormat::Json => {
            println!("{}", json!({ "ok": false, "error": error.message }))
        }
    }
    error.kind.exit_code()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaptureLexiconError {
    kind: CaptureLexiconErrorKind,
    message: String,
}

impl CaptureLexiconError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            kind: CaptureLexiconErrorKind::Usage,
            message: message.into(),
        }
    }

    fn io(message: impl Into<String>) -> Self {
        Self {
            kind: CaptureLexiconErrorKind::Io,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureLexiconErrorKind {
    Usage,
    Io,
}

impl CaptureLexiconErrorKind {
    fn exit_code(self) -> i32 {
        match self {
            Self::Usage => 2,
            Self::Io => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::test_dir::TestDir;

    fn write_note(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent directories");
        }
        fs::write(path, body).expect("write note");
    }

    #[test]
    fn counts_notes_not_uses_and_respects_min_notes() {
        let temp = TestDir::new("bob-cli-capture-lexicon-counts");
        write_note(
            temp.as_path(),
            "one.md",
            "pydantic pydantic pydantic pydantic vimium once",
        );
        write_note(temp.as_path(), "two.md", "pydantic vimium twice");
        write_note(temp.as_path(), "three.md", "vimium thrice");

        let default =
            scan_capture_lexicon(temp.as_path(), 3).expect("scan m=3");
        assert_eq!(default.result.min_notes, 3);
        assert_eq!(default.result.count, 1);
        assert_eq!(default.result.words, vec!["vimium"]);
        assert!(default.warnings.is_empty());

        let min_two =
            scan_capture_lexicon(temp.as_path(), 2).expect("scan m=2");
        assert_eq!(min_two.result.count, 2);
        assert_eq!(min_two.result.words, vec!["pydantic", "vimium"]);

        let min_one =
            scan_capture_lexicon(temp.as_path(), 1).expect("scan m=1");
        assert_eq!(
            min_one.result.words,
            vec!["once", "pydantic", "thrice", "twice", "vimium"]
        );
    }

    #[test]
    fn folds_case_and_unicode_normalization() {
        let temp = TestDir::new("bob-cli-capture-lexicon-folding");
        write_note(temp.as_path(), "a.md", "Pydantic Café Zoë don't");
        write_note(temp.as_path(), "b.md", "pydantic Cafe\u{301} zoë Don't");
        write_note(temp.as_path(), "c.md", "Pydantic café Zoë don't");

        let scan =
            scan_capture_lexicon(temp.as_path(), 3).expect("scan folding");
        assert_eq!(scan.result.words, vec!["café", "don't", "pydantic", "zoë"]);
    }

    #[test]
    fn skips_frontmatter_fences_masked_spans_and_excluded_directories() {
        let temp = TestDir::new("bob-cli-capture-lexicon-exclusions");
        let note = "\
---
title: frontmatterword
tags: [secretmeta]
---
Visible word, [linkedlabel](https://example.test/urlword), and [[wikilinktarget|wikilinkalias]].
Ignore `inlinecode`, ~~struckword~~, [fieldkey:: fieldval], and ^blockidword
%%
commentword
%%
<!--
htmlcommentword
-->
```rust
fencedbacktick
%% not an open comment
```
~~~text
fencedtilde
~~~
- task with indented fence
  ```sase
  saseblockword
  ```
After fence keeps proseword and well-known re-read API iPhone foo_bar p95.
";
        for name in ["a.md", "done/b.md", "nested/c.md"] {
            write_note(temp.as_path(), name, note);
        }

        // Excluded directories never contribute words.
        for excluded in [
            ".obsidian/x.md",
            ".git/x.md",
            ".bob/x.md",
            ".hidden/x.md",
            "_conflicts/x.md",
            "_generated/x.md",
            "_templates/x.md",
        ] {
            write_note(temp.as_path(), excluded, "excludeddirword");
        }
        // Album tracks projections are skipped too.
        write_note(temp.as_path(), "eat.md", "albumrootword");
        for track in ["eat/tracks/a.md", "eat/tracks/b.md", "eat/tracks/c.md"] {
            write_note(temp.as_path(), track, "albumtrackword");
        }
        // Non-markdown files are ignored.
        for other in ["a.txt", "b.txt", "c.txt"] {
            write_note(temp.as_path(), other, "nonmarkdownword");
        }

        let scan = scan_capture_lexicon(temp.as_path(), 3).expect("scan");
        let words: BTreeSet<&str> =
            scan.result.words.iter().map(String::as_str).collect();
        for expected in [
            "visible",
            "word",
            "linkedlabel",
            "proseword",
            "well",
            "known",
            "read",
            "after",
            "fence",
            "keeps",
            "task",
            "indented",
        ] {
            assert!(
                words.contains(expected),
                "missing expected word {expected:?} in {words:?}"
            );
        }
        for omitted in [
            "frontmatterword",
            "secretmeta",
            "urlword",
            "wikilinktarget",
            "wikilinkalias",
            "inlinecode",
            "struckword",
            "fieldkey",
            "fieldval",
            "blockidword",
            "commentword",
            "htmlcommentword",
            "fencedbacktick",
            "fencedtilde",
            "saseblockword",
            "api",
            "iphone",
            "foo_bar",
            "p95",
            "re",
            "excludeddirword",
            "albumtrackword",
            "nonmarkdownword",
        ] {
            assert!(
                !words.contains(omitted),
                "unexpected excluded word {omitted:?} in {words:?}"
            );
        }
    }

    #[test]
    fn empty_vault_returns_empty_lexicon() {
        let temp = TestDir::new("bob-cli-capture-lexicon-empty");
        let scan =
            scan_capture_lexicon(temp.as_path(), 3).expect("empty vault");
        assert_eq!(
            scan.result,
            CaptureLexiconResult {
                ok: true,
                schema_version: 1,
                min_notes: 3,
                count: 0,
                words: Vec::new(),
            }
        );
        assert!(scan.warnings.is_empty());
    }

    #[test]
    fn unreadable_note_is_skipped_with_warning() {
        let temp = TestDir::new("bob-cli-capture-lexicon-unreadable");
        write_note(temp.as_path(), "a.md", "alpha");
        write_note(temp.as_path(), "b.md", "alpha");
        write_note(temp.as_path(), "c.md", "alpha");
        write_note(temp.as_path(), "broken.md", "beta");

        let scan = scan_capture_lexicon_with(temp.as_path(), 3, &|path| {
            if path.file_name().and_then(|name| name.to_str())
                == Some("broken.md")
            {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "simulated deny",
                ))
            } else {
                fs::read_to_string(path)
            }
        })
        .expect("scan skips unreadable note");

        assert_eq!(scan.result.words, vec!["alpha"]);
        assert_eq!(scan.warnings.len(), 1);
        assert!(
            scan.warnings[0].contains("broken.md")
                && scan.warnings[0].contains("simulated deny"),
            "unexpected warning: {:?}",
            scan.warnings
        );
    }

    #[test]
    fn rejects_zero_min_notes_as_usage_error() {
        let matches = build_cli()
            .try_get_matches_from([COMMAND_NAME, "-m", "0"])
            .expect("parse -m 0");
        let error = CaptureLexiconRequest::from_matches(&matches)
            .expect_err("reject 0");
        assert_eq!(error.kind, CaptureLexiconErrorKind::Usage);
    }

    #[test]
    fn missing_vault_directory_is_io_error() {
        let temp = TestDir::new("bob-cli-capture-lexicon-missing");
        let missing = temp.as_path().join("does-not-exist");
        let error =
            scan_capture_lexicon(&missing, 3).expect_err("missing vault");
        assert_eq!(error.kind, CaptureLexiconErrorKind::Io);
    }
}
