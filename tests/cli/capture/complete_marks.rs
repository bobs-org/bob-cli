//! End-to-end CLI contract tests for Obsidian agent marks on `capture-complete`
//! pickers and `capture-related` (draft and `--query` modes).

use crate::support::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const BOB_NOW: &str = "2026-11-02 09:30:00";

const CONFIG_YML: &str = "\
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

fn write_vault(vault: &Path) -> PathBuf {
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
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
    write_file(
        &vault.join("agents/2026/sase-901.md"),
        concat!(
            "---\n",
            "agent: sase-901\n",
            "run: run-901\n",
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
        &vault.join("agents/2026/sase-closed.md"),
        "---\nagent: sase-closed\nrun: run-c\norigin: dispatch\nstate: needs_you\ndispatch_host: apollo\nevidence: 0\n---\n",
    );
    write_file(
        &vault.join("work.md"),
        concat!(
            "---\n",
            "type: [[area]]\n",
            "done_tasks: \"[[done/work_done]]\"\n",
            "---\n",
            "## Tasks\n",
            "- [/] #task Harden picker cache [[agents/2026/sase-901|🤖 sase-901]] ^harden\n",
            "- [ ] #task Armed dispatch task #agent ^armed\n",
            "- [ ] #task Ordinary task ^plain\n",
            "- [x] #task Retire legacy printer [[agents/2026/sase-closed|🤖 sase-closed]] [completion:: 2026-11-01] ^done-harden\n",
        ),
    );
    write_file(
        &vault.join("done/work_done.md"),
        "---\nparent: \"[[work]]\"\n---\n- [x] #task Archived task [[agents/2026/sase-closed|🤖 sase-closed]] [completion:: 2026-10-20] ^arch\n",
    );
    let day_file = vault.join("2026/20261102.md");
    write_file(
        &day_file,
        "## Pomodoros\n- [ ] (0900-0930) — FIX\n\t- [[work#^harden]]\n",
    );
    age_tree(vault, 10);
    day_file
}

fn age_file(path: &Path, secs: u64) {
    let old = SystemTime::now() - Duration::from_secs(secs);
    fs::File::open(path)
        .expect("open file")
        .set_times(fs::FileTimes::new().set_modified(old))
        .expect("age file");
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
            } else if path.extension().and_then(|ext| ext.to_str())
                == Some("md")
            {
                age_file(&path, secs);
            }
        }
    }
    walk(root, secs);
}

fn run_complete(
    vault: &Path,
    config: &Path,
    day_file: &Path,
    cache_home: &Path,
    extra: &[&str],
    text: &str,
    no_cache: bool,
) -> (String, Value) {
    let mut cmd = bob_command();
    cmd.arg("capture-complete")
        .arg("-b")
        .arg(vault)
        .arg("-c")
        .arg(text.len().to_string())
        .arg("-f")
        .arg("json");
    for arg in extra {
        cmd.arg(arg);
    }
    cmd.arg("--")
        .arg(text)
        .env("BOB_CONFIG_FILE", config)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", BOB_NOW)
        .env("XDG_CACHE_HOME", cache_home);
    if no_cache {
        cmd.env("BOB_NO_CACHE", "1");
    } else {
        cmd.env_remove("BOB_NO_CACHE");
    }
    let output = cmd.output().expect("run capture-complete");
    assert_success(&output);
    let raw = stdout(&output).trim().to_string();
    let json: Value = serde_json::from_str(&raw).expect("complete JSON");
    (raw, json)
}

fn run_related(
    vault: &Path,
    config: &Path,
    day_file: &Path,
    cache_home: &Path,
    args: &[&str],
    no_cache: bool,
) -> (String, Value) {
    let mut cmd = bob_command();
    cmd.arg("capture-related")
        .arg("-b")
        .arg(vault)
        .arg("-f")
        .arg("json");
    for arg in args {
        cmd.arg(arg);
    }
    cmd.env("BOB_CONFIG_FILE", config)
        .env("BOB_DAY_FILE", day_file)
        .env("BOB_NOW", BOB_NOW)
        .env("XDG_CACHE_HOME", cache_home);
    if no_cache {
        cmd.env("BOB_NO_CACHE", "1");
    } else {
        cmd.env_remove("BOB_NO_CACHE");
    }
    let output = cmd.output().expect("run capture-related");
    assert_success(&output);
    let raw = stdout(&output).trim().to_string();
    let json: Value = serde_json::from_str(&raw).expect("related JSON");
    (raw, json)
}

fn find_row<'a>(rows: &'a [Value], id: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["block_id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("missing row ^{id} in {rows:?}"))
}

#[test]
fn cli_pickers_and_related_share_marks_and_refresh_when_only_agent_note_changes(
) {
    let temp = TempDir::new("bob-cli-complete-marks-cli");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    let cache = temp.path().join("cache");
    write_file(&config, CONFIG_YML);
    let day_file = write_vault(&vault);

    // Cold run across representative pickers and capture-related (draft + query).
    let (cold_colon_raw, cold_colon) =
        run_complete(&vault, &config, &day_file, &cache, &[], ":", false);
    let (cold_dep_raw, cold_dep) =
        run_complete(&vault, &config, &day_file, &cache, &[], "Note &", false);
    let (cold_goto_raw, cold_goto) = run_complete(
        &vault,
        &config,
        &day_file,
        &cache,
        &["-g", "tasks"],
        "",
        false,
    );
    let (cold_caret_raw, cold_caret) =
        run_complete(&vault, &config, &day_file, &cache, &[], "@work^", false);
    let (cold_rel_raw, cold_rel) = run_related(
        &vault,
        &config,
        &day_file,
        &cache,
        &[
            "--",
            "Harden picker cache @work\n\nRetire legacy printer @work",
        ],
        false,
    );
    let (cold_query_raw, cold_query) = run_related(
        &vault,
        &config,
        &day_file,
        &cache,
        &["--query", "Harden picker cache"],
        false,
    );
    let (_, cold_query_closed) = run_related(
        &vault,
        &config,
        &day_file,
        &cache,
        &["--query", "Retire legacy printer"],
        false,
    );

    for json in [&cold_colon, &cold_dep, &cold_goto] {
        let rows = json["candidates"].as_array().unwrap();
        let harden = find_row(rows, "harden");
        assert_eq!(harden["text"], "Harden picker cache");
        assert_eq!(harden["marks"][0]["kind"], "agent");
        assert_eq!(harden["marks"][0]["badge"], "dot");
        assert_eq!(harden["marks"][0]["text"], "@apollo");
        assert_eq!(harden["marks"][0]["hue"], "orange");
        assert_eq!(find_row(rows, "armed")["marks"][0]["text"], "@apollo");
        assert!(find_row(rows, "plain").get("marks").is_none());
    }
    let caret_rows = cold_caret["block_id"]["goto"]["rows"].as_array().unwrap();
    assert_eq!(find_row(caret_rows, "harden")["marks"][0]["badge"], "dot");
    assert!(find_row(caret_rows, "done-harden").get("marks").is_none());
    assert!(find_row(caret_rows, "arch").get("marks").is_none());

    let rel_matches = cold_rel["items"][0]["matches"].as_array().unwrap();
    assert_eq!(find_row(rel_matches, "harden")["marks"][0]["badge"], "dot");
    let closed_rel_matches =
        cold_rel["items"][1]["matches"].as_array().unwrap();
    assert!(find_row(closed_rel_matches, "done-harden")
        .get("marks")
        .is_none());
    let query_matches = cold_query["items"][0]["matches"].as_array().unwrap();
    assert_eq!(
        find_row(query_matches, "harden")["marks"][0]["badge"],
        "dot"
    );
    let closed_query_matches =
        cold_query_closed["items"][0]["matches"].as_array().unwrap();
    assert!(find_row(closed_query_matches, "done-harden")
        .get("marks")
        .is_none());

    // Warm and BOB_NO_CACHE=1 runs must be byte-identical to cold output.
    for no_cache in [false, true] {
        assert_eq!(
            run_complete(
                &vault,
                &config,
                &day_file,
                &cache,
                &[],
                ":",
                no_cache
            )
            .0,
            cold_colon_raw
        );
        assert_eq!(
            run_complete(
                &vault,
                &config,
                &day_file,
                &cache,
                &[],
                "Note &",
                no_cache
            )
            .0,
            cold_dep_raw
        );
        assert_eq!(
            run_complete(
                &vault,
                &config,
                &day_file,
                &cache,
                &["-g", "tasks"],
                "",
                no_cache
            )
            .0,
            cold_goto_raw
        );
        assert_eq!(
            run_complete(
                &vault,
                &config,
                &day_file,
                &cache,
                &[],
                "@work^",
                no_cache
            )
            .0,
            cold_caret_raw
        );
        assert_eq!(
            run_related(
                &vault,
                &config,
                &day_file,
                &cache,
                &[
                    "--",
                    "Harden picker cache @work\n\nRetire legacy printer @work"
                ],
                no_cache
            )
            .0,
            cold_rel_raw
        );
        assert_eq!(
            run_related(
                &vault,
                &config,
                &day_file,
                &cache,
                &["--query", "Harden picker cache"],
                no_cache
            )
            .0,
            cold_query_raw
        );
    }

    // Edit ONLY the agent note (running -> failed); verify both
    // `capture-complete` and `capture-related` refresh immediately.
    let agent_path = vault.join("agents/2026/sase-901.md");
    write_file(
        &agent_path,
        concat!(
            "---\n",
            "agent: sase-901\n",
            "run: run-901\n",
            "origin: dispatch\n",
            "state: failed\n",
            "dispatch_host: apollo\n",
            "state_since: 2026-11-02T09:25:00Z\n",
            "reason: build timed out\n",
            "evidence: 0\n",
            "---\n",
        ),
    );
    age_file(&agent_path, 6);

    let (_, after_colon) =
        run_complete(&vault, &config, &day_file, &cache, &[], ":", false);
    let (_, after_dep) =
        run_complete(&vault, &config, &day_file, &cache, &[], "Note &", false);
    let (_, after_rel) = run_related(
        &vault,
        &config,
        &day_file,
        &cache,
        &["--", "Harden picker cache @work"],
        false,
    );
    let (_, after_query) = run_related(
        &vault,
        &config,
        &day_file,
        &cache,
        &["--query", "Harden picker cache"],
        false,
    );

    for (label, row) in [
        (
            "complete :",
            find_row(after_colon["candidates"].as_array().unwrap(), "harden"),
        ),
        (
            "complete &",
            find_row(after_dep["candidates"].as_array().unwrap(), "harden"),
        ),
        (
            "related draft",
            find_row(
                after_rel["items"][0]["matches"].as_array().unwrap(),
                "harden",
            ),
        ),
        (
            "related query",
            find_row(
                after_query["items"][0]["matches"].as_array().unwrap(),
                "harden",
            ),
        ),
    ] {
        assert_eq!(row["marks"][0]["badge"], "cross", "{label}: {row}");
        assert_eq!(row["marks"][0]["tone"], "bad", "{label}: {row}");
        assert!(
            row["marks"][0]["label"]
                .as_str()
                .unwrap()
                .contains("build timed out"),
            "{label}: {row}"
        );
    }
}
