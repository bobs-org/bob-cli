//! `((` picks of the draft's own new tasks (`capture-complete -D`), end to
//! end. The oracle is `bob capture` itself: each enabled row is applied to a
//! fresh vault, the draft is saved, and the saved link must open exactly the
//! task the row named.

use crate::support::*;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-21 10:05:00";

fn setup() -> (TempDir, PathBuf) {
    setup_with(&[])
}

/// The vault, with `extra` text at the end of some of its notes.
fn setup_with(extra: &[(&str, &str)]) -> (TempDir, PathBuf) {
    let temp = TempDir::new("bob-cli-capture-draft-links");
    let vault = temp.path().join("vault");
    write_blocked_tasks_settings(&vault);
    write_file(
        &vault.join("home.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Buy milk [created::2026-12-01] ^milk\n",
            "- Plain bullet ^anchor\n",
            "- [ ] #task Pack bags [created::2026-12-01] ^pack\n",
            "  - Tickets ^tickets\n",
        ),
    );
    write_file(
        &vault.join("work.md"),
        concat!(
            "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n\n",
            "- [ ] #task Old work [created::2026-12-01] ^old\n",
            "- [x] #task Shut [created::2026-12-01] [completion:: 2026-12-02] ^shut\n",
        ),
    );
    write_file(
        &vault.join("2026/20261221.md"),
        "## Pomodoros\n- [ ] (1000-1030) Work\n",
    );
    for (note, text) in extra {
        let path = vault.join(note);
        let before = fs::read_to_string(&path).unwrap_or_default();
        write_file(&path, &format!("{before}{text}"));
    }
    (temp, vault)
}

fn command(vault: &Path, name: &str) -> std::process::Command {
    let mut command = bob_command();
    command
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC0")
        .env("NO_COLOR", "1")
        .arg(name)
        .arg("-b")
        .arg(vault);
    command
}

/// Split `draft` at its `|`, the caret.
fn caret(draft: &str) -> (String, usize) {
    let cursor = draft.find('|').expect("caret");
    (draft.replacen('|', "", 1), cursor)
}

fn complete_text(vault: &Path, draft: &str, flags: &[&str]) -> String {
    let (text, cursor) = caret(draft);
    let output = command(vault, "capture-complete")
        .arg("-c")
        .arg(cursor.to_string())
        .args(flags)
        .arg("--")
        .arg(text)
        .output()
        .expect("run capture-complete");
    assert_success(&output);
    stdout(&output)
}

fn complete(vault: &Path, draft: &str, flags: &[&str]) -> serde_json::Value {
    let flags = [&["-f", "json"], flags].concat();
    let text = complete_text(vault, draft, &flags);
    serde_json::from_str(text.trim()).expect("completion JSON")
}

/// `(in-draft rows, vault rows)`.
fn split(
    completion: &serde_json::Value,
) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
    completion["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .cloned()
        .partition(|row| row["group"] == "in_draft")
}

/// Apply a row the way a client does. Its cursor must land after the link.
fn apply(
    draft: &str,
    completion: &serde_json::Value,
    row: &serde_json::Value,
) -> String {
    let edge = |edit: &serde_json::Value, name: &str| {
        usize::try_from(edit[name].as_u64().expect("offset")).expect("usize")
    };
    let link = row["replacement"].as_str().expect("replacement");
    let (mut text, _) = caret(draft);
    let cursor = if let Some(edits) = row["draft_edits"].as_array() {
        assert_eq!(edits.len(), 2, "{row}");
        let mut edits: Vec<_> = edits.iter().collect();
        edits.sort_by_key(|edit| std::cmp::Reverse(edge(edit, "start")));
        for edit in edits {
            text.replace_range(
                edge(edit, "start")..edge(edit, "end"),
                edit["replacement"].as_str().expect("edit text"),
            );
        }
        assert!(row.get("cursor_after").is_none(), "{row}");
        edge(row, "final_cursor")
    } else {
        let span = &completion["replacement"];
        text.replace_range(edge(span, "start")..edge(span, "end"), link);
        assert!(row.get("final_cursor").is_none(), "{row}");
        edge(row, "cursor_after")
    };
    assert!(text[..cursor].ends_with(link), "{text:?}: {row}");
    text
}

fn try_capture(vault: &Path, draft: &str) -> serde_json::Value {
    let output = command(vault, "capture")
        .args(["-f", "json", "--"])
        .arg(draft)
        .output()
        .expect("run capture");
    serde_json::from_str(stdout(&output).trim())
        .unwrap_or_else(|error| panic!("{error}\n{}", format_output(&output)))
}

fn capture(vault: &Path, draft: &str) -> serde_json::Value {
    let saved = try_capture(vault, draft);
    assert_eq!(saved["ok"], true, "{draft:?}: {saved}");
    saved
}

fn notes(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root).expect("read vault") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(notes(&path));
        } else if path.extension().is_some_and(|kind| kind == "md") {
            found.push(path);
        }
    }
    found
}

/// The lines of the one block a `[[note#^id]]` link opens, found the way
/// Obsidian does: an exact path first, then a unique basename.
fn opened(vault: &Path, link: &str) -> String {
    let (target, id) = link
        .strip_prefix("[[")
        .and_then(|link| link.strip_suffix("]]"))
        .and_then(|link| link.split_once("#^"))
        .unwrap_or_else(|| panic!("not a plain block link: {link}"));
    let exact = vault.join(format!("{target}.md"));
    let note = if exact.is_file() {
        exact
    } else {
        let mut named = notes(vault);
        named
            .retain(|path| path.file_stem().is_some_and(|stem| stem == target));
        assert_eq!(named.len(), 1, "{link} is ambiguous: {named:?}");
        named.remove(0)
    };
    let text = fs::read_to_string(&note).expect("read note");
    let lines: Vec<&str> = text.lines().collect();
    let anchor = format!(" ^{id}").to_lowercase();
    let mut fenced = false;
    let owners: Vec<usize> = (0..lines.len())
        .filter(|line| {
            fenced ^= lines[*line].trim_start().starts_with("```");
            !fenced && lines[*line].to_lowercase().ends_with(&anchor)
        })
        .collect();
    assert_eq!(owners.len(), 1, "{link} in {text}");
    let start = owners[0];
    let children = lines[start + 1..]
        .iter()
        .take_while(|line| line.starts_with([' ', '\t']))
        .count();
    lines[start..=start + children].join("\n")
}

/// `(task_ref, relation, pick)`. A pick is the link and some text of the task
/// it must open, or the reason the row is off.
type Row<'a> = (&'a str, &'a str, Result<(&'a str, &'a str), &'a str>);

fn check(draft: &str, expected: &[Row<'_>]) {
    check_in(&[], draft, expected);
}

/// Like [`check`], for a draft that gives one name to two lines of a note:
/// the menu still lists its tasks, and `bob capture` refuses it for `error`.
fn check_clash(draft: &str, expected: &[Row<'_>], error: &str) {
    let (completion, rows) = check_menu(&[], draft, expected);
    for (row, (_, _, pick)) in rows.iter().zip(expected) {
        if pick.is_ok() {
            let edited = apply(draft, &completion, row);
            let (_temp, vault) = setup_with(&[]);
            let refused = try_capture(&vault, &edited);
            assert_eq!(refused["ok"], false, "{draft:?}: {refused}");
            let said = refused["error"].as_str().expect("error");
            assert!(said.contains(error), "{draft:?}: {said}");
        }
    }
}

/// The menu lists exactly the `expected` rows. Returns it with those rows.
fn check_menu(
    extra: &[(&str, &str)],
    draft: &str,
    expected: &[Row<'_>],
) -> (serde_json::Value, Vec<serde_json::Value>) {
    let (_temp, vault) = setup_with(extra);
    let completion = complete(&vault, draft, &["-D"]);
    assert_eq!(completion["context"], "wikilink_task", "{draft:?}");
    let (rows, _) = split(&completion);
    let listed: Vec<_> = rows
        .iter()
        .map(|row| {
            assert_eq!(row["requires_block_id"], false, "{row}");
            (
                row["task_ref"].as_str().expect("task_ref"),
                row["in_draft"]["relation"].as_str().expect("relation"),
                match row["disabled_reason"].as_str() {
                    Some(reason) => Err(reason),
                    None => Ok(row["replacement"].as_str().expect("link")),
                },
            )
        })
        .collect();
    let wanted: Vec<_> = expected
        .iter()
        .map(|(key, relation, pick)| (*key, *relation, pick.map(|pick| pick.0)))
        .collect();
    assert_eq!(listed, wanted, "{draft:?}");
    (completion, rows)
}

fn check_in(extra: &[(&str, &str)], draft: &str, expected: &[Row<'_>]) {
    let (completion, rows) = check_menu(extra, draft, expected);
    for (row, (key, _, pick)) in rows.iter().zip(expected) {
        let Ok((link, task)) = pick else {
            assert_eq!(row["replacement"], "", "{row}");
            for name in [
                "cursor_after",
                "block_id_suggestions",
                "draft_edits",
                "final_cursor",
                "action_summary",
            ] {
                assert!(row.get(name).is_none(), "{name}: {row}");
            }
            continue;
        };
        let edited = apply(draft, &completion, row);
        let (_temp, vault) = setup_with(extra);
        capture(&vault, &edited);
        let block = opened(&vault, link);
        let title = block.lines().next().unwrap_or_default();
        assert!(title.contains("#task"), "{draft:?} {key}: {block}");
        assert!(block.contains(task), "{draft:?} {key}: {block}");
        assert!(
            notes(&vault).iter().any(|note| {
                fs::read_to_string(note).expect("note").contains(link)
            }),
            "{link} is saved as typed"
        );
    }
}

#[test]
fn every_pick_opens_the_new_task_it_names() {
    // Blank-line items on both sides of the caret, to the inbox and by route.
    check(
        "Plan it\n\nBook hotel @home\n\nAsk ((| about it\n\nPay bill @work^bill\n\nCall mom",
        &[
            ("draft:2", "previous", Ok(("[[home#^book-hotel]]", "Book hotel"))),
            ("draft:1", "above", Ok(("[[mac_inbox#^plan]]", "Plan it"))),
            ("draft:4", "below", Ok(("[[work#^bill]]", "Pay bill"))),
            ("draft:5", "below", Ok(("[[mac_inbox#^call-mom]]", "Call mom"))),
        ],
    );
    // Items under one `@route` header, and a sticky `@@route`.
    check(
        "@home\n- First job\n- Second job ^two\n\nSee ((|",
        &[
            ("draft:2", "previous", Ok(("[[home#^two]]", "Second job"))),
            ("draft:1", "above", Ok(("[[home#^first-job]]", "First job"))),
        ],
    );
    check(
        "@@home\nBook hotel\n\nPack boots @work\n\nSee ((|",
        &[
            (
                "draft:2",
                "previous",
                Ok(("[[work#^pack-boots]]", "Pack boots")),
            ),
            (
                "draft:1",
                "above",
                Ok(("[[home#^book-hotel]]", "Book hotel")),
            ),
        ],
    );
    // A Pomodoro task, and one with a SASE recipe.
    check(
        "Write intro @home:intro\n\nShip it @home %sase: #plan\n\nSee ((|",
        &[
            ("draft:2", "previous", Ok(("[[home#^ship]]", "Ship it"))),
            ("draft:1", "above", Ok(("[[home#^intro]]", "Write intro"))),
        ],
    );
    // One title twice: only the notes below tell the tasks apart.
    check(
        "Same title\n- one\n\nSame title\n- two\n\nSee ((|",
        &[
            (
                "draft:2",
                "previous",
                Ok(("[[mac_inbox#^same-title]]", "- two")),
            ),
            (
                "draft:1",
                "above",
                Ok(("[[mac_inbox#^same-title]]", "- one")),
            ),
        ],
    );
}

#[test]
fn a_new_project_offers_its_own_task_and_its_bullets() {
    let trip = "[[home_trip#^prj]]";
    check(
        "Trip @home^trip@\n- Book hotel\n  - by phone\n- Pack boots ^boots\n\nSee ((|",
        &[
            ("draft:1", "previous", Ok((trip, "Trip"))),
            ("draft:1.3", "above", Ok(("[[home_trip#^boots]]", "Pack boots"))),
            ("draft:1.1", "above", Ok(("[[home_trip#^book-hotel]]", "Book hotel"))),
        ],
    );
    // From one of its bullets, and from a note below one: that bullet is the
    // caret's own task.
    for draft in [
        "Trip @home^trip@\n- Book hotel\n- Ask ((|\n- Pack boots\n\nCall mom",
        "Trip @home^trip@\n- Book hotel\n- Ask\n  - why ((|\n- Pack boots\n\nCall mom",
    ] {
        let below = if draft.contains("why") { "draft:1.4" } else { "draft:1.3" };
        check(
            draft,
            &[
                ("draft:1.1", "previous", Ok(("[[home_trip#^book-hotel]]", "Book hotel"))),
                ("draft:1", "above", Ok((trip, "Trip"))),
                (below, "below", Ok(("[[home_trip#^pack-boots]]", "Pack boots"))),
                ("draft:2", "below", Ok(("[[mac_inbox#^call-mom]]", "Call mom"))),
            ],
        );
    }
    // A section note belongs to no task, so nothing is `previous`.
    check(
        "Trip @home^trip@\n- Book hotel\n- **Notes**\n  - see ((|\n- Pack boots",
        &[
            ("draft:1.1", "above", Ok(("[[home_trip#^book-hotel]]", "Book hotel"))),
            ("draft:1", "above", Ok((trip, "Trip"))),
            ("draft:1.4", "below", Ok(("[[home_trip#^pack-boots]]", "Pack boots"))),
        ],
    );
    // Every project's own task is `^prj`, each in its own note.
    check(
        "Trip @home^trip@\n\nMove @home^move@\n\nSee ((|",
        &[
            ("draft:2", "previous", Ok(("[[home_move#^prj]]", "Move"))),
            ("draft:1", "above", Ok((trip, "Trip"))),
        ],
    );
}

#[test]
fn the_caret_can_be_in_any_text_and_its_own_task_is_never_listed() {
    let job = ("[[mac_inbox#^real-job]]", "Real job");
    for draft in [
        "See ((|\n\nReal job",
        "See\n- why ((|\n\nReal job",
        "See ((| %n\n\nReal job",
        "Trip @home^trip@ ((|\n\nReal job",
        "See ((| @work^see\n\nReal job",
    ] {
        check(draft, &[("draft:2", "below", Ok(job))]);
    }
}

#[test]
fn only_tasks_the_capture_creates_are_listed() {
    // A note bullet, an edit of an existing task, a move, and a section.
    for other in ["Note one %n", "@home+pack > @work", "Aside @home#Ideas"] {
        check(
            &format!("{other}\n\nReal job\n\nSee ((|"),
            &[(
                "draft:2",
                "previous",
                Ok(("[[mac_inbox#^real-job]]", "Real job")),
            )],
        );
    }
    // Lines capture refuses here still must not be offered.
    let (_temp, vault) = setup();
    for draft in [
        "@home+milk &-\n\nSee ((|",
        "@home:milk\n\nSee ((|",
        "x=\n\nSee ((|",
        "Trip @home^trip@ %n\n\nSee ((|",
        "Trip @home^trip@\n- ^milk\n\nSee ((|",
    ] {
        let (rows, vault_rows) = split(&complete(&vault, draft, &["-D"]));
        let keys: Vec<_> = rows.iter().map(|row| &row["task_ref"]).collect();
        // The last draft still creates its project.
        let expected: &[&str] = if draft.contains("- ^milk") {
            &["draft:1"]
        } else {
            &[]
        };
        assert_eq!(keys, expected, "{draft:?}");
        assert!(!vault_rows.is_empty(), "{draft:?}");
    }
}

#[test]
fn a_link_that_would_not_hold_is_off_with_its_reason() {
    let used =
        |id: &str, note: &str| format!("^{id} is already used in {note}");
    let milk = used("milk", "home");
    let anchor = used("anchor", "home");
    let ship = used("ship", "home");
    let tickets = used("tickets", "work");
    for (draft, reason) in [
        ("Pay @home^milk\n\nSee ((|", &milk),
        // Any block claims an ID, not only a task.
        ("Pay @home^anchor\n\nSee ((|", &anchor),
        // A move brings the IDs below the task along.
        (
            "@home+pack > @work\n\nPay @work^tickets\n\nSee ((|",
            &tickets,
        ),
    ] {
        let key = if draft.contains('>') {
            "draft:2"
        } else {
            "draft:1"
        };
        check(draft, &[(key, "previous", Err(reason))]);
    }
    check(
        "Ship it @home^ship\n\nPay @home^ship\n\nSee ((|",
        &[
            ("draft:2", "previous", Err(&ship)),
            ("draft:1", "above", Err(&ship)),
        ],
    );
    // A bullet below another new task in the same note.
    check_clash(
        "Ship it @home^ship\n\nPay bill @home\n- note ^ship\n\nSee ((|",
        &[
            (
                "draft:2",
                "previous",
                Ok(("[[home#^pay-bill]]", "Pay bill")),
            ),
            ("draft:1", "above", Err(&ship)),
        ],
        "^ship is already used on line 1; try ^pay-bill-ship",
    );
    check(
        "☕☕\n\nSee ((|",
        &[(
            "draft:1",
            "previous",
            Err("Bob found no ID in that title; give the task an ID first"),
        )],
    );
    // The same ID in two notes is two addresses.
    check(
        "Ship it @home^ship\n\nPay @work^ship\n\nSee ((|",
        &[
            ("draft:2", "previous", Ok(("[[work#^ship]]", "Pay"))),
            ("draft:1", "above", Ok(("[[home#^ship]]", "Ship it"))),
        ],
    );
}

/// A block that answers to `^buy` in some way other than a plain `^buy`.
const TWINS: [&str; 4] = [
    "\n> Existing ^buy\n",
    "- Existing ^BUY\n",
    "\n> [!note] Shop\n> - Existing ^Buy\n",
    "\nExisting\n^BUY\n",
];

const BUY_IN_HOME: &str = "^buy is already used in home";

#[test]
fn any_block_a_link_would_open_claims_its_id() {
    for twin in TWINS {
        let vault = [("home.md", twin)];
        for query in ["", "^"] {
            check_in(
                &vault,
                &format!("Buy @home^buy\n\nSee (({query}|"),
                &[("draft:1", "previous", Err(BUY_IN_HOME))],
            );
            check_in(
                &vault,
                &format!("Buy @home\n\nSee (({query}|"),
                &[("draft:1", "previous", Ok(("[[home#^buy-2]]", "Buy")))],
            );
        }
        // The same ID in another note is another address.
        check_in(
            &vault,
            "Buy @work^buy\n\nSee ((|",
            &[("draft:1", "previous", Ok(("[[work#^buy]]", "Buy")))],
        );
    }
    // Code is not a block, and a quote elsewhere claims nothing here.
    for free in [
        ("home.md", "\n```\nExisting ^buy\n```\n"),
        ("work.md", "\n> Existing ^buy\n"),
    ] {
        for draft in ["Buy @home\n\nSee ((|", "Buy @home^buy\n\nSee ((|"] {
            check_in(
                &[free],
                draft,
                &[("draft:1", "previous", Ok(("[[home#^buy]]", "Buy")))],
            );
        }
    }
    // The rest of this note could hold anything.
    let hides = "an unclosed code block in home may hide another ^buy";
    for draft in ["Buy @home\n\nSee ((|", "Buy @home^buy\n\nSee ((|"] {
        check_in(
            &[("home.md", "\n```\ncode\n")],
            draft,
            &[("draft:1", "previous", Err(hides))],
        );
    }
}

#[test]
fn ids_that_differ_only_in_case_collide_across_the_draft() {
    let call = ("[[home#^call]]", "Call");
    check_clash(
        "Buy @home^buy\n\nCall @home^call\n- Note ^BUY\n\nSee ((|",
        &[
            ("draft:2", "previous", Ok(call)),
            ("draft:1", "above", Err(BUY_IN_HOME)),
        ],
        "^BUY is already used on line 1; try ^call-BUY",
    );
    // Each reason keeps the spelling of its own task.
    check(
        "Buy @home^buy\n\nBuy more @home^BUY\n\nSee ((|",
        &[
            ("draft:2", "previous", Err("^BUY is already used in home")),
            ("draft:1", "above", Err(BUY_IN_HOME)),
        ],
    );
    // A moved task brings its own ID and those of its notes and quotes.
    let taken = "^buy is already used in work";
    for child in ["  - Child ^BUY\n", "  > Child ^buy\n"] {
        let home = format!("- [ ] #task Sort ^sort\n{child}");
        let vault = [("home.md", home.as_str())];
        for (task, pick) in [
            ("Buy @work^buy", Err(taken)),
            ("Buy @work", Ok(("[[work#^buy-2]]", "Buy"))),
        ] {
            check_in(
                &vault,
                &format!("@home+sort > @work\n\n{task}\n\nSee ((|"),
                &[("draft:2", "previous", pick)],
            );
        }
    }
    check(
        "@home+pack > @work\n\nPay @work^PACK\n\nSee ((|",
        &[("draft:2", "previous", Err("^PACK is already used in work"))],
    );
    check_clash(
        "Call @home^call\n- Note ^BUY\n\n@home+call > @work\n\nBuy @work^buy\n\nSee ((|",
        &[
            ("draft:3", "previous", Err(taken)),
            ("draft:1", "above", Ok(("[[work#^call]]", "Call"))),
        ],
        "block ID ^BUY already exists",
    );
}

#[test]
fn a_link_that_would_not_be_live_is_off() {
    let off = "a link inside a comment or math does not work";
    for text in [
        "See <!-- example ((| here -->",
        "See %%example ((| here%%",
        "See $example ((| here$",
        "See $$example ((| here$$",
        "See %%one two\n- three ((|\n- four%%",
        "See <!-- one\n- two\n- three ((| -->",
        // The same link elsewhere in the text proves nothing about this one.
        "See [[home#^buy]] and <!-- ((| -->",
    ] {
        for task in ["Buy @home", "Buy @home^buy"] {
            check(
                &format!("{text}\n\n{task}"),
                &[("draft:2", "below", Err(off))],
            );
        }
    }
    let live = Ok(("[[home#^buy]]", "Buy"));
    for text in [
        "See %%example%% and ((|",
        "See ((| and <!-- example -->",
        "See <!-- [[home#^buy]] --> and ((|",
        "See `%%` and ((|",
        "See %%one two\n- three%% and ((|",
        r"See \$5 ((| \$",
        "Pay $5 for ((| or $6 each",
    ] {
        check(
            &format!("{text}\n\nBuy @home^buy"),
            &[("draft:2", "below", live)],
        );
    }
    // A comment marker inside a SASE recipe hides nothing after it.
    check(
        "Buy @home^buy %sase:run %% it\n\nSee ((|",
        &[("draft:1", "previous", live)],
    );
}

#[test]
fn a_warm_cache_gives_the_same_rows() {
    let twins = TWINS.concat();
    let (temp, vault) = setup_with(&[
        ("home.md", twins.as_str()),
        ("work.md", "\n```\nopen\n"),
    ]);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    for note in notes(&vault) {
        fs::File::open(note)
            .and_then(|note| {
                note.set_times(fs::FileTimes::new().set_modified(old))
            })
            .expect("age note");
    }
    let (text, cursor) =
        caret("Buy @home\n\nBuy @home^buy\n\nBuy @work\n\nSee ((|");
    let run = |cached: bool| {
        let mut command = command(&vault, "capture-complete");
        command.env("XDG_CACHE_HOME", temp.path().join("cache"));
        if cached {
            command.env_remove("BOB_NO_CACHE");
        } else {
            command.env("BOB_NO_CACHE", "1");
        }
        let output = command
            .args(["-D", "-O", "-f", "json", "-c", &cursor.to_string(), "--"])
            .arg(&text)
            .output()
            .expect("run capture-complete");
        assert_success(&output);
        stdout(&output)
    };
    let uncached = run(false);
    assert!(uncached.contains("[[home#^buy-2]]"), "{uncached}");
    assert!(uncached.contains(BUY_IN_HOME), "{uncached}");
    assert!(
        uncached.contains("unclosed code block in work"),
        "{uncached}"
    );
    // The first run fills the cache and the next one reads it.
    for _ in 0..2 {
        assert_eq!(run(true), uncached);
    }
}

#[test]
fn a_link_follows_the_moves_later_items_make() {
    for draft in [
        "Call bank @home^call\n\nSee ((|\n\n@home+call > @work",
        "Call bank @home^call\n\n@home+call > @work\n\nSee ((|",
    ] {
        let relation = if draft.ends_with('|') {
            "above"
        } else {
            "previous"
        };
        check(
            draft,
            &[("draft:1", relation, Ok(("[[work#^call]]", "Call bank")))],
        );
    }
    check(
        "Call bank @home^call\n\n@home+call > @work\n\n@work+call > @home\n\nSee ((|",
        &[("draft:1", "above", Ok(("[[home#^call]]", "Call bank")))],
    );
    // A new project takes the task over.
    check(
        "Call bank @home^call\n\nTrip @home^trip@\n- ^call\n\nSee ((|",
        &[
            ("draft:2", "previous", Ok(("[[home_trip#^prj]]", "Trip"))),
            ("draft:1", "above", Ok(("[[home_trip#^call]]", "Call bank"))),
        ],
    );
}

#[test]
fn suggested_ids_stay_clear_of_every_id_the_draft_names() {
    for (draft, id) in [
        ("Ship it @home\n\nSee ((| and [[home#^ship]]", "ship-2"),
        ("Ship it @home\n- note ^ship\n\nSee ((|", "ship-2"),
        (
            "@home+pack > @work\n\nTickets @work\n\nSee ((|",
            "tickets-2",
        ),
        ("Ship it @home\n\nSee ((| and [[ship]]", "ship"),
        // A link ignores case, so these name `^ship` as well.
        ("Ship it @home\n\nSee ((| and [[home#^SHIP]]", "ship-2"),
        ("Ship it @home\n- note ^Ship\n\nSee ((|", "ship-2"),
    ] {
        let (_temp, vault) = setup();
        let completion = complete(&vault, draft, &["-D"]);
        let (rows, _) = split(&completion);
        assert_eq!(rows.len(), 1, "{draft:?}: {rows:?}");
        assert_eq!(
            rows[0]["block_id_suggestions"],
            serde_json::json!([id]),
            "{draft:?}"
        );
        let link = rows[0]["replacement"].as_str().expect("link");
        capture(&vault, &apply(draft, &completion, &rows[0]));
        opened(&vault, link);
    }
}

#[test]
fn rows_match_the_wire_contract() {
    let (_temp, vault) = setup();
    write_file(&vault.join("sase_bob.md"), "---\ntype: \"[[area]]\"\n---\n");
    let draft = concat!(
        "#plan Plan ((|\n\n",
        "Migrate ~/bob/agents/ to ~/bob/beads/! @sase_bob:bob-beads-dir\n\n",
        "Add new \"bead card\" property card",
    );
    let completion = complete(&vault, draft, &["-D"]);
    assert_eq!(completion["schema_version"], 1);
    assert_eq!(completion["grammar"], 70);
    assert_eq!(completion["query"], "");
    assert!(completion["owner"].is_null(), "{completion}");
    assert_eq!(completion["picker"]["kind"], "wikilink_task");
    let (rows, _) = split(&completion);
    assert_eq!(
        rows,
        [
            serde_json::json!({
                "replacement": "[[sase_bob#^bob-beads-dir]]",
                "task_ref": "draft:2",
                "group": "in_draft",
                "requires_block_id": false,
                "in_draft": {"item": 2, "relation": "below"},
                "text": "Migrate ~/bob/agents/ to ~/bob/beads/!",
                "route": "sase_bob",
                "link_target": "sase_bob",
                "block_id": "bob-beads-dir",
                "cursor_after": 38,
            }),
            serde_json::json!({
                "replacement": "[[mac_inbox#^bead-card-property]]",
                "task_ref": "draft:3",
                "group": "in_draft",
                "requires_block_id": false,
                "in_draft": {"item": 3, "relation": "below"},
                "text": "Add new \"bead card\" property card",
                "link_target": "mac_inbox",
                "block_id_suggestions": ["bead-card-property"],
                "draft_edits": [
                    {"start": 112, "end": 112, "replacement": " ^bead-card-property"},
                    {"start": 11, "end": 13, "replacement": "[[mac_inbox#^bead-card-property]]"},
                ],
                "final_cursor": 44,
                "action_summary": "Inserts [[mac_inbox#^bead-card-property]] and names item 3 ^bead-card-property",
            }),
        ]
    );
}

#[test]
fn edits_fit_multibyte_text_and_trailing_markers() {
    for (draft, edited) in [
        (
            "Café prep\n\nVoir ((| ☕",
            "Café prep ^caf-prep\n\nVoir [[mac_inbox#^caf-prep]] ☕",
        ),
        (
            "Voir ☕ ((|\n\nCafé prep @home #plan",
            "Voir ☕ [[home#^caf-prep]]\n\nCafé prep @home^caf-prep #plan",
        ),
        // A closed token goes away whole.
        (
            "Ship it @home\n\nSee ((shi|)) now",
            "Ship it @home^ship\n\nSee [[home#^ship]] now",
        ),
        (
            "Ship it @home\r\n\r\nSee ((|",
            "Ship it @home^ship\r\n\r\nSee [[home#^ship]]",
        ),
    ] {
        let (_temp, vault) = setup();
        let completion = complete(&vault, draft, &["-D"]);
        let (rows, _) = split(&completion);
        assert_eq!(apply(draft, &completion, &rows[0]), edited);
    }
}

#[test]
fn a_caret_query_narrows_to_draft_rows_that_are_still_checked() {
    let (_temp, vault) = setup();
    let draft = "Ship it @home\n\nPay bill @home^milk\n\nSee ((^|";
    let (rows, vault_rows) = split(&complete(&vault, draft, &["-D"]));
    assert!(vault_rows.is_empty(), "{vault_rows:?}");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["disabled_reason"], "^milk is already used in home");
    assert_eq!(rows[1]["draft_edits"].as_array().map(Vec::len), Some(2));

    for (query, keys) in [
        ("^shi", vec!["draft:1"]),
        ("bill", vec!["draft:2"]),
        ("^zzz", vec![]),
    ] {
        let draft = draft.replace("^|", &format!("{query}|"));
        let (rows, _) = split(&complete(&vault, &draft, &["-D"]));
        let found: Vec<_> = rows.iter().map(|row| &row["task_ref"]).collect();
        assert_eq!(found, keys, "{query}");
    }
}

#[test]
fn the_flag_and_the_open_scope_decide_when_draft_rows_appear() {
    let (_temp, vault) = setup();
    for query in ["", "^", "^ship", "milk"] {
        let draft = format!("Ship it @home\n\nSee (({query}|");
        let plain = complete_text(&vault, &draft, &["-f", "json"]);
        assert!(!plain.contains("in_draft"), "{plain}");
        // Draft tasks are open, so the closed scope never lists one.
        assert_eq!(
            complete_text(&vault, &draft, &["-f", "json", "-D", "-C"]),
            complete_text(&vault, &draft, &["-f", "json", "-C"]),
            "{query}"
        );
    }
    // Prose has no draft.
    let prose =
        complete_text(&vault, "Ship\n\nSee ((|", &["-f", "json", "-L", "-T"]);
    assert!(!prose.contains("in_draft"), "{prose}");

    // The vault rows and the count of closed tasks do not depend on `-D`.
    let draft = "Trip @home^trip@\n- [x] Book hotel\n- Pack boots\n\nSee ((|";
    let mixed = complete(&vault, draft, &["-D"]);
    let open = complete(&vault, draft, &["-D", "-O"]);
    let keys = |completion: &serde_json::Value| -> Vec<String> {
        let (rows, _) = split(completion);
        rows.iter()
            .map(|row| row["task_ref"].as_str().expect("key").to_string())
            .collect()
    };
    assert_eq!(keys(&mixed), ["draft:1", "draft:1.2", "draft:1.1"]);
    // A bullet typed as finished is not an open task.
    assert_eq!(keys(&open), ["draft:1", "draft:1.2"]);
    for (scope, with_draft) in [(vec![], &mixed), (vec!["-O"], &open)] {
        let plain = complete(&vault, draft, &scope);
        assert_eq!(split(with_draft).1, split(&plain).1, "{scope:?}");
        assert_eq!(
            with_draft["omitted_closed_tasks"], plain["omitted_closed_tasks"],
            "{scope:?}"
        );
    }
    assert_eq!(open["omitted_closed_tasks"], 1);
    // The count stays when `^` lists no vault row.
    let named = complete(&vault, "Ship\n\nSee ((^|", &["-D", "-O"]);
    assert_eq!(named["omitted_closed_tasks"], 1);
}

#[test]
fn a_finished_project_bullet_can_be_linked() {
    let link = "[[home_trip#^book-hotel]]";
    check(
        "Trip @home^trip@\n- [x] Book hotel\n\nSee ((|",
        &[
            ("draft:1", "previous", Ok(("[[home_trip#^prj]]", "Trip"))),
            ("draft:1.1", "above", Ok((link, "- [x] #task Book hotel"))),
        ],
    );
}

#[test]
fn a_new_note_does_not_take_over_a_vault_task_link() {
    let (_temp, vault) = setup();
    write_file(
        &vault.join("old/home_trip.md"),
        "- [ ] #task Old trip ^prj\n- [ ] #task Old stop\n",
    );
    let vault_row = |draft: &str, title: &str| {
        let (_, rows) = split(&complete(&vault, draft, &["-D"]));
        rows.into_iter()
            .find(|row| row["text"] == title)
            .unwrap_or_else(|| panic!("{title} in {draft:?}"))
    };
    let ordinary = "Trip @home\n\nSee ((|";
    let shadowing = "Trip @home^trip@\n\nSee ((|";
    assert_eq!(
        vault_row(ordinary, "Old trip")["replacement"],
        "[[home_trip#^prj]]"
    );
    let row = vault_row(shadowing, "Old trip");
    assert_eq!(row["replacement"], "[[old/home_trip#^prj]]");
    assert_eq!(row["link_target"], "old/home_trip");
    // `capture-task-id` would answer with the name the new note takes.
    assert!(vault_row(ordinary, "Old stop")
        .get("disabled_reason")
        .is_none());
    assert_eq!(
        vault_row(shadowing, "Old stop")["disabled_reason"],
        "this capture creates another home_trip, so give this task an ID first"
    );

    let completion = complete(&vault, shadowing, &["-D"]);
    let saved = apply(shadowing, &completion, &row);
    capture(&vault, &saved);
    assert!(opened(&vault, "[[old/home_trip#^prj]]").contains("Old trip"));
    assert!(opened(&vault, "[[home_trip#^prj]]").contains("#prj Trip"));
}

#[test]
fn records_are_read_as_records_here_too() {
    let (_temp, vault) = setup();
    write_file(
        &vault.join("body.md"),
        "---\ntype: [[area]]\n---\n\n# Body\n",
    );
    write_file(
        &vault.join("eat.md"),
        concat!(
            "---\ntype: [[album]]\nparent: \"[[body]]\"\nsummary: Places.\n",
            "record:\n  noun: restaurant\n  label: Restaurant\n",
            "  fields:\n    status:\n      required: true\n",
            "      values:\n        to_try: To try\n---\n\n# Ideas\n",
        ),
    );
    fs::create_dir_all(vault.join("eat")).expect("create eat");
    for draft in [
        "Nagi @eat/\n- status:: to_try\n\nReal job\n\nSee ((|",
        "Nagi @eat/\n- status:: to_try\n- see ((|\n\nReal job",
    ] {
        let completion = complete(&vault, draft, &["-D"]);
        assert_eq!(completion["context"], "wikilink_task", "{draft:?}");
        let (rows, _) = split(&completion);
        let keys: Vec<_> = rows.iter().map(|row| &row["task_ref"]).collect();
        assert_eq!(keys, ["draft:2"], "{draft:?}");
        let saved = capture(&vault, &apply(draft, &completion, &rows[0]));
        assert_eq!(saved["captures"][0]["kind"], "record_note");
        assert!(opened(&vault, "[[mac_inbox#^real-job]]").contains("Real job"));
        fs::remove_file(vault.join("eat/nagi.md")).expect("record note");
        fs::remove_file(vault.join("mac_inbox.md")).expect("inbox");
    }
}

#[test]
fn an_unreadable_destination_certifies_no_id() {
    use std::os::unix::fs::PermissionsExt;
    let (_temp, vault) = setup();
    let work = vault.join("work.md");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o000))
        .expect("lock note");
    if fs::read(&work).is_ok() {
        return; // Root reads it anyway.
    }
    let draft = "Pay bill @work\n\nShip it @home\n\nSee ((|";
    let (rows, _) = split(&complete(&vault, draft, &["-D"]));
    fs::set_permissions(&work, fs::Permissions::from_mode(0o644))
        .expect("unlock note");
    assert!(rows[0].get("disabled_reason").is_none(), "{rows:?}");
    assert_eq!(
        rows[1]["disabled_reason"],
        "Bob could not read work.md to check ^pay-bill there"
    );
}

#[test]
fn a_picked_link_is_mirrored_on_the_new_task() {
    let (temp, vault) = setup();
    let config = temp.path().join("config.yml");
    write_file(&config, "relations:\n  linked_from_mentions: true\n");
    let draft = "Ship it @home\n\nSee ((| first @work^see";
    let completion = complete(&vault, draft, &["-D"]);
    let (rows, _) = split(&completion);
    let edited = apply(draft, &completion, &rows[0]);
    let output = command(&vault, "capture")
        .env("BOB_CONFIG_FILE", &config)
        .args(["-f", "json", "--"])
        .arg(edited)
        .output()
        .expect("run capture");
    assert_success(&output);
    let block = opened(&vault, "[[home#^ship]]");
    assert!(
        block.contains("LINKED FROM:** [[work#^see]] (💬 mentions)"),
        "{block}"
    );
}

#[test]
fn human_output_lists_draft_rows_before_vault_rows() {
    let (_temp, vault) = setup();
    let draft = "Ship it @home\n\nPay bill @home^milk\n\nSee ((|";
    let text = complete_text(&vault, draft, &["-D"]);
    let lines: Vec<&str> = text
        .lines()
        .skip_while(|line| line.trim() != "Candidates")
        .skip(1)
        .map(str::trim)
        .take(3)
        .collect();
    assert_eq!(
        lines,
        [
            "Pay bill · ^milk is already used in home",
            "[[home#^ship]] Ship it · Inserts [[home#^ship]] and names item 1 ^ship",
            "[[home#^milk]] [ ] Buy milk  · home  · open",
        ],
        "{text}"
    );
}
