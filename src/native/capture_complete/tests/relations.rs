use std::{ffi::OsStr, path::Path};

use super::{
    super::{
        engine::build_result,
        model::{Candidates, CaptureCompleteResult},
        render::candidate_lines,
        shell::shell_completion,
    },
    result, result_with_modes, write_file, write_settings, TempDir,
};
use crate::native::{capture_language::CompletionContext, env::TestEnvGuard};

/// Relation-label completion loads the relation catalog, which writes
/// its cache under `XDG_CACHE_HOME`. Point that at a tempdir so `cargo
/// test` never touches the real `~/.cache/bob-cli/relations`.
fn isolate_catalog_env(cache: &std::path::Path) -> TestEnvGuard {
    TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.as_os_str())),
        (
            "BOB_CONFIG_FILE",
            Some(OsStr::new("/nonexistent/bob-cli-test-config.yml")),
        ),
    ])
}

fn relation_fixture() -> TempDir {
    let temp = TempDir::new("bob-cli-capture-complete-relations");
    write_settings(temp.path());
    write_file(
        &temp.path().join("mac_inbox.md"),
        "- [ ] #task Owner ^owner\n  - 🪢 **LINKS:** [[tasks#^target|follow-up of]]\n  - 🪢 **LINKS:** [[tasks#^target|inspired by]]\n  - 🪢 **LINKS:** [[tasks#^target|inspired by]]\n  - 🪢 **LINKS:** [[tasks#^plain-peer]]\n  - 🪢 **LINKS:** [[tasks#^linked-child]]\n  - ⛓️ **DEPENDS ON:** [[tasks#^target]]\n- [ ] #task Owner neighbor ^owner-neighbor\n",
    );
    write_file(
        &temp.path().join("tasks.md"),
        "- [ ] #task Target ^target\n- [ ] #task Source ^source\n  - 🪢 **LINKS:** follow-up of [[mac_inbox#^owner]]\n  - 🪢 **LINKS:** Inspired By [[mac_inbox#^owner]]\n- [ ] #task Malformed source ^malformed\n  - 🪢 **LINKS:** see (old) [[mac_inbox#^owner]]\n- [ ] #task Idless source\n  - 🪢 **LINKS:** follow-up of [[mac_inbox#^owner]]\n- [ ] #task Plain peer ^plain-peer\n  - 🪢 **LINKS:** [[mac_inbox#^owner]]\n- [ ] #task Linked child ^linked-child\n- [ ] #task Linked parent ^linked-parent\n  - 🪢 **LINKS:** [[mac_inbox#^owner]]\n- [ ] #task Follower ^follower\n  - ⛓️ **DEPENDS ON:** [[mac_inbox#^owner]]\n- [/] #task In progress ^progress\n- [*] #task Next ^next\n- [x] #task Closed ^closed\n",
    );
    write_file(
        &temp.path().join("done/archive.md"),
        "- [ ] #task Archived without ID\n- [ ] #task Archived source ^archived-source\n  - 🪢 **LINKS:** follow-up of [[mac_inbox#^owner]]\n",
    );
    temp
}

#[test]
fn open_first_and_closed_history_modes_cover_dependency_relation_and_task_link_pickers(
) {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let contexts = [
        ("Use this @mac_inbox+owner &", false),
        ("Use this @mac_inbox+owner ~", false),
        ("Use this @mac_inbox+owner ~~", false),
        ("((", true),
    ];

    for (raw, links_only) in contexts {
        let ordinary = result_with_modes(
            temp.path(),
            raw,
            raw.len(),
            false,
            false,
            links_only,
            links_only,
        );
        let ordinary_json = serde_json::to_value(&ordinary).expect("json");
        assert!(ordinary_json.get("omitted_closed_tasks").is_none(), "{raw}");
        let default_bytes = serde_json::to_vec(&result_with_modes(
            temp.path(),
            raw,
            raw.len(),
            false,
            false,
            links_only,
            links_only,
        ))
        .expect("default bytes");
        assert_eq!(
            serde_json::to_vec(&ordinary).expect("ordinary bytes"),
            default_bytes,
            "default contract: {raw}"
        );

        let open = result_with_modes(
            temp.path(),
            raw,
            raw.len(),
            true,
            false,
            links_only,
            links_only,
        );
        let open_json = serde_json::to_value(open).expect("open-first json");
        assert_eq!(open_json["omitted_closed_tasks"], 3, "{raw}");
        let rows = open_json["candidates"].as_array().expect("candidate rows");
        assert!(
            !rows.iter().any(|row| {
                row["block_id"] == "closed"
                    || row["block_id"] == "archived-source"
                    || row["note_path"]
                        .as_str()
                        .is_some_and(|path| path.starts_with("done/"))
            }),
            "open-first included history for {raw}: {rows:?}"
        );

        let history = result_with_modes(
            temp.path(),
            raw,
            raw.len(),
            false,
            true,
            links_only,
            links_only,
        );
        let history_json = serde_json::to_value(history).expect("history json");
        assert!(history_json.get("omitted_closed_tasks").is_none(), "{raw}");
        let rows = history_json["candidates"].as_array().expect("history rows");
        assert!(!rows.is_empty(), "closed history should have rows: {raw}");
        assert!(
            rows.iter().all(|row| {
                row["block_id"] == "closed"
                    || row["block_id"] == "archived-source"
                    || row["note_path"]
                        .as_str()
                        .is_some_and(|path| path.starts_with("done/"))
                    || row["text"] == "Archived without ID"
            }),
            "closed-history included open rows for {raw}: {rows:?}"
        );
    }
}

fn write_closed_relation_settings(root: &Path) {
    write_file(
        &root.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        r##"{
          "globalFilter": "#task",
          "statusSettings": {
            "coreStatuses": [
              {"symbol":" ","name":"Ready","type":"TODO"},
              {"symbol":"x","name":"Done","type":"DONE"}
            ],
            "customStatuses": [
              {"symbol":"*","name":"Next","type":"ON_HOLD"},
              {"symbol":"?","name":"Blocked","type":"TODO"},
              {"symbol":"/","name":"In Progress","type":"IN_PROGRESS"},
              {"symbol":"-","name":"Canceled","type":"CANCELLED"}
            ]
          }
        }"##,
    );
}

fn closed_relation_fixture() -> TempDir {
    let temp = TempDir::new("bob-cli-capture-complete-closed-relations");
    write_closed_relation_settings(temp.path());
    write_file(
        &temp.path().join("mac_inbox.md"),
        "- [ ] #task Owner ^owner\n",
    );
    write_file(
        &temp.path().join("work.md"),
        concat!(
            "- [ ] #task Open living ^open-living\n",
            "- [x] #task Done later [completion:: 2026-09-29] ^done-later\n",
            "- [x] #task Evening [closed_at:: 2026-09-28T19:42] [completion:: 2026-09-28] ^evening\n",
            "- [x] #task Morning [closed_at:: 2026-09-28T08:03] [completion:: 2026-09-28] ^morning\n",
            "- [x] #task Untimed [completion:: 2026-09-28] ^untimed\n",
            "- [-] #task Cancelled [cancelled:: 2026-09-20] ^cancelled\n",
            "- [x] #task Undated living ^undated-living\n",
            "- [x] #task Hidden newest #hide [completion:: 2026-09-30] ^hidden-newest\n",
            "- [x] #task Idless closed [completion:: 2026-09-10]\n",
            "- [x] #task Gadget review [completion:: 2026-08-20] ^gadget-new\n",
            "- [x] #task Gadget review [completion:: 2026-08-15] ^gadget-old\n",
            "- [x] #task Tune the gadget [completion:: 2026-09-27] ^tune\n",
        ),
    );
    write_file(
        &temp.path().join("done/old.md"),
        concat!(
            "- [x] #task Archived done [completion:: 2026-09-05] ^archived-done\n",
            "- [ ] #task Archived open ^archived-open\n",
        ),
    );
    write_file(
        &temp.path().join("2026/20260929.md"),
        "- [x] #task Daily done [completion:: 2026-09-15] ^daily-done\n",
    );
    write_file(
        &temp.path().join("locked.md"),
        "- [x] #task Locked closed [completion:: 2026-09-12] ^locked-closed\n",
    );
    let locked = temp.path().join("locked.md");
    let mut permissions = std::fs::metadata(&locked)
        .expect("locked metadata")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions).expect("lock note");
    temp
}

fn relation_mode_rows(
    temp: &TempDir,
    raw: &str,
    open_first: bool,
    closed_tasks: bool,
) -> (CaptureCompleteResult, Vec<serde_json::Value>) {
    let value = result_with_modes(
        temp.path(),
        raw,
        raw.len(),
        open_first,
        closed_tasks,
        false,
        false,
    );
    let json = serde_json::to_value(&value).expect("json");
    let rows = json["candidates"].as_array().expect("rows").clone();
    (value, rows)
}

fn row_ids(rows: &[serde_json::Value]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            row["block_id"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!("idless:{}", row["text"].as_str().unwrap_or(""))
                })
        })
        .collect()
}

fn assert_no_closed_wire_fields(rows: &[serde_json::Value], raw: &str) {
    assert!(
        rows.iter().all(|row| {
            row.get("closed").is_none() && row.get("closed_at").is_none()
        }),
        "flagless/-O rows must omit closed wire fields for {raw}: {rows:?}"
    );
}

#[test]
fn relation_closed_tasks_order_newest_close_first_and_carry_wire_fields() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = closed_relation_fixture();
    let raw = "Use this @mac_inbox+owner ~";
    let (value, rows) = relation_mode_rows(&temp, raw, false, true);
    assert_eq!(value.context, Some(CompletionContext::RelationTo));
    assert_eq!(
        row_ids(&rows),
        vec![
            "done-later",
            "evening",
            "morning",
            "untimed",
            "tune",
            "cancelled",
            "daily-done",
            "locked-closed",
            "idless:Idless closed",
            "archived-done",
            "gadget-new",
            "gadget-old",
            "archived-open",
            "undated-living",
            "hidden-newest",
        ],
        "{rows:?}"
    );
    let evening = find_row(&rows, "evening");
    assert_eq!(evening["closed"], "2026-09-28");
    assert_eq!(evening["closed_at"], "2026-09-28T19:42");
    let done_later = find_row(&rows, "done-later");
    assert_eq!(done_later["closed"], "2026-09-29");
    assert!(done_later.get("closed_at").is_none(), "{done_later}");
    let cancelled = find_row(&rows, "cancelled");
    assert_eq!(cancelled["closed"], "2026-09-20");
    assert_eq!(cancelled["status_symbol"], "-");
    let undated = find_row(&rows, "undated-living");
    assert!(undated.get("closed").is_none(), "{undated}");
    assert!(undated.get("closed_at").is_none(), "{undated}");
    let archived_open = find_row(&rows, "archived-open");
    assert_eq!(archived_open["group"], "open");
    let idless = rows
        .iter()
        .find(|row| row["text"] == "Idless closed")
        .expect("idless closed");
    assert!(idless["block_id"].is_null(), "{idless}");
    assert_eq!(idless["requires_block_id"], true);
    assert_eq!(idless["replacement"], "");
    let lines = candidate_lines(&value.candidates, value.context);
    assert!(
        lines
            .iter()
            .any(|(_, detail)| detail.contains("closed 2026-09-29")),
        "human closed date: {lines:?}"
    );
}

#[test]
fn relation_from_closed_admits_editable_living_and_omits_archives() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = closed_relation_fixture();
    let raw = "Use this @mac_inbox+owner ~~";
    let (value, rows) = relation_mode_rows(&temp, raw, false, true);
    assert_eq!(value.context, Some(CompletionContext::RelationFrom));
    assert_eq!(
        row_ids(&rows),
        vec![
            "done-later",
            "evening",
            "morning",
            "untimed",
            "tune",
            "cancelled",
            "idless:Idless closed",
            "gadget-new",
            "gadget-old",
            "undated-living",
            "hidden-newest",
        ],
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|row| {
            let path = row["note_path"].as_str().unwrap_or("");
            !path.starts_with("done/") && !path.starts_with("2026/")
        }),
        "~~ -C must omit done/ and daily sources: {rows:?}"
    );
    assert!(
        rows.iter().all(|row| row["block_id"] != "locked-closed"),
        "~~ -C must omit read-only files: {rows:?}"
    );
    let evening = find_row(&rows, "evening");
    assert_eq!(evening["closed"], "2026-09-28");
    assert_eq!(evening["closed_at"], "2026-09-28T19:42");
    assert_eq!(evening["replacement"], "~~work:evening");
    let idless = rows
        .iter()
        .find(|row| row["text"] == "Idless closed")
        .expect("idless closed");
    assert_eq!(idless["requires_block_id"], true);
    assert_eq!(idless["replacement"], "");
}

#[test]
fn relation_flagless_and_open_first_omit_closed_wire_fields() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = closed_relation_fixture();
    for raw in [
        "Use this @mac_inbox+owner ~",
        "Use this @mac_inbox+owner ~~",
    ] {
        let (flagless_value, flagless) =
            relation_mode_rows(&temp, raw, false, false);
        assert_no_closed_wire_fields(&flagless, raw);
        let flagless_bytes =
            serde_json::to_vec(&flagless_value).expect("flagless bytes");
        let again = serde_json::to_vec(&result_with_modes(
            temp.path(),
            raw,
            raw.len(),
            false,
            false,
            false,
            false,
        ))
        .expect("flagless bytes again");
        assert_eq!(flagless_bytes, again, "flagless bytes stable: {raw}");
        let (_, open) = relation_mode_rows(&temp, raw, true, false);
        assert_no_closed_wire_fields(&open, raw);
        assert!(
            open.iter().all(|row| {
                row["block_id"] != "done-later"
                    && row["block_id"] != "cancelled"
                    && row["block_id"] != "archived-done"
                    && !row["note_path"]
                        .as_str()
                        .is_some_and(|path| path.starts_with("done/"))
            }),
            "open-first included history for {raw}: {open:?}"
        );
    }
}

#[test]
fn relation_closed_query_ranks_by_score_then_date() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = closed_relation_fixture();
    for raw in [
        "Use this @mac_inbox+owner ~gadget",
        "Use this @mac_inbox+owner ~~gadget",
    ] {
        let (_, rows) = relation_mode_rows(&temp, raw, false, true);
        assert_eq!(
            row_ids(&rows),
            vec!["gadget-new", "gadget-old", "tune"],
            "{raw}: {rows:?}"
        );
    }
}

#[test]
fn relation_target_contexts_use_directional_markers_and_owner_links() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();

    let bare_to = result(temp.path(), "New task ~", "New task ~".len());
    assert_eq!(bare_to.context, Some(CompletionContext::RelationTo));
    let note_prefix = "New task ~tasks:";
    let prefixed = result(temp.path(), note_prefix, note_prefix.len());
    assert_eq!(prefixed.context, Some(CompletionContext::RelationTo));
    assert_eq!(prefixed.query.as_deref(), Some("tasks:"));
    let to_marker = "New task ~tasks:tar";
    let from_marker = "New task ~~tasks:tar";
    let to_flip = result(temp.path(), to_marker, to_marker.len());
    let from_flip = result(temp.path(), from_marker, from_marker.len());
    assert_eq!(to_flip.context, Some(CompletionContext::RelationTo));
    assert_eq!(from_flip.context, Some(CompletionContext::RelationFrom));
    assert_eq!(to_flip.replacement.start, from_flip.replacement.start);

    let raw = "Use this @mac_inbox+owner ~tar";
    let to = result(temp.path(), raw, raw.len());
    assert_eq!(to.context, Some(CompletionContext::RelationTo));
    assert_eq!(to.replacement.start, raw.find('~').expect("sigil"));
    let json = serde_json::to_value(&to).expect("serialize to picker");
    let target = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["block_id"] == "target")
        .expect("target candidate");
    assert_eq!(target["replacement"], "~tasks:target");
    assert_eq!(target["already_linked"], true);
    assert_eq!(target["existing_label"], "follow-up of");
    assert_eq!(target["dependency_tie"], "prerequisite");
    assert_eq!(target["also_prerequisite"], true);

    let raw = "Use this @mac_inbox+owner ~~sou";
    let from = result(temp.path(), raw, raw.len());
    assert_eq!(from.context, Some(CompletionContext::RelationFrom));
    let json = serde_json::to_value(&from).expect("serialize from picker");
    let source = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["block_id"] == "source")
        .expect("source candidate");
    assert_eq!(source["replacement"], "~~tasks:source");
    assert_eq!(source["already_linked"], true);
    assert_eq!(source["existing_label"], "follow-up of");
    let json = serde_json::to_value(&from).expect("serialize guarded rows");
    let malformed = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["block_id"] == "malformed")
        .expect("malformed source candidate");
    assert_eq!(malformed["disabled_reason"], "its LINKS line is malformed");
    let archived = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["block_id"] == "archived-source")
        .expect("archived source candidate");
    assert_eq!(archived["disabled_reason"], "read-only note");
}

#[test]
fn relation_target_replacement_stops_before_an_existing_label() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let raw = "New task ~tasks:tar|\"follow-up of\"";
    let cursor = raw.find('|').expect("label separator");
    let value = result(temp.path(), raw, cursor);
    assert_eq!(value.context, Some(CompletionContext::RelationTo));
    assert_eq!(
        &raw[value.replacement.start..value.replacement.end],
        "~tasks:tar"
    );
    assert_eq!(value.query.as_deref(), Some("tasks:tar"));
}

#[test]
fn relation_pools_follow_directional_tiers_and_editability() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let raw = "Use this @mac_inbox+owner ~";
    let to = result(temp.path(), raw, raw.len());
    let json = serde_json::to_value(to).expect("serialize relation-to rows");
    let texts = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        texts,
        [
            "Owner",
            "Owner neighbor",
            "In progress",
            "Next",
            "Target",
            "Source",
            "Malformed source",
            "Idless source",
            "Plain peer",
            "Linked child",
            "Linked parent",
            "Follower",
            "Closed",
            "Archived without ID",
            "Archived source",
        ]
    );

    let raw = "Use this @mac_inbox+owner ~~";
    let from = result(temp.path(), raw, raw.len());
    let json =
        serde_json::to_value(from).expect("serialize relation-from rows");
    let rows = json["candidates"].as_array().unwrap();
    let texts = rows
        .iter()
        .map(|row| row["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(!texts.contains(&"Closed"));
    let archived = rows
        .iter()
        .find(|row| row["text"] == "Archived source")
        .expect("read-only archived source remains visible");
    assert_eq!(archived["disabled_reason"], "read-only note");
}

#[test]
fn relation_label_suggestions_count_links_and_put_typed_spelling_first() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let raw = "Use this @mac_inbox+owner ~tasks:target|follow";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    assert_eq!(
        &raw[value.replacement.start..value.replacement.end],
        "|follow"
    );
    let Candidates::RelationLabel(rows) = &value.candidates else {
        panic!("expected relation label suggestions");
    };
    assert_eq!(rows[0].label, "follow");
    assert!(rows[0].typed);
    assert_eq!(rows[0].replacement, "|follow");
    assert!(rows.iter().any(|row| {
        row.label == "follow-up of"
            && row.count == Some(4)
            && row.replacement == "|\"follow-up of\""
    }));
    assert_eq!(serde_json::to_value(&value).unwrap()["hidden_count"], 0);
    let canonical = result(
        temp.path(),
        "New task ~tasks:target|\"INSPIRED BY",
        "New task ~tasks:target|\"INSPIRED BY".len(),
    );
    let canonical_json = serde_json::to_value(canonical).unwrap();
    let typed = &canonical_json["candidates"][0];
    assert_eq!(typed["label"], "inspired by");
    assert_eq!(typed["key"], "inspired by");
    assert_eq!(typed["existing"], true);
    assert_eq!(typed["count"], 3);
    assert_eq!(typed["replacement"], "|\"inspired by\"");
    assert_eq!(typed["inverse"], "inspires");

    let unused = result(
        temp.path(),
        "New task ~tasks:target|\"blocked by",
        "New task ~tasks:target|\"blocked by".len(),
    );
    let unused_json = serde_json::to_value(unused).unwrap();
    let unused_typed = &unused_json["candidates"][0];
    assert_eq!(unused_typed["label"], "blocked by");
    assert_eq!(unused_typed["existing"], false);
    assert_eq!(unused_typed["inverse"], "blocks");

    write_file(
        &temp.path().join(".bob/relations/test.jsonl"),
        "{\"v\":1,\"ts\":\"2026-10-24T09:41:07Z\",\"host\":\"test\",\"kind\":\"relation_label.hide\",\"key\":\"follow-up of\",\"name\":\"follow-up of\",\"via\":\"test\"}\n",
    );
    let prefix = result(
        temp.path(),
        "New task ~tasks:target|follow",
        "New task ~tasks:target|follow".len(),
    );
    let prefix_json = serde_json::to_value(prefix).unwrap();
    assert_eq!(prefix_json["hidden_count"], 1);
    assert!(!prefix_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["key"] == "follow-up of"));
    let exact = result(
        temp.path(),
        "New task ~tasks:target|\"follow-up of",
        "New task ~tasks:target|\"follow-up of".len(),
    );
    let exact_json = serde_json::to_value(exact).unwrap();
    assert_eq!(exact_json["candidates"][0]["typed"], true);
    assert_eq!(exact_json["candidates"][0]["existing"], true);
    assert_eq!(exact_json["candidates"][0]["hidden"], true);
    assert_eq!(exact_json["candidates"][0]["count"], 4);

    let tasks_path = temp.path().join("tasks.md");
    let mut tasks = std::fs::read_to_string(&tasks_path).unwrap();
    tasks.push_str(
        "- [ ] #task New source ^new-source\n  - 🪢 **LINKS:** prompted by [[mac_inbox#^owner]]\n",
    );
    write_file(&tasks_path, &tasks);
    crate::native::relation_labels::mark_scan_paths_stale(
        temp.path(),
        &[std::path::PathBuf::from("tasks.md")],
    );
    let refreshed = result(
        temp.path(),
        "New task ~tasks:target|prompted",
        "New task ~tasks:target|prompted".len(),
    );
    let refreshed_json = serde_json::to_value(refreshed).unwrap();
    let refreshed_row = refreshed_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == "prompted by")
        .expect("new relation label appears after the note changes");
    assert_eq!(refreshed_row["count"], 1);
    let raw = "Use this @mac_inbox+owner ~";
    let to = result(temp.path(), raw, raw.len());
    let json = serde_json::to_value(to).expect("serialize archived rows");
    let archived = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["text"] == "Archived without ID")
        .expect("archived task candidate");
    assert_eq!(
        archived["disabled_reason"],
        "archived tasks can't get an id"
    );
    assert_eq!(
        candidate_lines(&value.candidates, value.context)[0].0,
        "|follow"
    );
    let raw = "New task ~tasks:target|\"see (old";
    let invalid = result(temp.path(), raw, raw.len());
    assert_eq!(invalid.context, Some(CompletionContext::RelationLabel));
    let Candidates::RelationLabel(rows) = invalid.candidates else {
        panic!("expected invalid typed relation label");
    };
    assert_eq!(rows[0].label, "see (old");
    assert!(rows[0].typed);
    assert_eq!(rows[0].replacement, "");
    assert_eq!(
        rows[0].disabled_reason.as_deref(),
        Some("label contains a forbidden character")
    );
}

#[test]
fn relation_label_completions_carry_relation_and_owner() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    for (raw, direction, token, separator) in [
        ("New task ~tasks:target|", "to", "~tasks:target", 22),
        ("New task ~~tasks:source|", "from", "~~tasks:source", 23),
        (
            "New task ~\"My Note\":target|",
            "to",
            "~\"My Note\":target",
            26,
        ),
    ] {
        let value = result(temp.path(), raw, raw.len());
        assert_eq!(
            value.context,
            Some(CompletionContext::RelationLabel),
            "{raw}"
        );
        assert_eq!(
            (value.replacement.start, value.replacement.end),
            (separator, raw.len()),
            "{raw}"
        );
        let json =
            serde_json::to_value(&value).expect("serialize relation label");
        assert_eq!(json["relation"]["direction"], direction, "{raw}");
        assert_eq!(
            json["relation"]["range"],
            serde_json::json!({
                "start": raw.find(token).expect("token"),
                "end": separator,
            }),
            "{raw}"
        );
        assert_eq!(
            json["replacement"],
            serde_json::json!({ "start": separator, "end": raw.len() }),
            "{raw}"
        );
        assert_eq!(json["owner"]["text"], "New task", "{raw}");
    }

    // Inside a typed label the replacement owns the pipe plus the partial
    // label, while the relation range still ends at the separator.
    let raw = "Use this @mac_inbox+owner ~tasks:target|follow";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    let json = serde_json::to_value(&value).expect("serialize label");
    assert_eq!(
        &raw[value.replacement.start..value.replacement.end],
        "|follow"
    );
    assert_eq!(json["relation"]["direction"], "to");
    assert_eq!(
        json["relation"]["range"]["end"],
        json["replacement"]["start"]
    );
    assert_eq!(json["owner"]["text"], "Owner");

    // Target contexts carry no relation object.
    let raw = "New task ~tasks:tar";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationTo));
    let json = serde_json::to_value(&value).expect("serialize target");
    assert!(json.get("relation").is_none(), "{json}");
    let raw = "New task ~~tasks:sou";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationFrom));
    let json = serde_json::to_value(&value).expect("serialize target");
    assert!(json.get("relation").is_none(), "{json}");
}

#[test]
fn relation_label_double_pipe_keeps_pipes_and_reports_one_off() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    // A `||` probe reads the label text past both pipes: the query drops
    // the second pipe, the typed replacement keeps `||`, every row gains
    // the `||` hide form, and the response reports `one_off`.
    let raw = "Use this @mac_inbox+owner ~tasks:target||follow";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    assert_eq!(value.query.as_deref(), Some("follow"));
    assert_eq!(
        &raw[value.replacement.start..value.replacement.end],
        "||follow"
    );
    let json = serde_json::to_value(&value).expect("serialize one-off");
    assert_eq!(json["one_off"], true);
    let rows = json["candidates"].as_array().expect("rows");
    let typed = &rows[0];
    assert_eq!(typed["typed"], true);
    assert_eq!(typed["replacement"], "||follow");
    assert_eq!(typed["hide_replacement"], "||follow");
    let catalog = rows
        .iter()
        .find(|row| row["key"] == "follow-up of")
        .expect("catalog row");
    assert_eq!(catalog["replacement"], "||\"follow-up of\"");
    assert_eq!(catalog["hide_replacement"], "||\"follow-up of\"");

    // The empty `||` probe is the same context with an empty query.
    let raw = "Use this @mac_inbox+owner ~tasks:target||";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    assert_eq!(value.query.as_deref(), Some(""));
    assert_eq!(&raw[value.replacement.start..value.replacement.end], "||");
    let json = serde_json::to_value(&value).expect("serialize empty probe");
    assert_eq!(json["one_off"], true);

    // A `|` probe omits `one_off` but still carries `hide_replacement`
    // on every row.
    let raw = "Use this @mac_inbox+owner ~tasks:target|follow";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    let json = serde_json::to_value(&value).expect("serialize pipe probe");
    assert!(json.get("one_off").is_none(), "{json}");
    for row in json["candidates"].as_array().expect("rows") {
        let hide = row["hide_replacement"].as_str().expect("hide form");
        assert!(hide.starts_with("||"), "{row}");
    }
    let typed = &json["candidates"][0];
    assert_eq!(typed["replacement"], "|follow");
}

#[test]
fn relation_label_leading_and_dependency_tail_keep_narrow_ranges() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    for (raw, token_start, separator, owner) in [
        ("~tasks:target| Fix it", 0, 13, "Fix it"),
        ("Fix it ~tasks:target| &tasks:source", 7, 20, "Fix it"),
    ] {
        let cursor = separator + 1;
        let value = result(temp.path(), raw, cursor);
        assert_eq!(
            value.context,
            Some(CompletionContext::RelationLabel),
            "{raw}"
        );
        assert_eq!(
            (value.replacement.start, value.replacement.end),
            (separator, cursor),
            "{raw}"
        );
        let json =
            serde_json::to_value(&value).expect("serialize leading/tail");
        assert_eq!(json["relation"]["direction"], "to", "{raw}");
        assert_eq!(
            json["relation"]["range"],
            serde_json::json!({ "start": token_start, "end": separator }),
            "{raw}"
        );
        assert_eq!(
            json["replacement"],
            serde_json::json!({ "start": separator, "end": cursor }),
            "{raw}"
        );
        assert_eq!(json["owner"]["text"], owner, "{raw}");
    }
}

#[test]
fn parent_picker_reports_typed_relation_direction_and_target_text() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let raw = "~tasks:target New task +";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::TaskParent));
    let json = serde_json::to_value(value).expect("serialize parent picker");
    assert_eq!(
        json["picker"]["relationship"]["relations"],
        serde_json::json!([
            { "direction": "to", "text": "Target" }
        ])
    );
}

#[test]
fn relation_shell_groups_are_directional_and_skip_guarded_rows() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    for (raw, group, expected) in [
        ("New task ~", "links to", "~tasks:target"),
        ("New task ~~", "linked from", "~~tasks:source"),
    ] {
        let completion = shell_completion(temp.path(), raw, raw.len())
            .expect("shell completion")
            .expect("relation shell rows");
        assert!(completion
            .rows
            .iter()
            .any(|row| { row.full == expected && row.group == group }));
        assert!(completion
            .rows
            .iter()
            .all(|row| { !row.full.contains("Archived without ID") }));
    }
}

/// Cancel-label cue vault: an open owner and target, a recurring owner,
/// closed owners, and a `^prj` project with two open residents plus one
/// cataloged open child project.
fn cancel_fixture() -> TempDir {
    let temp = TempDir::new("bob-cli-capture-complete-cancel");
    write_settings(temp.path());
    write_file(
        &temp.path().join("cash.md"),
        "- [ ] #task Sell stocks! ^sell\n",
    );
    write_file(
        &temp.path().join("invest.md"),
        "- [ ] #task Sell stocks now! ^now\n- [ ] #task Weekly review 🔁 ^weekly\n- [x] #task Old idea ^old\n- [-] #task Gone idea ^gone\n",
    );
    write_file(
        &temp.path().join("proj.md"),
        concat!(
            "---\ntype: [[project]]\nstatus: wip\n---\n",
            "- [ ] #task Big project ^prj\n",
            "- [ ] #task Resident one ^r1\n",
            "- [ ] #task Resident two ^r2\n\n",
            "## Projects\n\n> [!projects]\n>\n",
            "> - **[[proj/Child]]**\n",
            "> - ✅ **[[proj/Done]]**\n",
        ),
    );
    write_file(
        &temp.path().join("solo.md"),
        "- [ ] #task Solo project ^prj\n- [ ] #task Only resident ^r1\n",
    );
    temp
}

fn write_cancel_config(path: &Path) {
    write_file(
        path,
        "relations:\n  cancel_labels:\n    - duplicate of\n    - superseded by\n",
    );
}

/// `build_result` with a real cancel-label config plus an isolated
/// relation-catalog cache.
fn cancel_result(
    bob_dir: &Path,
    config: &Path,
    cache: &Path,
    raw: &str,
) -> CaptureCompleteResult {
    let _guard = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
    ]);
    let cursor = raw.len();
    build_result(bob_dir, raw, cursor, false, false)
        .expect("build cancel result")
}

fn cancel_json(value: &CaptureCompleteResult) -> serde_json::Value {
    serde_json::to_value(value).expect("serialize cancel result")
}

fn write_complete_config(path: &Path) {
    write_file(
        path,
        "relations:\n  complete_labels:\n    - implemented by\n    - verified by\n",
    );
}

fn complete_result(
    bob_dir: &Path,
    config: &Path,
    cache: &Path,
    raw: &str,
) -> CaptureCompleteResult {
    let _guard = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache.as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
    ]);
    build_result(bob_dir, raw, raw.len(), false, false)
        .expect("build complete result")
}

fn complete_json(value: &CaptureCompleteResult) -> serde_json::Value {
    serde_json::to_value(value).expect("serialize complete result")
}

#[test]
fn successor_labels_offer_and_explain_inverse_and_released_targets() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "relations:\n  successor_labels:\n    - starts after\n",
    );

    let raw = "Use this @cash+sell ~invest:now|\"starts after\"";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    assert_eq!(json["relation_successor"]["verdict"], "offers", "{json}");
    assert_eq!(
        json["relation_successor"]["message"],
        "🪢 Offers “Sell stocks!” when “Sell stocks now!” is parked or done · never blocks"
    );
    let row = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == "starts after")
        .expect("configured successor-label row");
    assert_eq!(row["offers_source"], true);
    assert!(row.get("configured").is_none());
    assert!(candidate_lines(&value.candidates, value.context)
        .iter()
        .any(|(_, detail)| detail.contains("🪢 offers")));

    let empty_query = "Use this @cash+sell ~invest:now|";
    let empty_query =
        complete_result(temp.path(), &config, cache_home.path(), empty_query);
    let empty_query = complete_json(&empty_query);
    let overlay = empty_query["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == "starts after")
        .expect("zero-use configured successor-label overlay");
    assert_eq!(overlay["offers_source"], true);
    assert_eq!(overlay["configured"], true);

    // Describing the label gives it a catalog row before its first link.
    // It is still a configured, unused label.
    write_file(
        &temp.path().join(".bob/relations/apollo.jsonl"),
        "{\"v\":1,\"ts\":\"2026-12-23T10:00:00-05:00\",\"host\":\"apollo\",\"kind\":\"relation_label.describe\",\"key\":\"starts after\",\"name\":\"starts after\",\"description\":\"Best begun once the other task ends.\",\"via\":\"test\"}\n",
    );
    let described = complete_json(&complete_result(
        temp.path(),
        &config,
        cache_home.path(),
        "Use this @cash+sell ~invest:now|",
    ));
    let rows = described["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["key"] == "starts after")
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1, "{described}");
    assert_eq!(rows[0]["offers_source"], true);
    assert_eq!(rows[0]["configured"], true);

    let inverse = "Use this @cash+sell ~invest:old|\"starts before\"";
    let inverse =
        complete_result(temp.path(), &config, cache_home.path(), inverse);
    let inverse = complete_json(&inverse);
    assert_eq!(
        inverse["relation_successor"]["hint"],
        "“starts before” never offers anything · to offer “Sell stocks!” after this task, use ~~ with “starts after”"
    );

    let closed = "Use this @cash+sell ~invest:old|\"starts after\"";
    let closed =
        complete_result(temp.path(), &config, cache_home.path(), closed);
    let closed = complete_json(&closed);
    assert_eq!(closed["relation_successor"]["verdict"], "already_closed");
    assert_eq!(
        closed["relation_successor"]["message"],
        "“Old idea” is already closed — nothing left to wait for"
    );

    write_file(
        &temp.path().join("invest.md"),
        "- [/] #task Sell stocks now! ^now\n",
    );
    let day = temp.path().join("today.md");
    write_file(&day, "## Pomodoros\n- [ ] Unrelated placeholder\n");
    let raw = "Use this @cash+sell ~invest:now|\"starts after\"";
    let parked =
        crate::native::env::with_var("BOB_DAY_FILE", day.as_os_str(), || {
            complete_result(temp.path(), &config, cache_home.path(), raw)
        });
    let parked = complete_json(&parked);
    assert_eq!(parked["relation_successor"]["verdict"], "already_parked");
    assert_eq!(
        parked["relation_successor"]["message"],
        "“Sell stocks now!” is already parked — “Sell stocks!” will be offered when it is done"
    );
}

/// Tagged and untagged tasks around one agent that has run for 12 minutes.
fn agent_wait_fixture(config: &str) -> (TempDir, std::path::PathBuf) {
    let temp = TempDir::new("bob-cli-capture-complete-agent-wait");
    write_settings(temp.path());
    write_file(
        &temp.path().join("work.md"),
        concat!(
            "- [/] #task Fix the parser [[agents/2026/k1|🤖 k1]] ^fix\n",
            "- [x] #task Fix the lexer ^lex\n",
            "- [ ] #task Write the docs #agent ^docs\n",
            "- [ ] #task Write the post ^post\n",
            "- [ ] #task Record the demo #agent ^demo\n",
            "  - 🪢 **LINKS:** starts after [[#^post]]\n",
            "- [?] #task Cut the release #agent ^cut\n",
        ),
    );
    write_file(
        &temp.path().join("agents/2026/k1.md"),
        "---\nagent: k1\nrun: run-k1\nstate: running\nstate_since: 2026-11-02T09:18:00Z\nevidence: 0\n---\n",
    );
    write_file(
        &temp.path().join("today.md"),
        "## Pomodoros\n- [ ] Unrelated placeholder\n",
    );
    let path = temp.path().join("config.yml");
    write_file(&path, &format!("timezone: UTC\nrelations:\n{config}"));
    (temp, path)
}

fn agent_wait_json(
    vault: &TempDir,
    config: &Path,
    cache: &Path,
    raw: &str,
) -> serde_json::Value {
    let day = vault.path().join("today.md");
    let _guard = TestEnvGuard::set(&[
        ("BOB_DAY_FILE", Some(day.as_os_str())),
        ("BOB_NOW", Some(OsStr::new("2026-11-02 09:30:00"))),
    ]);
    complete_json(&complete_result(vault.path(), config, cache, raw))
}

#[test]
fn an_agent_wait_label_says_when_the_agent_starts() {
    let cache = tempfile::tempdir().expect("cache home");
    let (vault, config) = agent_wait_fixture(
        "  successor_labels: [starts after]\n  agent_wait_labels: [starts after, gated by]\n",
    );
    let agent = "running 12m";
    for (raw, tagged, reason, verdict, message) in [
        (
            "@work+post ~work:docs|\"starts after\"",
            false,
            "agent_requested",
            Some("offers"),
            "🪢 Offers “Write the post” when “Write the docs” is parked or done · a tagged agent waits for “Write the docs”".to_string(),
        ),
        (
            "@work+docs ~work:fix|\"starts after\"",
            true,
            "agent_active",
            Some("offers"),
            format!("⧗ Starts after “Fix the parser” lands · {agent}"),
        ),
        (
            "@work+docs ~work:lex|\"starts after\"",
            true,
            "task_done",
            Some("already_closed"),
            "⧗ “Fix the lexer” has landed · starts right away".to_string(),
        ),
        (
            "@work+post ~work:demo|\"starts after\"",
            false,
            "loop",
            Some("offers"),
            "⚠ “Record the demo” already waits for “Write the post” · neither would start".to_string(),
        ),
        // An untagged source keeps the words about a released target.
        (
            "@work+post ~work:lex|\"starts after\"",
            false,
            "task_done",
            Some("already_closed"),
            "“Fix the lexer” is already closed — nothing left to wait for"
                .to_string(),
        ),
        (
            "@work+cut ~work:fix|\"starts after\"",
            true,
            "agent_active",
            Some("offers"),
            format!(
                "⧗ Starts once unblocked and “Fix the parser” lands · {agent}"
            ),
        ),
        (
            "@work+demo ~work:lex|\"starts after\"",
            true,
            "task_done",
            Some("already_closed"),
            "⧗ “Fix the lexer” has landed · still waits for “Write the post”"
                .to_string(),
        ),
        // Tasks that this draft creates.
        (
            "Ship it #agent @work ~work:fix|\"starts after\"",
            true,
            "agent_active",
            Some("offers"),
            format!("⧗ Starts after “Fix the parser” lands · {agent}"),
        ),
        (
            "Ship it @work ~~work:docs|\"starts after\"",
            true,
            "no_agent",
            Some("offers"),
            "⧗ Starts after “Ship it” lands · not started".to_string(),
        ),
        // A label that offers nothing has no verdict about an offer.
        (
            "@work+docs ~work:fix|\"gated by\"",
            true,
            "agent_active",
            None,
            format!("⧗ Starts after “Fix the parser” lands · {agent}"),
        ),
        (
            "@work+post ~work:fix|\"gated by\"",
            false,
            "agent_active",
            None,
            "⧗ “Write the post” has no agent yet · a tagged agent waits for “Fix the parser”".to_string(),
        ),
    ] {
        let json = agent_wait_json(&vault, &config, cache.path(), raw);
        let shown = &json["relation_successor"];
        assert_eq!(shown["message"], message, "{raw}: {shown}");
        assert_eq!(shown["verdict"].as_str(), verdict, "{raw}: {shown}");
        assert!(shown.get("hint").is_none(), "{raw}: {shown}");
        let wait = &shown["agent_wait"];
        assert_eq!(wait["tagged"], tagged, "{raw}: {shown}");
        assert_eq!(wait["reason"], reason, "{raw}: {shown}");
        // One sentence is enough.
        assert!(wait.get("message").is_none(), "{raw}: {shown}");
    }

    let raw = "Use this @work+docs ~work:fix|";
    let value = complete_result(vault.path(), &config, cache.path(), raw);
    let json = complete_json(&value);
    for (key, offers) in [("starts after", true), ("gated by", false)] {
        let rows = json["candidates"].as_array().expect("candidates");
        let row = rows
            .iter()
            .find(|row| row["key"] == key)
            .unwrap_or_else(|| panic!("no row for {key}: {json}"));
        assert_eq!(row["holds_agent"], true, "{row}");
        assert_eq!(row["offers_source"] == true, offers, "{row}");
    }
    let details = candidate_lines(&value.candidates, value.context)
        .iter()
        .filter(|(_, detail)| detail.contains("⧗ holds agents"))
        .count();
    assert_eq!(details, 2);
}

#[test]
fn a_successor_label_never_offers_a_task_that_an_agent_has() {
    let cache = tempfile::tempdir().expect("cache home");
    let (vault, config) =
        agent_wait_fixture("  successor_labels: [starts after]\n");
    for (raw, title) in [
        ("@work+docs ~work:post|\"starts after\"", "Write the docs"),
        ("@work+fix ~work:post|\"starts after\"", "Fix the parser"),
        ("Ship it #agent ~work:post|\"starts after\"", "Ship it"),
    ] {
        let json = agent_wait_json(&vault, &config, cache.path(), raw);
        let shown = &json["relation_successor"];
        assert_eq!(
            shown["hint"],
            format!("“{title}” already has an agent, so it is never offered"),
            "{raw}: {json}"
        );
        for absent in ["verdict", "message", "agent_wait"] {
            assert!(shown.get(absent).is_none(), "{raw}: {shown}");
        }
    }
    let raw = "@work+post ~work:docs|\"starts after\"";
    let json = agent_wait_json(&vault, &config, cache.path(), raw);
    let shown = &json["relation_successor"];
    assert_eq!(
        shown["message"],
        "🪢 Offers “Write the post” when “Write the docs #agent” is parked or done · never blocks"
    );
    assert!(!json.to_string().contains("agent_wait"), "{json}");
    assert!(!json.to_string().contains("holds_agent"), "{json}");
}

#[test]
fn complete_overlay_marks_rows_and_reports_source_consequence() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_complete_config(&config);

    let raw = "Use this @cash+sell ~invest:now|implem";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    let overlay = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == "implemented by")
        .expect("configured complete-label overlay");
    assert_eq!(overlay["completes_source"], true);
    assert_eq!(overlay["configured"], true);
    assert_eq!(overlay["replacement"], "|\"implemented by\"");
    let complete = &json["relation_complete"];
    assert_eq!(complete["verdict"], "completes");
    assert_eq!(complete["source"]["path"], "cash.md");
    assert_eq!(complete["source"]["block_id"], "sell");
    assert_eq!(complete["source"]["text"], "Sell stocks!");
    assert_eq!(
        complete["message"],
        "✓ Completes “Sell stocks!” · Todo → Done"
    );
    assert!(json.get("relation_cancel").is_none());
    assert!(candidate_lines(&value.candidates, value.context)
        .iter()
        .any(|(_, detail)| detail.contains("✓ completes")));

    let _guard = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache_home.path().as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
    ]);
    let shell = shell_completion(temp.path(), raw, raw.len())
        .expect("shell completion")
        .expect("complete-label rows");
    assert!(shell.rows.iter().any(|row| {
        row.full.contains("implemented by")
            && row.description.contains("completes source")
    }));

    write_file(
        &temp.path().join(".bob/relations/test.jsonl"),
        "{\"v\":1,\"ts\":\"2026-10-24T09:41:07Z\",\"host\":\"test\",\"kind\":\"relation_label.hide\",\"key\":\"implemented by\",\"name\":\"implemented by\",\"via\":\"test\"}\n",
    );
    let hidden_overlay = complete_result(
        temp.path(),
        &config,
        cache_home.path(),
        "Use this @cash+sell ~invest:now|implem",
    );
    let hidden_json = complete_json(&hidden_overlay);
    assert!(!hidden_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["key"] == "implemented by"
            && row["configured"].as_bool() == Some(true)));
    let typed_hidden = complete_result(
        temp.path(),
        &config,
        cache_home.path(),
        "Use this @cash+sell ~invest:now|\"implemented by\"",
    );
    let typed_json = complete_json(&typed_hidden);
    assert!(typed_json["candidates"][0]["hidden"].as_bool().unwrap());
    assert!(typed_json["candidates"][0]["completes_source"]
        .as_bool()
        .unwrap());
}

#[test]
fn complete_from_direction_hints_inverses_and_disables_refused_rows() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_complete_config(&config);

    let raw = "Fresh idea ~~invest:now|implements";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    let complete = &json["relation_complete"];
    assert_eq!(json["relation"]["direction"], "from");
    assert_eq!(complete["verdict"], "completes");
    assert_eq!(complete["source"]["path"], "invest.md");
    assert_eq!(complete["source"]["block_id"], "now");
    assert_eq!(
        complete["hint"],
        "“implements” never completes · to finish “Fresh idea”, use ~~ with “implemented by”"
    );

    let raw = "Fresh idea ~invest:now|\"implemented by\"";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    assert_eq!(json["relation_complete"]["verdict"], "new_task");
    let typed = &json["candidates"][0];
    assert_eq!(typed["completes_source"], true);
    assert!(typed["disabled_reason"]
        .as_str()
        .unwrap()
        .contains("born done"));
    assert_eq!(typed["replacement"], "");

    let raw = "Use this @invest+weekly ~cash:sell|\"implemented by\"";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    // Recurring sources close through the planner now, so the cue stays
    // enabled and names Bob's spawn.
    assert_eq!(json["relation_complete"]["verdict"], "completes");
    assert!(json["candidates"].as_array().unwrap().iter().any(|row| {
        row["completes_source"] == true
            && row["disabled_reason"].is_null()
            && row["replacement"] != ""
    }));
    assert!(json["relation_complete"]["message"]
        .as_str()
        .unwrap()
        .contains("Bob writes the next occurrence"));
    let _guard = TestEnvGuard::set(&[
        ("XDG_CACHE_HOME", Some(cache_home.path().as_os_str())),
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
    ]);
    let shell = shell_completion(temp.path(), raw, raw.len())
        .expect("shell completion");
    // Recurring sources complete through the planner now, so the shell
    // offers the row instead of skipping it.
    assert!(shell.is_some_and(|completion| completion
        .rows
        .iter()
        .any(|row| row.description.contains("completes source"))));
}

#[test]
fn complete_project_and_closed_sources_only_report_link_effects() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_complete_config(&config);

    let raw = "Use this @proj+prj ~invest:now|\"implemented by\"";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    assert_eq!(json["relation_complete"]["verdict"], "completes");
    assert_eq!(json["relation_complete"]["source"]["project_open_tasks"], 2);
    assert_eq!(
        json["relation_complete"]["message"],
        "✓ Completes “Big project” · Todo → Done · its 2 open tasks stay open"
    );

    let raw = "Use this @invest+old ~cash:sell|\"implemented by\"";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    assert_eq!(json["relation_complete"]["verdict"], "already_closed");
    assert_eq!(
        json["relation_complete"]["message"],
        "Already Done · link only"
    );
}

#[test]
fn complete_and_cancel_cues_coexist_when_both_policies_are_configured() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_file(
        &config,
        "relations:\n  cancel_labels:\n    - duplicate of\n  complete_labels:\n    - implemented by\n",
    );
    let raw = "Use this @cash+sell ~invest:now|\"implemented by\"";
    let value = complete_result(temp.path(), &config, cache_home.path(), raw);
    let json = complete_json(&value);
    assert!(json.get("relation_cancel").is_some(), "{json}");
    assert!(json.get("relation_complete").is_some(), "{json}");
    assert!(json["candidates"][0].get("cancels_source").is_none());
    assert!(json["candidates"][0]["completes_source"].as_bool().unwrap());
}

#[test]
fn cancel_overlay_marks_rows_and_reports_cancels_for_to_owner() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let raw = "Use this @cash+sell ~invest:now|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    let json = cancel_json(&value);
    // The typed partial row is not itself a cancel label.
    assert_eq!(json["candidates"][0]["label"], "dup");
    assert!(json["candidates"][0].get("cancels_source").is_none());
    // The zero-use configured overlay carries both flags.
    let overlay = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == "duplicate of")
        .expect("cancel overlay row");
    assert_eq!(overlay["cancels_source"], true);
    assert_eq!(overlay["configured"], true);
    assert_eq!(overlay["replacement"], "|\"duplicate of\"");
    assert!(overlay.get("disabled_reason").is_none());
    // The cue names the source and its transition.
    assert_eq!(json["relation_cancel"]["verdict"], "cancels");
    assert_eq!(json["relation_cancel"]["source"]["path"], "cash.md");
    assert_eq!(json["relation_cancel"]["source"]["block_id"], "sell");
    assert_eq!(json["relation_cancel"]["source"]["text"], "Sell stocks!");
    assert_eq!(
        json["relation_cancel"]["message"],
        "⊘ Cancels “Sell stocks!” · Todo → Cancelled"
    );
    assert!(json["relation_cancel"].get("hint").is_none());
    assert!(json["relation_cancel"]["source"]
        .get("project_open_tasks")
        .is_none());

    // A fully typed cancel label marks even the typed row.
    let raw = "Use this @cash+sell ~invest:now|\"duplicate of\"";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    let typed = &json["candidates"][0];
    assert_eq!(typed["typed"], true);
    assert_eq!(typed["cancels_source"], true);
    assert!(typed.get("configured").is_none());
    assert_eq!(json["relation_cancel"]["verdict"], "cancels");
}

#[test]
fn cancel_from_direction_resolves_the_token_source() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let raw = "Retire this ~~invest:now|sup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    assert_eq!(value.context, Some(CompletionContext::RelationLabel));
    let json = cancel_json(&value);
    assert_eq!(json["relation"]["direction"], "from");
    let cancel = &json["relation_cancel"];
    assert_eq!(cancel["verdict"], "cancels");
    assert_eq!(cancel["source"]["path"], "invest.md");
    assert_eq!(cancel["source"]["block_id"], "now");
    assert_eq!(cancel["source"]["text"], "Sell stocks now!");
    assert_eq!(
        cancel["message"],
        "⊘ Cancels “Sell stocks now!” · Todo → Cancelled"
    );
}

#[test]
fn cancel_project_source_takes_residents_and_open_subprojects_with_it() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let raw = "Use this @proj+prj ~invest:now|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    assert_eq!(json["relation_cancel"]["verdict"], "cancels");
    assert_eq!(json["relation_cancel"]["source"]["text"], "Big project");
    assert_eq!(
        json["relation_cancel"]["message"],
        "⊘ Cancels “Big project” · Todo → Cancelled · takes its 2 open tasks and 1 sub-project with it"
    );
    assert_eq!(json["relation_cancel"]["source"]["project_open_tasks"], 2);
    assert_eq!(
        json["relation_cancel"]["source"]["project_open_subprojects"],
        1
    );

    let raw = "Use this @solo+prj ~invest:now|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    assert_eq!(json["relation_cancel"]["verdict"], "cancels");
    assert_eq!(json["relation_cancel"]["source"]["text"], "Solo project");
    assert_eq!(
        json["relation_cancel"]["message"],
        "⊘ Cancels “Solo project” · Todo → Cancelled · takes its 1 open task with it"
    );
    assert_eq!(json["relation_cancel"]["source"]["project_open_tasks"], 1);
    assert_eq!(
        json["relation_cancel"]["source"]["project_open_subprojects"],
        0
    );
}

#[test]
fn cancel_recurring_source_disables_cancel_rows() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let raw = "Use this @invest+weekly ~cash:sell|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    assert_eq!(json["relation_cancel"]["verdict"], "recurring");
    assert_eq!(
        json["relation_cancel"]["message"],
        "“Weekly review 🔁” repeats — skip or stop it from the Task Card (Space x)"
    );
    // Every cancel row is disabled with an empty replacement; other
    // rows are untouched (none here beyond the typed row).
    for row in json["candidates"].as_array().unwrap() {
        if row["cancels_source"] == true {
            assert_eq!(
                row["disabled_reason"],
                "“Weekly review 🔁” repeats — skip or stop it from the Task Card (Space x)"
            );
            assert_eq!(row["replacement"], "");
        }
    }
    // zsh skips refused cancel rows instead of inserting them, and
    // describes live cancel rows with the consequence.
    {
        let _guard = TestEnvGuard::set(&[
            ("XDG_CACHE_HOME", Some(cache_home.path().as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ]);
        let refused =
            shell_completion(temp.path(), raw, raw.len()).expect("shell");
        assert!(
            refused.is_none()
                || refused
                    .unwrap()
                    .rows
                    .iter()
                    .all(|row| !row.description.contains("cancels source"))
        );
        let live_raw = "Use this @cash+sell ~invest:now|dup";
        let live = shell_completion(temp.path(), live_raw, live_raw.len())
            .expect("shell")
            .expect("live cancel rows");
        assert!(live
            .rows
            .iter()
            .any(|row| row.description.contains("cancels source")));
    }
}

#[test]
fn cancel_new_owner_is_refused_with_relabel_hint() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let raw = "Fresh idea ~invest:now|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    assert_eq!(json["relation_cancel"]["verdict"], "new_task");
    assert_eq!(
        json["relation_cancel"]["message"],
        "“Fresh idea” is new — it would be born cancelled · to retire “Sell stocks now!”, use ~~"
    );
    assert_eq!(json["relation_cancel"]["source"]["text"], "Fresh idea");
    assert!(json["relation_cancel"]["source"].get("block_id").is_none());
}

#[test]
fn cancel_closed_source_links_only_without_disabling() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    for (owner, message) in [
        ("old", "Stays Done · link only"),
        ("gone", "Already Cancelled · link only"),
    ] {
        let raw = format!("Use this @invest+{owner} ~cash:sell|dup");
        let value =
            cancel_result(temp.path(), &config, cache_home.path(), &raw);
        let json = cancel_json(&value);
        assert_eq!(
            json["relation_cancel"]["verdict"], "already_closed",
            "{raw}"
        );
        assert_eq!(json["relation_cancel"]["message"], message, "{raw}");
        // Link-only rows stay enabled: no disabled reason anywhere.
        assert!(
            json["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("disabled_reason").is_none()),
            "{raw}"
        );
    }
}

#[test]
fn cancel_inverse_query_teaches_the_flip() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let raw = "Use this @cash+sell ~invest:now|supersedes";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    assert_eq!(json["relation_cancel"]["verdict"], "cancels");
    assert_eq!(
        json["relation_cancel"]["hint"],
        "“supersedes” never cancels · to retire “Sell stocks now!”, use ~~ with “superseded by”"
    );
    // The typed inverse row itself never cancels.
    assert!(json["candidates"][0].get("cancels_source").is_none());
}

fn relation_rows(raw: &str, temp: &TempDir) -> Vec<serde_json::Value> {
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(value.context, Some(CompletionContext::RelationTo), "{raw}");
    let json = serde_json::to_value(&value).expect("serialize relation rows");
    json["candidates"].as_array().expect("rows").clone()
}

fn find_row<'a>(
    rows: &'a [serde_json::Value],
    block_id: &str,
) -> &'a serde_json::Value {
    rows.iter()
        .find(|row| row["block_id"] == block_id)
        .unwrap_or_else(|| panic!("row ^{block_id}"))
}

#[test]
fn relation_candidates_carry_dependency_tie_in_both_directions() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();

    // Vault edges: the owner waits on target, follower waits on the owner.
    let base = relation_rows("Use this @mac_inbox+owner ~", &temp);
    let target = find_row(&base, "target");
    assert_eq!(target["dependency_tie"], "prerequisite");
    assert_eq!(target["also_prerequisite"], true);
    let follower = find_row(&base, "follower");
    assert_eq!(follower["dependency_tie"], "dependent");
    assert!(follower.get("also_prerequisite").is_none());
    // A labelled relation with no dependency is untied: both fields
    // stay omitted.
    let source = find_row(&base, "source");
    assert!(source.get("dependency_tie").is_none());
    assert!(source.get("also_prerequisite").is_none());

    // The same item's typed `&` counts as the owner waiting on the row.
    let typed_dep =
        relation_rows("Use this @mac_inbox+owner &tasks:source ~sou", &temp);
    let source = find_row(&typed_dep, "source");
    assert_eq!(source["dependency_tie"], "prerequisite");
    assert_eq!(source["also_prerequisite"], true);

    // The same item's typed `*` counts as the row waiting on the owner.
    let typed_blocked =
        relation_rows("Use this @mac_inbox+owner *tasks:source ~sou", &temp);
    let source = find_row(&typed_blocked, "source");
    assert_eq!(source["dependency_tie"], "dependent");
    assert!(source.get("also_prerequisite").is_none());
}

#[test]
fn relation_human_render_names_the_tie() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let raw = "Use this @mac_inbox+owner ~";
    let value = result(temp.path(), raw, raw.len());
    let lines = candidate_lines(&value.candidates, value.context);
    let detail = |text: &str| {
        let marker = format!("] {text} ");
        lines
            .iter()
            .find(|(_, detail)| detail.contains(&marker))
            .map(|(_, detail)| detail.clone())
            .unwrap_or_else(|| panic!("line for {text}"))
    };
    assert!(detail("Target").contains("· prerequisite"), "target line");
    assert!(detail("Follower").contains("· dependent"), "follower line");
    assert!(
        !lines
            .iter()
            .any(|(_, line)| line.contains("also prerequisite")),
        "no deprecated wording in human render"
    );
}

#[test]
fn dependency_and_blocked_candidates_carry_plain_link() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    for raw in ["Use this @mac_inbox+owner &", "Use this @mac_inbox+owner *"] {
        let value = result(temp.path(), raw, raw.len());
        let json = serde_json::to_value(&value).expect("serialize tie rows");
        let rows = json["candidates"].as_array().expect("rows");
        // Plain entries both ways: owner's line names the peer and the
        // peer's line names the owner.
        assert_eq!(find_row(rows, "plain-peer")["plain_link"], "both");
        // Only the owner's line holds a plain entry.
        assert_eq!(find_row(rows, "linked-child")["plain_link"], "to");
        // Only the candidate's line holds a plain entry.
        assert_eq!(find_row(rows, "linked-parent")["plain_link"], "from");
        // Labelled entries never count, in either direction.
        assert!(find_row(rows, "target").get("plain_link").is_none());
        assert!(find_row(rows, "source").get("plain_link").is_none());
        assert!(
            json["candidates"].as_array().unwrap().iter().all(|row| row
                .get("plain_link")
                .is_none_or(|tie| tie == "to"
                    || tie == "from"
                    || tie == "both")),
            "{raw}"
        );
    }

    // Human render marks tied rows as linked.
    let raw = "Use this @mac_inbox+owner &";
    let value = result(temp.path(), raw, raw.len());
    assert_eq!(
        value.context,
        Some(CompletionContext::TaskDependency),
        "{raw}"
    );
    let lines = candidate_lines(&value.candidates, value.context);
    assert!(
        lines.iter().any(|(_, detail)| detail.contains("· linked")),
        "tied rows render linked"
    );
}

#[test]
fn cancel_hidden_overlay_stays_out_but_typed_match_shows_state() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    write_file(
        &temp.path().join(".bob/relations/test.jsonl"),
        "{\"v\":1,\"ts\":\"2026-10-24T09:41:07Z\",\"host\":\"test\",\"kind\":\"relation_label.hide\",\"key\":\"duplicate of\",\"name\":\"duplicate of\",\"via\":\"test\"}\n",
    );
    let raw = "Use this @cash+sell ~invest:now|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    // Hidden wins: no overlay row for the hidden cancel label.
    assert!(!json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["key"] == "duplicate of"));
    // The exact typed match still surfaces, hidden and cancelling.
    let raw = "Use this @cash+sell ~invest:now|\"duplicate of\"";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    let typed = &json["candidates"][0];
    assert_eq!(typed["typed"], true);
    assert_eq!(typed["hidden"], true);
    assert_eq!(typed["cancels_source"], true);
}

/// Moving-close estimate vault (§23 MD6–MD7). `^rest`'s BLOCKS line lists
/// a same-note dependent, one qualified dependent twice, and the GraphQL
/// task; `^ghost` lists dependents whose notes do not exist, while the
/// real `^unlisted` dependent of `^ghost` is missing from its stale line.
fn estimate_fixture() -> TempDir {
    let temp = TempDir::new("bob-cli-capture-complete-estimate");
    write_settings(temp.path());
    write_file(
        &temp.path().join("api.md"),
        "- [ ] #task Ship v1 via REST ^rest\n  - 🧱 **BLOCKS:** [[#^docs]] • [[#^graphql]] • [[client#^sdk]] • [[client.md#^sdk|SDK]]\n- [ ] #task GraphQL API ^graphql\n- [ ] #task Write docs ^docs\n  - ⛓️ **DEPENDS ON:** [[#^rest]]\n- [ ] #task Single blocker ^single\n  - 🧱 **BLOCKS:** [[#^docs]]\n- [ ] #task Lonely ^lonely\n- [ ] #task Broken projection ^broken\n  - 🧱 **BLOCKS:** [[#^docs]] stray words\n- [ ] #task Ghost blocker ^ghost\n  - 🧱 **BLOCKS:** [[missing#^m1]] • [[elsewhere/missing#^m2]]\n- [ ] #task Unlisted ^unlisted\n  - ⛓️ **DEPENDS ON:** [[#^ghost]]\n- [x] #task Old plan ^old\n  - 🧱 **BLOCKS:** [[#^docs]]\n- [ ] #task Weekly sync 🔁 every week ^weekly\n  - 🧱 **BLOCKS:** [[#^docs]]\n",
    );
    write_file(
        &temp.path().join("client.md"),
        "- [ ] #task Build SDK ^sdk\n  - ⛓️ **DEPENDS ON:** [[api#^rest]]\n",
    );
    temp
}

/// One free and one moving label per close effect.
fn write_moving_config(path: &Path) {
    write_file(
        path,
        "relations:\n  cancel_labels:\n    - duplicate of\n    - label: superseded by\n      dependents: move\n  complete_labels:\n    - implemented by\n    - label: verified by\n      dependents: move\n",
    );
}

/// `(relation_cancel, relation_complete)` JSON for a draft.
fn close_cues(
    temp: &TempDir,
    config: &Path,
    cache: &Path,
    raw: &str,
) -> (serde_json::Value, serde_json::Value) {
    let value = cancel_result(temp.path(), config, cache, raw);
    let json = cancel_json(&value);
    (
        json["relation_cancel"].clone(),
        json["relation_complete"].clone(),
    )
}

#[test]
fn moving_labels_estimate_dependents_from_the_source_blocks_line() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = estimate_fixture();
    let config = temp.path().join("config.yml");
    write_moving_config(&config);

    // (draft tail after the owner, expected k, target text). The source
    // is the owner for `~` and the `~~` token's task for `~~`.
    let cases = [
        // T (same-note `[[#^graphql]]`) is listed and subtracted; the two
        // `client` spellings of ^sdk count once.
        ("Use this @api+rest ~api:graphql|", 2, "GraphQL API"),
        // `~~`: S is the token's task, T the existing owner.
        ("Use this @api+graphql ~~api:rest|", 2, "GraphQL API"),
        // `~~` onto new-target text: nothing is subtracted.
        ("GraphQL API v2 ~~api:rest|", 3, "GraphQL API v2"),
        // A qualified T matches the qualified BLOCKS links.
        ("Use this @api+rest ~client:sdk|", 2, "Build SDK"),
        ("Use this @api+single ~api:graphql|", 1, "GraphQL API"),
        // The BLOCKS projection is read as-is: dependents in notes that
        // do not exist still count, and an unlisted real dependent does
        // not, because no dependent note is ever loaded.
        ("Use this @api+ghost ~api:graphql|", 2, "GraphQL API"),
    ];
    for (draft, k, target) in cases {
        for (label, effect, transition) in [
            ("superseded by", "relation_cancel", "⊘ Cancels"),
            ("verified by", "relation_complete", "✓ Completes"),
        ] {
            let raw = format!("{draft}\"{label}\"");
            let (cancel, complete) =
                close_cues(&temp, &config, cache_home.path(), &raw);
            let cue = if effect == "relation_cancel" {
                &cancel
            } else {
                &complete
            };
            assert_eq!(cue["dependents_estimate"], k, "{raw}: {cue}");
            let message = cue["message"].as_str().unwrap();
            assert!(message.starts_with(transition), "{raw}: {message}");
            let noun = if k == 1 { "dependent" } else { "dependents" };
            assert!(
                message
                    .ends_with(&format!(" · ⛓ moves {k} {noun} to “{target}”")),
                "{raw}: {message}"
            );
            // The other effect's cue never borrows this label's policy.
            let other = if effect == "relation_cancel" {
                &complete
            } else {
                &cancel
            };
            assert!(other.get("dependents_estimate").is_none(), "{raw}");
            assert!(!other["message"].as_str().unwrap().contains('⛓'));
        }
    }

    let raw = "Use this @api+rest ~api:graphql|\"superseded by\"";
    let (cancel, _) = close_cues(&temp, &config, cache_home.path(), raw);
    assert_eq!(
        cancel["message"],
        "⊘ Cancels “Ship v1 via REST” · Todo → Cancelled · ⛓ moves 2 dependents to “GraphQL API”"
    );
    let raw = "Use this @api+single ~api:graphql|\"verified by\"";
    let (_, complete) = close_cues(&temp, &config, cache_home.path(), raw);
    assert_eq!(
        complete["message"],
        "✓ Completes “Single blocker” · Todo → Done · ⛓ moves 1 dependent to “GraphQL API”"
    );
}

#[test]
fn moving_estimate_reports_zero_without_promising_a_move() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = estimate_fixture();
    let config = temp.path().join("config.yml");
    write_moving_config(&config);

    // No BLOCKS line, or a malformed one: zero, field still present.
    for (owner, name) in [("lonely", "Lonely"), ("broken", "Broken projection")]
    {
        let raw =
            format!("Use this @api+{owner} ~api:graphql|\"superseded by\"");
        let (cancel, _) = close_cues(&temp, &config, cache_home.path(), &raw);
        assert_eq!(cancel["dependents_estimate"], 0, "{raw}");
        assert_eq!(
            cancel["message"],
            format!("⊘ Cancels “{name}” · Todo → Cancelled")
        );
        let raw = format!("Use this @api+{owner} ~api:graphql|\"verified by\"");
        let (_, complete) = close_cues(&temp, &config, cache_home.path(), &raw);
        assert_eq!(complete["dependents_estimate"], 0, "{raw}");
        assert_eq!(
            complete["message"],
            format!("✓ Completes “{name}” · Todo → Done")
        );
    }

    // T is the only listed dependent: zero after subtraction.
    let raw = "Use this @api+single ~api:docs|\"superseded by\"";
    let (cancel, _) = close_cues(&temp, &config, cache_home.path(), raw);
    assert_eq!(cancel["dependents_estimate"], 0);
    assert_eq!(
        cancel["message"],
        "⊘ Cancels “Single blocker” · Todo → Cancelled"
    );
}

#[test]
fn moving_estimate_skips_refused_closed_and_nonmoving_cues() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = estimate_fixture();
    let config = temp.path().join("config.yml");
    write_moving_config(&config);

    // Free labels, partial labels, and inverse spellings never estimate,
    // even though a moving label of the same effect is configured.
    for (tail, hint) in [
        ("\"duplicate of\"", None),
        ("\"implemented by\"", None),
        ("supers", None),
        (
            "supersedes",
            Some("“supersedes” never cancels · to retire “GraphQL API”, use ~~ with “superseded by”"),
        ),
    ] {
        let raw = format!("Use this @api+rest ~api:graphql|{tail}");
        let (cancel, complete) =
            close_cues(&temp, &config, cache_home.path(), &raw);
        for cue in [&cancel, &complete] {
            assert!(cue.get("dependents_estimate").is_none(), "{raw}: {cue}");
            assert!(!cue["message"].as_str().unwrap().contains('⛓'), "{raw}");
        }
        assert_eq!(cancel["verdict"], "cancels");
        if let Some(hint) = hint {
            assert_eq!(cancel["hint"], hint);
        }
    }
    let raw = "Use this @api+rest ~api:graphql|verifies";
    let (_, complete) = close_cues(&temp, &config, cache_home.path(), raw);
    assert!(complete.get("dependents_estimate").is_none());
    assert!(complete["hint"]
        .as_str()
        .unwrap()
        .contains("use ~~ with “verified by”"));

    // Non-actionable verdicts keep their link-only or refusal copy.
    // (Recurring cancel still refuses, but recurring complete now closes
    // through the planner, so it is handled below.)
    for (raw, verdict, cancel_message) in [
        (
            "Use this @api+old ~api:graphql|\"superseded by\"",
            "already_closed",
            "Stays Done · link only",
        ),
        (
            "Fresh idea ~api:graphql|\"superseded by\"",
            "new_task",
            "“Fresh idea” is new — it would be born cancelled · to retire “GraphQL API”, use ~~",
        ),
    ] {
        let (cancel, _) = close_cues(&temp, &config, cache_home.path(), raw);
        assert_eq!(cancel["verdict"], verdict, "{raw}");
        assert_eq!(cancel["message"], cancel_message, "{raw}");
        assert!(cancel.get("dependents_estimate").is_none(), "{raw}");
        let complete_raw = raw.replace("superseded by", "verified by");
        let (_, complete) =
            close_cues(&temp, &config, cache_home.path(), &complete_raw);
        assert!(complete.get("dependents_estimate").is_none(), "{raw}");
        assert!(!complete["message"].as_str().unwrap().contains('⛓'));
    }
    // Recurring cancel still refuses; recurring complete is actionable now.
    {
        let raw = "Use this @api+weekly ~api:graphql|\"superseded by\"";
        let (cancel, _) = close_cues(&temp, &config, cache_home.path(), raw);
        assert_eq!(cancel["verdict"], "recurring", "{raw}");
        assert_eq!(
            cancel["message"],
            "“Weekly sync 🔁 every week” repeats — skip or stop it from the Task Card (Space x)",
            "{raw}"
        );
        assert!(cancel.get("dependents_estimate").is_none(), "{raw}");
        let complete_raw = raw.replace("superseded by", "verified by");
        let (_, complete) =
            close_cues(&temp, &config, cache_home.path(), &complete_raw);
        assert_eq!(complete["verdict"], "completes", "{raw}");
        assert!(
            complete["message"]
                .as_str()
                .unwrap()
                .contains("Bob writes the next occurrence"),
            "{raw}"
        );
    }
}

#[test]
fn hidden_moving_label_still_estimates_when_typed() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = estimate_fixture();
    let config = temp.path().join("config.yml");
    write_moving_config(&config);
    write_file(
        &temp.path().join(".bob/relations/test.jsonl"),
        "{\"v\":1,\"ts\":\"2026-10-24T09:41:07Z\",\"host\":\"test\",\"kind\":\"relation_label.hide\",\"key\":\"superseded by\",\"name\":\"superseded by\",\"via\":\"test\"}\n",
    );
    let raw = "Use this @api+rest ~api:graphql|\"superseded by\"";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    let json = cancel_json(&value);
    assert_eq!(json["candidates"][0]["hidden"], true);
    assert_eq!(json["candidates"][0]["moves_dependents"], true);
    assert_eq!(json["relation_cancel"]["dependents_estimate"], 2);
}

#[test]
fn moving_estimate_reads_no_notes_beyond_the_cue_endpoints() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = estimate_fixture();
    let free = temp.path().join("free.yml");
    write_file(&free, "relations:\n  cancel_labels:\n    - superseded by\n");
    let moving = temp.path().join("moving.yml");
    write_file(
        &moving,
        "relations:\n  cancel_labels:\n    - label: superseded by\n      dependents: move\n",
    );
    let raw = "Use this @api+rest ~client:sdk|\"superseded by\"";
    let mut reads = Vec::new();
    for config in [&free, &moving] {
        super::super::cancel::take_cue_note_reads();
        let value = cancel_result(temp.path(), config, cache_home.path(), raw);
        reads.push(super::super::cancel::take_cue_note_reads());
        let json = cancel_json(&value);
        assert_eq!(json["relation_cancel"]["verdict"], "cancels");
    }
    // One read for S's note and one for T's display text; the estimate
    // reuses S's bytes and never opens a dependent's note.
    assert_eq!(reads, vec![2, 2]);
}

/// One journal line per `(label, sentence)`.
fn write_descriptions(vault: &Path, rows: &[(&str, &str)]) {
    let lines = rows
        .iter()
        .map(|(label, text)| {
            let event = serde_json::json!({
                "v": 1,
                "ts": "2026-12-23T10:00:00-05:00",
                "host": "apollo",
                "kind": "relation_label.describe",
                "key": label,
                "name": label,
                "description": text,
                "via": "test",
            });
            format!("{event}\n")
        })
        .collect::<String>();
    write_file(&vault.join(".bob/relations/apollo.jsonl"), &lines);
}

/// The JSON label rows for `raw`, with the cursor at its end.
fn label_rows(vault: &Path, raw: &str) -> Vec<serde_json::Value> {
    let value = result(vault, raw, raw.len());
    assert_eq!(
        value.context,
        Some(CompletionContext::RelationLabel),
        "{raw}"
    );
    serde_json::to_value(value).expect("serialize labels")["candidates"]
        .as_array()
        .expect("label rows")
        .clone()
}

fn find_label<'a>(
    rows: &'a [serde_json::Value],
    key: &str,
) -> &'a serde_json::Value {
    rows.iter()
        .find(|row| row["key"] == key)
        .unwrap_or_else(|| panic!("label row {key}"))
}

#[test]
fn label_rows_carry_their_sentence_or_say_it_is_missing() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    write_descriptions(
        temp.path(),
        &[
            ("inspired by", "The idea came from the other task."),
            ("idea for", "A suggestion the other task could use."),
        ],
    );

    let rows = label_rows(temp.path(), "New task ~tasks:target|");
    let row = find_label(&rows, "inspired by");
    assert_eq!(row["description"], "The idea came from the other task.");
    assert!(row.get("undescribed").is_none(), "{row}");
    // Described before its first link, so it is ready to pick.
    let row = find_label(&rows, "idea for");
    assert_eq!(row["count"], 0);
    assert_eq!(row["description"], "A suggestion the other task could use.");
    // Used, visible, and without a sentence.
    let row = find_label(&rows, "follow-up of");
    assert_eq!(row["undescribed"], true);
    assert!(row.get("description").is_none(), "{row}");
    // Only a typed row can need a sentence before its first link.
    for row in &rows {
        assert!(row.get("needs_description").is_none(), "{row}");
        assert!(row.get("did_you_mean").is_none(), "{row}");
    }

    // A label that exists is never asked about, whether or not it has a
    // sentence. The labels bob writes itself carry fixed text.
    for (query, field, expected) in [
        (
            "\"inspired by",
            "description",
            serde_json::json!("The idea came from the other task."),
        ),
        ("\"follow-up of", "undescribed", serde_json::json!(true)),
        (
            "\"recurred from",
            "description",
            serde_json::json!("The other task is its previous occurrence."),
        ),
    ] {
        let raw = format!("New task ~tasks:target|{query}");
        let typed = &label_rows(temp.path(), &raw)[0];
        assert_eq!(typed["typed"], true, "{typed}");
        assert_eq!(typed[field], expected, "{typed}");
        assert!(typed.get("needs_description").is_none(), "{typed}");
        assert!(typed.get("did_you_mean").is_none(), "{typed}");
    }

    // A label that cannot be written needs no sentence.
    let invalid =
        &label_rows(temp.path(), "New task ~tasks:target|\"see (old")[0];
    assert!(invalid["disabled_reason"].is_string(), "{invalid}");
    assert!(invalid.get("needs_description").is_none(), "{invalid}");

    // The printed rows and the draft's shell completion show it too.
    let raw = "New task ~tasks:target|";
    let value = result(temp.path(), raw, raw.len());
    let lines = candidate_lines(&value.candidates, value.context);
    let detail = |label: &str| {
        lines
            .iter()
            .find(|(text, _)| text.contains(label))
            .map(|(_, detail)| detail.as_str())
            .expect("printed label row")
    };
    assert_eq!(
        detail("inspired by"),
        "3 uses · The idea came from the other task."
    );
    assert_eq!(detail("follow-up of"), "4 uses · no description yet");
    let shell = shell_completion(temp.path(), raw, raw.len())
        .expect("shell completion")
        .expect("label shell rows");
    assert!(
        shell.rows.iter().any(|row| {
            row.full.contains("inspired by")
                && row.description
                    == "3 links · The idea came from the other task."
        }),
        "the draft's shell completion shows the sentence"
    );
}

#[test]
fn a_new_label_asks_for_a_sentence_and_offers_the_closest_label() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();

    // The begun label, whichever pipe count is typed.
    for (raw, replacement) in [
        ("New task ~tasks:target|follow", "|\"follow-up of\""),
        ("New task ~tasks:target||follow", "||\"follow-up of\""),
    ] {
        let typed = &label_rows(temp.path(), raw)[0];
        assert_eq!(typed["typed"], true, "{typed}");
        assert_eq!(typed["needs_description"], true, "{typed}");
        assert_eq!(
            typed["did_you_mean"],
            serde_json::json!({
                "label": "follow-up of",
                "key": "follow-up of",
                "replacement": replacement,
                "hide_replacement": "||\"follow-up of\"",
                "reason": "start",
            }),
            "{raw}"
        );
    }

    // A slip of the keyboard.
    let typed =
        &label_rows(temp.path(), "New task ~tasks:target|\"inspred by")[0];
    assert_eq!(typed["did_you_mean"]["key"], "inspired by");
    assert_eq!(typed["did_you_mean"]["reason"], "near");
    assert!(
        typed["did_you_mean"].get("flips_direction").is_none(),
        "{typed}"
    );

    // The same link seen from its other end: swapping only the word would
    // point it the wrong way.
    let typed = &label_rows(temp.path(), "New task ~tasks:target|inspires")[0];
    assert_eq!(typed["did_you_mean"]["key"], "inspired by");
    assert_eq!(typed["did_you_mean"]["reason"], "inverse");
    assert_eq!(typed["did_you_mean"]["flips_direction"], true);

    // Nothing close: ask, and offer nothing.
    let raw = "New task ~tasks:target|\"grows out of";
    let typed = &label_rows(temp.path(), raw)[0];
    assert_eq!(typed["needs_description"], true, "{typed}");
    assert!(typed.get("did_you_mean").is_none(), "{typed}");

    // Once it has a sentence there is nothing left to ask.
    write_descriptions(
        temp.path(),
        &[("grows out of", "It starts from the other task's result.")],
    );
    let typed = &label_rows(temp.path(), raw)[0];
    assert!(typed.get("needs_description").is_none(), "{typed}");
    assert_eq!(
        typed["description"],
        "It starts from the other task's result."
    );
}

#[test]
fn configured_labels_say_when_they_have_no_sentence() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    let rows = |raw: &str| {
        let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
        cancel_json(&value)["candidates"]
            .as_array()
            .expect("label rows")
            .clone()
    };
    let all = rows("Use this @cash+sell ~invest:now|");
    let row = find_label(&all, "duplicate of");
    assert_eq!(row["configured"], true);
    assert_eq!(row["undescribed"], true);

    // It has an effect, so it is known before its first link.
    let exact = &rows("Use this @cash+sell ~invest:now|\"duplicate of")[0];
    assert_eq!(exact["undescribed"], true);
    assert!(exact.get("needs_description").is_none(), "{exact}");

    write_descriptions(
        temp.path(),
        &[("duplicate of", "The same work written down twice.")],
    );
    let all = rows("Use this @cash+sell ~invest:now|");
    let row = find_label(&all, "duplicate of");
    assert_eq!(row["configured"], true);
    assert_eq!(row["description"], "The same work written down twice.");
    assert!(row.get("undescribed").is_none(), "{row}");

    // A recurring source refuses every cancel label, so bob offers none in
    // place of a new one. Flipping the link changes its source.
    let live = &rows("Use this @cash+sell ~invest:now|dup")[0];
    assert_eq!(live["did_you_mean"]["key"], "duplicate of");
    let refused = &rows("Use this @invest+weekly ~cash:sell|dup")[0];
    assert_eq!(refused["needs_description"], true);
    assert!(refused.get("did_you_mean").is_none(), "{refused}");
    let flipped =
        &rows("Use this @invest+weekly ~cash:sell|\"duplicated by")[0];
    assert_eq!(flipped["did_you_mean"]["flips_direction"], true);
}

#[test]
fn linked_task_rows_carry_their_labels_sentence() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let _guard = isolate_catalog_env(cache_home.path());
    let temp = relation_fixture();
    let bare = "Use this @mac_inbox+owner ~";
    assert!(relation_rows(bare, &temp)
        .iter()
        .all(|row| row.get("label_description").is_none()));

    write_descriptions(
        temp.path(),
        &[
            ("follow-up of", "It picks up where the other task ended."),
            ("inspired by", "The idea came from the other task."),
        ],
    );
    let rows = relation_rows(bare, &temp);
    let row = find_row(&rows, "target");
    assert_eq!(row["existing_label"], "follow-up of");
    assert_eq!(
        row["label_description"],
        "It picks up where the other task ended."
    );
    // `description` would mean the task's own text here.
    assert!(row.get("description").is_none(), "{row}");
    // Linked without a label, and not linked at all.
    for id in ["plain-peer", "follower"] {
        let row = find_row(&rows, id);
        assert!(row.get("label_description").is_none(), "{row}");
    }

    // The label typed in this draft wins over the stored one.
    let rows = relation_rows(
        "Use this @mac_inbox+owner ~tasks:target|\"Inspired By\" ~",
        &temp,
    );
    let row = find_row(&rows, "target");
    assert_eq!(
        row["label_description"],
        "The idea came from the other task."
    );
}

#[test]
fn close_after_reads_each_linked_note_once_and_skips_unrelated_queries() {
    use super::super::cancel::take_cue_note_reads;

    let cache = tempfile::tempdir().unwrap();
    let vault = cancel_fixture();
    let config = vault.path().join("config.yml");
    write_file(
        &config,
        "relations: {close_after_labels: [closed after, finished with]}\n",
    );
    write_file(&vault.path().join("work.md"), concat!(
        "- [ ] #task Read it ^read\n",
        "- [-] #task First ^one\n  - 🪢 **LINKS:** merged into [[#^two]]\n",
        "- [-] #task Second ^two\n  - 🪢 **LINKS:** merged into [[invest#^now]]\n",
        "- [-] #task Loop ^loop\n  - 🪢 **LINKS:** merged into [[#^loop]]\n",
    ));
    let menu = |draft: &str| {
        take_cue_note_reads();
        let result =
            complete_result(vault.path(), &config, cache.path(), draft);
        (complete_json(&result), take_cue_note_reads())
    };
    let (json, reads) = menu("@work+read ~work:one|");
    assert_eq!(reads, 2);
    assert_eq!(json["relation_close_after"]["message"],
        "✓ Completes “Read it” when “Sell stocks now!” is done · it replaced “First”");
    let (json, reads) = menu("Read it ~work:loop|");
    assert_eq!(reads, 1);
    assert!(json.get("relation_close_after").is_none());
    let (json, reads) = menu("Read it ~work:one|unrelated");
    assert_eq!(reads, 0);
    assert!(json.get("relation_close_after").is_none());
    assert!(json["candidates"][0].get("closes_after").is_none());
    let (json, reads) = menu("Build it ~~work:read|");
    assert_eq!(reads, 1);
    assert_eq!(
        json["relation_close_after"]["message"],
        "✓ Completes “Read it” when “Build it” is done"
    );
}

#[test]
fn project_cue_counts_parked_tasks_with_one_more_read() {
    let cache_home = tempfile::tempdir().expect("cache home");
    let temp = cancel_fixture();
    let config = temp.path().join("config.yml");
    write_cancel_config(&config);
    write_file(
        &temp.path().join("solo.md"),
        "---\ntype: \"[[project]]\"\nidea_note: \"[[solo_ideas]]\"\n---\n\
         - [ ] #task Solo project ^prj\n- [ ] #task Only resident ^r1\n",
    );
    write_file(
        &temp.path().join("solo_ideas.md"),
        "---\nparent: \"[[solo]]\"\ntype: \"[[idea_note]]\"\n---\n\
         - [?] #task Parked ^p1\n- [x] #task Old ^p2\n",
    );
    super::super::cancel::take_cue_note_reads();
    let raw = "Use this @solo+prj ~invest:now|dup";
    let value = cancel_result(temp.path(), &config, cache_home.path(), raw);
    assert_eq!(super::super::cancel::take_cue_note_reads(), 3);
    let cancel = &cancel_json(&value)["relation_cancel"];
    assert_eq!(cancel["source"]["project_open_tasks"], 2);
    assert_eq!(
        cancel["message"],
        "⊘ Cancels “Solo project” · Todo → Cancelled · takes its 2 open tasks with it"
    );
}

/// A parked target costs one more read: its owner, then the idea note.
#[test]
fn a_parked_target_costs_one_extra_read() {
    use super::super::cancel::take_cue_note_reads;

    let cache = tempfile::tempdir().unwrap();
    let vault = cancel_fixture();
    let config = vault.path().join("config.yml");
    write_file(
        &config,
        "relations: {close_after_labels: [closed after, finished with]}\n",
    );
    write_file(
        &vault.path().join("sase.md"),
        "---\ntype: \"[[project]]\"\nidea_note: \"[[sase_ideas]]\"\n---\n\
         - [ ] #task Live ^live\n",
    );
    write_file(
        &vault.path().join("sase_ideas.md"),
        "---\ntype: \"[[idea_note]]\"\nparent: \"[[sase]]\"\n---\n\
         - [?] #task Parked ^parked\n",
    );
    for (draft, expected) in [
        ("Read it ~sase_ideas:parked|", 1),
        ("Read it ~sase:parked|", 2),
    ] {
        take_cue_note_reads();
        let result =
            complete_result(vault.path(), &config, cache.path(), draft);
        assert_eq!(take_cue_note_reads(), expected, "{draft}");
        let json = complete_json(&result);
        assert_eq!(
            json["relation_close_after"]["message"],
            "✓ Completes “Read it” when “Parked” is done"
        );
    }
}
