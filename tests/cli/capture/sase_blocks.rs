//! Public SASE payload ranges and client isolation contract.

use crate::support::*;
use serde_json::Value;
use std::fs;

fn parse(raw: &str) -> Value {
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .output()
        .expect("run capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("parse JSON")
}

fn parse_with_config(raw: &str, config_text: &str) -> Value {
    let temp = tempfile::tempdir().expect("config tempdir");
    let config = temp.path().join("config.yaml");
    fs::write(&config, config_text).expect("write config");
    let output = bob_command()
        .arg("capture-parse")
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .env("BOB_CONFIG_FILE", config)
        .output()
        .expect("run configured capture-parse");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("parse JSON")
}

fn complete(raw: &str, cursor: usize) -> Value {
    let output = bob_command()
        .arg("capture-complete")
        .arg("-c")
        .arg(cursor.to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .output()
        .expect("run capture-complete");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("completion JSON")
}

fn rewrite(raw: &str, cursor: usize) -> Value {
    let output = bob_command()
        .arg("capture-rewrite")
        .arg("-c")
        .arg(cursor.to_string())
        .arg("-f")
        .arg("json")
        .arg("--")
        .arg(raw)
        .output()
        .expect("run capture-rewrite");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("rewrite JSON")
}

fn capture_dry_run(
    vault: &std::path::Path,
    config: &std::path::Path,
    raw: &str,
) -> Value {
    let output = bob_command()
        .arg("capture")
        .arg("-b")
        .arg(vault)
        .arg("--dry-run")
        .args(["-f", "json", "--", raw])
        .env("BOB_NOW", "2026-10-07 13:40:00")
        .env("BOB_CONFIG_FILE", config)
        .env_remove("BOB_TEST_AGENT_NAME")
        .env("TZ", "UTC0")
        .output()
        .expect("run capture dry-run");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("capture JSON")
}

fn payload_spans(value: &Value) -> Vec<&Value> {
    value["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .filter(|span| span["kind"] == "sase_block_payload")
        .collect()
}

#[test]
fn mac_client_examples_match_the_payload_projection_of_capture_parse() {
    let examples: Vec<Value> = serde_json::from_str(include_str!(
        "../../fixtures/capture_sase/parse.json"
    ))
    .unwrap();
    for example in examples {
        let value = parse(example["input"].as_str().unwrap());
        for key in ["schema_version", "grammar", "input", "mode", "needs"] {
            assert_eq!(value[key], example[key], "{key}: {value}");
        }
        assert_eq!(
            serde_json::json!(payload_spans(&value)),
            example["spans"],
            "{value}"
        );
    }
}

#[test]
fn payload_templates_are_literal_during_parse_and_expansion() {
    for raw in [
        "@work Draft %sase: {0} %t\n\nSecond task",
        "@work Draft\n```sase\n%t {0} [[fake]]\n```\n\nSecond task",
    ] {
        let value = parse(raw);
        assert!(value["template"].is_null(), "{value}");
        assert!(
            value["diagnostics"].as_array().unwrap().is_empty(),
            "{value}"
        );
        assert_eq!(payload_spans(&value).len(), 1, "{value}");
        let expanded = bob_command()
            .args(["capture", "--expand", "--", raw])
            .output()
            .expect("expand recipe");
        assert_success(&expanded);
        assert_eq!(stdout(&expanded), raw);
    }
}

#[test]
fn inline_payload_has_utf8_ranges_and_opaque_marker_contents() {
    let raw = "@work 🚀 Fix %sase: 🚲 #plan @fake+task [[decoy]] %o:agent @fake^block x=~1200\r\n";
    let value = parse(raw);
    assert_eq!(value["grammar"], 70);
    let spans = payload_spans(&value);
    assert_eq!(spans.len(), 1, "{value}");
    let start = raw.find('🚲').expect("payload emoji");
    let end = raw.trim_end_matches("\r\n").len();
    assert_eq!(spans[0]["start"], start);
    assert_eq!(spans[0]["end"], end);
    assert_eq!(
        spans[0]["sase_payload_source"],
        serde_json::json!({
            "line_start": 0,
            "marker_start": raw.find("%sase:").unwrap(),
            "marker_end": raw.find("%sase:").unwrap() + "%sase:".len(),
            "structural_prefix": "",
            "line_ending": "\r\n"
        })
    );
    assert!(value["spans"].as_array().unwrap().iter().all(|span| {
        span["kind"] == "sase_block_payload"
            || (span["end"].as_u64().unwrap() <= start as u64
                || span["start"].as_u64().unwrap() >= end as u64)
    }));
    assert!(
        value["diagnostics"].as_array().unwrap().is_empty(),
        "{value}"
    );
}

#[test]
fn configured_inline_machine_has_a_colored_span_and_unknowns_get_a_fix() {
    let config = concat!(
        "agents:\n",
        "  writer: athena\n",
        "  machines:\n",
        "    - name: athena\n      label: home\n      color: blue\n",
        "    - name: apollo\n      label: rendezvous\n      color: orange\n",
    );
    let raw = "@work Fix %sase:apollo #plan";
    let value = parse_with_config(raw, config);
    assert_eq!(value["grammar"], 70, "{value}");
    let machine = value["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["kind"] == "sase_machine")
        .expect("machine span");
    assert_eq!(machine["hue"], "orange", "{value}");
    assert_eq!(
        &raw[machine["start"].as_u64().unwrap() as usize
            ..machine["end"].as_u64().unwrap() as usize],
        "apollo"
    );
    assert_eq!(
        &raw[payload_spans(&value)[0]["start"].as_u64().unwrap() as usize
            ..payload_spans(&value)[0]["end"].as_u64().unwrap() as usize],
        "#plan"
    );
    assert_eq!(
        payload_spans(&value)[0]["sase_payload_source"]["marker_start"],
        raw.find("%sase:").unwrap()
    );

    let unknown = parse_with_config("@work Fix %sase:apolo #plan", config);
    assert_eq!(
        unknown["diagnostics"][0]["code"], "unknown_sase_machine",
        "{unknown}"
    );
    assert!(
        unknown["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("%sase:apollo #plan"),
        "{unknown}"
    );
}

#[test]
fn an_old_machine_name_keeps_the_color_of_its_row() {
    let config = concat!(
        "agents:\n",
        "  machines:\n",
        "    - {name: athena, label: home, color: blue}\n",
        "    - {name: hypnos, hosts: [mac], label: MacBook, color: green}\n",
    );
    for (raw, text) in [
        ("@work Fix %sase:mac #plan", "mac"),
        ("@work Fix\n```sase @Mac\n#plan\n```", "@Mac"),
    ] {
        let value = parse_with_config(raw, config);
        assert_eq!(value["diagnostics"], serde_json::json!([]), "{value}");
        let machine = value["spans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|span| span["kind"] == "sase_machine")
            .expect("machine span");
        assert_eq!(machine["hue"], "green", "{value}");
        let at = |key: &str| machine[key].as_u64().unwrap() as usize;
        assert_eq!(&raw[at("start")..at("end")], text);
    }
}

#[test]
fn fenced_payload_maps_indentation_and_crlf_including_empty_lines() {
    let raw = concat!(
        "@work 🚀 Fix\r\n",
        "\t```sase\r\n",
        "\t+demo #plan\r\n",
        "\t\r\n",
        "\tCheck {{ bead_id }}\r\n",
        "\t```\r\n",
    );
    let value = parse(raw);
    assert_eq!(value["grammar"], 70);
    let spans = payload_spans(&value);
    assert_eq!(spans.len(), 3, "{value}");
    assert_eq!(
        &raw[spans[0]["start"].as_u64().unwrap() as usize
            ..spans[0]["end"].as_u64().unwrap() as usize],
        "+demo #plan"
    );
    assert_eq!(
        spans[0]["sase_payload_source"],
        serde_json::json!({
            "line_start": raw.find("\t+demo").unwrap(),
            "marker_start": raw.find("\t```sase").unwrap(),
            "marker_end": raw.find("\t```sase").unwrap() + "\t```sase".len(),
            "structural_prefix": "\t",
            "line_ending": "\r\n"
        })
    );
    assert_eq!(spans[1]["start"], spans[1]["end"]);
    assert_eq!(spans[1]["sase_payload_source"]["structural_prefix"], "\t");
    assert_eq!(spans[1]["sase_payload_source"]["line_ending"], "\r\n");
    assert_eq!(
        &raw[spans[2]["start"].as_u64().unwrap() as usize
            ..spans[2]["end"].as_u64().unwrap() as usize],
        "Check {{ bead_id }}"
    );
    let payload_ranges: Vec<(u64, u64)> = spans
        .iter()
        .map(|span| {
            (
                span["start"].as_u64().unwrap(),
                span["end"].as_u64().unwrap(),
            )
        })
        .collect();
    assert!(value["spans"].as_array().unwrap().iter().all(|span| {
        span["kind"] == "sase_block_payload"
            || payload_ranges.iter().all(|(start, end)| {
                span["end"].as_u64().unwrap() <= *start
                    || span["start"].as_u64().unwrap() >= *end
            })
    }));
}

#[test]
fn completion_and_rewrite_do_not_interpret_recipe_payloads() {
    for raw in [
        "@work Draft %sase: #plan @fake+task",
        "@work Draft\n```sase\n#plan @fake+task\n```",
    ] {
        let cursor = raw.find("#plan").unwrap() + "#plan".len();
        let completion = complete(raw, cursor);
        assert_eq!(completion["grammar"], 70, "{completion}");
        assert!(completion["context"].is_null(), "{completion}");
        assert!(completion["auto_apply"].is_null(), "{completion}");
        assert!(completion["candidates"].as_array().unwrap().is_empty());

        let rewrite = rewrite(raw, cursor);
        assert_eq!(rewrite["changed"], false, "{rewrite}");
        assert_eq!(rewrite["text"], raw, "{rewrite}");
        assert!(rewrite["rule"].is_null(), "{rewrite}");
    }

    for (key, sigil) in [("/", "#"), ("\\", "%")] {
        let raw = format!("{key} %sase: @fake+task #agent");
        let rewrite = rewrite(&raw, 1);
        assert_eq!(rewrite["changed"], true, "{rewrite}");
        assert_eq!(
            rewrite["text"],
            format!("{sigil} %sase: @fake+task #agent"),
            "{rewrite}"
        );
    }
}

#[test]
fn public_capture_dry_run_previews_a_grammar_52_recipe() {
    let temp = TempDir::new("bob-cli-capture-sase-block-preview");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    fs::write(vault.join("cash.md"), "# Tasks\n").expect("write route note");
    let config = temp.path().join("config.yml");
    fs::write(&config, "").expect("write empty config");

    let value = capture_dry_run(&vault, &config, "@cash Draft %sase: #plan");
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["dry_run"], true, "{value}");
    let rows = value["preview_rows"].as_array().expect("preview rows");
    assert!(
        rows.iter().any(|row| row["text"] == "\t```sase"),
        "{rows:?}"
    );
    assert!(rows.iter().any(|row| row["text"] == "\t#plan"), "{rows:?}");
    assert!(rows.iter().any(|row| row["text"] == "\t```"), "{rows:?}");
    assert_eq!(
        fs::read_to_string(vault.join("cash.md")).expect("read route note"),
        "# Tasks\n",
        "dry-run must not write the recipe"
    );
}

const SASE_GMAIL_URL: &str =
    "https://mail.google.com/mail/u/0/#inbox/FMfcgzGtvsZLkJmbwVjqQlxLrkRdfRqj";

fn gmail_spans(value: &Value) -> Vec<&Value> {
    value["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .filter(|span| span["kind"] == "gmail_url")
        .collect()
}

#[test]
fn sase_payloads_do_not_emit_gmail_or_relation_grammar() {
    let inline = format!("@work Fix %sase: check {SASE_GMAIL_URL}");
    let value = parse(&inline);
    let payloads = payload_spans(&value);
    assert_eq!(payloads.len(), 1, "{value}");
    assert_eq!(
        &inline[payloads[0]["start"].as_u64().unwrap() as usize
            ..payloads[0]["end"].as_u64().unwrap() as usize],
        format!("check {SASE_GMAIL_URL}")
    );
    assert!(gmail_spans(&value).is_empty(), "{value}");
    assert!(value.get("relation_grammar").is_none(), "{value}");

    let fenced =
        format!("@work Fix\n\t```sase\n\tcheck {SASE_GMAIL_URL}\n\t``` ");
    let value = parse(&fenced);
    let payloads = payload_spans(&value);
    assert_eq!(payloads.len(), 1, "{value}");
    assert_eq!(
        &fenced[payloads[0]["start"].as_u64().unwrap() as usize
            ..payloads[0]["end"].as_u64().unwrap() as usize],
        format!("check {SASE_GMAIL_URL}")
    );
    assert!(gmail_spans(&value).is_empty(), "{value}");

    let tilde = parse("@work Fix %sase: check ~/foo");
    assert!(tilde.get("relation_grammar").is_none(), "{tilde}");
    let fence = parse("@work Fix\n~~~sase\n#plan\n~~~");
    assert!(fence.get("relation_grammar").is_none(), "{fence}");
}

#[test]
fn marker_directive_span_covers_the_sase_token_only() {
    let raw = "Fix @work:demo %o:agent %sase: ";
    let value = parse(raw);
    assert_eq!(value["grammar"], 70);
    let spans = value["spans"].as_array().expect("spans");
    let marker = spans
        .iter()
        .find(|span| span["kind"] == "directive")
        .expect("marker directive");
    assert_eq!(marker["start"], 24);
    assert_eq!(marker["end"], 30);
    assert_eq!(&raw[24..30], "%sase:");
    let payloads = payload_spans(&value);
    assert_eq!(payloads.len(), 1, "{value}");
    assert_eq!(payloads[0]["start"], 31);
    assert_eq!(payloads[0]["end"], 31);

    let clear = parse("@work+demo %sase!");
    let marker = clear["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["kind"] == "directive")
        .expect("clear marker");
    assert_eq!(
        &"@work+demo %sase!"[marker["start"].as_u64().unwrap() as usize
            ..marker["end"].as_u64().unwrap() as usize],
        "%sase!"
    );

    let pictured = "Fix @work:demo %o:agent %sa";
    let completion = complete(pictured, pictured.len());
    assert_eq!(completion["grammar"], 70);
    let rows = completion["candidates"].as_array().expect("rows");
    assert_eq!(rows.len(), 1, "{completion}");
    assert_eq!(rows[0]["token"], "%sase:");
    assert_eq!(rows[0]["replacement"], "\n  %sase: ");
    assert_eq!(rows[0]["cursor_after"], 34);
    assert!(rows[0].get("continuation").is_none());

    let rewrite = rewrite(pictured, pictured.len());
    assert_eq!(rewrite["rule"], "expand_sase_directive");
    assert_eq!(rewrite["text"], "Fix @work:demo %o:agent \n  %sase: ");
    assert_eq!(rewrite["cursor"], 34);
}

#[test]
fn template_sase_payloads_do_not_emit_gmail_spans() {
    let raw =
        format!("%t @work Fix {{0}} %sase: #agent {SASE_GMAIL_URL}\n\nitem");
    let value = parse(&raw);
    assert!(gmail_spans(&value).is_empty(), "{value}");
    let payloads = payload_spans(&value);
    assert_eq!(payloads.len(), 1, "{value}");
    assert_eq!(
        &raw[payloads[0]["start"].as_u64().unwrap() as usize
            ..payloads[0]["end"].as_u64().unwrap() as usize],
        format!("#agent {SASE_GMAIL_URL}")
    );
}

const TWO_MACHINES: &str = concat!(
    "agents:\n",
    "  writer: athena\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue}\n",
    "    - {name: apollo, label: rendezvous server, color: orange}\n",
);

/// Run a cursor command (`capture-complete`, `capture-rewrite`) at the end
/// of `raw` with two configured machines.
fn at_end_with_machines(command: &str, raw: &str) -> Value {
    let temp = tempfile::tempdir().expect("config tempdir");
    let config = temp.path().join("config.yaml");
    fs::write(&config, TWO_MACHINES).expect("write config");
    let output = bob_command()
        .arg(command)
        .arg("-c")
        .arg(raw.len().to_string())
        .args(["-f", "json", "--", raw])
        .env("BOB_CONFIG_FILE", config)
        .output()
        .expect("run cursor command");
    assert_success(&output);
    serde_json::from_str(stdout(&output).trim()).expect("JSON")
}

#[test]
fn percent_o_a_chains_into_the_machine_menu() {
    let raw = "@work Fix sink %o:a";
    let tags = at_end_with_machines("capture-complete", raw);
    assert_eq!(tags["schema_version"], 1, "{tags}");
    assert_eq!(tags["grammar"], 70, "{tags}");
    assert_eq!(tags["context"], "task_tag", "{tags}");
    let proposal = &tags["auto_apply"];
    assert_eq!(proposal["overtype"], "gent", "{tags}");
    assert_eq!(
        proposal["lead"],
        serde_json::json!({
            "text": "%sase:",
            "insert_at": 23,
            "insertion": "\n  %sase:",
            "cursor_after": 32,
            "continuation": {"cursor": 32, "next_missing_field": false},
            "footer_hint": "⏎ default · ⌫ keep %o:agent",
        }),
        "{tags}"
    );

    let menu = at_end_with_machines(
        "capture-complete",
        "@work Fix sink %o:agent %sase:",
    );
    assert_eq!(menu["context"], "sase_machine", "{menu}");
    assert_eq!(menu["replacement"]["start"], 30, "{menu}");
    assert_eq!(menu["replacement"]["end"], 30, "{menu}");
    assert!(menu["initial_selection"].is_null(), "{menu}");
    assert_eq!(menu["place_menu"]["title"], "Machine", "{menu}");
    assert_eq!(menu["place_menu"]["caption"], "Where should this run?");
    assert_eq!(
        menu["candidates"],
        serde_json::json!([
            {
                "name": "athena",
                "label": "home server",
                "detail": "default · home server",
                "default": true,
                "hue": "blue",
                "accelerator": "t",
                "replacement": "athena ",
                "cursor_after": 37,
            },
            {
                "name": "apollo",
                "label": "rendezvous server",
                "detail": "rendezvous server",
                "hue": "orange",
                "accelerator": "p",
                "replacement": "apollo ",
                "cursor_after": 37,
            },
        ]),
        "{menu}"
    );

    let picked = at_end_with_machines(
        "capture-complete",
        "@work Fix sink %o:agent %sase:p",
    );
    assert_eq!(picked["auto_apply"]["overtype"], " ", "{picked}");
    assert_eq!(picked["auto_apply"]["peel"]["text"], "", "{picked}");
    assert_eq!(picked["candidates"][0]["replacement"], "apollo ");

    // Without `agents.machines` neither the lead nor the menu exists.
    assert!(complete(raw, raw.len())["auto_apply"].get("lead").is_none());
    let raw = "@work Fix sink %sase:";
    assert!(complete(raw, raw.len())["context"].is_null());
}

#[test]
fn an_existing_task_lead_names_the_preview_fact_it_needs() {
    let value = at_end_with_machines("capture-complete", "@work+demo %o:a");
    assert_eq!(
        value["auto_apply"]["lead"]["requires"],
        serde_json::json!({"existing_sase_block": "absent"}),
        "{value}"
    );
}

#[test]
fn percent_sa_stops_in_the_machine_menu_and_a_sigil_leaves_it() {
    let raw = "@work Fix sink %sa";
    let value = at_end_with_machines("capture-rewrite", raw);
    assert_eq!(value["rule"], "expand_sase_directive", "{value}");
    assert_eq!(value["text"], "@work Fix sink \n  %sase:", "{value}");
    assert_eq!(value["cursor"], 24, "{value}");
    let plain = rewrite(raw, raw.len());
    assert_eq!(plain["text"], "@work Fix sink \n  %sase: ", "{plain}");
    assert_eq!(plain["cursor"], 25, "{plain}");

    let raw = "@work Fix sink %sase:#";
    let value = at_end_with_machines("capture-rewrite", raw);
    assert_eq!(value["rule"], "space_sase_recipe", "{value}");
    assert_eq!(value["text"], "@work Fix sink %sase: #", "{value}");
    assert_eq!(value["cursor"], 23, "{value}");
    assert_eq!(rewrite(raw, raw.len())["changed"], false);
}

#[test]
fn a_machine_name_after_the_separator_space_is_recipe_text() {
    let raw = "@work Fix sink %sase: apollo disk is full";
    let value = parse_with_config(raw, TWO_MACHINES);
    assert!(
        value["diagnostics"].as_array().unwrap().is_empty(),
        "{value}"
    );
    assert!(
        value["spans"]
            .as_array()
            .unwrap()
            .iter()
            .all(|span| span["kind"] != "sase_machine"),
        "{value}"
    );
    let span = payload_spans(&value)[0];
    assert_eq!(
        &raw[span["start"].as_u64().unwrap() as usize
            ..span["end"].as_u64().unwrap() as usize],
        "apollo disk is full"
    );
}

#[test]
fn machine_menu_appends_cached_capacity_without_fetching_or_locking() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = temp.path().join("config.yaml");
    fs::write(
        &config,
        concat!(
            "agents:\n",
            "  writer: athena\n",
            "  machines:\n",
            "    - {name: athena, label: home server, color: blue, gateway_url: https://athena.example:8443}\n",
            "    - {name: apollo, label: rendezvous server, color: orange, gateway_url: https://apollo.example:8443}\n",
            "    - {name: mac, label: laptop, color: green, gateway_url: https://mac.example:8443}\n",
        ),
    )
    .expect("write config");
    let state = temp.path().join("state");
    let curl_marker = temp.path().join("curl-ran");
    let fake_curl = temp.path().join("fake-curl.sh");
    write_executable(
        &fake_curl,
        &format!(
            "#!/bin/sh\necho ran > '{}'\nexit 99\n",
            curl_marker.display()
        ),
    );

    let run = |now: &str| -> Value {
        let raw = "@work Fix sink %o:agent %sase:";
        let output = bob_command()
            .arg("capture-complete")
            .arg("-c")
            .arg(raw.len().to_string())
            .args(["-f", "json", "--", raw])
            .env("BOB_CONFIG_FILE", &config)
            .env("XDG_STATE_HOME", &state)
            .env("BOB_AGENTS_CURL", &fake_curl)
            .env("BOB_NOW", now)
            .output()
            .expect("run capture-complete");
        assert_success(&output);
        serde_json::from_str(stdout(&output).trim()).expect("JSON")
    };

    // Missing cache adds nothing and never touches state or spawns curl.
    let empty = run("2026-12-28T20:41:00Z");
    assert_eq!(empty["candidates"][0]["detail"], "default · home server");
    assert_eq!(empty["candidates"][1]["detail"], "rendezvous server");
    assert_eq!(empty["candidates"][2]["detail"], "laptop");
    assert!(!curl_marker.exists(), "must never invoke curl");
    assert!(!state.exists(), "must never create state dir or lock");

    // Live readings append headlines; stale reading adds nothing.
    let agents_dir = state.join("bob-cli/agents");
    fs::create_dir_all(&agents_dir).expect("create agents dir");
    let cache_path = agents_dir.join("capacity.json");
    let cache_json = serde_json::json!({
        "cache_version": 1,
        "generation": 1,
        "fetched_at": "2026-12-28T20:40:30.000Z",
        "machines": [
            {
                "name": "athena",
                "gateway_url": "https://athena.example:8443",
                "last_good": {
                    "as_of": "2026-12-28T20:40:00Z",
                    "state": "ok",
                    "used": 6.25,
                    "limit": 8.0,
                    "free": 1.75,
                    "room": 1,
                    "queued": 2,
                    "warnings": []
                },
                "last_error": null
            },
            {
                "name": "apollo",
                "gateway_url": "https://apollo.example:8443",
                "last_good": {
                    "as_of": "2026-12-28T20:40:30Z",
                    "state": "blocked",
                    "used": null,
                    "limit": null,
                    "free": null,
                    "room": null,
                    "queued": 1,
                    "warnings": []
                },
                "last_error": null
            },
            {
                "name": "mac",
                "gateway_url": "https://mac.example:8443",
                "last_good": {
                    "as_of": "2026-12-28T20:37:00Z",
                    "state": "ok",
                    "used": 0.0,
                    "limit": 2.0,
                    "free": 2.0,
                    "room": 2,
                    "queued": 0,
                    "warnings": []
                },
                "last_error": null
            }
        ]
    })
    .to_string();
    fs::write(&cache_path, &cache_json).expect("write cache");

    let live = run("2026-12-28T20:41:00Z");
    assert_eq!(live["context"], "sase_machine");
    assert!(live["initial_selection"].is_null());
    assert_eq!(live["candidates"][0]["name"], "athena");
    assert_eq!(live["candidates"][0]["default"], true);
    assert_eq!(live["candidates"][0]["accelerator"], "t");
    assert_eq!(
        live["candidates"][0]["detail"],
        "default · home server · 1 free"
    );
    assert_eq!(live["candidates"][1]["name"], "apollo");
    assert_eq!(live["candidates"][1]["accelerator"], "p");
    assert_eq!(
        live["candidates"][1]["detail"],
        "rendezvous server · blocked"
    );
    assert_eq!(live["candidates"][2]["name"], "mac");
    assert_eq!(live["candidates"][2]["detail"], "laptop");
    assert!(!curl_marker.exists(), "must never invoke curl");
    assert!(
        !agents_dir.join("capacity.lock").exists(),
        "must never touch capacity.lock"
    );
    assert_eq!(
        fs::read_to_string(&cache_path).expect("read cache"),
        cache_json
    );
}

pub(super) const PACING: &str = concat!(
    "agent:\n  name_env: [BOB_TEST_AGENT_NAME]\n",
    "gaps:\n  track_empty: false\n",
    "themes:\n  FIX: blue\n  WORK: red\n",
    "agents:\n  writer: athena\n  capacity_pacing: true\n  machines:\n",
    "    - {name: athena, label: home, color: blue, gateway_url: https://athena.example}\n",
    "    - {name: apollo, label: server, color: orange, gateway_url: https://apollo.example}\n",
);

pub(super) struct AutoVault {
    pub(super) temp: tempfile::TempDir,
}

impl AutoVault {
    pub(super) fn new() -> Self {
        use super::agent_links::{DAY, OPEN_DAY};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let vault = root.join("vault");
        write_blocked_tasks_settings(&vault);
        write_file(
            &vault.join("work.md"),
            concat!(
                "---\ntype: \"[[area]]\"\ntask_type: FIX\n---\n## Tasks\n",
                "- [ ] #task Existing ^ex\n\t```sase @athena\n\t#plan\n\t```\n",
            ),
        );
        write_file(&vault.join(DAY), OPEN_DAY);
        write_file(&root.join("config.yml"), PACING);
        write_executable(
            &root.join("curl"),
            "#!/bin/sh\necho ran >> \"$FAKE_CURL_LOG\"\nexit 7\n",
        );
        Self { temp }
    }

    pub(super) fn command(&self) -> std::process::Command {
        let root = self.temp.path();
        let vault = root.join("vault");
        let mut command = bob_command();
        command
            .arg("capture")
            .arg("-b")
            .arg(&vault)
            .env("BOB_DIR", &vault)
            .env("BOB_DAY_FILE", vault.join(super::agent_links::DAY))
            .env("BOB_CONFIG_FILE", root.join("config.yml"))
            .env("BOB_NOW", "2026-12-22 10:00:00")
            .env("TZ", "UTC0")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", root.join("state"))
            .env("BOB_AGENTS_CURL", root.join("curl"))
            .env("FAKE_CURL_LOG", root.join("curl.log"))
            .env_remove("BOB_TEST_AGENT_NAME");
        command
    }

    pub(super) fn capture(&self, draft: &str, preview: bool) -> Value {
        let mut command = self.command();
        if preview {
            command.arg("--dry-run");
        }
        let output =
            command.args(["-f", "json", "--", draft]).output().unwrap();
        assert_success(&output);
        serde_json::from_str(&stdout(&output)).unwrap()
    }

    /// Live for pacing, older than the capacity command's fetch interval.
    pub(super) fn cache(&self, athena: u64, apollo: u64) {
        let row = |name: &str, free: u64| {
            serde_json::json!({
                "name": name, "gateway_url": format!("https://{name}.example"),
                "last_good": {
                    "as_of": "2026-12-22T09:59:00Z", "state": "ok", "limit": 5,
                    "used": 5 - free, "free": free, "room": free, "queued": 0, "warnings": []
                }
            })
        };
        write_file(
            &self.temp.path().join("state/bob-cli/agents/capacity.json"),
            &serde_json::json!({
                "cache_version": 1, "fetched_at": "2026-12-22T09:59:00Z",
                "machines": [row("athena", athena), row("apollo", apollo)]
            })
            .to_string(),
        );
    }

    fn work(&self) -> String {
        let vault = self.temp.path().join("vault");
        for (path, bytes) in tree_files(&vault) {
            assert!(
                !String::from_utf8_lossy(&bytes)
                    .to_ascii_lowercase()
                    .contains("@auto"),
                "{path:?}"
            );
        }
        fs::read_to_string(vault.join("work.md")).unwrap()
    }
}

#[test]
fn auto_has_a_neutral_span_and_reports_config_refusals() {
    let raw = "🚲 Fix %sase:AuTo #plan";
    let parsed = parse_with_config(raw, PACING);
    let span = parsed["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|span| span["kind"] == "sase_machine")
        .unwrap();
    let at = |key: &str| span[key].as_u64().unwrap() as usize;
    assert_eq!(&raw[at("start")..at("end")], "AuTo");
    assert!(span.get("hue").is_none(), "{span}");
    assert!(
        parsed["diagnostics"].as_array().unwrap().is_empty(),
        "{parsed}"
    );

    let vault = AutoVault::new();
    let before = vault.work();
    for (config, code) in [
        (
            PACING.replace("capacity_pacing: true", "capacity_pacing: false"),
            "capacity_pacing_off",
        ),
        (
            PACING.replace("label:", "capacity_pacing: false, label:"),
            "capacity_pacing_excluded",
        ),
        (
            PACING.replace("capacity_pacing: true", "capacity_pacing: on"),
            "config_invalid",
        ),
    ] {
        write_file(&vault.temp.path().join("config.yml"), &config);
        let parsed = parse_with_config(raw, &config);
        assert_eq!(parsed["diagnostics"][0]["code"], code, "{parsed}");
        let output = vault
            .command()
            .args(["-f", "json", "--", "@work Fix %sase:auto"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error: Value = serde_json::from_str(&stdout(&output)).unwrap();
        assert_eq!(error["code"], code, "{error}");
        assert!(
            error["error"].as_str().unwrap().contains("capacity_pacing"),
            "{error}"
        );
        assert_eq!(vault.work(), before);
    }
    assert!(!vault.temp.path().join("curl.log").exists());
}

#[test]
fn auto_preview_save_and_existing_edits_use_the_real_name() {
    let vault = AutoVault::new();
    vault.cache(1, 2);
    let draft = "@work Fix\n  %sase:AuTo #plan";
    let preview = vault.capture(draft, true);
    let human = vault
        .command()
        .args(["--dry-run", "--", draft])
        .output()
        .unwrap();
    assert_success(&human);
    assert!(
        stdout(&human).contains("runs on ● apollo · auto · 40% free"),
        "{}",
        stdout(&human)
    );
    let saved = vault.capture(draft, false);
    assert_eq!(saved["machine"], "apollo", "{saved}");
    assert_eq!(
        saved["machine_pick"],
        serde_json::json!({
            "source": "auto", "reason": "room", "hue": "orange", "summary": "auto · 40% free"
        })
    );
    for key in ["machine", "machine_pick", "preview_rows"] {
        assert_eq!(preview[key], saved[key], "{key}");
    }
    assert!(vault.work().contains("\t```sase @apollo\n\t#plan\n\t```"));
    let saved =
        vault.capture("@work Fence\n```sase @AUTO\n#commit\n```", false);
    assert_eq!(saved["machine"], "apollo");
    assert!(vault.work().contains("\t```sase @apollo\n\t#commit\n\t```"));

    let edit = vault.capture("@work+ex %sase:auto", false);
    assert_eq!(edit["machine"], "apollo");
    assert_eq!(vault.work().matches("sase @apollo\n\t#plan").count(), 2);
    vault.cache(4, 0);
    let manual = vault.capture("@work+ex %sase: #research", false);
    assert!(manual.get("machine_pick").is_none());
    assert!(vault.work().contains("sase @apollo\n\t#research"));
    assert!(!vault.temp.path().join("curl.log").exists());
}

#[test]
fn auto_accounts_for_earlier_agent_items_only() {
    let vault = AutoVault::new();
    vault.cache(1, 2);
    for first in [
        "%o:agent %sase:auto",
        "%o:agent %sase:apollo",
        "#agent %sase:apollo",
        "%sase:auto",
    ] {
        let draft = format!(
            "@work^one First {first}\n\n@work^two Second %o:agent %sase:auto"
        );
        let preview = vault.capture(&draft, true);
        let rows = &preview["captures"];
        assert_eq!(rows[0]["machine"], "apollo", "{preview}");
        assert_eq!(
            rows[1]["machine"],
            if first == "%sase:auto" {
                "apollo"
            } else {
                "athena"
            },
            "{draft}"
        );
    }
    vault.cache(2, 2);
    let preview = vault
        .capture("@work^one First %o:agent\n\n@work Second %sase:auto", true);
    assert_eq!(preview["captures"][1]["machine"], "apollo", "{preview}");

    vault.cache(1, 2);
    let saved = vault.capture(
        concat!(
            "@work^one First %o:agent %sase:auto\n\n",
            "@work^two Second %o:agent %sase:auto",
        ),
        false,
    );
    assert_eq!(saved["captures"][0]["machine"], "apollo");
    assert_eq!(saved["captures"][1]["machine"], "athena");
    assert_eq!(
        saved["captures"][1]["machine_pick"]["summary"],
        "auto · 20% free"
    );
    assert!(vault.work().contains("sase @athena\n\t```"));
    assert!(vault.work().contains("sase @apollo\n\t```"));
}

#[test]
fn auto_only_contacts_gateways_on_save_and_warns_when_offline() {
    let vault = AutoVault::new();
    let root = vault.temp.path();
    let preview = vault.capture("@work Fix %o:agent %sase:auto", true);
    assert_eq!(
        preview["machine_pick"]["summary"],
        "auto · checks again when you save"
    );
    assert!(
        preview["agent_handoff"]["needs"][0]["splice"].is_object(),
        "{preview}"
    );
    assert!(!root.join("curl.log").exists());
    assert!(!root.join("state/bob-cli/agents/capacity.lock").exists());
    let saved = vault.capture("@work Offline %sase:auto", false);
    assert_eq!(saved["machine"], "athena");
    assert_eq!(saved["machine_pick"]["reason"], "unchecked");
    assert_eq!(
        saved["machine_pick"]["summary"],
        "auto · couldn't check capacity"
    );
    assert!(saved["warnings"].as_array().unwrap().iter().any(|warning|
        warning == "couldn't check capacity, so this runs on athena, the default machine"), "{saved}");
    assert!(vault.work().contains("sase @athena\n\t```"));
    assert_eq!(
        fs::read_to_string(root.join("curl.log"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[test]
fn auto_save_uses_a_new_gateway_reading_for_the_whole_draft() {
    let vault = AutoVault::new();
    let root = vault.temp.path();
    write_executable(
        &root.join("curl"),
        r#"#!/bin/sh
for url in "$@"; do :; done
echo "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *apollo.example*) free=2 ;;
  *) free=1 ;;
esac
printf '{"schema_version":1,"age_seconds":0,"state":"ok","limit":5,"used":%d,"free":%d,"room":%d}\n200\n' "$((5-free))" "$free" "$free"
"#,
    );
    let draft = "@work One %sase:auto\n\n@work Two %sase:auto";
    let preview = vault.capture(draft, true);
    assert_eq!(preview["machine_pick"]["reason"], "unchecked");
    assert!(!root.join("curl.log").exists());
    let saved = vault.capture(draft, false);
    for item in saved["captures"].as_array().unwrap() {
        assert_eq!(item["machine"], "apollo", "{item}");
        assert_eq!(item["machine_pick"]["summary"], "auto · 40% free");
    }
    assert_eq!(vault.work().matches("sase @apollo").count(), 2);
    let log = fs::read_to_string(root.join("curl.log")).unwrap();
    assert_eq!(log.lines().count(), 2, "{log}");
}
