//! `bob audible search`: ranked books from Audible's public catalog.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use clap::{
    builder::PossibleValuesParser, Arg, ArgAction, ArgMatches,
    Command as ClapCommand,
};
use serde::Serialize;

use super::{
    audible::{
        audible_key, parse_search_hits, search_url, SearchHit,
        MARKETPLACE_CODES,
    },
    audiobook::{
        format_duration_minutes, format_names, FETCH_MAX_TIME_SECS,
        JSON_MAX_BYTES,
    },
    bob_dir_arg, configured_path_from,
    fetch::fetch_url_capped,
    ENV_REF_DIR,
};
use crate::native::{
    env as bob_env,
    ref_library::{build_index, LibraryConfig},
    style::Styler,
};

const COMMAND_NAME: &str = "bob audible search";
const DEFAULT_LIMIT: u64 = 5;
const NO_RESULTS_HINT: &str = "try fewer words or another --marketplace";

fn print_clap_error(error: clap::Error) -> i32 {
    let code = error.exit_code();
    if let Err(print_error) = error.print()
        && print_error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!(
            "{COMMAND_NAME}: failed to print command-line error: {print_error}"
        );
    }
    code
}

pub(crate) fn run(args: Vec<OsString>) -> i32 {
    let mut command = build_cli();
    let name = command.get_name().to_owned();
    let matches = match command.try_get_matches_from_mut(
        std::iter::once(OsString::from(name)).chain(args),
    ) {
        Ok(matches) => matches,
        Err(error) => return print_clap_error(error),
    };
    execute(&matches)
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Search Audible's public catalog for canonical book links")
        .long_about(
            "Rank matching books from Audible's public catalog and print a ready-to-run `bob ref create` line, or the stem when the book is already filed. Series and podcasts are dropped. This command is read-only and does not log in.",
        )
        .after_help(
            "Examples:\n  bob audible search four thousand weeks\n  bob audible search -j four thousand weeks\n  bob audible search -m uk -l 10 atomic habits\n\nSee docs/highlights-create.md for Audible book capture.",
        )
        .disable_help_flag(true)
        .arg(bob_dir_arg())
        .arg(help_arg())
        .arg(json_arg())
        .arg(limit_arg())
        .arg(marketplace_arg())
        .arg(words_arg())
}

fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

fn json_arg() -> Arg {
    Arg::new("json")
        .long("json")
        .short('j')
        .action(ArgAction::SetTrue)
        .help("Print results as JSON")
}

fn limit_arg() -> Arg {
    Arg::new("limit")
        .long("limit")
        .short('l')
        .value_name("N")
        .value_parser(clap::value_parser!(u64).range(1..=20))
        .default_value("5")
        .help("Maximum books to show (default 5, maximum 20)")
}

fn marketplace_arg() -> Arg {
    Arg::new("marketplace")
        .long("marketplace")
        .short('m')
        .value_name("CODE")
        .value_parser(PossibleValuesParser::new(MARKETPLACE_CODES))
        .ignore_case(true)
        .default_value("us")
        .help("Audible marketplace (default us)")
}

fn words_arg() -> Arg {
    Arg::new("words")
        .value_name("WORDS")
        .required(true)
        .num_args(1..)
        .help("Words to search for in Audible's public catalog")
}

fn execute(matches: &ArgMatches) -> i32 {
    let json = matches.get_flag("json");
    let limit = matches
        .get_one::<u64>("limit")
        .copied()
        .unwrap_or(DEFAULT_LIMIT);
    let marketplace = matches
        .get_one::<String>("marketplace")
        .map(String::as_str)
        .unwrap_or("us");
    let marketplace = MARKETPLACE_CODES
        .iter()
        .copied()
        .find(|code| code.eq_ignore_ascii_case(marketplace))
        .unwrap_or("us");
    let keywords = matches
        .get_many::<String>("words")
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let Some(url) = search_url(marketplace, &keywords, limit) else {
        print_error(
            &format!("unknown Audible marketplace: {marketplace}"),
            None,
        );
        return 2;
    };
    let scratch = match tempfile::Builder::new()
        .prefix("bob-audible-search-")
        .tempdir()
    {
        Ok(scratch) => scratch,
        Err(error) => {
            print_error(
                &format!(
                    "cannot create a temporary file for the catalog search: {error}"
                ),
                None,
            );
            return 1;
        }
    };
    let dest = scratch.path().join("search.json");
    let fetched = match fetch_url_capped(
        &url,
        &dest,
        FETCH_MAX_TIME_SECS,
        JSON_MAX_BYTES,
        None,
    ) {
        Ok(fetched) => fetched,
        Err(error) => {
            print_error(error.message(), error.hint());
            return 1;
        }
    };
    if fetched.status != 200 {
        print_error(
            &format!("Audible catalog search returned HTTP {}", fetched.status),
            None,
        );
        return 1;
    }
    let body = match fs::read_to_string(&fetched.path) {
        Ok(body) => body,
        Err(error) => {
            print_error(
                &format!("cannot read the catalog search body: {error}"),
                None,
            );
            return 1;
        }
    };
    let Some(mut hits) = parse_search_hits(&body, marketplace) else {
        print_error("Audible catalog search returned invalid JSON", None);
        return 1;
    };
    hits.truncate(limit as usize);
    if hits.is_empty() {
        if json {
            println!("[]");
        }
        print_error("no Audible books matched", Some(NO_RESULTS_HINT));
        return 1;
    }
    let filed = filed_stems(&library_config(matches));
    let rows: Vec<SearchRow> = hits
        .into_iter()
        .map(|hit| {
            let key = audible_key(&hit.marketplace, &hit.asin);
            SearchRow::from_hit(hit, filed.get(&key).cloned())
        })
        .collect();
    if json {
        match serde_json::to_string_pretty(&rows) {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(error) => {
                print_error(
                    &format!("cannot encode search results as JSON: {error}"),
                    None,
                );
                1
            }
        }
    } else {
        print_human(&rows);
        0
    }
}

fn library_config(matches: &ArgMatches) -> LibraryConfig {
    let bob_dir = matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir);
    let ref_dir = configured_path_from(None, ENV_REF_DIR, "ref", &bob_dir);
    LibraryConfig {
        xlib_dir: bob_dir.join("xlib"),
        bob_dir,
        ref_dir,
    }
}

fn filed_stems(config: &LibraryConfig) -> BTreeMap<String, String> {
    let Ok(index) = build_index(config) else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for row in &index.rows {
        let Some(stem) = Path::new(&row.path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
        else {
            continue;
        };
        for key in &row.identity.keys {
            map.entry(key.clone()).or_insert_with(|| stem.clone());
        }
    }
    map
}

#[derive(Debug, Serialize)]
struct SearchRow {
    asin: String,
    marketplace: String,
    title: String,
    subtitle: Option<String>,
    authors: Vec<String>,
    narrators: Vec<String>,
    duration_minutes: Option<u64>,
    released: Option<String>,
    canonical_url: String,
    filed_stem: Option<String>,
}

impl SearchRow {
    fn from_hit(hit: SearchHit, filed_stem: Option<String>) -> Self {
        Self {
            asin: hit.asin,
            marketplace: hit.marketplace,
            title: hit.title,
            subtitle: hit.subtitle,
            authors: hit.authors,
            narrators: hit.narrators,
            duration_minutes: hit.duration_minutes,
            released: hit.released,
            canonical_url: hit.canonical_url,
            filed_stem,
        }
    }
}

fn print_human(rows: &[SearchRow]) {
    let styler = Styler::detect();
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            println!();
        }
        let mut title = format!("{}. {}", index + 1, styler.bold(&row.title));
        if let Some(subtitle) = row.subtitle.as_deref() {
            title.push(' ');
            title.push_str(&styler.dim(subtitle));
        }
        println!("{title}");
        let byline = byline(row);
        if !byline.is_empty() {
            println!("   {byline}");
        }
        match row.filed_stem.as_deref() {
            Some(stem) => println!("     filed: {stem}"),
            None => {
                println!("     bob ref create {}", row.canonical_url);
            }
        }
    }
}

fn byline(row: &SearchRow) -> String {
    let mut parts = Vec::new();
    if let Some(authors) = format_names(&row.authors) {
        parts.push(format!("by {authors}"));
    }
    if let Some(narrators) = format_names(&row.narrators) {
        parts.push(format!("read by {narrators}"));
    }
    if let Some(minutes) = row.duration_minutes {
        parts.push(format_duration_minutes(minutes));
    }
    if let Some(year) = row.released.as_deref() {
        parts.push(year.to_string());
    }
    parts.join(" · ")
}

fn print_error(message: &str, hint: Option<&str>) {
    eprintln!("error: {message}");
    if let Some(hint) = hint {
        eprintln!("hint: {hint}");
    }
}
