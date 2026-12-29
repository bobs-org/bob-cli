//! End-to-end tests for configurable `vault.root_file`, including the shared
//! JSON contract, old-name behavior after switching, warm cache flips, shell
//! completion, and both directions of config-vs-vault mismatch rehearsals.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NOW: &str = "2026-12-24 12:00:00";

fn bob_with_config(vault: &Path, config: &Path) -> Command {
    let mut cmd = bob_command();
    cmd.env("BOB_CONFIG_FILE", config)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    cmd
}

fn parse_json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("expected JSON stdout: {error}\n{}", format_output(output))
    })
}

fn write_life_config(path: &Path, extra: &str) {
    write_file(path, &format!("vault:\n  root_file: life\n{extra}"));
}

fn commit_all(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
    git_in(vault, ["push", "-q"]);
}

#[test]
fn config_validation_rejects_invalid_and_reserved_values_at_startup() {
    let temp = TempDir::new("vault-root-config-validation");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("vault");
    write_file(&vault.join("root.md"), "# Root\n");

    for (name, yaml, key_needle, value_needle) in [
        (
            "empty",
            "vault:\n  root_file: ''\n",
            "vault.root_file",
            "\"\"",
        ),
        (
            "upper",
            "vault:\n  root_file: Life\n",
            "vault.root_file",
            "Life",
        ),
        (
            "extension",
            "vault:\n  root_file: life.md\n",
            "vault.root_file",
            "life.md",
        ),
        (
            "slash",
            "vault:\n  root_file: a/b\n",
            "vault.root_file",
            "a/b",
        ),
        (
            "digits",
            "vault:\n  root_file: '2026'\n",
            "vault.root_file",
            "2026",
        ),
        (
            "number",
            "vault:\n  root_file: 42\n",
            "vault.root_file",
            "42",
        ),
        (
            "reserved_bank",
            "vault:\n  root_file: bank\n",
            "vault.root_file",
            "bank",
        ),
        (
            "reserved_all_time",
            "vault:\n  root_file: all_time\n",
            "vault.root_file",
            "all_time",
        ),
        (
            "reserved_mac_inbox",
            "vault:\n  root_file: mac_inbox\n",
            "vault.root_file",
            "mac_inbox",
        ),
        ("malformed_block", "vault: 42\n", "vault", "42"),
    ] {
        let config = temp.path().join(format!("{name}.yml"));
        write_file(&config, yaml);
        let output = bob_with_config(&vault, &config)
            .args(["areas", "list", "-f", "json"])
            .output()
            .expect("run areas list");
        assert_eq!(
            output.status.code(),
            Some(2),
            "{name}: {}",
            format_output(&output)
        );
        let err = stderr(&output);
        assert!(
            err.contains(key_needle)
                && err.contains(value_needle)
                && err.contains(&config.display().to_string()),
            "{name}: stderr missing key/value/path:\n{err}"
        );
    }

    // Unparseable YAML falls back to default `root`, matching timezone.
    let broken = temp.path().join("broken.yml");
    write_file(&broken, "::: not yaml [[[\n");
    let output = bob_with_config(&vault, &broken)
        .args(["areas", "list", "-f", "json"])
        .output()
        .expect("run with broken yaml");
    assert_success(&output);
    let payload = parse_json(&output);
    assert_eq!(payload["root"]["path"], "root.md");

    // Precedence: BOB_CONFIG_FILE > XDG_CONFIG_HOME > HOME/.config.
    let home = temp.path().join("home");
    let xdg = temp.path().join("xdg");
    let explicit = temp.path().join("explicit.yml");
    write_file(
        &home.join(".config/bob/config.yml"),
        "vault:\n  root_file: my_home\n",
    );
    write_file(&xdg.join("bob/config.yml"), "vault:\n  root_file: my_xdg\n");
    write_file(&explicit, "vault:\n  root_file: life\n");
    write_file(&vault.join("my_home.md"), "# Home\n");
    write_file(&vault.join("my_xdg.md"), "# XDG\n");
    write_file(&vault.join("life.md"), "# Life\n");

    let from_home = bob_command()
        .args(["areas", "list", "-b", vault.to_str().unwrap(), "-f", "json"])
        .env_remove("BOB_CONFIG_FILE")
        .env_remove("XDG_CONFIG_HOME")
        .env("HOME", &home)
        .output()
        .expect("home config");
    assert_success(&from_home);
    assert_eq!(parse_json(&from_home)["root"]["path"], "my_home.md");

    let from_xdg = bob_command()
        .args(["areas", "list", "-b", vault.to_str().unwrap(), "-f", "json"])
        .env("BOB_CONFIG_FILE", "   ")
        .env("XDG_CONFIG_HOME", &xdg)
        .env("HOME", &home)
        .output()
        .expect("xdg config");
    assert_success(&from_xdg);
    assert_eq!(parse_json(&from_xdg)["root"]["path"], "my_xdg.md");

    let from_explicit = bob_command()
        .args(["areas", "list", "-b", vault.to_str().unwrap(), "-f", "json"])
        .env("BOB_CONFIG_FILE", &explicit)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("HOME", &home)
        .output()
        .expect("explicit config");
    assert_success(&from_explicit);
    assert_eq!(parse_json(&from_explicit)["root"]["path"], "life.md");
}

#[test]
fn life_vault_root_covers_areas_albums_capture_periods_props_hues_completion_and_bank(
) {
    let temp = TempDir::new("vault-root-life-full");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    let config = temp.path().join("config.yml");
    write_life_config(
        &config,
        concat!(
            "capture:\n",
            "  route_scopes:\n",
            "    5: root\n",
            "types:\n",
            "  DEV: auto\n",
            "  CASH: auto\n",
            "  OLDAREA: auto\n",
        ),
    );
    let cache_dir = temp.path().join("shared-cache");

    // Vault root plus decoy root.md, nested sub/life.md, and generated namesakes.
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        "{\"taskFormat\":\"dataview\"}\n",
    );
    write_file(
        &vault.join("life.md"),
        "---\nsummary: Every chain ends here.\naliases:\n  - root\n---\n\n# Life\n",
    );
    write_file(
        &vault.join("sub/life.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[dev]]\"\n---\n\n# Sub life\n",
    );
    write_file(
        &vault.join("root.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[life]]\"\nsummary: Ordinary area named root.\n---\n\n# Root area\n",
    );
    write_file(
        &vault.join("_generated/tag_pages/topic/root.md"),
        "# Tag root\n",
    );
    write_file(
        &vault.join("_generated/tag_pages/topic/life.md"),
        "# Tag life\n",
    );
    write_file(
        &vault.join("dev.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[life]]\"\ncolor: blue\nsummary: Software.\n---\n\n# Dev\n",
    );
    write_file(
        &vault.join("cash.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[life]]\"\ncolor: magenta\nsummary: Money.\n---\n\n# Cash\n",
    );
    write_file(
        &vault.join("dev_tools.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[dev]]\"\n---\n\n# Dev tools\n",
    );
    write_file(
        &vault.join("oldarea.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[root]]\"\ncolor: red\n---\n\n# Old area\n",
    );
    write_file(
        &vault.join("sase.md"),
        "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\nstatus: wip\n---\n\n# SASE\n",
    );
    write_file(
        &vault.join("mac_inbox.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[life]]\"\n---\n\n# Mac Inbox\n",
    );
    write_file(
        &vault.join("bank.md"),
        "---\nparent: \"[[cash]]\"\nbank:\n  accounts: {}\n---\n\n# Bank\n",
    );
    write_file(
        &vault.join("bank/2026-12.md"),
        "---\nmonth: 2026-12\n---\n\n# Bank December 2026\n\n## Thu Dec 24\n- [ ] $4.79 Coffee ^bank-a1b2c3d4\n",
    );
    // Root album using `values: root`.
    write_file(
        &vault.join("topics.md"),
        concat!(
            "---\n",
            "type: \"[[album]]\"\n",
            "parent: \"[[life]]\"\n",
            "summary: Cross-area topics.\n",
            "record:\n",
            "  noun: topic\n",
            "  label: Topic\n",
            "  fields:\n",
            "    root:\n",
            "      label: Root\n",
            "      description: Area or root project.\n",
            "      values: root\n",
            "      required: true\n",
            "---\n\n",
            "# Topics\n",
        ),
    );
    write_file(
        &vault.join("topics/one.md"),
        "---\nparent: \"[[topics]]\"\ntype: \"[[record]]\"\ntitle: Topic One\nroot: \"[[sase]]\"\ncreated: 2026-12-20\n---\n",
    );
    commit_all(&vault, "life vault fixture");

    let run_sync_env = |args: &[&str], cfg: &Path| -> Output {
        bob_with_config(&vault, cfg)
            .args(args)
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&temp))
            .env("BOB_VAULT_SYNC_STATE_FILE", vault_sync_state_file(&temp))
            .env("XDG_CACHE_HOME", &cache_dir)
            .output()
            .expect("run bob")
    };

    // 1. Areas list / check / sync.
    let areas_json =
        parse_json(&run_sync_env(&["areas", "list", "-f", "json"], &config));
    assert_eq!(areas_json["root"]["path"], "life.md");
    assert_eq!(areas_json["root"]["stem"], "life");
    assert_eq!(areas_json["root"]["state"], "found");
    let catalogs = areas_json["catalogs"].as_array().unwrap();
    let root_catalog = catalogs
        .iter()
        .find(|entry| entry["kind"] == "root")
        .expect("root catalog");
    assert_eq!(root_catalog["path"], "life.md");
    assert_eq!(root_catalog["host"], "life");
    let areas = areas_json["areas"].as_array().unwrap();
    let dev_area = areas.iter().find(|a| a["stem"] == "dev").expect("dev area");
    assert_eq!(dev_area["parent"], "life.md");
    assert_eq!(dev_area["depth"], 1);
    assert_eq!(dev_area["hue"], "blue");
    let root_as_area = areas
        .iter()
        .find(|a| a["stem"] == "root")
        .expect("decoy root.md is an ordinary area");
    assert_eq!(root_as_area["parent"], "life.md");
    assert_eq!(root_as_area["depth"], 1);
    let oldarea = areas
        .iter()
        .find(|a| a["stem"] == "oldarea")
        .expect("oldarea under decoy root");
    assert_eq!(oldarea["parent"], "root.md");
    assert_eq!(oldarea["depth"], 2);
    assert_eq!(oldarea["top"], "root");

    let areas_human = run_sync_env(&["areas", "list"], &config);
    assert_success(&areas_human);
    assert!(
        stdout(&areas_human).contains("\nlife\n"),
        "{}",
        stdout(&areas_human)
    );

    let areas_sync = run_sync_env(&["areas", "sync", "-f", "json"], &config);
    assert_success(&areas_sync);
    let life_after_sync = fs::read_to_string(vault.join("life.md")).unwrap();
    assert!(life_after_sync.contains("## Areas"), "{life_after_sync}");
    assert!(
        life_after_sync.contains("- **[[dev]]**"),
        "{life_after_sync}"
    );
    assert!(!fs::read_to_string(vault.join("sub/life.md"))
        .unwrap()
        .contains("## Areas"));

    let areas_check = run_sync_env(&["areas", "check", "-f", "json"], &config);
    assert_success(&areas_check);
    assert_eq!(parse_json(&areas_check)["ok"], true);

    // 2. Album create / list / sync.
    let create_out = run_sync_env(
        &[
            "albums", "create", "life", "podcasts", "-n", "podcast", "-s",
            "Shows.", "-f", "json",
        ],
        &config,
    );
    assert_success(&create_out);
    let podcasts_md = fs::read_to_string(vault.join("podcasts.md")).unwrap();
    assert!(
        podcasts_md.contains("parent: \"[[life]]\""),
        "{podcasts_md}"
    );
    assert!(!fs::read_to_string(vault.join("life.md"))
        .unwrap()
        .contains("## Albums"));

    write_file(
        &vault.join("podcasts/ep1.md"),
        "---\nparent: \"[[podcasts]]\"\ntype: \"[[podcast]]\"\ntitle: Ep One\narea: \"[[dev]]\"\ncreated: 2026-12-21\n---\n",
    );
    commit_all(&vault, "add podcast record");

    let albums_sync = run_sync_env(&["albums", "sync", "-f", "json"], &config);
    assert_success(&albums_sync);
    assert!(!fs::read_to_string(vault.join("life.md"))
        .unwrap()
        .contains("## Albums"));

    let albums_json =
        parse_json(&run_sync_env(&["albums", "list", "-f", "json"], &config));
    let albums = albums_json["albums"].as_array().unwrap();
    for stem in ["podcasts", "topics"] {
        let entry = albums
            .iter()
            .find(|a| a["stem"] == stem)
            .unwrap_or_else(|| panic!("missing {stem}: {albums_json}"));
        assert_eq!(entry["parent"], "life", "{entry}");
        assert_eq!(entry["owner"], "life", "{entry}");
        assert_eq!(entry["parent_kind"], "root", "{entry}");
        assert_eq!(entry["root_album"], true, "{entry}");
        assert!(entry["root"].is_null(), "{entry}");
        assert_eq!(entry["walk_by_origin"], "root_default", "{entry}");
    }

    let albums_human = run_sync_env(&["albums", "list"], &config);
    assert_success(&albums_human);
    assert!(
        stdout(&albums_human).contains("Life\n"),
        "expected Life heading:\n{}",
        stdout(&albums_human)
    );
    let albums_area_human =
        run_sync_env(&["albums", "list", "-a", "dev"], &config);
    assert_success(&albums_area_human);
    assert!(
        stdout(&albums_area_human).contains("🌳 LIFE"),
        "expected 🌳 LIFE slice badge:\n{}",
        stdout(&albums_area_human)
    );

    // 3. Capture targets, @5 scope, @life refusal, bare root-album refusal, record preview.
    let targets =
        parse_json(&run_sync_env(&["capture-targets", "-f", "json"], &config));
    let rows = targets["targets"].as_array().unwrap();
    let dev_target =
        rows.iter().find(|r| r["route"] == "dev").expect("dev row");
    assert_eq!(dev_target["parent"], "life");
    let pod_target = rows
        .iter()
        .find(|r| r["route"] == "podcasts/")
        .expect("podcasts row");
    assert_eq!(pod_target["owner"], "life");
    assert_eq!(pod_target["breadcrumb"], serde_json::json!(["Podcasts"]));

    // Configure stray type on life.md and verify props + capture-parse + @5 + completion.
    let stray_life = "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\nsummary: Every chain ends here.\n---\n\n# Life\n";
    write_file(&vault.join("life.md"), stray_life);

    let props_life = parse_json(&run_sync_env(
        &["props", "show", "life.md", "-f", "json"],
        &config,
    ));
    assert_eq!(props_life["note_kind"], "root");
    let props_list = props_life["properties"].as_array().unwrap();
    let type_prop = props_list.iter().find(|p| p["key"] == "type").unwrap();
    assert_eq!(
        type_prop["diagnostic"],
        "life.md is the untyped vault root; identity is its path — remove `type:`"
    );
    let parent_prop = props_list.iter().find(|p| p["key"] == "parent").unwrap();
    assert_eq!(
        parent_prop["diagnostic"],
        "life.md is where every parent chain ends — remove `parent:`"
    );
    let props_sub = parse_json(&run_sync_env(
        &["props", "show", "sub/life.md", "-f", "json"],
        &config,
    ));
    assert_eq!(props_sub["note_kind"], "area");
    let props_decoy = parse_json(&run_sync_env(
        &["props", "show", "root.md", "-f", "json"],
        &config,
    ));
    assert_eq!(props_decoy["note_kind"], "area");

    // @5 root scope: role is "root", life.md is excluded even with stray area type,
    // and vault root never appears in breadcrumbs.
    let scope_five = parse_json(&run_sync_env(
        &[
            "capture-complete",
            "--all-tasks",
            "--cursor",
            "2",
            "-f",
            "json",
            "--",
            "@5",
        ],
        &config,
    ));
    let scope_rows = scope_five["candidates"].as_array().unwrap();
    assert!(
        !scope_rows.iter().any(|r| r["route"] == "life"),
        "life.md must never appear in @5: {scope_rows:?}"
    );
    let dev_scope = scope_rows.iter().find(|r| r["route"] == "dev").unwrap();
    assert_eq!(dev_scope["role"], "root");
    assert!(
        dev_scope["breadcrumb"].is_null(),
        "top-level area has no vault root in breadcrumb: {dev_scope}"
    );
    let dev_tools_scope = scope_rows
        .iter()
        .find(|r| r["route"] == "dev_tools")
        .unwrap();
    assert_eq!(
        dev_tools_scope["breadcrumb"],
        serde_json::json!(["dev"]),
        "nested area breadcrumb excludes life: {dev_tools_scope}"
    );

    // Album `values: root` field completion keeps `kind: "root"` and excludes life.
    let root_field_draft = "Ask @topics/\n- root:: ";
    let root_field_complete = parse_json(&run_sync_env(
        &[
            "capture-complete",
            "--all-tasks",
            "--cursor",
            &root_field_draft.len().to_string(),
            "-f",
            "json",
            "--",
            root_field_draft,
        ],
        &config,
    ));
    let rf_rows = root_field_complete["candidates"].as_array().unwrap();
    assert!(!rf_rows.iter().any(|r| r["value"] == "[[life]]"));
    let sase_rf = rf_rows
        .iter()
        .find(|r| r["value"] == "[[sase]]")
        .expect("sase root row");
    assert_eq!(sase_rf["kind"], "root");

    // Record capture preview reports `owner: "life"` matching the full registry.
    let pod_preview = parse_json(&run_sync_env(
        &[
            "capture",
            "-d",
            "-f",
            "json",
            "New Show @podcasts/\n- area:: [[dev]]",
        ],
        &config,
    ));
    assert_eq!(pod_preview["ok"], true, "{pod_preview}");
    let pod_note = pod_preview["note_files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "podcasts/new_show.md")
        .unwrap_or_else(|| panic!("missing podcast preview: {pod_preview}"));
    assert_eq!(pod_note["album"]["owner"], "life", "{pod_note}");
    assert_eq!(
        pod_note["album"]["breadcrumb"],
        serde_json::json!(["Podcasts"]),
        "{pod_note}"
    );

    // Bare root-album refusal never suggests @life.
    let bare_pod_parse = parse_json(&run_sync_env(
        &["capture-parse", "-f", "json", "--", "Buy mic @podcasts"],
        &config,
    ));
    let bare_diag = bare_pod_parse["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "album_holds_no_tasks")
        .expect("bare root album diag");
    let bare_msg = bare_diag["message"].as_str().unwrap();
    assert!(!bare_msg.contains("@life"), "{bare_msg}");
    assert_eq!(bare_diag["rewrite"]["replacement"], "@podcasts/");

    let bare_pod_dry = run_sync_env(
        &["capture", "-d", "-f", "json", "Buy mic @podcasts"],
        &config,
    );
    assert_eq!(bare_pod_dry.status.code(), Some(2));
    let bare_dry_json = parse_json(&bare_pod_dry);
    assert_eq!(bare_dry_json["code"], "album_holds_no_tasks");
    assert!(!bare_dry_json["error"].as_str().unwrap().contains("@life"));

    // @life refusal with stray area type AND when life.md is missing.
    for (case, remove_life) in [("stray_area", false), ("missing_file", true)] {
        if remove_life {
            fs::remove_file(vault.join("life.md")).unwrap();
        }
        let parse_out = parse_json(&run_sync_env(
            &["capture-parse", "-f", "json", "--", "Buy stamps @life"],
            &config,
        ));
        let diag = parse_out["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["code"] == "root_holds_no_tasks")
            .unwrap_or_else(|| {
                panic!("{case}: missing root_holds_no_tasks: {parse_out}")
            });
        assert!(
            diag["message"].as_str().unwrap().contains("life.md"),
            "{case}: {diag}"
        );
        assert_eq!(
            diag["rewrite"]["replacement"], "@mac_inbox",
            "{case}: {diag}"
        );

        let dry = run_sync_env(
            &["capture", "-d", "-f", "json", "Buy stamps @life"],
            &config,
        );
        assert_eq!(dry.status.code(), Some(2), "{case}");
        let dry_json = parse_json(&dry);
        assert_eq!(dry_json["code"], "root_holds_no_tasks", "{case}");
        assert!(
            dry_json["error"].as_str().unwrap().contains("life.md"),
            "{case}: {dry_json}"
        );
    }
    // Restore life.md for the remaining checks.
    write_file(&vault.join("life.md"), stray_life);

    // Record `values: root` refuses [[life]] naming life.md.
    let bad_root_val = run_sync_env(
        &[
            "capture",
            "-d",
            "-f",
            "json",
            "Bad topic @topics/\n- root:: [[life]]",
        ],
        &config,
    );
    assert_eq!(bad_root_val.status.code(), Some(2));
    let bad_root_json = parse_json(&bad_root_val);
    assert_eq!(bad_root_json["code"], "record_root_invalid");
    assert!(
        bad_root_json["invalid"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["field"] == "root"
                && item["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("life.md is the vault root")),
        "{bad_root_json}"
    );

    // 4. Periods scaffold, show, and problems.
    let ensure_out =
        run_sync_env(&["periods", "ensure", "-f", "json"], &config);
    assert_success(&ensure_out);
    let all_time_md = fs::read_to_string(vault.join("all_time.md")).unwrap();
    assert!(
        all_time_md.contains("parent: \"[[life]]\""),
        "{all_time_md}"
    );
    assert!(all_time_md.contains("[[life|↑ life]]"), "{all_time_md}");

    let all_time_show = parse_json(&run_sync_env(
        &["periods", "show", "all_time", "-f", "json"],
        &config,
    ));
    assert_eq!(all_time_show["links"]["parent"]["id"], "root");
    assert_eq!(all_time_show["links"]["parent"]["path"], "life.md");
    assert_eq!(all_time_show["links"]["parent"]["label"], "↑ life");

    let clean_problems = parse_json(&run_sync_env(
        &["periods", "list", "-p", "-f", "json"],
        &config,
    ));
    assert!(
        clean_problems["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["path"] != "all_time.md"),
        "{clean_problems}"
    );

    // Wrong parent `[[root]]` reports fix naming `[[life]]`.
    let wrong_all_time =
        all_time_md.replace("parent: \"[[life]]\"", "parent: \"[[root]]\"");
    write_file(&vault.join("all_time.md"), &wrong_all_time);
    let bad_problems = parse_json(&run_sync_env(
        &["periods", "list", "-p", "-f", "json"],
        &config,
    ));
    let wrong = bad_problems["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["path"] == "all_time.md" && p["kind"] == "wrong_parent")
        .expect("wrong_parent on all_time.md");
    assert!(
        wrong["fix"].as_str().unwrap().contains("[[life]]"),
        "{wrong}"
    );
    // Legacy `[[org]]` stays accepted.
    write_file(
        &vault.join("all_time.md"),
        &all_time_md.replace("parent: \"[[life]]\"", "parent: \"[[org]]\""),
    );
    let legacy_problems = parse_json(&run_sync_env(
        &["periods", "list", "-p", "-f", "json"],
        &config,
    ));
    assert!(
        legacy_problems["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| !(p["path"] == "all_time.md"
                && p["kind"] == "wrong_parent")),
        "{legacy_problems}"
    );

    // 5. Theme hues and warm cache flip via config change only.
    let themes_life =
        parse_json(&run_sync_env(&["types", "list", "-f", "json"], &config));
    let theme_row = |payload: &Value, key: &str| -> Value {
        payload["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["key"] == key)
            .cloned()
            .unwrap_or_else(|| panic!("missing theme {key}: {payload}"))
    };
    assert_eq!(theme_row(&themes_life, "dev")["hue"], "blue");
    assert_eq!(theme_row(&themes_life, "dev")["hue_source"], "area");
    assert_eq!(theme_row(&themes_life, "oldarea")["hue_source"], "hash");

    // Flip ONLY config back to default root, reusing the exact same warm cache_dir.
    let default_config = temp.path().join("default-config.yml");
    write_file(
        &default_config,
        "types:\n  DEV: auto\n  CASH: auto\n  OLDAREA: auto\n",
    );
    let themes_root = parse_json(&run_sync_env(
        &["types", "list", "-f", "json"],
        &default_config,
    ));
    assert_eq!(theme_row(&themes_root, "dev")["hue_source"], "hash");
    assert_eq!(theme_row(&themes_root, "oldarea")["hue"], "red");
    assert_eq!(theme_row(&themes_root, "oldarea")["hue_source"], "area");

    // 6. Shell completion (`bob __complete`).
    let complete_parents = bob_with_config(&vault, &config)
        .env("BOB_COMPLETE_DEADLINE_MS", BOB_COMPLETION_TEST_DEADLINE_MS)
        .args([
            "__complete",
            "zsh",
            "--protocol",
            "1",
            "--",
            "bob",
            "albums",
            "create",
            "",
        ])
        .output()
        .expect("complete album parents");
    assert_success(&complete_parents);
    let parent_lines = stdout(&complete_parents);
    assert!(
        parent_lines.contains("life\tvault root (root album)"),
        "{parent_lines}"
    );
    assert!(
        !parent_lines
            .lines()
            .any(|line| line.starts_with("life\tarea")),
        "stray area life.md must not duplicate as area:\n{parent_lines}"
    );
    assert!(
        parent_lines
            .lines()
            .any(|line| line.starts_with("sub/life\tarea")),
        "nested sub/life.md should remain an ordinary area:\n{parent_lines}"
    );
    assert!(
        !parent_lines.contains("root\tvault root (root album)"),
        "root must not be offered as vault root:\n{parent_lines}"
    );

    let complete_areas = bob_with_config(&vault, &config)
        .env("BOB_COMPLETE_DEADLINE_MS", BOB_COMPLETION_TEST_DEADLINE_MS)
        .args([
            "__complete",
            "zsh",
            "--protocol",
            "1",
            "--",
            "bob",
            "albums",
            "list",
            "-a",
            "",
        ])
        .output()
        .expect("complete area filter");
    assert_success(&complete_areas);
    let area_lines = stdout(&complete_areas);
    assert!(area_lines.contains("dev\t"), "{area_lines}");
    assert!(
        !area_lines.lines().any(|line| line.starts_with("life\t")),
        "stray area life.md must not appear in -a:\n{area_lines}"
    );

    // Invalid vault.root_file preserves quiet failure in `bob __complete`.
    let bad_cfg = temp.path().join("bad-complete.yml");
    write_file(&bad_cfg, "vault:\n  root_file: 42\n");
    let complete_bad = bob_with_config(&vault, &bad_cfg)
        .env("BOB_COMPLETE_DEADLINE_MS", BOB_COMPLETION_TEST_DEADLINE_MS)
        .args([
            "__complete",
            "zsh",
            "--protocol",
            "1",
            "--",
            "bob",
            "albums",
            "create",
            "",
        ])
        .output()
        .expect("complete with invalid config");
    assert_success(&complete_bad);
    assert!(
        stdout(&complete_bad).is_empty(),
        "{}",
        stdout(&complete_bad)
    );
    assert!(
        stderr(&complete_bad).is_empty(),
        "{}",
        stderr(&complete_bad)
    );

    // 7. Bank flags refuse `life` and accept ordinary area `root`.
    commit_all(&vault, "prepare bank flag");
    let flag_life = run_sync_env(
        &["bank", "flag", "a1b2c3d4", "-r", "life", "-f", "json"],
        &config,
    );
    assert_eq!(
        flag_life.status.code(),
        Some(2),
        "{}",
        format_output(&flag_life)
    );
    let flag_life_json = parse_json(&flag_life);
    assert_eq!(flag_life_json["error"]["code"], "root_holds_no_tasks");
    assert!(
        flag_life_json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("life.md"),
        "{flag_life_json}"
    );

    let flag_root = run_sync_env(
        &["bank", "flag", "a1b2c3d4", "-r", "root", "-d", "-f", "json"],
        &config,
    );
    assert_success(&flag_root);
    let flag_root_json = parse_json(&flag_root);
    assert_eq!(flag_root_json["ok"], true, "{flag_root_json}");
}

#[test]
fn old_name_root_is_ordinary_after_switch_to_life() {
    let temp = TempDir::new("vault-root-old-name-ordinary");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let config = temp.path().join("config.yml");
    write_life_config(&config, "");

    write_file(&vault.join("life.md"), "# Life\n");
    write_file(
        &vault.join("_generated/tag_pages/topic/root.md"),
        "# Tag root\n",
    );

    // 1. With only the generated namesake, `albums create root ...` refuses
    //    and gives the configured path (`life.md`) in its hint.
    let create_only_tag = bob_with_config(&vault, &config)
        .args([
            "albums", "create", "root", "shows", "-n", "show", "-s", "Shows.",
            "-d", "-f", "json",
        ])
        .output()
        .expect("albums create under tag-only root");
    assert_eq!(
        create_only_tag.status.code(),
        Some(2),
        "{}",
        format_output(&create_only_tag)
    );
    let tag_json = parse_json(&create_only_tag);
    assert!(
        matches!(
            tag_json["error"]["code"].as_str(),
            Some("album_parent_missing" | "album_parent_unsupported")
        ),
        "{tag_json}"
    );
    assert!(
        tag_json["error"]["hint"]
            .as_str()
            .unwrap_or_default()
            .contains("life.md"),
        "expected life.md in hint: {tag_json}"
    );

    // Explicit missing parent hint also names `life.md`.
    let create_missing = bob_with_config(&vault, &config)
        .args([
            "albums", "create", "nope", "shows", "-n", "show", "-s", "Shows.",
            "-d", "-f", "json",
        ])
        .output()
        .expect("albums create under missing parent");
    assert_eq!(create_missing.status.code(), Some(2));
    let missing_json = parse_json(&create_missing);
    assert_eq!(missing_json["error"]["code"], "album_parent_missing");
    assert!(
        missing_json["error"]["hint"]
            .as_str()
            .unwrap_or_default()
            .contains("life.md"),
        "expected life.md in missing hint: {missing_json}"
    );

    // 2. A task at `@root` targets top-level `root.md` and creates it, never
    //    redirecting to `life.md` or the tag page.
    let life_before = fs::read_to_string(vault.join("life.md")).unwrap();
    let tag_before =
        fs::read_to_string(vault.join("_generated/tag_pages/topic/root.md"))
            .unwrap();
    let capture_out = bob_with_config(&vault, &config)
        .args([
            "capture",
            "-b",
            vault.to_str().unwrap(),
            "-f",
            "json",
            "@root Buy stamps",
        ])
        .output()
        .expect("capture to @root");
    assert_success(&capture_out);
    let cap_json = parse_json(&capture_out);
    assert_eq!(cap_json["route"], "root");
    assert_eq!(cap_json["relative_target"], "root.md");
    assert_eq!(cap_json["placement"], "created");
    assert!(vault.join("root.md").is_file());
    assert!(fs::read_to_string(vault.join("root.md"))
        .unwrap()
        .contains("Buy stamps"));
    assert_eq!(
        fs::read_to_string(vault.join("life.md")).unwrap(),
        life_before
    );
    assert_eq!(
        fs::read_to_string(vault.join("_generated/tag_pages/topic/root.md"))
            .unwrap(),
        tag_before
    );

    // 3. Now top-level `root.md` exists as a plain note (unsupported parent):
    //    `albums create root ...` refuses with `album_parent_unsupported` and
    //    names `life.md` in its hint.
    let create_unsupported = bob_with_config(&vault, &config)
        .args([
            "albums", "create", "root", "shows", "-n", "show", "-s", "Shows.",
            "-d", "-f", "json",
        ])
        .output()
        .expect("albums create under plain root.md");
    assert_eq!(create_unsupported.status.code(), Some(2));
    let unsupported_json = parse_json(&create_unsupported);
    assert_eq!(
        unsupported_json["error"]["code"],
        "album_parent_unsupported"
    );
    assert!(
        unsupported_json["error"]["hint"]
            .as_str()
            .unwrap_or_default()
            .contains("life.md"),
        "expected life.md in unsupported hint: {unsupported_json}"
    );
}

struct MismatchVault {
    temp: TempDir,
    vault: PathBuf,
    matched_config: PathBuf,
    mismatched_config: PathBuf,
}

impl MismatchVault {
    /// Build a vault whose vault-root note is `root_stem` (`root` or `life`),
    /// with both root album schemas (`journal` with `values: area`, `topics`
    /// with `values: root`), an automatic walk whose 3-record outline ring
    /// (`body` -> `cash` -> `dev`: `Z Body` -> `M Cash` -> `A Dev`) differs
    /// from flat title order (`A Dev` -> `M Cash` -> `Z Body`), and Choices
    /// tracks (`tracks: [status]`).
    fn build(name: &str, vault_root_stem: &str) -> Self {
        let temp = TempDir::new(name);
        let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
        let matched_config = temp.path().join("matched.yml");
        let mismatched_config = temp.path().join("mismatched.yml");
        if vault_root_stem == "life" {
            write_life_config(&matched_config, "");
            write_file(&mismatched_config, "plan: {}\n");
        } else {
            write_file(&matched_config, "plan: {}\n");
            write_life_config(&mismatched_config, "");
        }

        write_file(
            &vault.join(format!("{vault_root_stem}.md")),
            &format!("# {vault_root_stem}\n"),
        );
        // `body` -> `cash` -> `dev` in AreaGraph outline order, while record
        // titles `Z Body` > `M Cash` > `A Dev` invert that 3-record ring under
        // flat title sort.
        for (stem, title) in
            [("body", "Body"), ("cash", "Cash"), ("dev", "Dev")]
        {
            write_file(
                &vault.join(format!("{stem}.md")),
                &format!(
                    "---\ntype: \"[[area]]\"\nparent: \"[[{vault_root_stem}]]\"\n---\n\n# {title}\n"
                ),
            );
        }
        write_file(
            &vault.join("journal.md"),
            &format!(
                concat!(
                    "---\n",
                    "type: \"[[album]]\"\n",
                    "parent: \"[[{root}]]\"\n",
                    "summary: Area-keyed journal.\n",
                    "tracks: [status]\n",
                    "record:\n",
                    "  noun: entry\n",
                    "  label: Entry\n",
                    "  fields:\n",
                    "    area:\n",
                    "      label: Area\n",
                    "      description: Life area.\n",
                    "      required: true\n",
                    "      values: area\n",
                    "    status:\n",
                    "      label: Status\n",
                    "      description: Entry status.\n",
                    "      values:\n",
                    "        open:\n",
                    "          label: Open\n",
                    "          description: Open entry.\n",
                    "        done:\n",
                    "          label: Done\n",
                    "          description: Done entry.\n",
                    "---\n\n",
                    "# Journal\n",
                ),
                root = vault_root_stem,
            ),
        );
        for (slug, title, area, status) in [
            ("z_body", "Z Body", "body", "open"),
            ("m_cash", "M Cash", "cash", "open"),
            ("a_dev", "A Dev", "dev", "done"),
        ] {
            write_file(
                &vault.join(format!("journal/{slug}.md")),
                &format!(
                    "---\nparent: \"[[journal]]\"\ntype: \"[[entry]]\"\ntitle: {title}\narea: \"[[{area}]]\"\nstatus: {status}\ncreated: 2026-12-01\n---\n\n# {title}\n"
                ),
            );
        }
        write_file(
            &vault.join("topics.md"),
            &format!(
                concat!(
                    "---\n",
                    "type: \"[[album]]\"\n",
                    "parent: \"[[{root}]]\"\n",
                    "summary: Root-keyed topics.\n",
                    "tracks: [status]\n",
                    "record:\n",
                    "  noun: topic\n",
                    "  label: Topic\n",
                    "  fields:\n",
                    "    root:\n",
                    "      label: Root\n",
                    "      description: Area or root project.\n",
                    "      required: true\n",
                    "      values: root\n",
                    "    status:\n",
                    "      label: Status\n",
                    "      description: Topic status.\n",
                    "      values:\n",
                    "        open:\n",
                    "          label: Open\n",
                    "          description: Open topic.\n",
                    "        done:\n",
                    "          label: Done\n",
                    "          description: Done topic.\n",
                    "---\n\n",
                    "# Topics\n",
                ),
                root = vault_root_stem,
            ),
        );
        for (slug, title, area, status) in [
            ("z_body", "Z Body", "body", "open"),
            ("m_cash", "M Cash", "cash", "open"),
            ("a_dev", "A Dev", "dev", "done"),
        ] {
            write_file(
                &vault.join(format!("topics/{slug}.md")),
                &format!(
                    "---\nparent: \"[[topics]]\"\ntype: \"[[topic]]\"\ntitle: {title}\nroot: \"[[{area}]]\"\nstatus: {status}\ncreated: 2026-12-01\n---\n\n# {title}\n"
                ),
            );
        }
        commit_all(&vault, "mismatch rehearsal fixture");

        let fixture = Self {
            temp,
            vault,
            matched_config,
            mismatched_config,
        };
        // Sync under matched config so indexes, walks, and Choices tracks start current.
        let sync = fixture
            .run(&fixture.matched_config, &["albums", "sync", "-f", "json"]);
        assert_success(&sync);
        assert!(fixture
            .vault
            .join("journal/tracks/status/open.md")
            .is_file());
        assert!(fixture.vault.join("topics/tracks/status/open.md").is_file());
        // Verify automatic walk puts Z Body -> M Cash -> A Dev (differs from title order).
        let journal_z =
            fs::read_to_string(fixture.vault.join("journal/z_body.md"))
                .unwrap();
        assert!(
            journal_z.contains("[[journal/m_cash|M Cash ›]]"),
            "expected outline order Z Body -> M Cash:\n{journal_z}"
        );
        let topics_z =
            fs::read_to_string(fixture.vault.join("topics/z_body.md")).unwrap();
        assert!(
            topics_z.contains("[[topics/m_cash|M Cash ›]]"),
            "expected root order Z Body -> M Cash:\n{topics_z}"
        );
        fixture
    }

    fn run(&self, config: &Path, args: &[&str]) -> Output {
        bob_with_config(&self.vault, config)
            .args(args)
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .output()
            .expect("run mismatch bob")
    }
}

fn changes_by_kind(sync_json: &Value, kind: &str) -> Vec<(String, String)> {
    sync_json["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == kind)
        .map(|change| {
            (
                change["path"].as_str().unwrap().to_owned(),
                change["action"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn config_mismatch_rehearsal_both_directions() {
    for (label, vault_root_stem) in [
        ("vault_life_config_root", "life"),
        ("vault_root_config_life", "root"),
    ] {
        let fixture = MismatchVault::build(label, vault_root_stem);

        // Matched control: sync -d is a clean no-op, and both record captures succeed.
        let control_sync = parse_json(&fixture.run(
            &fixture.matched_config,
            &["albums", "sync", "-d", "-f", "json"],
        ));
        assert_eq!(control_sync["ok"], true, "{label}: {control_sync}");
        assert!(
            control_sync["changes"].as_array().unwrap().is_empty(),
            "{label}: control should propose zero changes: {control_sync}"
        );

        let journal_draft =
            "Mid Entry @journal/\n- area:: [[body]]\n- status:: open";
        let topics_draft =
            "Mid Topic @topics/\n- root:: [[body]]\n- status:: open";
        let control_journal_cap = parse_json(&fixture.run(
            &fixture.matched_config,
            &["capture", "-d", "-f", "json", journal_draft],
        ));
        let control_topics_cap = parse_json(&fixture.run(
            &fixture.matched_config,
            &["capture", "-d", "-f", "json", topics_draft],
        ));
        assert_eq!(control_journal_cap["ok"], true, "{label}");
        assert_eq!(control_topics_cap["ok"], true, "{label}");

        // Mismatched config: inspect index, walk, track edits, track removals,
        // and both record capture dry runs separately.
        let mismatch_sync_out = fixture.run(
            &fixture.mismatched_config,
            &["albums", "sync", "-d", "-f", "json"],
        );
        let mismatch_sync = parse_json(&mismatch_sync_out);
        let index_changes = changes_by_kind(&mismatch_sync, "index");
        let walk_changes = changes_by_kind(&mismatch_sync, "walk");
        let track_changes = changes_by_kind(&mismatch_sync, "track");
        let track_removals: Vec<_> = track_changes
            .iter()
            .filter(|(_, action)| action == "remove" || action == "delete")
            .cloned()
            .collect();

        // Both albums lose root-album identity and report parent/field errors.
        let mismatch_albums = mismatch_sync["albums"].as_array().unwrap();
        assert_eq!(mismatch_albums.len(), 2, "{label}: {mismatch_sync}");
        for album in mismatch_albums {
            assert_eq!(album["root_album"], false, "{label}: {album}");
            assert_eq!(album["walk_by_origin"], "none", "{label}: {album}");
            assert_eq!(album["tracks"]["state"], "held", "{label}: {album}");
            assert!(
                album["issues"].as_array().unwrap().iter().any(|issue| {
                    matches!(
                        issue["code"].as_str(),
                        Some(
                            "album_area_needs_root"
                                | "album_root_field_needs_root"
                        )
                    )
                }),
                "{label}: expected root-field mismatch finding: {album}"
            );
        }

        // Index edits and Choices tracks are held (zero index changes, zero
        // track writes, zero track removals), while walk edits ARE proposed
        // because losing `root_default` falls back to flat title order!
        // This documents the exact hazard cutover guards against by keeping
        // writers and Obsidian idle during the switch.
        assert!(
            index_changes.is_empty(),
            "{label}: index must be held on invalid root album: {index_changes:?}"
        );
        assert!(
            track_changes.is_empty(),
            "{label}: tracks must be held on invalid root album: {track_changes:?}"
        );
        assert!(
            track_removals.is_empty(),
            "{label}: track removals must be held: {track_removals:?}"
        );
        assert_eq!(
            walk_changes.len(),
            6,
            "{label}: losing root_default reorders both 3-record walks to title order: {walk_changes:?}"
        );

        // Valid record captures against both schemas refuse with
        // `album_schema_invalid` and write nothing.
        for (schema, draft) in [("area", journal_draft), ("root", topics_draft)]
        {
            let cap_out = fixture.run(
                &fixture.mismatched_config,
                &["capture", "-d", "-f", "json", draft],
            );
            assert_eq!(
                cap_out.status.code(),
                Some(2),
                "{label}/{schema}: {}",
                format_output(&cap_out)
            );
            let cap_json = parse_json(&cap_out);
            assert_eq!(
                cap_json["code"], "album_schema_invalid",
                "{label}/{schema}: {cap_json}"
            );
        }

        // Restore agreement: verify sync -d returns to 0 changes and both
        // record capture dry runs match the original control plans.
        let restored_sync = parse_json(&fixture.run(
            &fixture.matched_config,
            &["albums", "sync", "-d", "-f", "json"],
        ));
        assert_eq!(restored_sync["ok"], true, "{label}");
        assert!(
            restored_sync["changes"].as_array().unwrap().is_empty(),
            "{label}: restored sync must be clean: {restored_sync}"
        );
        let restored_journal_cap = parse_json(&fixture.run(
            &fixture.matched_config,
            &["capture", "-d", "-f", "json", journal_draft],
        ));
        let restored_topics_cap = parse_json(&fixture.run(
            &fixture.matched_config,
            &["capture", "-d", "-f", "json", topics_draft],
        ));
        assert_eq!(restored_journal_cap, control_journal_cap, "{label}");
        assert_eq!(restored_topics_cap, control_topics_cap, "{label}");
    }
}
