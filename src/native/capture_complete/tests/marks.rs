use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;

use super::{
    super::{
        engine::{build_result_for, CompleteRequest},
        model::GotoScope,
    },
    write_file, TempDir,
};
use crate::native::{
    capture_dependency_tasks::DEPENDENCY_TASK_NAMESPACE,
    capture_link_tasks::LINK_TASK_FALLBACK_READS,
    capture_related::{
        draft_related_json_for_test, query_related_json_for_test,
        related_body_opens_get, related_body_opens_reset,
    },
    env::TestEnvGuard,
    ob,
    task_link_marks::picker::{
        agent_note_body_opens, reset_agent_note_body_opens,
        AGENT_NOTE_NAMESPACE,
    },
    vault_cache,
};

const NOW_FRESH: &str = "2026-11-02 09:30:00";
const NOW_CHECKING: &str = "2026-11-02 09:50:00";

const CONFIG_DEFAULT: &str = "\
timezone: UTC
agents:
  writer: apollo
  machines:
    - name: apollo
      label: rendezvous server
      color: orange
    - name: athena
      label: home server
      color: blue
";

const CONFIG_UPDATED: &str = "\
timezone: UTC
agents:
  writer: athena
  machines:
    - name: apollo
      label: rendezvous server
      color: green
    - name: athena
      label: home server
      color: blue
";

struct MarksFixture {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
    day_file: PathBuf,
    cache_home: PathBuf,
}

impl MarksFixture {
    fn new(prefix: &str) -> Self {
        let temp = TempDir::new(prefix);
        let vault = temp.path().join("vault");
        let config = temp.path().join("config.yml");
        let cache_home = temp.path().join("cache");
        let day_file = vault.join("2026/20261102.md");

        write_full_settings(&vault);
        write_file(&config, CONFIG_DEFAULT);

        write_file(
            &vault.join("agents/2026/sase-281.md"),
            concat!(
                "---\n",
                "agent: sase-281\n",
                "run: run-281\n",
                "origin: dispatch\n",
                "state: running\n",
                "dispatch_host: apollo\n",
                "state_since: 2026-11-02T09:10:00Z\n",
                "observed_at: 2026-11-02T09:20:00Z\n",
                "evidence: 0\n",
                "---\n",
            ),
        );
        write_file(
            &vault.join("agents/2026/sase-282.md"),
            concat!(
                "---\n",
                "agent: sase-282\n",
                "run: run-282\n",
                "origin: dispatch\n",
                "state: needs_you\n",
                "dispatch_host: athena\n",
                "reason: waiting on schema decision\n",
                "state_since: 2026-11-02T09:12:00Z\n",
                "evidence: 0\n",
                "---\n",
            ),
        );
        write_file(
            &vault.join("agents/2026/sase-closed.md"),
            concat!(
                "---\n",
                "agent: sase-closed\n",
                "run: run-closed\n",
                "origin: dispatch\n",
                "state: needs_you\n",
                "dispatch_host: apollo\n",
                "evidence: 0\n",
                "---\n",
            ),
        );

        write_file(&vault.join("mac_inbox.md"), "---\ntype: [[area]]\n---\n");
        write_file(
            &vault.join("work.md"),
            concat!(
                "---\n",
                "type: [[area]]\n",
                "done_tasks: \"[[done/work_done]]\"\n",
                "---\n",
                "## Tasks\n",
                "- [/] #task Fix parser [[agents/2026/sase-281|🤖 sase-281]] ^fix\n",
                "- [*] #task Fix parser follow-up [[agents/2026/sase-281|🤖 sase-281]] ^fix-peer\n",
                "- [*] #task Ship schema [[agents/2026/sase-282|🤖 sase-282]] ^schema\n",
                "- [ ] #task Armed default task #agent ^armed\n",
                "- [?] #task Blocked armed task #agent ^blocked-armed\n",
                "\t```sase @athena\n",
                "\tGo.\n",
                "\t```\n",
                "- [ ] #task Unknown machine task #agent ^unknown-mach\n",
                "\t```sase @mars\n",
                "\tGo.\n",
                "\t```\n",
                "- [ ] #task Broken recipe task #agent ^broken-recipe\n",
                "\t```sase @apollo @athena\n",
                "\tGo.\n",
                "\t```\n",
                "- [ ] #task Plain task ^plain\n",
                "- [x] #task Closed linked task [[agents/2026/sase-closed|🤖 sase-closed]] [completion:: 2026-11-01] ^done-task\n",
                "- [-] #task Cancelled linked task [[agents/2026/sase-closed|🤖 sase-closed]] [cancelled:: 2026-11-01] ^drop-task\n",
            ),
        );
        write_file(
            &vault.join("done/work_done.md"),
            concat!(
                "---\n",
                "parent: \"[[work]]\"\n",
                "---\n",
                "- [x] #task Archived linked task [[agents/2026/sase-closed|🤖 sase-closed]] [completion:: 2026-10-25] ^arch-task\n",
            ),
        );
        write_file(
            &day_file,
            "## Pomodoros\n- [ ] (0900-0930) — FIX\n\t- [[work#^fix]]\n",
        );

        age_tree(&vault, 10);

        Self {
            _temp: temp,
            vault,
            config,
            day_file,
            cache_home,
        }
    }

    fn env_guard(&self, now: &str, no_cache: bool) -> TestEnvGuard {
        let no_cache_val = no_cache.then_some(OsStr::new("1"));
        TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(self.config.as_os_str())),
            ("BOB_DAY_FILE", Some(self.day_file.as_os_str())),
            ("BOB_NOW", Some(OsStr::new(now))),
            ("XDG_CACHE_HOME", Some(self.cache_home.as_os_str())),
            ("BOB_NO_CACHE", no_cache_val),
        ])
    }

    fn complete(&self, raw: &str, cursor: usize) -> Value {
        self.complete_with(raw, cursor, None, false, false, false, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn complete_with(
        &self,
        raw: &str,
        cursor: usize,
        goto: Option<GotoScope>,
        open_first: bool,
        closed_tasks: bool,
        links_only: bool,
        task_links: bool,
    ) -> Value {
        let result = build_result_for(&CompleteRequest {
            bob_dir: &self.vault,
            raw_text: raw,
            cursor,
            all_tasks: false,
            archived_notes: false,
            closed_tasks,
            goto,
            open_first,
            links_only,
            next_missing_field: false,
            record_field: None,
            source_note: None,
            task_links,
            draft_candidates: false,
            draft_splices_allowed: false,
        })
        .expect("build completion result");
        serde_json::to_value(result).expect("serialize completion result")
    }
}

fn write_full_settings(root: &Path) {
    write_file(
        &root.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Ready","type":"TODO"},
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

fn age_file(path: &Path, secs: u64) {
    let old = SystemTime::now() - Duration::from_secs(secs);
    fs::File::open(path)
        .unwrap_or_else(|error| panic!("open {}: {error}", path.display()))
        .set_times(fs::FileTimes::new().set_modified(old))
        .unwrap_or_else(|error| panic!("age {}: {error}", path.display()));
}

fn age_tree(root: &Path, secs: u64) {
    fn walk(dir: &Path, secs: u64) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, secs);
            } else if path.extension().and_then(OsStr::to_str) == Some("md") {
                age_file(&path, secs);
            }
        }
    }
    walk(root, secs);
}

fn candidate_by_id<'a>(json: &'a Value, id: &str) -> &'a Value {
    json["candidates"]
        .as_array()
        .expect("candidates array")
        .iter()
        .find(|row| row["block_id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("missing candidate ^{id} in {json}"))
}

fn assert_running_mark_with_text(row: &Value, expected_text: &str) {
    assert_eq!(row["text"], expected_text, "{row}");
    let marks = row["marks"].as_array().expect("marks array");
    assert_eq!(marks.len(), 1, "{row}");
    let mark = &marks[0];
    assert_eq!(mark["kind"], "agent");
    assert_eq!(mark["place"], "after");
    assert_eq!(mark["order"], 40);
    assert_eq!(mark["glyph"], "robot");
    assert_eq!(mark["badge"], "dot");
    assert_eq!(mark["text"], "@apollo");
    assert_eq!(mark["hue"], "orange");
    assert_eq!(mark["then"]["badge"], "dashed");
    assert_eq!(mark["then"]["at"], "2026-11-02T09:45:00.001+00:00");
}

fn assert_running_fix_mark(row: &Value) {
    assert_running_mark_with_text(row, "Fix parser");
}

fn assert_needs_you_schema_mark(row: &Value) {
    assert_eq!(row["text"], "Ship schema", "{row}");
    let marks = row["marks"].as_array().expect("marks array on ^schema");
    assert_eq!(marks.len(), 1, "{row}");
    let mark = &marks[0];
    assert_eq!(mark["kind"], "agent");
    assert_eq!(mark["glyph"], "robot");
    assert_eq!(mark["badge"], "ask");
    assert_eq!(mark["tone"], "accent");
    assert_eq!(mark["style"], "pill");
    assert_eq!(mark["text"], "@athena");
    assert_eq!(mark["hue"], "blue");
    assert!(
        mark["label"]
            .as_str()
            .unwrap()
            .contains("waiting on schema decision"),
        "{mark}"
    );
}

fn assert_armed_rows(json: &Value) {
    let armed = candidate_by_id(json, "armed");
    let mark = &armed["marks"][0];
    assert_eq!(mark["kind"], "agent");
    assert!(mark.get("glyph").is_none());
    assert_eq!(mark["text"], "@apollo");
    assert_eq!(mark["hue"], "orange");
    assert!(
        mark["label"]
            .as_str()
            .unwrap()
            .contains("will run on apollo (default machine)"),
        "{mark}"
    );

    let blocked = candidate_by_id(json, "blocked-armed");
    let bmark = &blocked["marks"][0];
    assert_eq!(bmark["text"], "@athena");
    assert_eq!(bmark["hue"], "blue");
    assert!(
        bmark["label"]
            .as_str()
            .unwrap()
            .contains("will run on athena once unblocked"),
        "{bmark}"
    );

    let unknown = candidate_by_id(json, "unknown-mach");
    let umark = &unknown["marks"][0];
    assert_eq!(umark["text"], "@mars");
    assert_eq!(umark["text_warning"], true);
    assert!(umark.get("hue").is_none());

    let broken = candidate_by_id(json, "broken-recipe");
    assert!(
        broken.get("marks").is_none(),
        "invalid SASE block must suppress armed mark: {broken}"
    );

    let plain = candidate_by_id(json, "plain");
    assert!(
        plain.get("marks").is_none(),
        "unmarked row must omit marks key: {plain}"
    );
}

fn cache_file_for(cache_home: &Path, namespace: &str) -> Option<PathBuf> {
    let root = cache_home.join("bob-cli/vault-cache");
    for entry in fs::read_dir(root).ok()?.flatten() {
        let candidate = entry.path().join(format!("{namespace}.json"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Ensure a cache namespace has persisted on disk before asserting warm-hit
/// counters. Parallel lib tests can transiently contend on `CACHE_WRITE_STATE`
/// via `try_lock`, which legitimately skips persistence on that single call.
fn ensure_cache_ready(
    cache_home: &Path,
    namespace: &str,
    mut ready: impl FnMut(&Path) -> bool,
    mut warm: impl FnMut(),
) -> bool {
    let mut retried = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if cache_file_for(cache_home, namespace)
            .as_deref()
            .is_some_and(&mut ready)
        {
            return retried;
        }
        assert!(
            Instant::now() < deadline,
            "cache namespace {namespace} did not persist within 5s"
        );
        std::thread::sleep(Duration::from_millis(10));
        warm();
        retried = true;
    }
}

#[test]
fn all_capture_complete_task_pickers_attach_agent_marks_and_strip_links() {
    let fixture = MarksFixture::new("bob-cli-picker-marks-all-surfaces");
    let _env = fixture.env_guard(NOW_FRESH, false);
    reset_agent_note_body_opens(&fixture.vault);

    // 1. task_link (`:`)
    let link = fixture.complete(":", 1);
    assert_eq!(link["context"], "task_link");
    assert_running_fix_mark(candidate_by_id(&link, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&link, "schema"));
    assert_armed_rows(&link);

    // 2. pomodoro_block_id (`@work:` link intent)
    let scoped_link = fixture.complete("@work:", 6);
    assert_eq!(scoped_link["context"], "pomodoro_block_id");
    assert_running_fix_mark(candidate_by_id(&scoped_link, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&scoped_link, "schema"));
    assert_armed_rows(&scoped_link);

    // 3. active_task (`^`)
    let active = fixture.complete("^", 1);
    assert_eq!(active["context"], "active_task");
    assert_running_fix_mark(candidate_by_id(&active, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&active, "schema"));

    // 4. task_complete (`!`)
    let complete = fixture.complete("!", 1);
    assert_eq!(complete["context"], "task_complete");
    assert_running_fix_mark(candidate_by_id(&complete, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&complete, "schema"));
    assert_armed_rows(&complete);

    // 5. task_dependency (`&`, `-O`, and `-C`)
    let dep_raw = "Follow up &";
    let dep = fixture.complete(dep_raw, dep_raw.len());
    assert_eq!(dep["context"], "task_dependency");
    assert_running_fix_mark(candidate_by_id(&dep, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&dep, "schema"));
    assert_armed_rows(&dep);
    for closed_id in ["done-task", "drop-task", "arch-task"] {
        let row = candidate_by_id(&dep, closed_id);
        assert!(
            row.get("marks").is_none(),
            "closed row must omit marks: {row}"
        );
        assert!(
            !row["text"].as_str().unwrap().contains("sase-closed"),
            "closed row title still strips agent link: {row}"
        );
    }
    let dep_open = fixture.complete_with(
        dep_raw,
        dep_raw.len(),
        None,
        true,
        false,
        false,
        false,
    );
    assert_running_fix_mark(candidate_by_id(&dep_open, "fix"));
    let dep_closed = fixture.complete_with(
        dep_raw,
        dep_raw.len(),
        None,
        false,
        true,
        false,
        false,
    );
    for row in dep_closed["candidates"].as_array().unwrap() {
        assert!(row.get("marks").is_none(), "closed -C row: {row}");
    }

    // 6. blocked_task (`*`)
    let blocked_raw = "Follow up *";
    let blocked = fixture.complete(blocked_raw, blocked_raw.len());
    assert_eq!(blocked["context"], "blocked_task");
    assert_running_fix_mark(candidate_by_id(&blocked, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&blocked, "schema"));
    assert_armed_rows(&blocked);

    // 7. relation_to (`~`, `-O`, `-C`) and relation_from (`~~`, `-O`, `-C`)
    for (raw, expected_ctx) in [
        ("Follow up ~", "relation_to"),
        ("Follow up ~~", "relation_from"),
    ] {
        let rel = fixture.complete(raw, raw.len());
        assert_eq!(rel["context"], expected_ctx);
        assert_running_fix_mark(candidate_by_id(&rel, "fix"));
        assert_needs_you_schema_mark(candidate_by_id(&rel, "schema"));
        assert_armed_rows(&rel);
        if expected_ctx == "relation_to" {
            for closed_id in ["done-task", "drop-task", "arch-task"] {
                assert!(candidate_by_id(&rel, closed_id)
                    .get("marks")
                    .is_none());
            }
        } else {
            // Flagless `~~` omits editable living closed rows (they appear
            // under `-C`) and keeps archived read-only rows disabled.
            assert!(candidate_by_id(&rel, "arch-task").get("marks").is_none());
        }
        let rel_open = fixture.complete_with(
            raw,
            raw.len(),
            None,
            true,
            false,
            false,
            false,
        );
        assert_running_fix_mark(candidate_by_id(&rel_open, "fix"));
        let rel_closed = fixture.complete_with(
            raw,
            raw.len(),
            None,
            false,
            true,
            false,
            false,
        );
        for closed_id in ["done-task", "drop-task"] {
            assert!(
                candidate_by_id(&rel_closed, closed_id)
                    .get("marks")
                    .is_none(),
                "closed -C {expected_ctx} row {closed_id} must omit marks"
            );
        }
        for row in rel_closed["candidates"].as_array().unwrap() {
            assert!(row.get("marks").is_none(), "closed relation row: {row}");
        }
    }

    // 8. wikilink_task (`((` draft AND `-L -T` prose, `-O`, `-C`)
    let wl_raw = "See ((";
    let wl = fixture.complete(wl_raw, wl_raw.len());
    assert_eq!(wl["context"], "wikilink_task");
    assert_running_fix_mark(candidate_by_id(&wl, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&wl, "schema"));
    assert_armed_rows(&wl);
    assert!(candidate_by_id(&wl, "done-task").get("marks").is_none());
    let wl_prose =
        fixture.complete_with("Prose ((", 8, None, true, false, true, true);
    assert_eq!(wl_prose["context"], "wikilink_task");
    assert_running_fix_mark(candidate_by_id(&wl_prose, "fix"));
    let wl_closed = fixture.complete_with(
        wl_raw,
        wl_raw.len(),
        None,
        false,
        true,
        false,
        false,
    );
    for row in wl_closed["candidates"].as_array().unwrap() {
        assert!(row.get("marks").is_none(), "closed wikilink row: {row}");
    }

    // 9. task_parent (`+`) and note-scoped task (`@work+`)
    let parent = fixture.complete("+", 1);
    assert_eq!(parent["context"], "task_parent");
    assert_running_fix_mark(candidate_by_id(&parent, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&parent, "schema"));
    assert_armed_rows(&parent);

    let scoped_parent = fixture.complete("@work+", 6);
    assert_eq!(scoped_parent["context"], "task");
    assert_running_fix_mark(candidate_by_id(&scoped_parent, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&scoped_parent, "schema"));
    assert_armed_rows(&scoped_parent);

    // 10. project_task_move (`- ^`)
    let move_raw = "New project @work^sub@\n- ^";
    let move_res = fixture.complete(move_raw, move_raw.len());
    assert_eq!(move_res["context"], "project_task_move");
    assert_running_fix_mark(candidate_by_id(&move_res, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&move_res, "schema"));
    assert_armed_rows(&move_res);

    // 11. task_goto (`--goto tasks` open and `-C` closed)
    let goto_open = fixture.complete_with(
        "",
        0,
        Some(GotoScope::Tasks),
        false,
        false,
        false,
        false,
    );
    assert_eq!(goto_open["context"], "task_goto");
    assert_running_fix_mark(candidate_by_id(&goto_open, "fix"));
    assert_needs_you_schema_mark(candidate_by_id(&goto_open, "schema"));
    assert_armed_rows(&goto_open);

    let goto_closed = fixture.complete_with(
        "",
        0,
        Some(GotoScope::Tasks),
        false,
        true,
        false,
        false,
    );
    assert_eq!(goto_closed["context"], "task_goto");
    for row in goto_closed["candidates"].as_array().unwrap() {
        assert!(row.get("marks").is_none(), "closed goto row: {row}");
    }

    // 12. Scoped `@work^` (`block_id.goto.rows`)
    let caret_goto = fixture.complete("@work^", 6);
    assert_eq!(caret_goto["context"], "task_block_id");
    let goto_rows = caret_goto["block_id"]["goto"]["rows"]
        .as_array()
        .expect("block_id.goto.rows");
    let goto_by_id = |id: &str| {
        goto_rows
            .iter()
            .find(|row| row["block_id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("missing goto row ^{id}"))
    };
    assert_running_fix_mark(goto_by_id("fix"));
    assert_needs_you_schema_mark(goto_by_id("schema"));
    assert!(goto_by_id("plain").get("marks").is_none());
    assert!(goto_by_id("done-task").get("marks").is_none());
    assert!(goto_by_id("arch-task").get("marks").is_none());
    assert_eq!(goto_by_id("arch-task")["archived"], true);

    // Closed/archived rows keep their `agent_ids` while omitting `marks`.
    assert_eq!(
        goto_by_id("done-task")["agent_ids"],
        serde_json::json!(["sase-closed"])
    );
    assert_eq!(
        goto_by_id("arch-task")["agent_ids"],
        serde_json::json!(["sase-closed"])
    );
}

#[test]
fn stripping_agent_links_preserves_search_ranking_identity_and_replacements() {
    let fixture = MarksFixture::new("bob-cli-picker-marks-search-preserved");
    let _env = fixture.env_guard(NOW_FRESH, false);

    // Searching by the agent link's name (`sase-281`) must still match `^fix`
    // and `^fix-peer`, while the displayed `text` omits the agent link and
    // keeps `block_id`, `ref`, and `replacement` intact.
    let queries: &[(&str, Option<GotoScope>, &str)] = &[
        (":sase-281", None, "@work:fix"),
        ("^sase-281", None, "work:fix"),
        ("!sase-281", None, "!work:fix"),
        ("Follow up &sase-281", None, "&work:fix"),
        ("Follow up *sase-281", None, "*work:fix"),
        ("Follow up ~sase-281", None, "~work:fix"),
        ("Follow up ~~sase-281", None, "~~work:fix"),
        ("See ((sase-281", None, "[[work#^fix]]"),
        ("+sase-281", None, "@work+fix"),
        ("@work+sase-281", None, "fix"),
        ("New prj @work^sub@\n- ^sase-281", None, "fix"),
        ("sase-281", Some(GotoScope::Tasks), ""),
    ];

    for &(raw, goto, expected_replacement) in queries {
        let json = fixture.complete_with(
            raw,
            raw.len(),
            goto,
            false,
            false,
            false,
            false,
        );
        let ids: Vec<&str> = json["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .filter_map(|row| row["block_id"].as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["fix", "fix-peer"],
            "query {raw:?} should preserve agent-link search & ranking order"
        );
        let fix = &json["candidates"][0];
        assert_eq!(fix["text"], "Fix parser", "query {raw:?}: {fix}");
        assert_eq!(
            fix["agent_ids"],
            serde_json::json!(["sase-281"]),
            "query {raw:?}: {fix}"
        );
        assert_eq!(
            fix["replacement"], expected_replacement,
            "query {raw:?}: {fix}"
        );
        if let Some(line) = fix.get("line") {
            assert_eq!(line, 6, "query {raw:?}: {fix}");
        }
        assert!(
            fix["ref"].as_str().is_some_and(|r| r.starts_with("6:")),
            "query {raw:?}: {fix}"
        );
        assert_running_fix_mark(fix);
    }
}

#[test]
fn warm_cache_opens_zero_agent_notes_and_edit_refreshes_complete_and_related() {
    let fixture = MarksFixture::new("bob-cli-picker-marks-cache-freshness");
    let _env = fixture.env_guard(NOW_FRESH, false);

    // Cold pass: shared agent note `sase-281` is referenced by TWO open tasks
    // (`^fix` and `^fix-peer`) and must be opened at most once.
    reset_agent_note_body_opens(&fixture.vault);
    let cold_colon = fixture.complete(":", 1);
    let colon_opens = agent_note_body_opens(&fixture.vault);
    assert_eq!(
        colon_opens
            .iter()
            .filter(|path| path.as_str() == "agents/2026/sase-281.md")
            .count(),
        1,
        "shared agent note should be opened once within one picker call: {colon_opens:?}"
    );
    let retried_cold_agent = ensure_cache_ready(
        &fixture.cache_home,
        AGENT_NOTE_NAMESPACE,
        |_| true,
        || {
            let _ = fixture.complete(":", 1);
        },
    );
    let cold_dep = fixture.complete("Task &", 6);
    let cold_rel = draft_related_json_for_test(
        &fixture.vault,
        "Fix parser @work",
        NOW_FRESH,
    );
    assert_running_fix_mark(candidate_by_id(&cold_colon, "fix"));
    assert_running_mark_with_text(
        candidate_by_id(&cold_colon, "fix-peer"),
        "Fix parser follow-up",
    );
    assert_running_fix_mark(candidate_by_id(&cold_dep, "fix"));
    let cold_rel_fix = cold_rel["items"][0]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["block_id"] == "fix")
        .expect("related match for ^fix");
    assert_eq!(cold_rel_fix["title"], "Fix parser");
    assert_eq!(cold_rel_fix["marks"][0]["badge"], "dot");

    let cold_opens = agent_note_body_opens(&fixture.vault);
    if !retried_cold_agent {
        assert_eq!(
            cold_opens
                .iter()
                .filter(|path| path.as_str() == "agents/2026/sase-281.md")
                .count(),
            1,
            "shared agent note should stay at one open across cold pass: {cold_opens:?}"
        );
    }
    ensure_cache_ready(
        &fixture.cache_home,
        DEPENDENCY_TASK_NAMESPACE,
        |_| true,
        || {
            let _ = fixture.complete("Task &", 6);
        },
    );

    // Warm pass: zero agent-note body opens, zero fallback note reads,
    // zero dependency-task-facts re-parses, zero living-note related opens
    // (only the in-window archive `done/work_done.md` is read once per
    // `capture_related` call).
    reset_agent_note_body_opens(&fixture.vault);
    LINK_TASK_FALLBACK_READS.reset(&fixture.vault);
    related_body_opens_reset(&fixture.vault);
    vault_cache::reset_namespace_body_opens(
        &fixture.vault,
        DEPENDENCY_TASK_NAMESPACE,
    );

    let _ = fixture.complete(":", 1);
    let _ = fixture.complete("^", 1);
    let _ = fixture.complete("!", 1);
    let _ = fixture.complete("Task &", 6);
    let _ = fixture.complete("Task *", 6);
    let _ = fixture.complete("Task ~", 6);
    let _ = fixture.complete("See ((", 6);
    let _ = fixture.complete("+", 1);
    let _ = fixture.complete("@work+", 6);
    let _ = fixture.complete("@work:", 6);
    let _ = fixture.complete("@work^", 6);
    let _ = fixture.complete_with(
        "",
        0,
        Some(GotoScope::Tasks),
        false,
        false,
        false,
        false,
    );
    let _ = draft_related_json_for_test(
        &fixture.vault,
        "Fix parser @work",
        NOW_FRESH,
    );
    assert_eq!(
        related_body_opens_get(&fixture.vault),
        1,
        "draft related must reuse warm snapshot for living notes and only open the in-window archive"
    );
    let _ =
        query_related_json_for_test(&fixture.vault, "Fix parser", NOW_FRESH);

    assert!(
        agent_note_body_opens(&fixture.vault).is_empty(),
        "warm pass must open 0 agent notes, got {:?}",
        agent_note_body_opens(&fixture.vault)
    );
    assert_eq!(LINK_TASK_FALLBACK_READS.get(&fixture.vault), 0);
    assert_eq!(
        related_body_opens_get(&fixture.vault),
        2,
        "query related must reuse warm snapshot for living notes and only open the in-window archive"
    );
    assert!(
        vault_cache::namespace_body_opens(
            &fixture.vault,
            DEPENDENCY_TASK_NAMESPACE
        )
        .is_empty(),
        "warm pass must not re-read dependency-task-facts notes"
    );

    // Change ONLY `agents/2026/sase-281.md` (running -> review); leave
    // `work.md` and `sase-282.md` completely untouched.
    let agent_path = fixture.vault.join("agents/2026/sase-281.md");
    write_file(
        &agent_path,
        concat!(
            "---\n",
            "agent: sase-281\n",
            "run: run-281\n",
            "origin: dispatch\n",
            "state: review\n",
            "dispatch_host: apollo\n",
            "state_since: 2026-11-02T09:29:00Z\n",
            "evidence: 3\n",
            "---\n",
        ),
    );
    age_file(&agent_path, 6);

    reset_agent_note_body_opens(&fixture.vault);
    let refreshed_colon = fixture.complete(":", 1);
    assert_eq!(
        agent_note_body_opens(&fixture.vault),
        vec!["agents/2026/sase-281.md".to_string()],
        "changed agent note must open once on refresh"
    );
    let retried_refresh = ensure_cache_ready(
        &fixture.cache_home,
        AGENT_NOTE_NAMESPACE,
        |path| {
            fs::read_to_string(path)
                .ok()
                .is_some_and(|text| text.contains("\"review\""))
        },
        || {
            let _ = fixture.complete(":", 1);
        },
    );
    if retried_refresh {
        reset_agent_note_body_opens(&fixture.vault);
    }
    let refreshed_dep = fixture.complete("Task &", 6);
    let refreshed_related = draft_related_json_for_test(
        &fixture.vault,
        "Fix parser @work",
        NOW_FRESH,
    );
    let refreshed_query =
        query_related_json_for_test(&fixture.vault, "Fix parser", NOW_FRESH);

    for (label, row) in [
        ("complete :", candidate_by_id(&refreshed_colon, "fix")),
        (
            "complete : peer",
            candidate_by_id(&refreshed_colon, "fix-peer"),
        ),
        ("complete &", candidate_by_id(&refreshed_dep, "fix")),
    ] {
        assert_eq!(row["marks"][0]["badge"], "check", "{label}: {row}");
        assert_eq!(row["marks"][0]["tone"], "good", "{label}: {row}");
        assert!(
            row["marks"][0]["label"]
                .as_str()
                .unwrap()
                .contains("3 evidence items"),
            "{label}: {row}"
        );
    }
    let rel_fix = refreshed_related["items"][0]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["block_id"] == "fix")
        .expect("refreshed draft related ^fix");
    assert_eq!(rel_fix["marks"][0]["badge"], "check", "{rel_fix}");
    assert_eq!(rel_fix["marks"][0]["tone"], "good", "{rel_fix}");
    let query_fix = refreshed_query["items"][0]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["block_id"] == "fix")
        .expect("refreshed query related ^fix");
    assert_eq!(query_fix["marks"][0]["badge"], "check", "{query_fix}");
    assert_eq!(query_fix["marks"][0]["tone"], "good", "{query_fix}");

    // At most 1 open for the single changed note, and 0 for untouched notes.
    let expected_refresh_opens = if retried_refresh {
        Vec::new()
    } else {
        vec!["agents/2026/sase-281.md".to_string()]
    };
    assert_eq!(
        agent_note_body_opens(&fixture.vault),
        expected_refresh_opens
    );
}

#[test]
fn response_time_clock_and_machine_config_updates_reopen_zero_agent_notes() {
    let fixture = MarksFixture::new("bob-cli-picker-marks-response-time");
    {
        let _env = fixture.env_guard(NOW_FRESH, false);
        let warm = fixture.complete(":", 1);
        assert_eq!(candidate_by_id(&warm, "fix")["marks"][0]["badge"], "dot");
        assert!(candidate_by_id(&warm, "fix")["marks"][0]
            .get("then")
            .is_some());
        ensure_cache_ready(
            &fixture.cache_home,
            AGENT_NOTE_NAMESPACE,
            |_| true,
            || {
                let _ = fixture.complete(":", 1);
            },
        );
    }

    // Advance BOB_NOW past `observed_at + 25m + 1ms`: Running -> Checking
    // without reopening any agent note.
    reset_agent_note_body_opens(&fixture.vault);
    {
        let _env = fixture.env_guard(NOW_CHECKING, false);
        let later = fixture.complete(":", 1);
        let fix_mark = &candidate_by_id(&later, "fix")["marks"][0];
        assert_eq!(fix_mark["badge"], "dashed", "{fix_mark}");
        assert!(fix_mark.get("then").is_none(), "{fix_mark}");
        assert!(
            fix_mark["label"].as_str().unwrap().contains("Checking"),
            "{fix_mark}"
        );
        let rel_later = draft_related_json_for_test(
            &fixture.vault,
            "Fix parser @work",
            NOW_CHECKING,
        );
        let rel_fix = rel_later["items"][0]["matches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["block_id"] == "fix")
            .unwrap();
        assert_eq!(rel_fix["marks"][0]["badge"], "dashed");
    }
    assert!(
        agent_note_body_opens(&fixture.vault).is_empty(),
        "clock shift must reopen 0 agent notes"
    );

    // Update machine colors and default machine in config: marks update at
    // response time with 0 agent-note body opens.
    write_file(&fixture.config, CONFIG_UPDATED);
    reset_agent_note_body_opens(&fixture.vault);
    {
        let _env = fixture.env_guard(NOW_FRESH, false);
        let reconfigured = fixture.complete(":", 1);
        assert_eq!(
            candidate_by_id(&reconfigured, "fix")["marks"][0]["hue"],
            "green"
        );
        let armed = &candidate_by_id(&reconfigured, "armed")["marks"][0];
        assert_eq!(armed["text"], "@athena");
        assert_eq!(armed["hue"], "blue");
    }
    assert!(
        agent_note_body_opens(&fixture.vault).is_empty(),
        "machine config change must reopen 0 agent notes"
    );
}

#[test]
fn warm_cold_and_no_cache_outputs_are_byte_identical_and_read_only_writes_nothing(
) {
    let fixture = MarksFixture::new("bob-cli-picker-marks-parity");

    let run_suite = |no_cache: bool| -> Vec<String> {
        let _env = fixture.env_guard(NOW_FRESH, no_cache);
        vec![
            serde_json::to_string(&fixture.complete(":", 1)).unwrap(),
            serde_json::to_string(&fixture.complete("^", 1)).unwrap(),
            serde_json::to_string(&fixture.complete("!", 1)).unwrap(),
            serde_json::to_string(&fixture.complete("Task &", 6)).unwrap(),
            serde_json::to_string(&fixture.complete("Task *", 6)).unwrap(),
            serde_json::to_string(&fixture.complete("Task ~", 6)).unwrap(),
            serde_json::to_string(&fixture.complete("See ((", 6)).unwrap(),
            serde_json::to_string(&fixture.complete("@work^", 6)).unwrap(),
            serde_json::to_string(&fixture.complete_with(
                "",
                0,
                Some(GotoScope::Tasks),
                false,
                false,
                false,
                false,
            ))
            .unwrap(),
            serde_json::to_string(&draft_related_json_for_test(
                &fixture.vault,
                "Fix parser @work",
                NOW_FRESH,
            ))
            .unwrap(),
            serde_json::to_string(&query_related_json_for_test(
                &fixture.vault,
                "Fix parser",
                NOW_FRESH,
            ))
            .unwrap(),
        ]
    };

    let cold = run_suite(false);
    let warm = run_suite(false);
    let bypass = run_suite(true);
    assert_eq!(cold, warm, "cold vs warm JSON must be byte-identical");
    assert_eq!(
        warm, bypass,
        "warm vs BOB_NO_CACHE=1 JSON must be byte-identical"
    );

    // Read-only completion (`bob __complete`) computes marks without writing
    // `agent-note-facts.json`.
    let ro_cache = TempDir::new("bob-cli-picker-marks-ro-cache");
    let _env = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(fixture.config.as_os_str())),
        ("BOB_DAY_FILE", Some(fixture.day_file.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(NOW_FRESH))),
        ("XDG_CACHE_HOME", Some(ro_cache.path().as_os_str())),
        ("BOB_NO_CACHE", None),
    ]);
    let _ro = ob::enter_completion_read_only();
    let ro_json = fixture.complete(":", 1);
    assert_running_fix_mark(candidate_by_id(&ro_json, "fix"));
    assert!(
        cache_file_for(ro_cache.path(), AGENT_NOTE_NAMESPACE).is_none(),
        "read-only completion must not write agent-note-facts.json"
    );
}

#[test]
fn custom_agents_folder_strips_links_and_invalidates_dependency_cache() {
    let temp = TempDir::new("bob-cli-picker-marks-custom-folder");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    let cache_home = temp.path().join("cache");
    let day_file = vault.join("2026/20261102.md");

    write_full_settings(&vault);
    write_file(
        &config,
        "\
timezone: UTC
agents:
  folder: bots
  writer: apollo
  machines:
    - name: apollo
      label: rendezvous server
      color: orange
",
    );
    write_file(
        &vault.join("bots/2026/b1.md"),
        "---\nagent: b1\nrun: run-b1\norigin: dispatch\nstate: review\ndispatch_host: apollo\nevidence: 1\n---\n",
    );
    write_file(
        &vault.join("work.md"),
        "---\ntype: [[area]]\n---\n- [/] #task Tune cache [[bots/2026/b1|🤖 b1]] ^tune\n",
    );
    write_file(&day_file, "## Pomodoros\n");
    age_tree(&vault, 10);

    let _env = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_DAY_FILE", Some(day_file.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(NOW_FRESH))),
        ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
        ("BOB_NO_CACHE", None),
    ]);

    for (raw, expected_ctx) in
        [(":", "task_link"), ("Task &", "task_dependency")]
    {
        let res = build_result_for(&CompleteRequest {
            bob_dir: &vault,
            raw_text: raw,
            cursor: raw.len(),
            all_tasks: false,
            archived_notes: false,
            closed_tasks: false,
            goto: None,
            open_first: false,
            links_only: false,
            next_missing_field: false,
            record_field: None,
            source_note: None,
            task_links: false,
            draft_candidates: false,
            draft_splices_allowed: false,
        })
        .expect("build result");
        let json = serde_json::to_value(res).unwrap();
        assert_eq!(json["context"], expected_ctx);
        let row = candidate_by_id(&json, "tune");
        assert_eq!(row["text"], "Tune cache", "{row}");
        assert_eq!(row["marks"][0]["badge"], "check", "{row}");
        assert_eq!(row["marks"][0]["text"], "@apollo", "{row}");
    }

    let related =
        draft_related_json_for_test(&vault, "Tune cache @work", NOW_FRESH);
    let rel_row = &related["items"][0]["matches"][0];
    assert_eq!(rel_row["title"], "Tune cache", "{rel_row}");
    assert_eq!(rel_row["marks"][0]["badge"], "check", "{rel_row}");
}

#[test]
fn unmarked_vault_omits_marks_and_touches_zero_agent_notes() {
    let temp = TempDir::new("bob-cli-picker-marks-unmarked");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    let cache_home = temp.path().join("cache");
    let day_file = vault.join("2026/20261102.md");

    write_full_settings(&vault);
    write_file(&config, CONFIG_DEFAULT);
    write_file(
        &vault.join("work.md"),
        "---\ntype: [[area]]\n---\n- [ ] #task Call dentist ^dentist\n",
    );
    write_file(&day_file, "## Pomodoros\n");
    age_tree(&vault, 10);

    let _env = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_DAY_FILE", Some(day_file.as_os_str())),
        ("BOB_NOW", Some(OsStr::new(NOW_FRESH))),
        ("XDG_CACHE_HOME", Some(cache_home.as_os_str())),
        ("BOB_NO_CACHE", None),
    ]);
    reset_agent_note_body_opens(&vault);

    let res = build_result_for(&CompleteRequest {
        bob_dir: &vault,
        raw_text: ":",
        cursor: 1,
        all_tasks: false,
        archived_notes: false,
        closed_tasks: false,
        goto: None,
        open_first: false,
        links_only: false,
        next_missing_field: false,
        record_field: None,
        source_note: None,
        task_links: false,
        draft_candidates: false,
        draft_splices_allowed: false,
    })
    .expect("build result");
    let text = serde_json::to_string(&res).unwrap();
    assert!(
        !text.contains("\"marks\""),
        "sparse payload expected: {text}"
    );
    let related =
        draft_related_json_for_test(&vault, "Call dentist @work", NOW_FRESH);
    let rel_text = serde_json::to_string(&related).unwrap();
    assert!(
        !rel_text.contains("\"marks\""),
        "sparse related payload expected: {rel_text}"
    );
    assert!(agent_note_body_opens(&vault).is_empty());
    assert!(cache_file_for(&cache_home, AGENT_NOTE_NAMESPACE).is_none());
}
