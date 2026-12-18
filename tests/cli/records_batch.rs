//! `bob records update -i`: pinned single-record bytes and the batch
//! envelope that updates several records of one album at once.

use crate::support::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

const ALBUM: &str = concat!(
    "---\n",
    "type: [[album]]\n",
    "parent: \"[[body]]\"\n",
    "summary: Beats of one long post.\n",
    "emoji: \"📇\"\n",
    "walk_by: status\n",
    "record:\n",
    "  noun: beat\n",
    "  label: Beat\n",
    "  dated_notes: true\n",
    "  fields:\n",
    "    status:\n",
    "      required: true\n",
    "      values:\n",
    "        to_write: \"To write\"\n",
    "        placed: \"Placed\"\n",
    "        cut: \"Cut\"\n",
    "    claim:\n",
    "      required: true\n",
    "    role:\n",
    "      values:\n",
    "        anchor: \"Anchor\"\n",
    "        fold: \"Fold\"\n",
    "    host: {values: link}\n",
    "    order: {values: number}\n",
    "    tags: {list: true}\n",
    "---\n\n",
    "# Beats\n",
);

struct Beats {
    _temp: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

fn beat(title: &str, status: &str, extra: &str) -> String {
    format!(
        "---\nparent: \"[[beats]]\"\ntype: \"[[record]]\"\ntitle: {title:?}\nstatus: {status}\nclaim: {title} matters.\n{extra}---\n\n## Notes\n\n- *2026-10-01 09:00* — Seeded.\n"
    )
}

/// Quoting, comments, gaps, and key order that no bob writer would produce.
fn messy_beat() -> String {
    concat!(
        "---\n",
        "# kept by hand\n",
        "order:   30.0   # third\n",
        "\n",
        "tags:\n",
        "  - 'one, two'\n",
        "  # why three\n",
        "  - three\n",
        "host: '[[beats/alpha|Alpha]]' # the anchor\n",
        "# between\n",
        "parent: \"[[beats]]\"\n",
        "type: \"[[record]]\"\n",
        "title: Messy\n",
        "status: \"to_write\" # triaged\n",
        "role: 'fold'\n",
        "claim: \"Messy \\u2014 still exact.\"\n",
        "---\n\n",
        "## Notes\n\n",
        "- *2026-10-01 09:00* — Seeded.\n",
    )
    .to_owned()
}

/// One walked album with an anchor, two folds, a messy record, and a
/// neighbour, synced so the index and every walk line start current.
fn beats() -> Beats {
    let temp = TempDir::new("bob-cli-records-batch");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    fs::create_dir_all(vault.join("beats")).expect("beats folder");
    fs::create_dir_all(vault.join("movies")).expect("movies folder");
    write_file(&config, "other: true\n");
    write_file(
        &vault.join("body.md"),
        "---\ntype: [[area]]\n---\n\n# Body\n",
    );
    write_file(&vault.join("beats.md"), ALBUM);
    write_file(
        &vault.join("movies.md"),
        concat!(
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Films.\n",
            "record:\n  noun: movie\n  label: Movie\n  fields:\n",
            "    status: {required: true, values: {seen: \"Seen\"}}\n",
            "---\n\n# Movies\n"
        ),
    );
    write_file(
        &vault.join("movies/dune.md"),
        "---\nparent: \"[[movies]]\"\ntype: \"[[record]]\"\ntitle: Dune\nstatus: seen\n---\n",
    );
    for (stem, contents) in [
        (
            "alpha",
            beat("Alpha", "to_write", "role: anchor\norder: 10\n"),
        ),
        (
            "bravo",
            beat(
                "Bravo",
                "to_write",
                "role: fold\nhost: \"[[beats/alpha|Alpha]]\"\norder: 10\n",
            ),
        ),
        (
            "charlie",
            beat(
                "Charlie",
                "to_write",
                "role: fold\nhost: \"[[beats/alpha|Alpha]]\"\norder: 20\n",
            ),
        ),
        (
            "delta",
            beat("Delta", "placed", "role: anchor\norder: 20\n"),
        ),
        ("messy", messy_beat()),
    ] {
        write_file(&vault.join(format!("beats/{stem}.md")), &contents);
    }
    let fixture = Beats {
        _temp: temp,
        vault,
        config,
    };
    settle(&fixture);
    fixture
}

/// Bring the index and walk lines to their canonical bytes with the sync
/// engine, outside the code under test.
fn settle(fixture: &Beats) {
    let output = bob_command()
        .args(["albums", "sync", "-d", "-f", "json"])
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .env("BOB_NOW", "2026-10-07 13:40:00")
        .output()
        .expect("bob albums sync -d");
    assert_success(&output);
    let payload: Value =
        serde_json::from_str(stdout(&output).trim()).expect("sync JSON");
    for change in payload["changes"].as_array().expect("changes") {
        let path = change["path"].as_str().expect("change path");
        if change["kind"] == "track" {
            continue;
        }
        let target = fixture.vault.join(path);
        let before = fs::read_to_string(&target).unwrap_or_default();
        let patch = change["diff"].as_str().expect("diff");
        write_file(&target, &apply_unified(&before, patch));
    }
}

/// Apply one unified diff produced by bob itself.
fn apply_unified(before: &str, patch: &str) -> String {
    let source: Vec<&str> = before.split_inclusive('\n').collect();
    let mut out = String::new();
    let mut at = 0;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with('\\')
        {
            continue;
        }
        if let Some(header) = line.strip_prefix("@@ -") {
            let start: usize = header
                .split([',', ' '])
                .next()
                .and_then(|number| number.parse().ok())
                .expect("hunk start");
            let start = start.saturating_sub(1);
            out.extend(source[at..start.max(at)].iter().copied());
            at = start.max(at);
        } else if let Some(added) = line.strip_prefix('+') {
            out.push_str(added);
        } else if line.starts_with('-') {
            at += 1;
        } else {
            out.push_str(source[at]);
            at += 1;
        }
    }
    out.extend(source[at..].iter().copied());
    out
}

fn records(fixture: &Beats, args: &[&str]) -> Output {
    records_stdin(fixture, args, None)
}

fn records_stdin(
    fixture: &Beats,
    args: &[&str],
    stdin: Option<&str>,
) -> Output {
    let mut command = bob_command();
    command
        .arg("records")
        .args(args)
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .env("BOB_NOW", "2026-10-07 13:40:00")
        .env("NO_COLOR", "1");
    match stdin {
        Some(input) => run_with_stdin(&mut command, input),
        None => command.output().expect("bob records"),
    }
}

fn payload(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("parse JSON ({error}):\n{}", format_output(output))
    })
}

fn fingerprint(fixture: &Beats, stem: &str) -> String {
    let output = records(fixture, &["show", "beat", stem, "-f", "json"]);
    assert_success(&output);
    payload(&output)["record"]["fingerprint"]
        .as_str()
        .expect("fingerprint")
        .to_owned()
}

/// Every vault file's bytes, for before/after comparisons.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).expect("read dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let key = path
                    .strip_prefix(root)
                    .expect("inside root")
                    .to_string_lossy()
                    .into_owned();
                out.insert(key, fs::read_to_string(&path).expect("UTF-8"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The single-record contract, pinned byte for byte. Every request, exit
/// code, and stream below was recorded before batch envelopes existed.
#[test]
fn single_record_updates_keep_their_exact_bytes() {
    let fixture = beats();
    let mut transcript = String::new();
    let mut step = |args: &[&str], stdin: Option<&str>| -> Output {
        let output = records_stdin(&fixture, args, stdin);
        transcript.push_str(&format!("$ bob records {}\n", args.join(" ")));
        if let Some(stdin) = stdin {
            transcript.push_str(&format!("< {stdin}\n"));
        }
        transcript.push_str(&format!(
            "exit {}\n--- stdout\n{}--- stderr\n{}\n",
            output.status.code().expect("exit code"),
            stdout(&output),
            stderr(&output),
        ));
        output
    };
    let single = |expect: &str, ops: &str| {
        format!(
            "{{\"schema_version\":1,\"expect\":\"{expect}\",\"ops\":[{ops}]}}"
        )
    };
    let json_input =
        |stem: &'static str| ["update", "beat", stem, "-i", "-", "-f", "json"];

    // Flags: dry run, write, and the required-empty refusal.
    step(
        &[
            "update",
            "beat",
            "bravo",
            "-s",
            "status=cut",
            "-d",
            "-f",
            "json",
        ],
        None,
    );
    step(&["update", "beat", "bravo", "-s", "status=cut", "-d"], None);
    step(
        &["update", "beats", "bravo", "-s", "order=15", "-n", "Moved."],
        None,
    );
    step(&["update", "beat", "bravo", "-s", "claim="], None);

    // Envelope: dry run, write, exact-key undo, and human output.
    let before = fingerprint(&fixture, "charlie");
    let cut = single(
        &before,
        r#"{"op":"field.set","field":"status","value":"cut"},{"op":"field.unset","field":"host"},{"op":"field.set","field":"tags","value":["a, b","c"]}"#,
    );
    step(
        &["update", "beat", "charlie", "-i", "-", "-d", "-f", "json"],
        Some(&cut),
    );
    step(&["update", "beat", "charlie", "-i", "-", "-d"], Some(&cut));
    let written = payload(&step(&json_input("charlie"), Some(&cut)));
    let undo = single(
        written["fingerprint_after"].as_str().expect("after"),
        &written["inverse_ops"]
            .as_array()
            .expect("inverse")
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(","),
    );
    step(&json_input("charlie"), Some(&undo));
    let place = single(
        &before,
        r#"{"op":"field.set","field":"status","value":"placed"}"#,
    );
    step(&["update", "beat", "charlie", "-i", "-"], Some(&place));

    // Stale, no-op, and typed refusals.
    step(&json_input("charlie"), Some(&place));
    step(&["update", "beat", "charlie", "-i", "-"], Some(&place));
    let messy = fingerprint(&fixture, "messy");
    for ops in [
        "",
        r#"{"op":"field.set","field":"status","value":"to_write"}"#,
        r#"{"op":"field.set","field":"status","value":"someday"}"#,
        r#"{"op":"field.set","field":"statsu","value":"cut"}"#,
        r#"{"op":"field.set","field":"order","value":"soon"}"#,
        r#"{"op":"field.set","field":"tags","value":"one"}"#,
        r#"{"op":"field.set","field":"host","value":""}"#,
        r#"{"op":"field.unset","field":"claim"}"#,
        r#"{"op":"field.unset","field":"host"},{"op":"field.set","field":"host","value":"[[x]]"}"#,
        r#"{"op":"field.set","field":"status","value":"cut"}"#,
    ] {
        step(&json_input("messy"), Some(&single(&messy, ops)));
    }
    step(&json_input("mesy"), Some(&single(&messy, "")));
    step(
        &json_input("messy"),
        Some(r#"{"schema_version":1,"ops":[]}"#),
    );
    step(
        &json_input("messy"),
        Some(r#"{"schema_version":2,"ops":[]}"#),
    );
    step(&json_input("messy"), Some("{"));

    for (path, contents) in tree(&fixture.vault) {
        if path.starts_with("beats") {
            transcript.push_str(&format!("=== {path}\n{contents}"));
        }
    }
    check_golden("single_update.txt", &transcript);
}

/// A batch envelope over the current fingerprints of `stems`.
fn batch(fixture: &Beats, stems: &[&str], ops: Value) -> String {
    let expect: serde_json::Map<String, Value> = stems
        .iter()
        .map(|stem| ((*stem).to_owned(), json!(fingerprint(fixture, stem))))
        .collect();
    json!({"schema_version": 1, "expect_records": expect, "ops": ops})
        .to_string()
}

fn set(stem: &str, field: &str, value: impl Into<Value>) -> Value {
    json!({"op": "field.set", "stem": stem, "field": field, "value": value.into()})
}

fn unset(stem: &str, field: &str) -> Value {
    json!({"op": "field.unset", "stem": stem, "field": field})
}

const STEMLESS: &[&str] = &["update", "beat", "-i", "-", "-f", "json"];

/// Send one envelope without `STEM` and expect success.
fn apply(fixture: &Beats, envelope: &str) -> Value {
    let output = records_stdin(fixture, STEMLESS, Some(envelope));
    assert_success(&output);
    payload(&output)
}

/// Send one envelope, expect a typed refusal, and prove nothing changed.
fn refuse(fixture: &Beats, args: &[&str], envelope: &str) -> Value {
    let before = tree(&fixture.vault);
    let output = records_stdin(fixture, args, Some(envelope));
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(tree(&fixture.vault), before, "a refusal writes nothing");
    let payload = payload(&output);
    assert_eq!(payload["ok"], false);
    payload
}

fn refusal_code(fixture: &Beats, envelope: &str) -> String {
    refuse(fixture, STEMLESS, envelope)["error"]["code"]
        .as_str()
        .expect("error code")
        .to_owned()
}

#[test]
fn batch_cuts_an_anchor_with_its_folds_in_one_write() {
    let fixture = beats();
    let before = tree(&fixture.vault);
    let stems = ["alpha", "bravo", "charlie"];
    let envelope = batch(
        &fixture,
        &stems,
        stems.map(|stem| set(stem, "status", "cut")).to_vec().into(),
    );

    let dry = records_stdin(
        &fixture,
        &["update", "beat", "-i", "-", "-f", "json", "-d"],
        Some(&envelope),
    );
    assert_success(&dry);
    assert_eq!(tree(&fixture.vault), before, "a dry run writes nothing");
    let planned = payload(&dry);
    assert_eq!(
        planned["consequence"],
        "would apply: 3 records updated (Alpha, Bravo, Charlie)"
    );

    let written = apply(&fixture, &envelope);
    for key in ["album_index", "walk_files", "inverse"] {
        assert_eq!(written[key], planned[key], "{key} matches its preview");
    }
    let after = tree(&fixture.vault);
    let rows = written["records"].as_array().expect("records");
    assert_eq!(
        rows.iter().map(|row| &row["stem"]).collect::<Vec<_>>(),
        stems,
        "rows follow the envelope"
    );
    for (row, dry) in rows.iter().zip(planned["records"].as_array().unwrap()) {
        let path = row["path"].as_str().expect("path");
        assert_eq!(row["markdown"], after[path].as_str(), "{path}");
        assert_eq!(row["markdown"], dry["markdown"], "{path}");
        assert_eq!(row["changed"], json!(["status"]));
        assert_eq!(row["group_after"]["value"], "cut");
        assert_eq!(
            row["fingerprint_after"],
            fingerprint(&fixture, row["stem"].as_str().unwrap()),
        );
    }
    // Without STEM, today's per-record keys are there and empty.
    assert!(written["stem"].is_null() && written["path"].is_null());
    assert_eq!(written["changed"], json!([]));
    assert_eq!(written["type"], "beat");
    assert_eq!(written["album"]["stem"], "beats");

    // The index and every walk line settled in that same write.
    let sync = bob_command()
        .args(["albums", "sync", "-d", "-f", "json"])
        .env("BOB_DIR", &fixture.vault)
        .env("BOB_CONFIG_FILE", &fixture.config)
        .output()
        .expect("bob albums sync -d");
    assert_success(&sync);
    let stale: Vec<Value> = payload(&sync)["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .filter(|change| change["kind"] != "track")
        .cloned()
        .collect();
    assert_eq!(stale, Vec::<Value>::new());

    // The returned envelope undoes all of it as sent.
    let undone = apply(&fixture, &written["inverse"].to_string());
    assert_eq!(tree(&fixture.vault), before);
    assert!(
        undone["inverse"].get("restore").is_none(),
        "clean frontmatter needs no restore metadata"
    );
    apply(&fixture, &undone["inverse"].to_string());
    assert_eq!(tree(&fixture.vault), after, "undo of the undo redoes it");
}

#[test]
fn batch_keeps_the_command_record_at_the_top_level() {
    let fixture = beats();
    let args = |stem| ["update", "beat", stem, "-i", "-", "-f", "json", "-d"];
    // An op without a stem targets STEM, whose keys stay where they were.
    let mixed = batch(
        &fixture,
        &["alpha", "bravo"],
        json!([
            {"op": "field.set", "field": "status", "value": "placed"},
            set("bravo", "order", 5),
            set("alpha", "order", 5),
        ]),
    );
    let output = records_stdin(&fixture, &args("alpha"), Some(&mixed));
    assert_success(&output);
    let value = payload(&output);
    assert_eq!(value["changed"], json!(["status", "order"]));
    assert_eq!(value["path"], "beats/alpha.md");
    let rows = value["records"].as_array().expect("records");
    assert_eq!(rows.len(), 2);
    for (key, expected) in rows[0].as_object().expect("row") {
        if !matches!(key.as_str(), "consequence" | "warnings") {
            assert_eq!(&value[key], expected, "{key} describes STEM");
        }
    }

    // One record through the batch form answers exactly like the single
    // form, plus the batch keys.
    let one = batch(
        &fixture,
        &["alpha"],
        json!([{"op": "field.set", "field": "status", "value": "cut"}]),
    );
    let single = json!({
        "schema_version": 1,
        "expect": fingerprint(&fixture, "alpha"),
        "ops": [{"op": "field.set", "field": "status", "value": "cut"}],
    })
    .to_string();
    let output = records_stdin(&fixture, &args("alpha"), Some(&one));
    let mut value = payload(&output);
    let object = value.as_object_mut().expect("object");
    assert!(object.remove("records").is_some());
    assert!(object.remove("inverse").is_some());
    let output = records_stdin(&fixture, &args("alpha"), Some(&single));
    assert_eq!(value, payload(&output));

    // STEM may be a record no op edits. It is reported, not listed.
    let other = batch(&fixture, &["bravo"], json!([set("bravo", "order", 5)]));
    let output = records_stdin(&fixture, &args("delta"), Some(&other));
    assert_success(&output);
    let value = payload(&output);
    assert_eq!(value["stem"], "delta");
    assert_eq!(value["changed"], json!([]));
    assert_eq!(value["fingerprint_before"], value["fingerprint_after"]);
    assert_eq!(value["records"].as_array().expect("records").len(), 1);
}

#[test]
fn one_stale_record_refuses_the_whole_batch() {
    let fixture = beats();
    let stems = ["alpha", "bravo", "charlie", "delta"];
    let envelope = batch(
        &fixture,
        &stems,
        stems.map(|stem| set(stem, "status", "cut")).to_vec().into(),
    );
    let edit = |stem: &str, value: &str| {
        let pair = format!("order={value}");
        assert_success(&records(
            &fixture,
            &["update", "beat", stem, "-s", &pair],
        ));
    };
    edit("charlie", "77");
    let refused = refuse(&fixture, STEMLESS, &envelope);
    assert_eq!(refused["error"]["code"], "stale_record");
    assert_eq!(refused["error"]["stem"], "charlie");
    assert_eq!(refused["record"]["stem"], "charlie");
    assert_eq!(
        refused["record"]["fingerprint"],
        fingerprint(&fixture, "charlie")
    );
    assert_eq!(refused["records"], json!([]));
    assert!(refused["inverse"].is_null());

    // Every stale record comes back at once, so one answer repaints all.
    edit("alpha", "78");
    let refused = refuse(&fixture, STEMLESS, &envelope);
    let stale = refused["stale_records"].as_array().expect("stale records");
    assert_eq!(
        stale.iter().map(|row| &row["stem"]).collect::<Vec<_>>(),
        ["alpha", "charlie"]
    );

    // A listed record guards the write even when no op edits it.
    let mut guarded: Value = serde_json::from_str(&batch(
        &fixture,
        &["bravo"],
        json!([set("bravo", "status", "cut")]),
    ))
    .expect("envelope");
    guarded["expect_records"]["alpha"] = json!("sha256:old");
    let refused = refuse(&fixture, STEMLESS, &guarded.to_string());
    assert_eq!(refused["error"]["stem"], "alpha");

    let human = records_stdin(
        &fixture,
        &["update", "beat", "-i", "-"],
        Some(&envelope),
    );
    assert_eq!(human.status.code(), Some(2));
    assert_eq!(stdout(&human), "");
    assert!(
        stderr(&human).contains(
            "records beats/alpha.md, beats/charlie.md changed on disk"
        ),
        "{}",
        stderr(&human)
    );
}

#[test]
fn batch_target_mistakes_refuse_by_record() {
    let fixture = beats();
    let code = |ops: Value| {
        refusal_code(&fixture, &batch(&fixture, &["alpha", "bravo"], ops))
    };
    // At most once per record, however the stem is spelled.
    for second in ["alpha", "ALPHA"] {
        assert_eq!(
            code(json!([
                set("alpha", "status", "cut"),
                set("bravo", "status", "cut"),
                unset(second, "status"),
            ])),
            "envelope_duplicate_field",
            "{second}"
        );
    }
    let implicit = batch(
        &fixture,
        &["alpha"],
        json!([
            set("alpha", "order", 1),
            {"op": "field.unset", "field": "order"},
        ]),
    );
    let refused = refuse(
        &fixture,
        &["update", "beat", "alpha", "-i", "-", "-f", "json"],
        &implicit,
    );
    assert_eq!(refused["error"]["code"], "envelope_duplicate_field");
    assert_eq!(refused["error"]["stem"], "alpha");

    assert_eq!(
        code(json!([set("charlie", "status", "cut")])),
        "envelope_missing_expect"
    );
    assert_eq!(
        code(json!([{"op": "field.unset", "field": "order"}])),
        "envelope_missing_stem"
    );

    // Two spellings of one record cannot carry two fingerprints.
    let twice = json!({
        "schema_version": 1,
        "expect_records": {
            "alpha": fingerprint(&fixture, "alpha"),
            "Alpha": fingerprint(&fixture, "alpha"),
        },
        "ops": [],
    });
    assert_eq!(
        refusal_code(&fixture, &twice.to_string()),
        "envelope_duplicate_record"
    );

    // One envelope updates one album, and says where the stranger lives.
    fs::create_dir_all(fixture.vault.join("beats/old")).expect("nested");
    write_file(&fixture.vault.join("beats/old/echo.md"), "---\na: b\n---\n");
    for (stem, hint) in [("dune", None), ("echo", Some("beats/old/echo.md"))] {
        let refused = refuse(
            &fixture,
            STEMLESS,
            &json!({
                "schema_version": 1,
                "expect_records": {stem: "sha256:any"},
                "ops": [set(stem, "status", "cut")],
            })
            .to_string(),
        );
        assert_eq!(refused["error"]["code"], "record_not_found");
        assert_eq!(refused["error"]["stem"], stem);
        if let Some(hint) = hint {
            let text = refused["error"]["hint"].as_str().expect("hint");
            assert!(text.contains(hint), "{text}");
        }
    }
    assert_eq!(
        refusal_code(
            &fixture,
            &json!({
                "schema_version": 1,
                "expect_records": {"movies/dune": "sha256:any"},
                "ops": [],
            })
            .to_string()
        ),
        "record_invalid_value"
    );

    // One bad value refuses every good one, and names its record.
    let refused = refuse(
        &fixture,
        STEMLESS,
        &batch(
            &fixture,
            &["alpha", "bravo"],
            json!([
                set("alpha", "status", "cut"),
                set("bravo", "status", "someday"),
            ]),
        ),
    );
    assert_eq!(refused["error"]["code"], "record_invalid_value");
    assert_eq!(refused["error"]["stem"], "bravo");
    assert_eq!(refused["error"]["field"], "status");
}

#[test]
fn a_missing_stem_needs_the_batch_form() {
    let fixture = beats();
    let before = tree(&fixture.vault);
    let bare = records(&fixture, &["update", "beat", "-s", "status=cut"]);
    assert_eq!(bare.status.code(), Some(2));
    assert!(stderr(&bare).contains("<STEM>"), "{}", stderr(&bare));
    let open = records_stdin(
        &fixture,
        &["update", "beat", "-i", "-", "-o"],
        Some("{}"),
    );
    assert_eq!(open.status.code(), Some(2), "--open needs one note to open");
    assert_eq!(tree(&fixture.vault), before);

    let single = json!({
        "schema_version": 1,
        "expect": fingerprint(&fixture, "alpha"),
        "ops": [{"op": "field.set", "field": "status", "value": "cut"}],
    });
    let refused = refuse(&fixture, STEMLESS, &single.to_string());
    assert_eq!(refused["error"]["code"], "envelope_missing_stem");
    assert!(refused["stem"].is_null());

    let mut both = single;
    both["expect_records"] = json!({});
    assert_eq!(
        refusal_code(&fixture, &both.to_string()),
        "envelope_conflicting_expect"
    );
}

#[test]
fn batch_no_ops_write_nothing_and_undo_to_nothing() {
    let fixture = beats();
    let before = tree(&fixture.vault);
    let empty = r#"{"schema_version":1,"expect_records":{},"ops":[]}"#;
    let written = apply(&fixture, empty);
    assert_eq!(
        written["consequence"],
        "no-op: the envelope carries no operations"
    );
    assert_eq!(written["records"], json!([]));
    assert_eq!(
        written["inverse"],
        serde_json::from_str::<Value>(empty).unwrap()
    );
    apply(&fixture, &written["inverse"].to_string());

    let same = batch(
        &fixture,
        &["alpha", "messy"],
        json!([set("alpha", "order", 10), set("messy", "order", 30)]),
    );
    let written = apply(&fixture, &same);
    assert_eq!(
        written["consequence"],
        "no changes: all 2 records already match"
    );
    assert_eq!(written["records"].as_array().expect("records").len(), 2);
    assert_eq!(written["inverse"]["ops"], json!([]));
    assert_eq!(tree(&fixture.vault), before);

    // Only what changed is undone.
    let half = batch(
        &fixture,
        &["alpha", "messy"],
        json!([set("alpha", "order", 10), set("messy", "order", 35)]),
    );
    let written = apply(&fixture, &half);
    assert_eq!(written["consequence"], "1 of 2 records updated (Messy)");
    assert_eq!(
        written["inverse"]["expect_records"],
        json!({"messy": fingerprint(&fixture, "messy")})
    );
}

/// Hand-written frontmatter comes back with its comments, quoting, blank
/// lines, key order, and number spelling, under LF and CRLF alike.
#[test]
fn batch_inverse_restores_the_original_bytes() {
    for crlf in [false, true] {
        let fixture = beats();
        let path = fixture.vault.join("beats/messy.md");
        if crlf {
            let text = fs::read_to_string(&path).expect("messy");
            write_file(&path, &text.replace('\n', "\r\n"));
        }
        let before = tree(&fixture.vault);
        let envelope = batch(
            &fixture,
            &["alpha", "messy"],
            json!([
                unset("messy", "host"),
                set("messy", "order", 7),
                set("alpha", "status", "cut"),
                unset("messy", "tags"),
                set("messy", "claim", "Plain."),
                set("messy", "status", "cut"),
                unset("messy", "role"),
            ]),
        );
        let written = apply(&fixture, &envelope);
        let after = tree(&fixture.vault);
        assert_ne!(after, before);
        let inverse = &written["inverse"];
        assert_eq!(
            inverse["restore"]
                .as_object()
                .expect("restore")
                .keys()
                .collect::<Vec<_>>(),
            ["messy"],
            "only the hand-written note needs help"
        );
        // A JavaScript client prints 30.0 as 30.
        let sent = inverse.to_string().replace("30.0,", "30,");
        let undone = apply(&fixture, &sent);
        assert_eq!(tree(&fixture.vault), before, "crlf: {crlf}");
        // Undo runs the records backwards.
        let rows = undone["records"].as_array().expect("records");
        assert_eq!(rows[0]["stem"], "alpha");
        assert_eq!(
            rows[1]["fingerprint_after"],
            fingerprint(&fixture, "messy")
        );
        assert_eq!(
            rows[1]["changed"],
            json!(["status", "claim", "role", "host", "order", "tags"])
        );
        apply(&fixture, &undone["inverse"].to_string());
        assert_eq!(tree(&fixture.vault), after, "redo, crlf: {crlf}");
    }
}

/// Undoing a repair brings back the broken state it repaired, even though a
/// plain op could never write it.
#[test]
fn batch_inverse_restores_values_the_schema_refuses() {
    let fixture = beats();
    let path = fixture.vault.join("beats/bravo.md");
    let text = fs::read_to_string(&path).expect("bravo");
    write_file(
        &path,
        &text
            .replace("status: to_write\n", "")
            .replace("role: fold", "role: sidekick")
            .replace("order: 10", "order:"),
    );
    // Settle the index and walk for the broken record first.
    settle(&fixture);
    let before = tree(&fixture.vault);
    let written = apply(
        &fixture,
        &batch(
            &fixture,
            &["bravo"],
            json!([
                set("bravo", "status", "placed"),
                set("bravo", "role", "fold"),
                set("bravo", "order", 10),
            ]),
        ),
    );
    apply(&fixture, &written["inverse"].to_string());
    assert_eq!(tree(&fixture.vault), before);
}

#[test]
fn restore_yields_to_later_formatting_and_cannot_smuggle_values() {
    let fixture = beats();
    let path = fixture.vault.join("beats/messy.md");
    let envelope = batch(
        &fixture,
        &["messy"],
        json!([set("messy", "status", "cut"), set("messy", "order", 7)]),
    );
    let written = apply(&fixture, &envelope);
    let inverse = written["inverse"].clone();
    assert!(inverse["restore"]["messy"].is_object(), "{inverse}");

    let tampered = |from: &str, to: &str| {
        let mut envelope = inverse.clone();
        let prior = &mut envelope["restore"]["messy"]["prior"];
        let text = prior.as_str().expect("prior").to_owned();
        assert!(text.contains(from), "{text}");
        *prior = json!(text.replace(from, to));
        refusal_code(&fixture, &envelope.to_string())
    };
    for (from, to) in [
        ("title: Messy", "title: Other"),
        ("\"to_write\"", "placed"),
        ("# between\n", "---\n"),
        ("title: Messy", "title: [Messy"),
        ("role: 'fold'\n", ""),
    ] {
        assert_eq!(tampered(from, to), "envelope_restore_invalid", "{to}");
    }
    let mut stranger = inverse.clone();
    stranger["restore"]["alpha"] = inverse["restore"]["messy"].clone();
    assert_eq!(
        refusal_code(&fixture, &stranger.to_string()),
        "envelope_restore_invalid"
    );

    // Someone added a comment since. The values still match, so the undo
    // applies, and their comment survives it.
    let text = fs::read_to_string(&path).expect("messy");
    write_file(&path, &text.replace("# between\n", "# between, edited\n"));
    apply(&fixture, &inverse.to_string());
    let text = fs::read_to_string(&path).expect("messy");
    assert!(text.contains("# between, edited\n"), "{text}");
    assert!(text.contains("status: to_write # triaged\n"), "{text}");
    assert!(text.contains("order:   30 # third\n"), "{text}");
}

#[test]
fn a_75_record_batch_is_one_write_with_one_undo() {
    let fixture = beats();
    let stems: Vec<String> = (0..75).map(|n| format!("beat_{n:02}")).collect();
    for (n, stem) in stems.iter().enumerate() {
        let status = if n % 2 == 0 { "to_write" } else { "placed" };
        write_file(
            &fixture.vault.join(format!("beats/{stem}.md")),
            &beat(&format!("Beat {n:02}"), status, ""),
        );
    }
    settle(&fixture);
    let before = tree(&fixture.vault);
    let names: Vec<&str> = stems.iter().map(String::as_str).collect();
    let ops: Vec<Value> = names
        .iter()
        .enumerate()
        .flat_map(|(n, stem)| {
            [
                set(stem, "role", if n % 5 == 0 { "anchor" } else { "fold" }),
                set(stem, "order", (n as i64 + 1) * 10),
                set(stem, "status", if n % 3 == 0 { "cut" } else { "placed" }),
            ]
        })
        .collect();
    let written = apply(&fixture, &batch(&fixture, &names, ops.into()));
    assert_eq!(written["records"].as_array().expect("records").len(), 75);
    assert_eq!(
        written["consequence"],
        "75 records updated (Beat 00, Beat 01, Beat 02 and 72 more)"
    );
    let after = tree(&fixture.vault);
    for row in written["records"].as_array().expect("records") {
        let path = row["path"].as_str().expect("path");
        assert_eq!(row["markdown"], after[path].as_str(), "{path}");
    }
    settle(&fixture);
    assert_eq!(tree(&fixture.vault), after, "index and walk are canonical");
    apply(&fixture, &written["inverse"].to_string());
    assert_eq!(tree(&fixture.vault), before);
}

#[test]
fn batch_human_output_names_each_record_once() {
    let fixture = beats();
    let envelope = batch(
        &fixture,
        &["alpha", "charlie", "delta"],
        json!([
            set("alpha", "status", "cut"),
            set("charlie", "status", "cut"),
            set("delta", "status", "placed"),
        ]),
    );
    let mut transcript = String::new();
    for args in [
        &["update", "beat", "-i", "-", "-d"][..],
        &["update", "beat", "-i", "-"][..],
    ] {
        let output = records_stdin(&fixture, args, Some(&envelope));
        assert_success(&output);
        assert_eq!(stderr(&output), "");
        transcript.push_str(&format!(
            "$ bob records {}\n{}\n",
            args.join(" "),
            stdout(&output)
        ));
    }
    check_golden("batch_update_human.txt", &transcript);
}

fn check_golden(name: &str, actual: &str) {
    let golden = crate::support::fixture(&format!("records/{name}"));
    if std::env::var("BOB_UPDATE_GOLDENS").is_ok() {
        fs::create_dir_all(golden.parent().expect("golden parent"))
            .expect("create golden dir");
        fs::write(&golden, actual).expect("write golden");
        return;
    }
    let expected = fs::read_to_string(&golden).unwrap_or_else(|error| {
        panic!("read committed golden {}: {error}", golden.display())
    });
    assert!(
        actual == expected,
        "golden {name} changed:\n{}",
        similar::TextDiff::from_lines(expected.as_str(), actual)
            .unified_diff()
            .context_radius(2)
    );
}

#[test]
fn rules_cascade_lock_optional_clear_undo_and_drifted_notes() {
    let temp = TempDir::new("bob-cli-records-rules-batch");
    let vault = temp.path().join("vault");
    let config = temp.path().join("config.yml");
    fs::create_dir_all(vault.join("items")).expect("create folder");
    write_file(&config, "other: true\n");
    write_file(
        &vault.join("body.md"),
        "---\ntype: [[area]]\n---\n\n# Body\n",
    );
    write_file(
        &vault.join("items.md"),
        concat!(
            "---\n",
            "type: [[album]]\n",
            "parent: \"[[body]]\"\n",
            "summary: Structured items.\n",
            "record:\n",
            "  noun: item\n",
            "  label: Item\n",
            "  dated_notes: true\n",
            "  fields:\n",
            "    kind:\n",
            "      values:\n",
            "        seed:\n",
            "          label: Seed\n",
            "          rules:\n",
            "            set: {role: anchor}\n",
            "        bloom:\n",
            "          label: Bloom\n",
            "          rules:\n",
            "            set: {role: bridge}\n",
            "            require: [url]\n",
            "    role: {values: {anchor: Anchor, bridge: Bridge}}\n",
            "    url: {values: url}\n",
            "    tag: {}\n",
            "---\n\n",
            "# Items\n",
        ),
    );
    write_file(
        &vault.join("items/alpha.md"),
        "---\nparent: \"[[items]]\"\ntype: \"[[record]]\"\ntitle: Alpha\nkind: seed\nrole: anchor\nurl: https://example.com\n---\n\n## Notes\n\n- Seed note\n",
    );
    write_file(
        &vault.join("items/drifted.md"),
        "---\nparent: \"[[items]]\"\ntype: \"[[record]]\"\ntitle: Drifted\nkind: bloom\nrole: anchor\n---\n\n## Notes\n\n- Old\n",
    );
    let fixture = Beats {
        _temp: temp,
        vault,
        config,
    };
    let show_fp = |stem: &str| -> String {
        let out = records(&fixture, &["show", "item", stem, "-f", "json"]);
        assert_success(&out);
        payload(&out)["record"]["fingerprint"]
            .as_str()
            .expect("fp")
            .to_owned()
    };

    // 1. Direct edit or clear of locked `role` while `kind=seed` is unchanged refuses `record_rule_locked`.
    for bad_op in [
        json!({"op": "field.set", "field": "role", "value": "bridge"}),
        json!({"op": "field.unset", "field": "role"}),
    ] {
        let env = json!({
            "schema_version": 1,
            "expect": show_fp("alpha"),
            "ops": [bad_op],
        })
        .to_string();
        let res = records_stdin(
            &fixture,
            &["update", "item", "alpha", "-i", "-", "-f", "json"],
            Some(&env),
        );
        assert_eq!(res.status.code(), Some(2), "{}", format_output(&res));
        assert_eq!(payload(&res)["error"]["code"], "record_rule_locked");
    }

    // 2. Single update switching `kind: seed -> bloom` auto-cascades `role: anchor -> bridge`,
    // includes `role` in `changed` and `inverse_ops`, and single-step Undo restores exact bytes.
    let before_alpha =
        fs::read_to_string(fixture.vault.join("items/alpha.md")).unwrap();
    let switch_env = json!({
        "schema_version": 1,
        "expect": show_fp("alpha"),
        "ops": [{"op": "field.set", "field": "kind", "value": "bloom"}],
    })
    .to_string();
    let switched = records_stdin(
        &fixture,
        &["update", "item", "alpha", "-i", "-", "-f", "json"],
        Some(&switch_env),
    );
    assert_success(&switched);
    let switched_json = payload(&switched);
    assert_eq!(switched_json["changed"], json!(["kind", "role"]));
    let inverse = switched_json["inverse_ops"].as_array().unwrap();
    assert!(inverse
        .iter()
        .any(|op| op["field"] == "role" && op["value"] == "anchor"));
    let undo_env = json!({
        "schema_version": 1,
        "expect": switched_json["fingerprint_after"],
        "ops": inverse,
    })
    .to_string();
    let undone = records_stdin(
        &fixture,
        &["update", "item", "alpha", "-i", "-", "-f", "json"],
        Some(&undo_env),
    );
    assert_success(&undone);
    assert_eq!(
        fs::read_to_string(fixture.vault.join("items/alpha.md")).unwrap(),
        before_alpha
    );

    // 3. Clearing optional source `kind` leaves persisted `role: anchor` untouched.
    let clear_env = json!({
        "schema_version": 1,
        "expect": show_fp("alpha"),
        "ops": [{"op": "field.unset", "field": "kind"}],
    })
    .to_string();
    let cleared = records_stdin(
        &fixture,
        &["update", "item", "alpha", "-i", "-", "-f", "json"],
        Some(&clear_env),
    );
    assert_success(&cleared);
    let after_clear =
        fs::read_to_string(fixture.vault.join("items/alpha.md")).unwrap();
    assert!(after_clear.contains("role: anchor"), "{after_clear}");
    assert!(!after_clear.contains("kind:"), "{after_clear}");
    let restore_clear = json!({
        "schema_version": 1,
        "expect": payload(&cleared)["fingerprint_after"],
        "ops": payload(&cleared)["inverse_ops"],
    })
    .to_string();
    assert_success(&records_stdin(
        &fixture,
        &["update", "item", "alpha", "-i", "-", "-f", "json"],
        Some(&restore_clear),
    ));
    assert_eq!(
        fs::read_to_string(fixture.vault.join("items/alpha.md")).unwrap(),
        before_alpha
    );

    // 4. Unrelated note-only CLI edit on drifted record succeeds and keeps drifted field untouched;
    // then batch envelope cascades `alpha` + updates unrelated `tag` on `drifted`, and batch
    // Undo restores the whole tree byte-for-byte.
    let drifted_note_edit = records(
        &fixture,
        &[
            "update",
            "item",
            "drifted",
            "-n",
            "Unrelated note",
            "-f",
            "json",
        ],
    );
    assert_success(&drifted_note_edit);
    let drifted_after_note =
        fs::read_to_string(fixture.vault.join("items/drifted.md")).unwrap();
    assert!(
        drifted_after_note.contains("role: anchor"),
        "{drifted_after_note}"
    );
    assert!(
        drifted_after_note.contains("Unrelated note"),
        "{drifted_after_note}"
    );

    let before_tree = tree(&fixture.vault);
    let batch_env = json!({
        "schema_version": 1,
        "expect_records": {
            "alpha": show_fp("alpha"),
            "drifted": show_fp("drifted"),
        },
        "ops": [
            {"op": "field.set", "stem": "alpha", "field": "kind", "value": "bloom"},
            {"op": "field.set", "stem": "drifted", "field": "tag", "value": "kept"},
        ],
    })
    .to_string();
    let batched = records_stdin(
        &fixture,
        &["update", "item", "-i", "-", "-f", "json"],
        Some(&batch_env),
    );
    assert_success(&batched);
    let batch_json = payload(&batched);
    let drifted_md =
        fs::read_to_string(fixture.vault.join("items/drifted.md")).unwrap();
    assert!(drifted_md.contains("role: anchor"), "{drifted_md}");
    assert!(drifted_md.contains("tag:"), "{drifted_md}");

    let undo_batch = records_stdin(
        &fixture,
        &["update", "item", "-i", "-", "-f", "json"],
        Some(&batch_json["inverse"].to_string()),
    );
    assert_success(&undo_batch);
    assert_eq!(tree(&fixture.vault), before_tree);
}
