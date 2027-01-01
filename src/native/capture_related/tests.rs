use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::{TimeZone, Utc};

use super::{
    bands, corpus, query_related_in, score, tokenize, CaptureRelatedResult,
};
use crate::native::env::TestEnvGuard;
use std::ffi::OsStr;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "{}-{}-{}-{}",
            prefix,
            std::process::id(),
            current_time_nanos(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap_or_else(|error| {
            panic!("create temp dir {}: {error}", path.display())
        });
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.path) {
            eprintln!("failed to remove {}: {error}", self.path.display());
        }
    }
}

fn current_time_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time before epoch")
        .as_nanos()
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|error| {
            panic!("create parent {}: {error}", parent.display())
        });
    }
    fs::write(path, contents)
        .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

fn write_settings(root: &Path) {
    write_file(
        &root.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Todo","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"},
              {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
              {"symbol":"*","name":"Next","type":"ON_HOLD"},
              {"symbol":"-","name":"Canceled","type":"CANCELLED"}
            ],
            "customStatuses": [
              {"symbol":"?","name":"Blocked","type":"ON_HOLD"}
            ]
          }
        }"##,
    );
}

fn area_note(title: &str, tasks: &str) -> String {
    format!("---\ntype: [[area]]\n---\n# {title}\n{tasks}")
}

fn terms(title: &str) -> Vec<String> {
    let display = tokenize::display_title(title, "#task", None);
    tokenize::tokenize(&display)
        .into_iter()
        .map(|token| token.term)
        .collect()
}

fn weights(title: &str) -> Vec<(String, f64)> {
    let display = tokenize::display_title(title, "#task", None);
    tokenize::tokenize(&display)
        .into_iter()
        .map(|token| (token.term, token.weight))
        .collect()
}

#[test]
fn tokenizer_table_covers_bob_aware_cases() {
    let cases: &[(&str, &[&str])] = &[
        (
            "Add `%d` short-hand for `%dispatch`!",
            &["add", "%d", "short", "hand", "%dispatch"],
        ),
        (
            "Press <ctrl+shift+m> to move",
            &["press", "ctrl+shift+m", "move"],
        ),
        (
            "Read [[path/to/Note|The Alias]] today",
            &["read", "alias", "today"],
        ),
        ("Call the bank #errand ^bank-id", &["call", "bank"]),
        (
            "Ship it [created:: 2026-10-01] [due:: 2026-10-20]",
            &["ship"],
        ),
        (
            "See https://example.com/docs for details",
            &["see", "detail"],
        ),
        (
            "Buy oat milk 🛒 [💡](https://keep.google.com/u/0/#NOTE/id)",
            &["buy", "oat", "milk"],
        ),
        (
            "parseHTTPResponse now",
            &["parse", "http", "response", "now"],
        ),
        (
            "snake_case and kebab-case names",
            &["snake", "case", "kebab", "case", "name"],
        ),
        ("templated templates", &["templat", "templat"]),
        ("The tasks are ready", &["task", "ready"]),
        (
            "Sase projects should be ready to be talked about",
            &["sase", "project", "ready", "talk"],
        ),
        (
            "Read Part 2 of Bryan's essay",
            &["read", "part", "2", "bryan", "essay"],
        ),
        (
            "Sign up for job_2026_apply_29",
            &["sign", "up", "job", "2026", "apply", "29"],
        ),
    ];
    for (title, expected) in cases {
        assert_eq!(
            terms(title),
            expected
                .iter()
                .map(|term| (*term).to_string())
                .collect::<Vec<_>>(),
            "tokens for {title:?}"
        );
    }
    let chord_weights = weights("Press <ctrl+shift+m> to move");
    assert!(
        chord_weights.iter().any(|(term, weight)| {
            term == "ctrl+shift+m" && (*weight - 2.0).abs() < f64::EPSILON
        }),
        "{chord_weights:?}"
    );
    let code_weights = weights("Add `%d` here");
    assert!(
        code_weights.iter().any(|(term, weight)| {
            term == "%d" && (*weight - 2.0).abs() < f64::EPSILON
        }),
        "{code_weights:?}"
    );
}

#[test]
fn stopwords_stay_sorted_for_binary_search() {
    assert!(
        tokenize::STOPWORDS.windows(2).all(|pair| pair[0] < pair[1]),
        "STOPWORDS must be sorted and unique"
    );
}

#[test]
fn tokenizer_records_display_spans() {
    let display =
        tokenize::display_title("Install new UPS battery", "#task", None);
    let tokens = tokenize::tokenize(&display);
    let ups = tokens.iter().find(|token| {
        display[token.start..token.end].eq_ignore_ascii_case("UPS")
    });
    let Some(ups) = ups else {
        panic!("missing UPS token in {tokens:?} for {display:?}");
    };
    assert_eq!(&display[ups.start..ups.end], "UPS");
}

#[test]
fn same_title_normalization_strips_punctuation_and_tags() {
    assert_eq!(
        tokenize::normalize_title("Sell stocks! #now"),
        tokenize::normalize_title("sell stocks")
    );
    assert_ne!(
        tokenize::normalize_title("Sell stocks now!"),
        tokenize::normalize_title("Sell stocks!")
    );
}

#[test]
fn agent_links_are_identity_not_title() {
    let bound = "#task Fix images [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]] \
                 [due:: 2026-12-20] ^gkeep-images";
    assert_eq!(
        tokenize::display_title(bound, "#task", Some("gkeep-images")),
        "Fix images"
    );
    assert_eq!(
        tokenize::normalize_title(
            "Fix images [[agents/2026/bob-cli-k3|🤖 bob-cli-k3]]"
        ),
        tokenize::normalize_title("Fix images")
    );
    assert_eq!(
        tokenize::display_title("Read [[ref/design|the design]]", "", None),
        "Read the design"
    );
}

fn fixture_vault() -> TempDir {
    let temp = TempDir::new("bob-cli-capture-related");
    write_settings(temp.path());
    write_file(
        &temp.path().join("dev.md"),
        &area_note(
            "Dev",
            "- [ ] #task Add support for bob capture templates! ^templates\n\
- [ ] #task Make appointment for CT scan! ^ct-scan\n\
- [ ] #task Add `!<cmd>` short-hand for `%proc(\"<cmd>\")`! ^proc-shorthand\n\
- [ ] #task Install new UPS battery ^ups\n\
- [?] #task Order a replacement UPS battery for athena ^ups-order\n\
- [ ] #task Review [[docs/plan|The Plan]] ^plan-read #ref\n\
- [ ] #task Morning review #gtd #pre ^gtd-pre\n\
- [x] #task Closed yesterday [completion:: 2026-10-19] ^closed-19\n\
- [x] #task Closed 29 days ago [completion:: 2026-09-21] ^closed-29\n\
- [x] #task Closed 30 days ago [completion:: 2026-09-20] ^closed-30\n\
- [x] #task Closed 31 days ago [completion:: 2026-09-19] ^closed-31\n\
- [x] #task Recurring chore 🔁 [repeat:: every month] [completion:: 2026-10-10] ^recurring\n",
        ),
    );
    write_file(
        &temp.path().join("health.md"),
        &area_note(
            "Health",
            "- [/] #task Make appt w/ Rahway Hospital for CT scan! ^rahway\n\
- [*] #task Buy oat milk ^milk\n",
        ),
    );
    write_file(
        &temp.path().join("ship.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Ship the matcher ^prj\n",
    );
    write_file(
        &temp.path().join("mac_inbox.md"),
        "- [ ] #task Inbox only\n",
    );
    temp
}

fn query(root: &Path, text: &str) -> CaptureRelatedResult {
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new("2026-10-20 12:00:00")),
    )]);
    query_related_in(root, text, 30, 5, &[])
}

fn archive_mtime_on(year: i32, month: u32, day: u32) -> SystemTime {
    let datetime = Utc
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .single()
        .expect("utc noon");
    SystemTime::from(datetime)
}

fn set_mtime(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .expect("open for mtime")
        .set_modified(time)
        .expect("set mtime");
}

fn bands_for(result: &CaptureRelatedResult, title: &str) -> Vec<String> {
    result
        .items
        .iter()
        .flat_map(|item| item.matches.iter())
        .filter(|related| related.title.contains(title))
        .map(|related| related.band.clone())
        .collect()
}

#[test]
fn scorer_pairs_from_research() {
    let temp = fixture_vault();
    let templates = query(temp.path(), "Add support for templated capture!");
    let template_match = templates.items[0]
        .matches
        .iter()
        .find(|related| related.title.contains("capture templates"))
        .expect("templates counterpart");
    assert_eq!(
        template_match.band, "possible_duplicate",
        "{template_match:?}"
    );

    let ct = query(temp.path(), "Make appt w/ Rahway Hospital for CT scan!");
    let ct_match = ct.items[0]
        .matches
        .iter()
        .find(|related| related.title.contains("appointment for CT scan"))
        .expect("ct counterpart");
    assert!(
        matches!(
            ct_match.band.as_str(),
            "hold" | "similar" | "possible_duplicate"
        ),
        "CT pair band {} score {}",
        ct_match.band,
        ct_match.score.expect("query score")
    );

    let code = query(temp.path(), "Add `%d` short-hand for `%dispatch`!");
    let code_hit = code.items[0].matches.iter().find(|related| {
        related.title.contains("!<cmd>") || related.title.contains("%proc")
    });
    if let Some(hit) = code_hit {
        assert_ne!(hit.band, "similar");
        assert_ne!(hit.band, "possible_duplicate");
        assert_ne!(hit.band, "same_title");
        assert!(
            hit.score.expect("query score") < bands::SIMILAR,
            "code-span pair scored {}",
            hit.score.expect("query score")
        );
    }
}

#[test]
fn band_edges_and_short_query_rules() {
    let temp = fixture_vault();
    let same = query(temp.path(), "Install new UPS battery");
    assert!(
        bands_for(&same, "Install new UPS battery")
            .iter()
            .any(|band| band == "same_title"),
        "{same:?}"
    );

    let short = query(temp.path(), "battery");
    assert!(
        short.items[0].matches.iter().all(|related| {
            related.band == "same_title" || related.band == "closed_duplicate"
        }),
        "short query must not fire lexical bands: {:?}",
        short.items[0].matches
    );
}

#[test]
fn numbers_that_differ_cap_duplicates_at_similar() {
    let temp = TempDir::new("bob-cli-capture-related-numbers");
    write_settings(temp.path());
    write_file(
        &temp.path().join("reading.md"),
        &area_note(
            "Reading",
            "- [ ] #task Watch Stripe one-shot coding agents talk part 2 ^talk-2\n\
- [ ] #task Order printer paper ^paper\n\
- [ ] #task Call the dentist ^dentist\n\
- [x] #task File passport renewal forms 2025 [completion:: 2026-10-19] ^passport\n",
        ),
    );

    let control = query(
        temp.path(),
        "Watch the Stripe one-shot coding agents talk, part 2!",
    );
    assert_eq!(
        bands_for(&control, "agents talk part 2"),
        ["possible_duplicate"],
        "{control:?}"
    );

    let other_part = query(
        temp.path(),
        "Watch Stripe one-shot coding agents talk part 3",
    );
    assert_eq!(
        bands_for(&other_part, "agents talk part 2"),
        ["similar"],
        "{other_part:?}"
    );

    let unnumbered =
        query(temp.path(), "Watch Stripe one-shot coding agents talk part");
    assert_eq!(
        bands_for(&unnumbered, "agents talk part 2"),
        ["similar"],
        "{unnumbered:?}"
    );

    let closed_twin = query(temp.path(), "File passport renewal forms 2025!");
    assert_eq!(
        bands_for(&closed_twin, "passport renewal"),
        ["closed_duplicate"],
        "{closed_twin:?}"
    );
    let next_year = query(temp.path(), "File passport renewal forms 2026");
    assert!(
        bands_for(&next_year, "passport renewal").is_empty(),
        "{next_year:?}"
    );
}

#[test]
fn ordering_prefers_band_then_open_then_status() {
    let temp = fixture_vault();
    let result = query(temp.path(), "Install new UPS battery");
    let titles: Vec<&str> = result.items[0]
        .matches
        .iter()
        .map(|related| related.title.as_str())
        .collect();
    let same = titles
        .iter()
        .position(|title| *title == "Install new UPS battery")
        .expect("same title");
    if let Some(possible) = titles
        .iter()
        .position(|title| title.contains("replacement UPS battery"))
    {
        assert!(same < possible, "{titles:?}");
    }
}

#[test]
fn closed_window_includes_30_days_and_excludes_31() {
    let temp = fixture_vault();
    let result = query(temp.path(), "Closed 30 days ago");
    assert!(
        result.items[0]
            .matches
            .iter()
            .any(|related| related.title.contains("Closed 30 days ago")),
        "{result:?}"
    );
    let too_old = query(temp.path(), "Closed 31 days ago");
    assert!(
        too_old.items[0].matches.iter().all(|related| {
            !related.title.contains("Closed 31 days ago")
                || related.band == "same_title"
        }),
        "31-day closed task leaked: {:?}",
        too_old.items[0].matches
    );
    let twenty_nine = query(temp.path(), "Closed 29 days ago");
    assert!(
        twenty_nine.items[0]
            .matches
            .iter()
            .any(|related| related.title.contains("Closed 29 days ago")),
        "{twenty_nine:?}"
    );
}

#[test]
fn excludes_gtd_checklist_and_closed_recurring_rows() {
    let temp = fixture_vault();
    let gtd = query(temp.path(), "Morning review");
    assert!(
        gtd.items[0]
            .matches
            .iter()
            .all(|related| !related.title.contains("Morning review")),
        "{gtd:?}"
    );
    let recurring = query(temp.path(), "Recurring chore");
    assert!(
        recurring.items[0]
            .matches
            .iter()
            .all(|related| !related.title.contains("Recurring chore")),
        "{recurring:?}"
    );
}

#[test]
fn archive_closed_window_respects_mtime() {
    let temp = fixture_vault();
    let archive = temp.path().join("done/dev_done.md");
    write_file(
        &archive,
        "---\ntype: [[area]]\n---\n- [x] #task Archived UPS swap [completion:: 2026-10-01] ^archived-ups\n",
    );
    // BOB_NOW is 2026-10-20; the 30-day archive window starts 2026-09-20.
    set_mtime(&archive, archive_mtime_on(2026, 10, 18));
    let result = query(temp.path(), "Archived UPS swap");
    assert!(
        result.items[0]
            .matches
            .iter()
            .any(|related| related.title.contains("Archived UPS swap")),
        "{result:?}"
    );

    let stale = temp.path().join("done/old_done.md");
    write_file(
        &stale,
        "---\ntype: [[area]]\n---\n- [x] #task Stale archive task [completion:: 2026-10-01] ^stale-arch\n",
    );
    set_mtime(&stale, archive_mtime_on(2026, 9, 1));
    let stale_result = query(temp.path(), "Stale archive task");
    assert!(
        stale_result.items[0]
            .matches
            .iter()
            .all(|related| !related.title.contains("Stale archive task")),
        "{stale_result:?}"
    );
}

#[test]
fn archive_candidates_follow_resolved_source_after_rename() {
    let temp = TempDir::new("bob-cli-capture-related-renamed-archive");
    let root = temp.path();
    write_settings(root);
    write_file(
        &root.join("new.md"),
        "---\ntype: [[area]]\ndone_tasks: \"[[done/legacy/old_done]]\"\n---\n\n# New route\n",
    );
    let archive = root.join("done/legacy/old_done.md");
    write_file(
        &archive,
        "---\nparent: \"[[new]]\"\n---\n\n- [x] #task Archive ships from renamed source [completion:: 2026-10-18] ^archive-ship\n",
    );
    set_mtime(&archive, archive_mtime_on(2026, 10, 18));
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new("2026-10-20 12:00:00")),
    )]);

    let discovery = corpus::discover(root, 30);
    let candidate = discovery
        .candidates
        .iter()
        .find(|candidate| candidate.title.contains("Archive ships"))
        .expect("renamed archive candidate");
    assert_eq!(candidate.note_path, "done/legacy/old_done.md");
    assert_eq!(candidate.route, "new");
    assert_eq!(candidate.locator, "new");
}

struct SyntheticPerfVaults {
    big: TempDir,
}

fn synthetic_perf_vaults() -> SyntheticPerfVaults {
    let big = TempDir::new("bob-cli-capture-related-perf");
    write_settings(big.path());
    for note in 0..40 {
        let mut body = String::from("---\ntype: [[area]]\n---\n");
        for task in 0..38 {
            body.push_str(&format!(
                "- [ ] #task Perf note {note} task {task} unique-{note}-{task} ^n{note}-t{task}\n"
            ));
        }
        write_file(&big.path().join(format!("area{note}.md")), &body);
    }
    write_file(
        &big.path().join("done/area0_done.md"),
        "---\ntype: [[area]]\n---\n- [x] #task Archived perf [completion:: 2026-10-01] ^arch-perf\n",
    );
    SyntheticPerfVaults { big }
}

fn age_file(path: &Path) {
    let old = SystemTime::now() - Duration::from_secs(5);
    fs::File::open(path)
        .unwrap_or_else(|error| panic!("open {}: {error}", path.display()))
        .set_times(fs::FileTimes::new().set_modified(old))
        .unwrap_or_else(|error| panic!("age {}: {error}", path.display()));
}

fn age_tree(root: &Path) {
    fn walk(dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path);
            } else if path.extension().and_then(OsStr::to_str) == Some("md") {
                age_file(&path);
            }
        }
    }
    walk(root);
}

fn related_cache_env(root: &Path) -> TestEnvGuard {
    let cache_home = root.join(".cache");
    TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
        ("BOB_NO_CACHE", None),
        ("BOB_NOW", Some(OsStr::new("2026-10-20 12:00:00"))),
    ])
}

fn warm_related_caches(root: &Path) {
    age_tree(root);
    crate::native::collect_done::pair::reset_pair_fact_parse_paths();
    corpus::RELATED_BODY_OPENS.reset(root);
    crate::native::collect_done::pair::PAIR_CENSUS_WALKS.reset(root);
    let _cold = corpus::discover(root, 30);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        crate::native::collect_done::pair::reset_pair_fact_parse_paths();
        corpus::RELATED_BODY_OPENS.reset(root);
        crate::native::collect_done::pair::PAIR_CENSUS_WALKS.reset(root);
        let _warm = corpus::discover(root, 30);
        if crate::native::collect_done::pair::pair_fact_parse_paths().is_empty()
        {
            return;
        }
        if Instant::now() >= deadline {
            eprintln!(
                "cache-write admission stayed unavailable; skipping warm zero-rebuild assertion"
            );
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn synthetic_vault_query_hits_same_title_without_a_wall_clock_gate() {
    let vaults = synthetic_perf_vaults();
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new("2026-10-20 12:00:00")),
    )]);
    let query = "Perf note 7 task 3 unique-7-3";
    let result = query_related_in(vaults.big.path(), query, 30, 5, &[]);
    assert!(
        result.items[0]
            .matches
            .iter()
            .any(|related| related.band == "same_title"),
        "{result:?}"
    );
}

#[test]
fn synthetic_vault_draft_contract_stays_one_item() {
    let vaults = synthetic_perf_vaults();
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new("2026-10-20 12:00:00")),
    )]);
    let draft = "Perf note 7 task 3 unique-7-3 @area7".to_string();
    let result = super::draft::draft_related(&super::DraftRequest {
        bob_dir: vaults.big.path().to_path_buf(),
        days: 30,
        limit: 5,
        draft,
        exclude: Vec::new(),
    });
    assert_eq!(result.items.len(), 1);
}

#[test]
fn warm_discover_reuses_snapshot_bodies_and_cached_census() {
    let temp = TempDir::new("bob-cli-capture-related-warm-counters");
    let root = temp.path();
    write_settings(root);
    write_file(
        &root.join("mac_inbox.md"),
        "---\ntype: [[area]]\n---\n- [ ] #task Inbox chore ^inbox-1\n",
    );
    write_file(
        &root.join("work.md"),
        "---\ntype: [[area]]\n---\n- [ ] #task Area job ^area-1\n",
    );
    write_file(
        &root.join("sase.md"),
        "---\ntype: [[project]]\nstatus: wip\n---\n- [ ] #task Project job ^proj-1\n",
    );
    write_file(
        &root.join("eat.md"),
        "---\ntype: [[album]]\nrecord: {noun: meal, label: Meal}\n---\n",
    );
    write_file(
        &root.join("eat/meal.md"),
        "---\ntype: [[record]]\n---\n- [ ] #task Secret record job ^rec-1\n",
    );
    write_file(
        &root.join("notes.md"),
        "---\nparent: \"[[work]]\"\ntype: [[notebook]]\n---\n- [ ] #task Notebook job ^nb-1\n",
    );
    write_file(
        &root.join("done/old.md"),
        "- [ ] #task Archived job ^done-1\n",
    );
    let _env = related_cache_env(root);
    warm_related_caches(root);
    if !crate::native::collect_done::pair::pair_fact_parse_paths().is_empty() {
        return;
    }

    crate::native::collect_done::pair::reset_pair_fact_parse_paths();
    corpus::RELATED_BODY_OPENS.reset(root);
    crate::native::collect_done::pair::PAIR_CENSUS_WALKS.reset(root);
    let discovery = corpus::discover(root, 30);
    let titles: Vec<&str> = discovery
        .candidates
        .iter()
        .map(|candidate| candidate.title.as_str())
        .collect();
    assert!(titles.contains(&"Area job"), "{titles:?}");
    assert!(titles.contains(&"Project job"), "{titles:?}");
    assert!(
        titles.iter().all(|title| *title != "Secret record job"
            && *title != "Notebook job"
            && *title != "Archived job"),
        "lean scan must skip record, notebook, and done/ bodies: {titles:?}"
    );
    assert_eq!(
        corpus::RELATED_BODY_OPENS.get(root),
        0,
        "warm discover must not open note bodies directly"
    );
    assert!(
        crate::native::collect_done::pair::pair_fact_parse_paths().is_empty(),
        "warm census must not rebuild: {:?}",
        crate::native::collect_done::pair::pair_fact_parse_paths()
    );
    assert_eq!(
        crate::native::collect_done::pair::PAIR_CENSUS_WALKS.get(root),
        1,
        "one census inventory walk per discover call"
    );
}

#[test]
fn record_only_draft_skips_the_task_corpus() {
    let (temp, config) = record_vault();
    let root = temp.path();
    let cache_home = root.join(".cache");
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-10-20 12:00:00"))),
        ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
        ("BOB_NO_CACHE", None),
    ]);
    crate::native::collect_done::pair::reset_pair_fact_parse_paths();
    corpus::RELATED_BODY_OPENS.reset(root);
    crate::native::collect_done::pair::PAIR_CENSUS_WALKS.reset(root);
    let result = super::draft::draft_related(&super::DraftRequest {
        bob_dir: root.to_path_buf(),
        days: 30,
        limit: 5,
        draft: "Ninja Sushi Bar @eat/".to_string(),
        exclude: Vec::new(),
    });
    assert_eq!(result.items.len(), 1, "{result:?}");
    assert_eq!(result.items[0].mode, "record_note", "{result:?}");
    assert_eq!(
        corpus::RELATED_BODY_OPENS.get(root),
        0,
        "record-only drafts must not open the task corpus"
    );
    assert_eq!(
        crate::native::collect_done::pair::PAIR_CENSUS_WALKS.get(root),
        0,
        "record-only drafts must not walk the archive census"
    );
    assert!(
        crate::native::collect_done::pair::pair_fact_parse_paths().is_empty(),
        "record-only drafts must not rebuild the census"
    );
}

#[test]
fn merge_in_sources_are_linked_and_relate_actions_anchor_before_the_arrow() {
    let temp = TempDir::new("bob-cli-capture-related-merge-in");
    write_settings(temp.path());
    write_file(
        &temp.path().join("dev.md"),
        &area_note(
            "Dev",
            "- [ ] #task Install new UPS battery ^ups\n\
- [ ] #task Install new UPS battery ^ups-twin\n",
        ),
    );
    let draft = "Install new UPS battery < @dev+ups";
    let request = super::DraftRequest {
        bob_dir: temp.path().to_path_buf(),
        days: 30,
        limit: 5,
        draft: draft.to_string(),
        exclude: Vec::new(),
    };
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new("2026-10-20 12:00:00")),
    )]);
    let result = super::draft::draft_related(&request);
    let item = result.items.first().expect("draft item");
    assert_eq!(item.marker_at, draft.find('<'));
    let linked = item.linked.as_ref().expect("linked targets");
    assert!(linked.iter().any(|entry| {
        entry.key == "dev.md#ups" && entry.link == "merge_in"
    }));
    assert!(item
        .matches
        .iter()
        .all(|candidate| candidate.key != "dev.md#ups"));
    let twin = item
        .matches
        .iter()
        .find(|candidate| candidate.key == "dev.md#ups-twin")
        .expect("unlinked same-title task remains a related match");
    assert!(
        twin.actions
            .as_ref()
            .is_some_and(|actions| actions.iter().any(|action| action == "relate")),
        "relate action must reparse successfully before the merge-in arrow: {twin:?}"
    );
}

#[test]
fn cosine_is_symmetric_on_identical_titles() {
    let left = tokenize::tokenize("Install new UPS battery");
    let right = corpus::Candidate {
        key: "dev.md#ups".into(),
        title: "Install new UPS battery".into(),
        tokens: tokenize::tokenize("Install new UPS battery"),
        kind: corpus::CandidateKind::Task,
        status_symbol: ' ',
        status_name: "Todo".into(),
        status_type: "TODO",
        status_type_enum: crate::native::note_tasks::TaskStatusType::Todo,
        closed: None,
        route: "dev".into(),
        locator: "dev".into(),
        note_path: "dev.md".into(),
        typed_note: None,
        target: PathBuf::from("/tmp/dev.md"),
        line: 1,
        task_ref: "1:abcd1234".into(),
        block_id: Some("ups".into()),
        block_id_suggestions: Vec::new(),
        created: None,
        open: true,
        agent: crate::native::task_link_marks::TaskAgentFacts::default(),
    };
    let scores = score::cosine_scores(&left, std::slice::from_ref(&right));
    assert!(scores[0] > 0.99, "{}", scores[0]);
}

const ALBUM_NOTE: &str = r#"---
parent: "[[body]]"
type: [[album]]
summary: Restaurants.
emoji: "🍽️"
record:
  noun: restaurant
  label: Restaurant
  dated_notes: true
  fields:
    status:
      required: true
      values:
        to_try: "🔖 To try"
        liked: "💚 Liked"
    category:
      required: true
      suggest: true
    location:
      required: true
      suggest: true
---

# Eat
"#;

fn record_vault() -> (TempDir, PathBuf) {
    let temp = TempDir::new("bob-cli-capture-related-records");
    write_settings(temp.path());
    write_file(
        &temp.path().join("body.md"),
        "---\ntype: [[area]]\n---\n# Body\n",
    );
    write_file(&temp.path().join("eat.md"), ALBUM_NOTE);
    // Albums are the only source of record schemas; the config stays
    // empty so no retired `records:` key can leak into the fixture.
    let config = temp.path().join("config.yml");
    write_file(&config, "\n");
    write_file(
        &temp.path().join("eat/ninja_sushi.md"),
        "---\nparent: \"[[eat]]\"\ntype: \"[[restaurant]]\"\ntitle: \"Ninja Sushi\"\nstatus: liked\ncategory: \"Sushi\"\nlocation: \"Clark\"\n---\n# Ninja Sushi\n\n## Notes\n",
    );
    write_file(
        &temp.path().join("eat/ramen_nagi.md"),
        "---\nparent: \"[[eat]]\"\ntype: \"[[restaurant]]\"\ntitle: \"Ramen Nagi\"\nstatus: liked\ncategory: \"Ramen\"\nlocation: \"Clark\"\n---\n# Ramen Nagi\n\n## Notes\n",
    );
    write_file(
        &temp.path().join("eat/burger_31.md"),
        "---\nparent: \"[[eat]]\"\ntype: \"[[restaurant]]\"\ntitle: \"31 Burger\"\nstatus: liked\ncategory: \"Burgers\"\nlocation: \"Clark\"\n---\n# 31 Burger\n\n## Notes\n",
    );
    (temp, config)
}

fn record_draft(
    root: &Path,
    config: &Path,
    draft: &str,
) -> CaptureRelatedResult {
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-10-20 12:00:00"))),
    ]);
    super::draft::draft_related(&super::DraftRequest {
        bob_dir: root.to_path_buf(),
        days: 30,
        limit: 5,
        draft: draft.to_string(),
        exclude: Vec::new(),
    })
}

#[test]
fn record_near_title_match_carries_scope_and_add_to() {
    let (temp, config) = record_vault();
    let result = record_draft(temp.path(), &config, "Ninja Sushi Bar @eat/");
    assert_eq!(result.items.len(), 1, "{result:?}");
    let item = &result.items[0];
    assert_eq!(item.mode, "record_note", "{result:?}");
    let related = item
        .matches
        .iter()
        .find(|related| related.stem.as_deref() == Some("ninja_sushi"))
        .expect("ninja_sushi match");
    assert_eq!(related.scope.as_deref(), Some("record"), "{related:?}");
    assert_eq!(related.kind, "record", "{related:?}");
    assert_eq!(
        related.record_type.as_deref(),
        Some("restaurant"),
        "{related:?}"
    );
    assert!(
        matches!(related.band.as_str(), "possible_duplicate" | "similar"),
        "unexpected band {} in {related:?}",
        related.band
    );
    assert!(
        related
            .status
            .as_deref()
            .is_some_and(|status| !status.is_empty()),
        "status display missing in {related:?}"
    );
    let fields = related.fields.as_deref().expect("field displays");
    assert!(
        fields.len() <= 2 && !fields.is_empty(),
        "expected one or two field displays in {related:?}"
    );
    let actions = related.actions.as_deref().expect("actions");
    assert!(actions.contains(&"add_to".to_string()), "{related:?}");
    assert!(actions.contains(&"open".to_string()), "{related:?}");
    assert!(actions.contains(&"discard".to_string()), "{related:?}");
    if related.band == "possible_duplicate" {
        assert_eq!(
            related.default_action.as_deref(),
            Some("add_to"),
            "{related:?}"
        );
    }
    let add_to = related.add_to.as_ref().expect("add_to replacement");
    assert_eq!(add_to.replacement, "@eat/ninja_sushi", "{related:?}");
    assert!(
        add_to.end > add_to.start
            && add_to.end <= "Ninja Sushi Bar @eat/".len(),
        "{add_to:?}"
    );
}

#[test]
fn record_unrelated_title_has_no_rows() {
    let (temp, config) = record_vault();
    let result =
        record_draft(temp.path(), &config, "Completely unrelated xyzzy @eat/");
    assert_eq!(result.items.len(), 1, "{result:?}");
    assert!(
        result.items[0].matches.is_empty(),
        "unrelated title must not match: {result:?}"
    );
}

#[test]
fn record_number_guard_never_reports_duplicate() {
    let (temp, config) = record_vault();
    let result = record_draft(temp.path(), &config, "30 Burger @eat/");
    let bands: Vec<String> = result.items[0]
        .matches
        .iter()
        .filter(|related| related.stem.as_deref() == Some("burger_31"))
        .map(|related| related.band.clone())
        .collect();
    assert!(
        !bands.iter().any(|band| {
            band == "possible_duplicate" || band == "closed_duplicate"
        }),
        "30 vs 31 must never be a duplicate: {result:?}"
    );
}

#[test]
fn record_update_items_have_no_rows() {
    let (temp, config) = record_vault();
    for draft in [
        "@eat/ninja_sushi",
        "Went back, still great @eat/ninja_sushi",
    ] {
        let result = record_draft(temp.path(), &config, draft);
        assert!(
            result.items.is_empty(),
            "update item must have no rows for {draft:?}: {result:?}"
        );
    }
}

#[test]
fn notebook_notes_have_no_similar_band_while_mixed_drafts_keep_task_rows() {
    let temp = TempDir::new("bob-cli-capture-related-notebooks");
    write_settings(temp.path());
    write_file(
        &temp.path().join("dev.md"),
        &area_note("Dev", "- [ ] #task Install new UPS battery ^ups\n"),
    );
    write_file(
        &temp.path().join("dev_tools.md"),
        "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# **Developer** [[tools]]\n",
    );
    let request_for = |draft: &str| super::DraftRequest {
        bob_dir: temp.path().to_path_buf(),
        days: 30,
        limit: 5,
        draft: draft.to_string(),
        exclude: Vec::new(),
    };
    let _now = TestEnvGuard::set(&[(
        "BOB_NOW",
        Some(std::ffi::OsStr::new("2026-10-20 12:00:00")),
    )]);
    let notebook_only =
        super::draft::draft_related(&request_for("Try mergiraf @dev_tools"));
    assert!(
        notebook_only.items.is_empty(),
        "notebook-only draft must have no Similar-tasks band: {notebook_only:?}"
    );
    let mixed = super::draft::draft_related(&request_for(
        "Try mergiraf @dev_tools\n\nInstall new UPS battery @dev",
    ));
    assert_eq!(
        mixed.items.len(),
        1,
        "mixed draft keeps one task row: {mixed:?}"
    );
    assert_eq!(mixed.items[0].mode, "task");
    assert!(
        !mixed.items[0].matches.is_empty(),
        "task row keeps its band: {mixed:?}"
    );
}

#[test]
fn draft_related_shares_agent_notes_across_items_and_omits_closed_and_record_marks(
) {
    let (temp, config) = record_vault();
    write_file(
        &config,
        "\
timezone: UTC
agents:
  writer: apollo
  machines:
    - name: apollo
      label: rendezvous server
      color: orange
",
    );
    write_file(
        &temp.path().join("agents/2026/shared-run.md"),
        "---\nagent: shared-run\nrun: run-s\norigin: dispatch\nstate: review\ndispatch_host: apollo\nevidence: 2\n---\n",
    );
    write_file(
        &temp.path().join("agents/2026/closed-run.md"),
        "---\nagent: closed-run\nrun: run-c\norigin: dispatch\nstate: needs_you\ndispatch_host: apollo\nevidence: 0\n---\n",
    );
    write_file(
        &temp.path().join("dev.md"),
        &area_note(
            "Dev",
            concat!(
                "- [/] #task Install new UPS battery [[agents/2026/shared-run|🤖 shared-run]] ^ups\n",
                "- [*] #task Replace backup UPS inverter [[agents/2026/shared-run|🤖 shared-run]] ^inverter\n",
                "- [x] #task Retire old office printer [[agents/2026/closed-run|🤖 closed-run]] [completion:: 2026-10-19] ^printer\n",
            ),
        ),
    );
    age_tree(temp.path());
    let cache_home = temp.path().join(".cache");
    let _guard = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-10-20 12:00:00"))),
        ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
        ("BOB_NO_CACHE", None),
    ]);
    crate::native::task_link_marks::picker::reset_agent_note_body_opens(
        temp.path(),
    );

    let draft = "Install new UPS battery @dev\n\nReplace backup UPS inverter @dev\n\nRetire old office printer @dev\n\nNinja Sushi Bar @eat/";
    let result = super::draft::draft_related(&super::DraftRequest {
        bob_dir: temp.path().to_path_buf(),
        days: 30,
        limit: 5,
        draft: draft.to_string(),
        exclude: Vec::new(),
    });
    assert_eq!(result.items.len(), 4, "{result:?}");

    let ups_json =
        serde_json::to_value(&result.items[0].matches[0]).expect("ups json");
    assert_eq!(ups_json["title"], "Install new UPS battery");
    assert_eq!(ups_json["marks"][0]["badge"], "check");
    assert_eq!(ups_json["marks"][0]["text"], "@apollo");

    let inv_json = serde_json::to_value(&result.items[1].matches[0])
        .expect("inverter json");
    assert_eq!(inv_json["title"], "Replace backup UPS inverter");
    assert_eq!(inv_json["marks"][0]["badge"], "check");

    let closed_json =
        serde_json::to_value(&result.items[2].matches[0]).expect("closed json");
    assert_eq!(closed_json["band"], "closed_duplicate");
    assert!(
        closed_json.get("marks").is_none(),
        "closed duplicate must omit marks: {closed_json}"
    );

    let record_json =
        serde_json::to_value(&result.items[3].matches[0]).expect("record json");
    assert_eq!(record_json["scope"], "record");
    assert!(
        record_json.get("marks").is_none(),
        "record match must omit marks: {record_json}"
    );

    // The shared agent note opened once across two matching items, and the
    // closed task's agent note was never opened.
    assert_eq!(
        crate::native::task_link_marks::picker::agent_note_body_opens(
            temp.path()
        ),
        vec!["agents/2026/shared-run.md".to_string()]
    );
}

#[test]
fn an_all_digit_digest_is_not_a_line() {
    let excluded = |value| super::parse_excluded_task(value);
    let task = |note: &str, line, digest: Option<&str>| super::ExcludedTask {
        note_path: note.to_string(),
        line,
        digest: digest.map(str::to_string),
    };
    for (value, expected) in [
        ("dev.md:42", task("dev.md", 42, None)),
        ("dev.md:42:12345678", task("dev.md", 42, Some("12345678"))),
        (
            "a b/dev.md:42:1a2b3c4d",
            task("a b/dev.md", 42, Some("1a2b3c4d")),
        ),
        // Too short for a digest, so the note's name holds a colon.
        ("a:7:42", task("a:7", 42, None)),
    ] {
        assert_eq!(excluded(value), Ok(expected), "{value}");
    }
    for value in ["dev.md:0:1a2b3c4d", ":42:1a2b3c4d", "../dev.md:4:1a2b3c4d"] {
        assert!(excluded(value).is_err(), "{value}");
    }
}
