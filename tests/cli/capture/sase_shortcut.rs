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

/// The same machines, with Bob allowed to pick either one.
fn paced() -> String {
    TWO_MACHINES.replace("machines:", "capacity_pacing: true\n  machines:")
}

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
            assert_eq!(menu["grammar"], 70, "{context}");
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
    // Global `@@route` declarations.
    "One @@work\n\nFix sink %sa|",
    "Fix sink @@work %sa|",
    "@@work\n\nFix sink %sa|",
    "Fix sink @@work %sa|\n\nNext task &-",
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
    "Fix %sa|\n\n@@",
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
    "Fix @@work # %sa|",
    "Fix @@work %o: %sa|",
    "Fix @@work ~ %sa|",
    "Fix @@work & %sa|",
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
        // A bare `%` takes a different path from `%sa`; confirm `@@route` keeps `%sase:`.
        let raw = "Fix @@work %";
        let menu = scratch.complete(raw, raw.len());
        assert!(tokens(&menu).contains(&"%sase:"), "{raw}: {menu}");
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

#[test]
fn bulk_agent_tag_chain_opens_machine_menu_and_previews_both_recipes() {
    let hosts = Scratch::new(TWO_MACHINES);
    let note = hosts.vault.join("work.md");
    let before = fs::read_to_string(&note).expect("read note");

    for (label, initial) in [
        (
            "explicit routes",
            concat!(
                "Add the new syntax @work^one %o:agent\n",
                "  %sase:athena #plan\n",
                "- A note\n",
                "\n",
                "Check this idea @work^two %o:a",
            ),
        ),
        (
            "global route",
            concat!(
                "@@work\n",
                "\n",
                "Add the new syntax ^one %o:agent\n",
                "  %sase:athena #plan\n",
                "- A note\n",
                "\n",
                "Check this idea ^two %o:a",
            ),
        ),
    ] {
        let tags = hosts.complete(initial, initial.len());
        assert_eq!(tags["context"], "task_tag", "{label}: {tags}");
        let proposal = &tags["auto_apply"];
        let index = proposal["index"].as_u64().expect("tag index") as usize;
        let tag_start =
            tags["replacement"]["start"].as_u64().expect("tag start") as usize;
        let tag_end =
            tags["replacement"]["end"].as_u64().expect("tag end") as usize;
        let tag_replacement = rows(&tags)[index]["replacement"]
            .as_str()
            .expect("tag replacement");

        let mut draft = initial.to_string();
        draft.replace_range(tag_start..tag_end, tag_replacement);
        let lead = &proposal["lead"];
        let insert_at = lead["insert_at"].as_u64().expect("insert_at") as usize;
        let insertion = lead["insertion"].as_str().expect("insertion");
        let lead_cursor =
            lead["cursor_after"].as_u64().expect("lead cursor") as usize;
        draft.insert_str(insert_at, insertion);

        let menu = hosts.complete(&draft, lead_cursor);
        assert_eq!(menu["context"], "sase_machine", "{label}: {menu}");
        let apollo = rows(&menu)
            .into_iter()
            .find(|row| row["name"] == "apollo")
            .unwrap_or_else(|| panic!("{label}: missing apollo row: {menu}"));
        let slot_start =
            menu["replacement"]["start"].as_u64().expect("slot start") as usize;
        let slot_end =
            menu["replacement"]["end"].as_u64().expect("slot end") as usize;
        let machine_replacement =
            apollo["replacement"].as_str().expect("machine replacement");
        let after_machine =
            apollo["cursor_after"].as_u64().expect("after machine") as usize;
        draft.replace_range(slot_start..slot_end, machine_replacement);
        draft.insert_str(after_machine, "#check");

        let dry = hosts.dry_run(&draft);
        assert_eq!(dry["ok"], true, "{label}: {dry}");
        assert_eq!(dry["dry_run"], true, "{label}: {dry}");
        let captures = dry["captures"].as_array().expect("captures");
        assert_eq!(captures.len(), 2, "{label}: {dry}");

        for (
            item_idx,
            id,
            machine,
            fence,
            payload,
            other_fence,
            other_payload,
        ) in [
            (
                0,
                "one",
                "athena",
                "\t```sase @athena",
                "\t#plan",
                "\t```sase @apollo",
                "\t#check",
            ),
            (
                1,
                "two",
                "apollo",
                "\t```sase @apollo",
                "\t#check",
                "\t```sase @athena",
                "\t#plan",
            ),
        ] {
            let capture = &captures[item_idx];
            assert_eq!(
                capture["route"], "work",
                "{label}[{item_idx}]: {capture}"
            );
            assert_eq!(
                capture["block_id"], id,
                "{label}[{item_idx}]: {capture}"
            );
            assert_eq!(
                capture["machine"], machine,
                "{label}[{item_idx}]: {capture}"
            );
            let preview_texts: Vec<&str> = capture["preview_rows"]
                .as_array()
                .expect("preview_rows")
                .iter()
                .filter_map(|row| row["text"].as_str())
                .collect();
            assert!(
                preview_texts.contains(&fence),
                "{label}[{item_idx}]: missing {fence:?} in {preview_texts:?}"
            );
            assert!(
                preview_texts.contains(&payload),
                "{label}[{item_idx}]: missing {payload:?} in {preview_texts:?}"
            );
            assert!(
                preview_texts.contains(&"\t```"),
                "{label}[{item_idx}]: missing closing fence in {preview_texts:?}"
            );
            assert!(
                !preview_texts.contains(&other_fence),
                "{label}[{item_idx}]: unexpected {other_fence:?} in {preview_texts:?}"
            );
            assert!(
                !preview_texts.contains(&other_payload),
                "{label}[{item_idx}]: unexpected {other_payload:?} in {preview_texts:?}"
            );
        }
    }

    assert_eq!(fs::read_to_string(&note).expect("read note"), before);
}

/// Apply a `fill` to `text`, whose caret is at `cursor`.
fn apply_fill(text: &str, cursor: &Value, fill: &Value) -> (String, usize) {
    assert_eq!(&fill["insert_at"], cursor, "{fill}");
    let at = cursor.as_u64().expect("cursor") as usize;
    let mut filled = text.to_string();
    filled.insert_str(at, fill["text"].as_str().expect("text"));
    (
        filled,
        fill["cursor_after"].as_u64().expect("after") as usize,
    )
}

#[test]
fn percent_sa_offers_auto_as_its_own_second_edit() {
    let hosts = Scratch::new(TWO_MACHINES);
    let pacing = Scratch::new(&paced());
    let drafts = ELIGIBLE
        .iter()
        .map(|marked| (*marked, marked.starts_with("@work+bare")))
        .chain([
            ("Fix sink\n- %sa|", false),
            ("Fix sink\r\n  - %sa|\r\n- détail", false),
            ("Fix sink %sa| ", false),
            ("Fix sink %sa| \r\n- note", false),
            ("@work+bare\n- %sa|", true),
            ("@work+bare %sa|\n- one\n- two", true),
            ("Note @work+bare %sa|", true),
            ("@work+preview %sa|", true),
        ]);
    for (marked, existing) in drafts {
        let (raw, cursor) = at_caret(marked);
        let plain = hosts.rewrite(&raw, cursor);
        let mut rewrite = pacing.rewrite(&raw, cursor);
        let fill = rewrite
            .as_object_mut()
            .and_then(|reply| reply.remove("fill"))
            .unwrap_or_else(|| panic!("no fill for {marked:?}"));
        assert_eq!(rewrite, plain, "{marked:?}");

        let text = rewrite["text"].as_str().expect("text");
        let at = rewrite["cursor"].as_u64().expect("cursor") as usize;
        // A space the author typed is kept, never added twice.
        let spaced = text[at..].starts_with(' ');
        let mut expected = json!({
            "insert_at": at,
            "text": if spaced { "auto" } else { "auto " },
            "cursor_after": at + 5,
        });
        if existing {
            expected["requires"] = json!({"existing_sase_block": "absent"});
        }
        assert_eq!(fill, expected, "{marked:?}");

        // It lands where the menu would open, and finishes the recipe line.
        let menu = pacing.complete(text, at);
        assert_eq!(menu["context"], "sase_machine", "{marked:?}: {menu}");
        let names = rows(&menu)
            .iter()
            .map(|row| row["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, ["athena", "apollo", "auto"], "{marked:?}");
        let (filled, after) = apply_fill(text, &rewrite["cursor"], &fill);
        assert_eq!(&filled[at..after], "auto ", "{marked:?}");
        let parse = pacing.parse(&filled);
        assert!(
            ranges(&parse, "sase_machine")
                .contains(&(at as u64, at as u64 + 4)),
            "{marked:?}: {parse}"
        );
        assert_eq!(
            item_state(&parse, at as u64),
            (json!([]), false),
            "{marked:?}: {parse}"
        );
    }
    for marked in INELIGIBLE {
        let (raw, cursor) = at_caret(marked);
        assert!(pacing.rewrite(&raw, cursor)["fill"].is_null(), "{marked:?}");
    }
}

#[test]
fn a_fill_needs_pacing_a_choice_and_an_allowed_machine() {
    let paced = paced();
    let one_allows =
        paced.replace("color: blue", "color: blue, capacity_pacing: false");
    let none_allow = one_allows
        .replace("color: orange", "color: orange, capacity_pacing: false");
    let lone = paced
        .lines()
        .filter(|line| !line.contains("apollo"))
        .collect::<Vec<_>>()
        .join("\n");
    for (config, like, fills) in [
        (paced.as_str(), TWO_MACHINES, true),
        // One allowed machine is enough; the other can still be named.
        (&one_allows, TWO_MACHINES, true),
        (&none_allow, TWO_MACHINES, false),
        (
            &paced.replace("pacing: true", "pacing: false"),
            TWO_MACHINES,
            false,
        ),
        (
            &paced.replace("pacing: true", "pacing: maybe"),
            TWO_MACHINES,
            false,
        ),
        // One configured machine opens no menu to fill.
        (&lone, "", false),
    ] {
        let scratch = Scratch::new(config);
        let plain = Scratch::new(like);
        for raw in ["Fix sink %sa", "Fix sink %o:a"] {
            let run = |scratch: &Scratch| {
                if raw.ends_with("%sa") {
                    scratch.rewrite(raw, raw.len())
                } else {
                    scratch.complete(raw, raw.len())
                }
            };
            let reply = run(&scratch);
            let fill = reply
                .get("fill")
                .or_else(|| reply["auto_apply"]["lead"].get("fill"));
            assert_eq!(fill.is_some(), fills, "{raw} with {config}: {reply}");
            if !fills {
                assert_eq!(reply, run(&plain), "{raw} with {config}");
            }
        }
    }
}

#[test]
fn a_filled_agent_lead_previews_a_pick() {
    let scratch = Scratch::new(&paced());
    let raw = "Fix sink @work^sink %o:a";
    let tags = scratch.complete(raw, raw.len());
    let proposal = &tags["auto_apply"];
    let row = rows(&tags)[proposal["index"].as_u64().unwrap() as usize];
    let start = tags["replacement"]["start"].as_u64().unwrap() as usize;
    let lead = &proposal["lead"];
    let led = format!(
        "{}{}{}",
        &raw[..start],
        row["replacement"].as_str().unwrap(),
        lead["insertion"].as_str().unwrap()
    );
    let (text, after) = apply_fill(&led, &lead["cursor_after"], &lead["fill"]);
    assert_eq!(text, "Fix sink @work^sink %o:agent\n  %sase:auto ");
    assert_eq!(after, text.len());
    let dry = scratch.dry_run(&text);
    assert_eq!(dry["ok"], true, "{dry}");
    assert!(dry.to_string().contains("\"machine_pick\""), "{dry}");
}
