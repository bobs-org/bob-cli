//! `%sa` and its menu row: one answer per line, for every client surface.
//!
//! `|` marks the caret in each draft below.

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

const TWO_MACHINES: &str = concat!(
    "agents:\n",
    "  writer: athena\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue}\n",
    "    - {name: apollo, label: rendezvous server, color: orange}\n",
);

/// A scratch vault with one note per route kind, and an isolated config.
struct Scratch {
    _temp: tempfile::TempDir,
    vault: PathBuf,
    config: PathBuf,
}

impl Scratch {
    fn new(config_text: &str) -> Self {
        let temp = tempfile::tempdir().expect("scratch tempdir");
        let vault = temp.path().join("vault");
        let config = temp.path().join("config.yaml");
        fs::create_dir_all(vault.join("eat")).expect("create vault");
        fs::write(&config, config_text).expect("write config");
        for (name, text) in [
            ("dev.md", "---\ntype: \"[[area]]\"\n---\n# Dev\n"),
            (
                "dev_tools.md",
                "---\nparent: \"[[dev]]\"\ntype: \"[[notebook]]\"\nsummary: Tools.\n---\n\n# Developer tools\n\n## Git\n",
            ),
            (
                "eat.md",
                "---\ntype: [[album]]\nparent: \"[[dev]]\"\nsummary: Places.\nemoji: \"🍽️\"\nrecord:\n  noun: restaurant\n  label: Restaurant\n  fields:\n    category: {suggest: true}\n---\n\n# Eat\n",
            ),
            (
                "work.md",
                "---\ntype: \"[[area]]\"\n---\n# Work\n\n- [ ] #task Draft the plan ^bare\n- [ ] #task Fix preview ^preview\n\t```sase\n\t#plan\n\t```\n",
            ),
        ] {
            write_file(&vault.join(name), text);
        }
        Self {
            _temp: temp,
            vault,
            config,
        }
    }

    fn run(&self, command: &str, args: &[&str], raw: &str) -> Value {
        let output = bob_command()
            .arg(command)
            .args(args)
            .args(["-f", "json", "--", raw])
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", &self.config)
            .env("BOB_NOW", "2026-10-07 13:40:00")
            .env("TZ", "UTC0")
            .env_remove("BOB_TEST_AGENT_NAME")
            .output()
            .expect("run bob");
        serde_json::from_str(stdout(&output).trim())
            .unwrap_or_else(|error| panic!("{error}: {output:?}"))
    }

    fn rewrite(&self, raw: &str, cursor: usize) -> Value {
        self.run("capture-rewrite", &["-c", &cursor.to_string()], raw)
    }

    fn complete(&self, raw: &str, cursor: usize) -> Value {
        self.run("capture-complete", &["-c", &cursor.to_string()], raw)
    }

    fn parse(&self, raw: &str) -> Value {
        self.run("capture-parse", &[], raw)
    }

    fn dry_run(&self, raw: &str) -> Value {
        self.run("capture", &["--dry-run"], raw)
    }
}

fn at_caret(marked: &str) -> (String, usize) {
    let cursor = marked.find('|').expect("caret");
    (marked.replacen('|', "", 1), cursor)
}

fn rows(completion: &Value) -> Vec<&Value> {
    completion["candidates"]
        .as_array()
        .map(|rows| rows.iter().collect())
        .unwrap_or_default()
}

fn tokens(completion: &Value) -> Vec<&str> {
    rows(completion)
        .into_iter()
        .filter_map(|row| row["token"].as_str())
        .collect()
}

fn ranges(parse: &Value, kind: &str) -> Vec<(u64, u64)> {
    parse["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .filter(|span| span["kind"] == kind)
        .map(|span| {
            (
                span["start"].as_u64().expect("start"),
                span["end"].as_u64().expect("end"),
            )
        })
        .collect()
}

/// What the item holding `at` still needs, and whether it has an error. A
/// single-item draft reports both at the top level.
fn item_state(parse: &Value, at: u64) -> (Value, bool) {
    let holds = |range: &Value| {
        range["start"].as_u64().is_some_and(|start| start <= at)
            && range["end"].as_u64().is_some_and(|end| at <= end)
    };
    let item = parse["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| holds(&item["range"])));
    let failed = parse["diagnostics"].as_array().is_some_and(|all| {
        all.iter().any(|one| {
            one["severity"] == "error"
                && item.is_none_or(|item| {
                    one["range"][0].as_u64().is_none_or(|start| {
                        item["range"]["start"].as_u64().unwrap() <= start
                            && start <= item["range"]["end"].as_u64().unwrap()
                    })
                })
        })
    });
    (item.unwrap_or(parse)["needs"].clone(), failed)
}

#[test]
fn the_pictured_line_expands_the_same_way_from_the_key_and_the_menu() {
    let plain = Scratch::new("");
    let hosts = Scratch::new(TWO_MACHINES);
    for eol in ["\n", "\r\n", "\r"] {
        let eol_len = eol.len();
        let marker_start = 24 + eol_len + 2;
        let marker_end = marker_start + "%sase:".len();
        // (scratch, spaces before the line end, suffix after `%sase:`, caret, payload)
        for (scratch, gap, suffix, caret, payload) in [
            (&plain, "", " ", marker_end + 1, marker_end + 1),
            (&plain, " ", "", marker_end + 1, marker_end + 1),
            (&hosts, "", "", marker_end, marker_end),
            (&hosts, " ", "", marker_end, marker_end + 1),
        ] {
            let tail = format!("{gap}{eol}- détail");
            let replacement = format!("{eol}  %sase:{suffix}");
            let raw = format!("Fix @work:demo %o:agent %sa{tail}");
            let text = format!("Fix @work:demo %o:agent {replacement}{tail}");
            let context = format!("{replacement:?} before {tail:?}");

            let rewrite = scratch.rewrite(&raw, 27);
            assert_eq!(rewrite["schema_version"], 1, "{context}");
            assert_eq!(rewrite["rule"], "expand_sase_directive", "{context}");
            assert_eq!(
                rewrite["edits"],
                json!([{
                    "range": {"start": 24, "end": 27},
                    "replacement": replacement,
                }]),
                "{context}"
            );
            assert_eq!(rewrite["text"], text, "{context}");
            assert_eq!(rewrite["cursor"], caret, "{context}");

            let menu = scratch.complete(&raw, 27);
            assert_eq!(menu["grammar"], 66, "{context}");
            assert_eq!(
                menu["replacement"],
                json!({"start": 24, "end": 27}),
                "{context}"
            );
            assert_eq!(tokens(&menu), ["%sase:"], "{context}");
            let row = rows(&menu)[0];
            assert_eq!(row["replacement"], replacement, "{context}");
            assert_eq!(row["cursor_after"], caret, "{context}");

            let parse = scratch.parse(&text);
            assert_eq!(
                ranges(&parse, "directive"),
                [(marker_start as u64, marker_end as u64)],
                "{context}"
            );
            assert_eq!(
                ranges(&parse, "sase_block_payload"),
                [(payload as u64, payload as u64)],
                "{context}"
            );
            assert_eq!(parse["needs"], json!(["sase_payload"]), "{context}");

            let next = scratch.complete(&text, caret);
            if caret == marker_end {
                assert_eq!(
                    row["continuation"]["cursor"], marker_end,
                    "{context}"
                );
                assert_eq!(next["context"], "sase_machine", "{context}");
            } else {
                assert!(row.get("continuation").is_none(), "{context}");
                assert!(next["context"].is_null(), "{context}");
            }
        }
    }
}

#[test]
fn a_named_machine_and_its_recipe_have_separate_spans() {
    let hosts = Scratch::new(TWO_MACHINES);
    let parse =
        hosts.parse("Fix @work:demo %o:agent %sase:apollo #plan\n- detail");
    assert_eq!(ranges(&parse, "directive"), [(24, 30)], "{parse}");
    assert_eq!(ranges(&parse, "sase_machine"), [(30, 36)], "{parse}");
    assert_eq!(ranges(&parse, "sase_block_payload"), [(37, 42)], "{parse}");
}

/// Drafts where `%sa` becomes a recipe.
const ELIGIBLE: &[&str] = &[
    "Fix sink %sa|",
    "Fix @work %sa|",
    "Fix @work ^sink %sa|",
    "Fix @dev %sa|",
    "@work+bare %sa|",
    "@work+bare %o:agent %sa|",
    "café 🚀 Fix %sa|",
    "First task\r\n\r\nFix sink %sa|\r\n- détail\r\n",
    // Another item keeps its own needs, errors, fences, and routes.
    "@work+\n\nFix sink %sa|",
    "Fix sink %sa|\n\nNote it @dev_tools",
    "Fix sink %sa|\n\nOther %sase: #a\n```sase\n#b\n```",
    "Other\n```sase\n#other\n```\n\nFix sink %sa|",
    // Draft-local references into and out of the edited item.
    "First task\n\nFix sink &- %sa|",
    "First task ^one\n\nFix sink &^one %sa|",
    "Fix sink %sa|\n\nNext task &-",
    // Alone on a line beneath the task, in place.
    "Fix sink\n%sa|",
    "Fix sink\n %sa|",
    "Fix sink\n  %sa|",
    "Fix sink\n    %sa|",
    "Fix sink\n  %sa|\n- note",
    "@work+bare\n  %sa|",
];

/// Drafts where it stays literal, whichever way the author asks.
const INELIGIBLE: &[&str] = &[
    // The route decides, so both surfaces must read it.
    "Fix @dev_tools %sa|",
    "@dev_tools Fix %sa|",
    "@dev_tools+x %sa|",
    "Fix %sa|\n\n@@dev_tools",
    "@eat/ramen %sa|",
    "@eat/ramen Great broth %sa|",
    "https://example.com/article %sa|",
    // The target is unfinished.
    "@work+ %sa|",
    "@work+ %o:agent %sa|",
    "Fix @ %sa|",
    "Fix @work: %sa|",
    "Fix @work^ %sa|",
    "Fix # %sa|",
    "Fix %o: %sa|",
    "Fix sink & %sa|",
    "%sa|",
    "@work %sa|",
    // A recipe already owns the item, or the bytes are not Bob's to read.
    "Fix sink %sa|\n```sase\n#plan\n```",
    "Fix sink %sa|\n  %sase: #plan",
    "Fix sink\n  %sase: #plan\n  %sa|",
    "Fix sink %sase: see %sa|",
    "Fix sink\n```sase\n%sa|\n```",
    "Fix sink\n- detail %sa|",
    "@work\n%sa|",
    "@work\n- %sa|",
    "Fix `%sa|",
    "see [[%sa|",
    "Fix \\%sa|",
    "Fix 50%sa|",
    "Fix %sa| milk",
    "Fix {0} %sa| %t\n\nmilk",
];

#[test]
fn the_key_and_the_menu_agree_on_every_route_and_target() {
    for config in ["", TWO_MACHINES] {
        let scratch = Scratch::new(config);
        let drafts = ELIGIBLE
            .iter()
            .map(|draft| (draft, true))
            .chain(INELIGIBLE.iter().map(|draft| (draft, false)));
        for (marked, eligible) in drafts {
            let (raw, cursor) = at_caret(marked);
            let rewrite = scratch.rewrite(&raw, cursor);
            let menu = scratch.complete(&raw, cursor);
            assert_eq!(
                rewrite["rule"] == "expand_sase_directive",
                eligible,
                "rewrite of {marked:?}: {rewrite}"
            );
            assert_eq!(
                tokens(&menu).contains(&"%sase:"),
                eligible,
                "menu for {marked:?}: {menu}"
            );
            if !eligible {
                assert_eq!(rewrite["text"], raw, "{marked:?}");
                assert_eq!(rewrite["changed"], false, "{marked:?}");
                continue;
            }
            let row = rows(&menu)[0];
            let start = menu["replacement"]["start"].as_u64().unwrap();
            let end = menu["replacement"]["end"].as_u64().unwrap();
            let mut picked = raw.clone();
            picked.replace_range(
                start as usize..end as usize,
                row["replacement"].as_str().unwrap(),
            );
            assert_eq!(rewrite["text"], picked, "{marked:?}");
            assert_eq!(rewrite["cursor"], row["cursor_after"], "{marked:?}");

            let parse = scratch.parse(&picked);
            assert_eq!(
                item_state(&parse, start),
                (json!(["sase_payload"]), false),
                "{marked:?}: {parse}"
            );
        }
    }
}

#[test]
fn a_caret_inside_the_word_offers_no_recipe() {
    for config in ["", TWO_MACHINES] {
        let scratch = Scratch::new(config);
        for marked in ["Fix %s|a", "Fix %sa|se", "Fix %sas|e", "Fix |%"] {
            let (raw, cursor) = at_caret(marked);
            let menu = scratch.complete(&raw, cursor);
            assert!(!tokens(&menu).contains(&"%sase:"), "{marked}: {menu}");
            let rewrite = scratch.rewrite(&raw, cursor);
            assert_eq!(rewrite["changed"], false, "{marked}: {rewrite}");
        }
        for word in ["%", "%sa", "%sas", "%sase"] {
            let raw = format!("Fix {word}");
            let menu = scratch.complete(&raw, raw.len());
            assert!(tokens(&menu).contains(&"%sase:"), "{raw}: {menu}");
        }
    }
}

#[test]
fn schedule_rows_and_an_explicit_clear_are_untouched() {
    let scratch = Scratch::new("");
    for marked in ["Fix %s|", "Fix %s3|", "Fix %s|3"] {
        let (raw, cursor) = at_caret(marked);
        let menu = scratch.complete(&raw, cursor);
        assert!(tokens(&menu).contains(&"%s3"), "{marked}: {menu}");
        assert!(!tokens(&menu).contains(&"%sase:"), "{marked}: {menu}");
        assert_eq!(scratch.rewrite(&raw, cursor)["changed"], false);
    }
    let malformed = scratch.parse("Fix %salt");
    assert!(
        malformed["diagnostics"]
            .as_array()
            .is_some_and(|all| !all.is_empty()),
        "{malformed}"
    );

    let clear = "@work+preview %sase!";
    assert!(rows(&scratch.complete(clear, clear.len())).is_empty());
    assert_eq!(scratch.rewrite(clear, clear.len())["changed"], false);
}

#[test]
fn an_expanded_target_previews_and_never_writes_an_empty_recipe() {
    let scratch = Scratch::new("");
    let note = scratch.vault.join("work.md");
    let before = fs::read_to_string(&note).expect("read note");
    for (id, state) in [("bare", "absent"), ("preview", "present")] {
        let raw = format!("@work+{id} %sa");
        let rewrite = scratch.rewrite(&raw, raw.len());
        let text = rewrite["text"].as_str().expect("text");
        assert_eq!(text, format!("@work+{id} \n  %sase: "));
        let preload = scratch.dry_run(text);
        assert_eq!(preload["ok"], true, "{preload}");
        assert_eq!(preload["existing_sase_block"]["state"], state, "{preload}");
        let refused = scratch.run("capture", &[], text);
        assert_eq!(refused["ok"], false, "{refused}");
    }
    // Notes below the caret change nothing: the shortcut opens the recipe,
    // the preview reads the stored one, and submitting it empty refuses.
    for (marked, id, state) in [
        ("@work+bare %sa|\n- one\n- two", "bare", "absent"),
        ("@work+preview %sa|\n- one\n- two", "preview", "present"),
        ("Note @work+preview %sa|", "preview", "present"),
        ("@work+preview\n- %sa|\n- one", "preview", "present"),
        ("@work+preview\n  %sa|\n- one", "preview", "present"),
    ] {
        let (raw, cursor) = at_caret(marked);
        let rewrite = scratch.rewrite(&raw, cursor);
        let text = rewrite["text"].as_str().expect("text");
        assert!(text.contains(&format!("@work+{id}")), "{rewrite}");
        assert!(text.contains("\n  %sase: "), "{rewrite}");
        let parse = scratch.parse(text);
        assert_eq!(parse["needs"], json!(["sase_payload"]), "{parse}");
        assert_eq!(parse["diagnostics"], json!([]), "{parse}");
        let preload = scratch.dry_run(text);
        assert_eq!(preload["ok"], true, "{preload}");
        assert_eq!(preload["existing_sase_block"]["state"], state, "{preload}");
        let refused = scratch.run("capture", &[], text);
        assert_eq!(refused["ok"], false, "{refused}");
    }
    let clear = scratch.dry_run("@work+preview %sase!");
    assert_eq!(clear["ok"], true, "{clear}");
    assert_eq!(clear["existing_sase_block"]["state"], "present", "{clear}");
    assert_eq!(fs::read_to_string(&note).expect("read note"), before);
}
