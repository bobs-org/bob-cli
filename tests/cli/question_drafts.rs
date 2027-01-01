//! A question answered and finished in one capture draft. The contract is
//! `docs/questions.md` §Answering in a draft.

use crate::{
    question_closing::{
        bob, bob_with, capture, captured, file, refused, refused_as, status,
        uproot, CONFIG, IDLE_DAY, REQUIRED,
    },
    question_filing::TOPIC_ALBUM,
    questions::{parse, Bob, AGENT},
    support::*,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

const PORT: &str = "\
!dev:port
- answer:: Port 8080.
- root:: home
- Only on the tailnet.";

/// Every note by its place in the vault, so that two vaults can be compared.
pub(crate) fn notes(bob: &Bob) -> BTreeMap<PathBuf, String> {
    let root = bob.path("");
    bob.notes()
        .into_iter()
        .map(|(path, text)| {
            let path = path.strip_prefix(&root).expect("vault path");
            (path.to_path_buf(), text)
        })
        .collect()
}

/// What filing and then closing leaves, in two commands.
fn in_two_steps(bob: Bob, args: &[&str], draft: &str) -> Bob {
    bob.ok(&[&["questions", "file"], args].concat());
    captured(&bob, draft);
    bob
}

/// A dry run's JSON, which must write nothing.
pub(crate) fn dry_run(bob: &Bob, draft: &str) -> Value {
    let before = bob.notes();
    let output = bob.run_as(None, &capture(&["-d"], draft));
    assert_success(&output);
    assert_eq!(before, bob.notes(), "{draft} wrote something");
    parse(&output)
}

/// The JSON of a command that reads a draft while it is typed.
pub(crate) fn typing(bob: &Bob, command: &[&str], draft: &str) -> Value {
    let args = [command, &["-f", "json", "--", draft]].concat();
    let output = bob.run_as(None, &args);
    assert_success(&output);
    parse(&output)
}

/// What an editor asks with the caret at the end of `draft`.
pub(crate) fn complete(bob: &Bob, draft: &str) -> Value {
    let cursor = draft.len().to_string();
    typing(bob, &["capture-complete", "-c", &cursor], draft)
}

/// The draft after Bob's edit, with `|` at the caret.
fn edited(draft: &str, report: &Value) -> String {
    edited_by(draft, &report["question_close"]["draft_edit"])
}

/// The draft after one of Bob's edits, with `|` at the caret.
pub(crate) fn edited_by(draft: &str, edit: &Value) -> String {
    let at = |value: &Value| value.as_u64().expect("offset") as usize;
    let range = &edit["replacement_range"];
    let mut text = draft.to_owned();
    text.replace_range(
        at(&range["start"])..at(&range["end"]),
        edit["replacement"].as_str().expect("replacement"),
    );
    text.insert(at(&edit["cursor_after"]), '|');
    text
}

#[test]
fn one_draft_files_the_answer_and_finishes_the_question() {
    let bob = bob("draft-one");
    let preview = dry_run(&bob, PORT);
    assert!(preview["question_close"].is_null(), "{preview}");
    let report = captured(&bob, PORT);
    let filed = &report["question_filed"];
    assert_eq!(filed, &preview["question_filed"]);
    assert_eq!(filed["action"], "filed");
    assert_eq!(filed["form"]["ready"], true);
    assert_eq!(filed["form"]["record"]["path"], "question/which_port.md");
    assert_eq!(filed["form"]["root"]["link"], "[[home]]");
    assert_eq!(filed["form"]["root"]["source"], "input");
    assert_eq!(status(&bob, "dev.md", "port"), 'x');

    let twin = in_two_steps(
        crate::question_closing::bob("draft-one-twin"),
        &[
            "dev:port",
            "-a",
            "Port 8080.",
            "-r",
            "home",
            "-n",
            "Only on the tailnet.",
        ],
        "!dev:port",
    );
    assert_eq!(notes(&bob), notes(&twin));
    assert_eq!(bob.ok(&["questions", "check"])["count"], 0);
}

#[test]
fn the_returned_edit_filled_in_gives_the_same_result() {
    let bob = bob("draft-edit");
    let report = dry_run(&bob, "!dev:port");
    assert!(report["question_filed"].is_null());
    let draft = edited("!dev:port", &report);
    assert_eq!(draft, "!dev:port\n- answer:: |");
    captured(&bob, &draft.replace('|', "Port 8080."));

    let twin = in_two_steps(
        crate::question_closing::bob("draft-edit-twin"),
        &["dev:port", "-a", "Port 8080."],
        "!dev:port",
    );
    assert_eq!(notes(&bob), notes(&twin));
}

#[test]
fn an_answered_question_without_a_root_needs_only_that() {
    let bob = bob("draft-root");
    uproot(&bob);
    let draft = edited("!dev:pair", &dry_run(&bob, "!dev:pair"));
    assert_eq!(draft, "!dev:pair\n- root:: |");
    captured(&bob, &draft.replace('|', "Home"));
    let twin = crate::question_closing::bob("draft-root-twin");
    uproot(&twin);
    let args = ["dev:pair", "-r", "home"];
    let twin = in_two_steps(twin, &args, "!dev:pair");
    assert_eq!(notes(&bob), notes(&twin));
}

#[test]
fn a_written_answer_replaces_the_one_on_the_task() {
    let bob = bob("draft-replace");
    captured(&bob, "!dev:pair\n- answer:: Scan the code.\n- root:: home");
    let text = bob.read("dev.md");
    assert!(
        text.contains("Scan the code.") && !text.contains("Run `bob pair`"),
        "{text}"
    );
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
}

#[test]
fn a_root_that_cannot_be_used_says_why() {
    let bob = bob("draft-bad-root");
    for (root, code, says) in [
        (
            "nowhere",
            "record_root_missing",
            "no note is named \"nowhere\"",
        ),
        ("question", "record_root_invalid", "question is an album"),
    ] {
        let draft = format!("!dev:pair\n- root:: {root}");
        let report = refused(&bob, &capture(&[], &draft), 1);
        assert_eq!(report["code"], REQUIRED);
        let close = &report["question_close"];
        assert_eq!(close["form_error"]["code"], code);
        assert!(close["form"].is_null());
        let message = report["error"].as_str().expect("message");
        assert!(message.contains(says), "{message}");
    }
}

#[test]
fn a_taken_filename_asks_for_a_title() {
    let bob = bob("draft-title");
    bob.write("question/which_port.md", "# Something else\n");
    let report = dry_run(&bob, PORT);
    let asked = edited(PORT, &report);
    assert_eq!(asked, PORT.replace("home\n", "home\n- title:: |\n"));
    let refusal = refused(&bob, &capture(&[], PORT), 1);
    assert!(
        refusal["error"]
            .as_str()
            .expect("message")
            .contains("question/which_port.md has this one's filename"),
        "{refusal}"
    );
    captured(&bob, &asked.replace('|', "Gateway port"));
    assert!(bob.read("question/gateway_port.md").contains("Port 8080."));
    assert_eq!(bob.read("question/which_port.md"), "# Something else\n");
    assert_eq!(status(&bob, "dev.md", "port"), 'x');
}

#[test]
fn took_records_the_session_too() {
    let bob = bob("draft-took");
    bob.write("2026/20261222.md", IDLE_DAY);
    let draft = "!dev:pair\n- root:: home";
    let output = bob.run_as(None, &capture(&["-T", "1"], draft));
    assert_success(&output);
    assert_eq!(parse(&output)["question_filed"]["action"], "filed");
    assert_eq!(status(&bob, "dev.md", "pair"), 'x');
    let day = bob.read("2026/20261222.md");
    assert!(day.contains("- [x] (**"), "{day}");
}

#[test]
fn other_items_of_the_draft_are_captured_with_it() {
    let bob = bob("draft-several");
    let draft = format!("Buy milk @dev\n\n{PORT}\n\n!dev:plain");
    let report = captured(&bob, &draft);
    assert_eq!(report["question_filed"]["action"], "filed");
    let text = bob.read("dev.md");
    assert!(text.contains("#task Buy milk"), "{text}");
    assert_eq!(status(&bob, "dev.md", "port"), 'x');
    assert_eq!(status(&bob, "dev.md", "plain"), 'x');

    // The edit lands in its own item and keeps the draft's line endings.
    let draft = "Buy eggs\r\n\r\n!dev:next\r\n\r\nBuy bread";
    assert_eq!(
        edited(draft, &dry_run(&bob, draft)),
        draft.replace("next", "next\r\n- answer:: |")
    );
}

#[test]
fn an_answer_does_not_free_another_question() {
    let bob = bob("draft-other");
    let draft = format!("{PORT}\n\n!dev:pair");
    let report = refused(&bob, &capture(&[], &draft), 1);
    assert_eq!(report["code"], REQUIRED);
    let close = &report["question_close"];
    assert_eq!(close["questions"].as_array().expect("questions").len(), 1);
    // It is complete, but one draft files only one answer.
    assert_eq!(close["form"]["ready"], true);
    assert_eq!(
        close["questions"][0]["fix"],
        "bob questions file 'dev:pair'"
    );
    assert!(close["draft_edit"].is_null(), "{close}");
}

#[test]
fn blank_fields_only_move_the_caret() {
    let rooted = bob("draft-blank");
    let loose = bob("draft-blank-loose");
    uproot(&loose);
    for (bob, draft, wanted) in [
        (
            &rooted,
            "!dev:port\n- answer:: \n- root:: home",
            "!dev:port\n- answer:: |\n- root:: home",
        ),
        // A blank root is no root, so the task's own is used.
        (
            &rooted,
            "!dev:port\n- root::\n- Only here.",
            "!dev:port\n- answer:: |\n- root::\n- Only here.",
        ),
        (
            &loose,
            "!dev:port\n- root::\n- Only here.",
            "!dev:port\n- answer:: |\n- root:: \n- Only here.",
        ),
        (
            &loose,
            "!dev:port\n- answer:: Yes.\n- root:: \n- Only here.",
            "!dev:port\n- answer:: Yes.\n- root:: |\n- Only here.",
        ),
        (
            &rooted,
            "!dev:port\n- root:: home",
            "!dev:port\n- answer:: |\n- root:: home",
        ),
    ] {
        assert_eq!(edited(draft, &dry_run(bob, draft)), wanted);
    }
}

#[test]
fn a_question_that_is_done_already_still_gets_its_answer() {
    let bob = bob("draft-done");
    file(&bob, "dev:port");
    captured(&bob, "!dev:port");
    let old = "- [x] #task Old one [type:: QUESTION] [created:: 2026-12-01] \
               [completion:: 2026-12-02] ^old\n";
    bob.write("dev.md", &format!("{}{old}", bob.read("dev.md")));

    let half = "!dev:old\n- Only here.";
    let report = refused(&bob, &capture(&[], half), 1);
    assert_eq!(report["code"], REQUIRED);
    let whole = edited(half, &report);
    assert_eq!(whole, "!dev:old\n- answer:: |\n- Only here.");
    let report = captured(&bob, &whole.replace('|', "Yes."));
    assert_eq!(report["question_filed"]["action"], "filed");
    assert_eq!(bob.ok(&["questions", "check"])["count"], 0);
}

#[test]
fn an_agent_cannot_answer_in_a_draft() {
    let bob = bob("draft-agent");
    let report = refused_as(&bob, Some("athena.k3"), &capture(&[], PORT), 1);
    assert_eq!(report["code"], REQUIRED);
    let close = &report["question_close"];
    assert_eq!(close["form_error"]["code"], "agent_refused");
    assert!(close["draft_edit"].is_null());
}

#[test]
fn a_person_sees_the_bullets_to_add_and_what_was_filed() {
    let bob = bob("draft-human");
    uproot(&bob);
    let refusal = bob.run_as(None, &["capture", "!dev:port"]);
    assert_eq!(refusal.status.code(), Some(1));
    assert!(
        stderr(&refusal).contains(
            "\n  or add to the draft, under `!dev:port`:\
             \n    - answer:: ANSWER\
             \n    - root:: ROOT\
             \n  root: the note is in no area or project — pick an area or \
             a root project\n"
        ),
        "{}",
        format_output(&refusal)
    );
    let output = bob.run_as(None, &["capture", PORT]);
    assert_success(&output);
    assert!(
        stdout(&output)
            .contains("\n  answer filed as question/which_port.md · Home\n"),
        "{}",
        format_output(&output)
    );
}

/// Bullets that are no answer. The editor and the capture say the same.
#[test]
fn a_bullet_that_is_no_answer_is_refused() {
    let bob = bob("draft-invalid");
    for (draft, wanted) in [
        ("!dev:port\n- topc:: gateway", "no `topc::` field"),
        ("!dev:port\n- answer:: a\n- Answer:: b", "written twice"),
        ("!dev:port\n- a\n  - b", "one level of bullets"),
        ("!dev:port\n- a\n\t- b", "start this line with `- `"),
        ("!dev:port\n- answer:: a\nb", "start this line with `- `"),
        ("!dev:port\n- answer:: %c", "takes no `%c`"),
        ("!dev:port\n- topic:: gateway", "`- root:: NOTE`"),
        (
            "!dev:port\n- answer:: a\n\n!dev:pair\n- root:: home",
            "a draft answers one question",
        ),
    ] {
        let report = refused(&bob, &capture(&[], draft), 2);
        assert_eq!(report["code"], "invalid_question_answer", "{report}");
        let message = report["error"].as_str().expect("message");
        assert!(message.contains(wanted), "{draft}: {message}");

        let parsed = typing(&bob, &["capture-parse"], draft);
        let shown = &parsed["diagnostics"][0];
        assert_eq!(shown["code"], "invalid_question_answer", "{parsed}");
        let shown = shown["message"].as_str().expect("message");
        assert!(message.contains(shown), "{message}\n{shown}");
    }
    // A path is prose, not a misspelled field.
    let draft = "!dev:port\n- std::fs reads it.\n- root:: home";
    let parsed = typing(&bob, &["capture-parse"], draft);
    assert_eq!(parsed["diagnostics"], json!([]));
}

/// What an editor gets for the `%c*` that was just typed in `draft`.
fn expand(bob: &Bob, draft: &str) -> Value {
    let star = draft.find("*").expect("star") + 1;
    typing(
        bob,
        &["capture-rewrite", "-C", "-c", &star.to_string()],
        draft,
    )
}

/// The rest of the draft expands as it does without the answer.
#[test]
fn a_clip_beside_an_answer_becomes_bullets() {
    let [live, expanded] = ["draft-clip-live", "draft-clip-star"].map(bob);
    live.copy("Two liters\nOat, not soy");
    expanded.copy("Two liters\nOat, not soy");
    let report = expand(&expanded, &format!("Buy milk %c*\n\n{PORT}"));
    let draft = format!("Buy milk\n- Two liters\n- Oat, not soy\n\n{PORT}");
    assert_eq!(report["text"], json!(draft), "{report}");
    expanded.copy("something else");

    captured(&live, &format!("Buy milk %c\n\n{PORT}"));
    captured(&expanded, &draft);
    assert_eq!(status(&expanded, "dev.md", "port"), 'x');
    assert_eq!(notes(&live), notes(&expanded));
}

/// No clipboard is set up, so a read would change the reason.
#[test]
fn a_clip_in_an_answer_gives_the_reason_a_plain_one_gets() {
    let bob = bob("draft-clip-refused");
    for bullet in ["answer:: ", "", "Only on "] {
        for star in ["%c*", "%c2!*"] {
            let draft = format!("!dev:port\n- {bullet}{star}");
            let report = expand(&bob, &draft);
            assert_eq!(report["changed"], false, "{report}");
            assert_eq!(report["text"], json!(draft));
            assert_eq!(report["notice_code"], "invalid_question_answer");
            let live = draft.trim_end_matches('*');
            let parsed = typing(&bob, &["capture-parse"], live);
            let reason = &parsed["diagnostics"][0]["message"];
            assert_eq!(report["notices"], json!([reason]), "{draft}");
        }
    }
    // Only the vault knows that this task is no question.
    let report = expand(&bob, "!dev:plain\n- Only on %c*");
    assert_eq!(report["changed"], false, "{report}");
    assert_eq!(report["notice_code"], "invalid_task_complete");
}

#[test]
fn the_editor_colors_the_fields() {
    let bob = bob("draft-spans");
    let parsed = typing(&bob, &["capture-parse"], PORT);
    assert_eq!(parsed["mode"], "task_complete");
    assert_eq!(parsed["needs"], json!([]));
    assert_eq!(parsed["diagnostics"], json!([]));
    let spans: Vec<(&str, &str)> = parsed["spans"]
        .as_array()
        .expect("spans")
        .iter()
        .map(|span| {
            let at = |key: &str| span[key].as_u64().expect("offset") as usize;
            (
                span["kind"].as_str().expect("kind"),
                &PORT[at("start")..at("end")],
            )
        })
        .collect();
    assert_eq!(
        spans,
        [
            ("task_complete_sigil", "!"),
            ("task_complete_note", "dev"),
            ("task_complete_block_id", "port"),
            ("record_field_key", "answer"),
            ("record_field_value", "Port 8080."),
            ("record_field_key", "root"),
            ("record_field_value", "home"),
        ]
    );
}

/// The menu at the end of `draft`: its context, and each row's replacement.
pub(crate) fn menu(bob: &Bob, draft: &str) -> (Value, Vec<String>) {
    let report = complete(bob, draft);
    let rows = report["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .map(|row| row["replacement"].as_str().expect("text").to_owned())
        .collect();
    (report["context"].clone(), rows)
}

#[test]
fn field_names_and_roots_complete() {
    let bob = bob("draft-menu");
    for (draft, context, wanted) in [
        (
            "!dev:port\n- ",
            json!("record_field"),
            vec!["answer:: ", "root:: ", "title:: ", "record:: "],
        ),
        ("!dev:port\n- ro", json!("record_field"), vec!["root:: "]),
        ("!dev:port\n- to", Value::Null, vec![]),
        (
            "!dev:port\n- answer:: a\n- ",
            json!("record_field"),
            vec!["root:: ", "title:: ", "record:: "],
        ),
        (
            "!dev:port\n- root:: ",
            json!("record_value"),
            vec!["asks", "dev", "home"],
        ),
        ("!dev:port\n- root::ho", json!("record_value"), vec!["home"]),
        (
            "!dev:port\n- root::",
            json!("record_value"),
            vec![" asks", " dev", " home"],
        ),
        // An answer is plain text.
        ("!dev:port\n- answer:: See #bu", Value::Null, vec![]),
        ("!dev:port\n- answer:: See @de", Value::Null, vec![]),
        ("!dev:port\n- Pairing is per device", Value::Null, vec![]),
        (
            "!dev:port\n- answer:: See [[home",
            json!("wikilink_note"),
            vec!["home]]"],
        ),
        // Nothing changes for another task.
        ("!dev:plain\n- ", Value::Null, vec![]),
        ("!dev:plain\n- ro", Value::Null, vec![]),
    ] {
        let wanted: Vec<String> =
            wanted.into_iter().map(str::to_owned).collect();
        assert_eq!(menu(&bob, draft), (context, wanted), "{draft}");
    }

    let draft = "!dev:pair\n- root:: ho";
    let report = complete(&bob, draft);
    assert_eq!(report["replacement"], json!({"start": 19, "end": 21}));
    assert_eq!(report["record"]["type"], "question");
    assert_eq!(report["record"]["field"], "root");
    assert_eq!(
        report["record"]["field_description"],
        "The area or root project this question belongs to."
    );
    let row = &report["candidates"][0];
    assert_eq!(row["replacement"], "home");
    assert_eq!(row["value"], "[[home]]");
    assert_eq!(row["display"], "Home");
    assert_eq!(row["kind"], "root");
    assert_eq!(row["cursor_after"], 23);

    // A picked row is a root that filing takes, and it counts records.
    captured(&bob, "!dev:pair\n- root:: home");
    let report = complete(&bob, "!dev:port\n- root:: ho");
    assert_eq!(report["candidates"][0]["count"], 1);

    // Topics have no menu any more.
    bob.write("question.md", TOPIC_ALBUM);
    assert_eq!(menu(&bob, "!dev:port\n- root:: "), (Value::Null, vec![]));
}

/// The field menu says what is missing and what the task would use.
#[test]
fn the_field_menu_asks_for_a_root_only_when_there_is_none() {
    let bob = bob("draft-menu-root");
    let root = |bob: &Bob, draft: &str| {
        let report = complete(bob, draft);
        let rows = report["candidates"].as_array().expect("rows").clone();
        let at = rows.iter().position(|row| row["key"] == "root");
        let row = &rows[at.expect("a root row")];
        (at, row["required"].clone(), row["current"].clone())
    };
    let pair = "!dev:pair\n- ";
    assert_eq!(root(&bob, pair), (Some(1), json!(false), json!("dev")));
    uproot(&bob);
    assert_eq!(root(&bob, pair), (Some(0), json!(true), Value::Null));
    bob.ok(&["questions", "file", "dev:pair", "-r", "home"]);
    assert_eq!(root(&bob, pair), (Some(1), json!(false), Value::Null));
}

/// Asking one needs no new code: the type menu types the rest.
#[test]
fn a_new_question_starts_with_two_keys() {
    let bob = bob("draft-ask");
    let draft = "Which cable? #q";
    let report = complete(&bob, draft);
    let row = report["auto_apply"]["index"].as_u64().expect("index");
    assert_eq!(
        report["candidates"][row as usize]["replacement"],
        "#question"
    );
}

#[test]
fn typing_never_changes_an_answer() {
    let bob = bob("draft-typing");
    for lead in ["- ", "- answer:: ", "- answer:: See "] {
        for key in [",", ".", ";", "/", "\\", "x", "=", "%o", "@@"] {
            let draft = format!("!dev:port\n{lead}{key}");
            let cursor = draft.len().to_string();
            let report =
                typing(&bob, &["capture-rewrite", "--cursor", &cursor], &draft);
            assert_eq!(report["text"], draft, "{report}");
        }
    }
}

/// Only a question takes bullets, and only where questions are on.
#[test]
fn every_other_task_refuses_bullets_as_before() {
    let on = bob("draft-plain");
    let off = bob_with("draft-off", &format!("{AGENT}{CONFIG}"));
    let bullets = "- answer:: Yes.\n- root:: home";
    let said = |bob: &Bob, id: &str| {
        let draft = format!("!dev:{id}\n{bullets}");
        let report = refused(bob, &capture(&[], &draft), 2);
        let parsed = typing(bob, &["capture-parse"], &draft);
        assert_eq!(parsed["diagnostics"][0]["code"], "invalid_task_complete");
        report["error"].as_str().expect("message").to_owned()
    };
    let wanted = "completes an existing task and must be the whole capture \
                  item; remove its child lines";
    for message in [
        said(&on, "plain"),
        said(&on, "missing"),
        said(&off, "port"),
        said(&off, "plain"),
    ] {
        assert!(message.contains(wanted), "{message}");
    }
    let report = captured(&off, "!dev:port");
    assert!(report["question_filed"].is_null(), "{report}");
    assert_eq!(status(&off, "dev.md", "port"), 'x');
}

/// What the preview's rows say beside the answer mark, `None` elsewhere.
fn answer_rows(report: &Value) -> Vec<Option<&str>> {
    report["task_blocks"][0]["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| line["answer"]["text"].as_str())
        .collect()
}

#[test]
fn the_preview_says_which_row_is_the_answer() {
    let bob = bob("draft-answer-row");
    // The answer the task already has, and its detail.
    assert_eq!(
        answer_rows(&dry_run(&bob, "!dev:pair")),
        [
            None,
            Some(
                "**ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run `bob pair`. \
                 · [[question/how_do_i_pair|❓ record]]"
            ),
            None,
        ]
    );
    let preview = dry_run(&bob, PORT);
    assert_eq!(
        answer_rows(&preview),
        [
            None,
            Some(
                "**ANSWER:** *2026-12-22 19:30* — Port 8080. · \
                 [[question/which_port|❓ record]]"
            ),
            None,
        ]
    );
    // The real run reports the same rows, and other tasks have no such key.
    assert_eq!(captured(&bob, PORT)["task_blocks"], preview["task_blocks"]);
    let plain = dry_run(&bob, "!dev:plain");
    let lines = plain["task_blocks"][0]["lines"].as_array().expect("lines");
    assert!(lines.iter().all(|line| line.get("answer").is_none()));
}

#[test]
fn a_draft_answers_a_question_parked_in_an_idea_note() {
    let bob = bob("draft-parked");
    bob.write(
        "dev.md",
        "---\ntype: \"[[area]]\"\nidea_note: \"[[dev_ideas]]\"\n---\n# Dev\n",
    );
    bob.write(
        "dev_ideas.md",
        "---\ntype: \"[[idea_note]]\"\nparent: \"[[dev]]\"\n---\n\
         - [ ] #task Which port? [type:: QUESTION] ^port\n",
    );
    let owner = bob.read("dev.md");
    captured(&bob, PORT);
    assert_eq!(status(&bob, "dev_ideas.md", "port"), 'x');
    assert_eq!(bob.read("dev.md"), owner);
}
