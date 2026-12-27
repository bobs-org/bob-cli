//! A capture gives an agent no task without a home and a block ID.
//!
//! Contract: `docs/capture.md` § A home and a name for an agent. A dry run
//! says what is missing and where the answer goes. A real run is refused
//! until it is there.

use super::agent_links::{links, Vault, DAY, LINKED_DAY, OPEN_DAY};
use crate::support::*;
use serde_json::{json, Value};

const REQUIRED: &str = "agent_home_required";
const SHIP: &str = "- [ ] #task Ship it ^ship\n";

/// A vault with `inbox` in `mac_inbox.md` and `tasks` in `work.md`.
fn vault(name: &str, inbox: &str, tasks: &str) -> Vault {
    let vault = Vault::new(&format!("needs-{name}"), tasks);
    vault.put("inbox.md", "# Inbox\n");
    vault.put(
        "mac_inbox.md",
        &format!(
            "---\ntype: \"[[area]]\"\nparent: \"[[inbox]]\"\n---\n## Tasks\n{inbox}"
        ),
    );
    vault
}

fn needs(json: &Value) -> &[Value] {
    json["agent_handoff"]["needs"].as_array().expect("needs")
}

/// The error of a real run that `code` refuses, which must not write.
fn refused(vault: &Vault, flags: &[&str], draft: &str, code: &str) -> Value {
    let before = tree_files(&vault.path(""));
    let output = vault.run_as(None, &[&["-f", "json"], flags].concat(), draft);
    assert!(!output.status.success(), "{draft}: {}", stdout(&output));
    assert_eq!(tree_files(&vault.path("")), before, "{draft}: it wrote");
    let error: Value =
        serde_json::from_str(stdout(&output).trim()).expect("error JSON");
    assert_eq!(error["code"], code, "{draft}: {error}");
    error
}

/// `draft` with an answer to `need` in it: `work`, `fix`, or `work^fix`.
fn answered(draft: &str, need: &Value, home: &str, id: &str) -> String {
    let missing: Vec<&str> = need["missing"]
        .as_array()
        .expect("missing")
        .iter()
        .map(|part| match part.as_str() {
            Some("home") => home,
            Some("block_id") => id,
            other => panic!("{other:?}"),
        })
        .collect();
    let splice = &need["splice"];
    let at = |key: &str| {
        let at = splice["range"][key].as_u64();
        at.unwrap_or_else(|| panic!("{draft}: no splice: {need}")) as usize
    };
    [
        &draft[..at("start")],
        splice["before"].as_str().expect("before"),
        &missing.join("^"),
        splice["after"].as_str().expect("after"),
        &draft[at("end")..],
    ]
    .concat()
}

#[test]
fn a_preview_says_what_is_missing_and_a_capture_is_refused() {
    let vault = vault("new", "", SHIP);
    let draft = "Fix the nightly sync %o:agent";
    let preview = vault.json(&["--dry-run"], draft);
    let need = json!({
        "item": 1,
        "line": 1,
        "title": "Fix the nightly sync",
        "missing": ["home", "block_id"],
        "home": null,
        "suggestions": [],
        "splice": {
            "range": {"start": 29, "end": 29},
            "before": " @",
            "after": "",
        },
        "text": "🤖 Needs a home and a name",
    });
    assert_eq!(
        preview["agent_handoff"],
        json!({"supported": true, "needs": [need], "day_links": []})
    );

    let error = refused(&vault, &[], draft, REQUIRED);
    assert_eq!(error[REQUIRED]["items"], json!([need]));
    let message = error["error"].as_str().expect("message");
    let (said, command) = message.split_once('\n').expect("a command");
    assert_eq!(
        said,
        "\"Fix the nightly sync\" needs a home and a name before an agent \
         can take it — add `@<area-or-project>^fix-nightly-sync`"
    );
    assert!(command.starts_with("bob capture "), "{command}");
    assert!(
        command.ends_with(
            " -- 'Fix the nightly sync %o:agent \
             @<area-or-project>^fix-nightly-sync'"
        ),
        "{command}"
    );
    let output = vault.run_as(None, &[], draft);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
}

#[test]
fn a_known_home_offers_free_names() {
    let vault = vault("names", "", SHIP);
    for (draft, first) in [
        ("@work Pack the boxes %o:agent", "pack-boxes"),
        ("@work Ship %o:agent", "ship-2"),
        // The other item has the best one already.
        (
            "@work^pack-boxes Pack\n\n@work Pack the boxes %o:agent",
            "pack-boxes-2",
        ),
    ] {
        let json = vault.json(&["--dry-run"], draft);
        let need = &needs(&json)[0];
        assert_eq!(need["home"], "work", "{need}");
        assert_eq!(need["missing"], json!(["block_id"]), "{need}");
        assert_eq!(need["text"], "🤖 Needs a name");
        assert_eq!(need["suggestions"][0], first, "{need}");
        let error = refused(&vault, &[], draft, REQUIRED);
        let message = error["error"].as_str().expect("message");
        assert!(message.contains(&format!("add `^{first}`\n")), "{message}");
    }
    // Two new names in one draft differ.
    let json = vault.json(
        &["--dry-run"],
        "@work\n- Pack it %o:agent\n- Pack it #agent",
    );
    let names: Vec<_> = needs(&json)
        .iter()
        .map(|need| &need["suggestions"][0])
        .collect();
    assert_eq!(names, ["pack", "pack-2"]);
}

/// Every draft, what its first task needs, and the draft with the answer.
/// The answer goes where the marker is, or to the end of the line, and
/// always before a recipe.
#[test]
fn each_answer_has_one_place_in_the_draft() {
    const HOME: &[&str] = &["home"];
    const NAME: &[&str] = &["block_id"];
    const BOTH: &[&str] = &["home", "block_id"];
    let cases = [
        ("Fix it %o:agent", BOTH, "Fix it %o:agent @work^fix"),
        ("Fix it #agent", BOTH, "Fix it #agent @work^fix"),
        ("%o:agent Fix it", BOTH, "%o:agent Fix it @work^fix"),
        ("Fix it %o:agent %s2", BOTH, "Fix it %o:agent %s2 @work^fix"),
        (
            "Fix it %o:agent\n- a note\n- b",
            BOTH,
            "Fix it %o:agent @work^fix\n- a note\n- b",
        ),
        // The marker first, and last.
        ("@work Fix it %o:agent", NAME, "@work^fix Fix it %o:agent"),
        ("Fix it %o:agent @work", NAME, "Fix it %o:agent @work^fix"),
        ("Fix it ^fix %o:agent", HOME, "Fix it @work^fix %o:agent"),
        ("Fix it %o:agent ^fix", HOME, "Fix it %o:agent @work^fix"),
        // An inbox that you typed is replaced.
        ("@mac_inbox Fix it %o:agent", BOTH, "@work^fix Fix it %o:agent"),
        ("Fix it @inbox %o:agent", BOTH, "Fix it @work^fix %o:agent"),
        (
            "@mac_inbox^fix Fix it %o:agent",
            HOME,
            "@work^fix Fix it %o:agent",
        ),
        (
            "Fix it @mac_inbox:fix %o:agent",
            HOME,
            "Fix it @work:fix %o:agent",
        ),
        (
            "Say `@mac_inbox` @mac_inbox %o:agent",
            BOTH,
            "Say `@mac_inbox` @work^fix %o:agent",
        ),
        // One home for the whole draft.
        (
            "@@work\n\nFix it %o:agent",
            NAME,
            "@@work\n\nFix it %o:agent ^fix",
        ),
        (
            "@@mac_inbox\n\nFix it %o:agent\n\nOther",
            BOTH,
            "@@mac_inbox\n\nFix it %o:agent @work^fix\n\nOther",
        ),
        (
            "Fix it @@mac_inbox %o:agent",
            BOTH,
            "Fix it @work^fix %o:agent",
        ),
        // Everything after `%sase:` is recipe text.
        (
            "Fix it %o:agent %sase: #plan  it @x ",
            BOTH,
            "Fix it %o:agent @work^fix %sase: #plan  it @x ",
        ),
        (
            "Fix it @work %o:agent %sase: #plan",
            NAME,
            "Fix it @work^fix %o:agent %sase: #plan",
        ),
        // A list names one home for all its tasks.
        (
            "@work\n- Fix it %o:agent\n- Other",
            NAME,
            "@work\n- Fix it %o:agent ^fix\n- Other",
        ),
        (
            "@work\n- Other\n- Fix it %o:agent %sase: #plan",
            NAME,
            "@work\n- Other\n- Fix it %o:agent ^fix %sase: #plan",
        ),
        // So a task that needs another one leaves the list.
        (
            "@mac_inbox\n- Fix it %o:agent\n  - detail\n- Other\n\nLast",
            BOTH,
            "@mac_inbox\n- Other\n\nFix it %o:agent @work^fix\n- detail\n\nLast",
        ),
        (
            "@mac_inbox\n- Other\n- Fix it %o:agent %sase: #plan",
            BOTH,
            "@mac_inbox\n- Other\n\nFix it %o:agent @work^fix %sase: #plan",
        ),
        (
            "First\n@mac_inbox\n- Fix it %o:agent",
            BOTH,
            "First\n\nFix it %o:agent @work^fix",
        ),
        // Several items: only the one that needs it changes.
        (
            "Other\n\nFix it %o:agent\n\n@work+ship More",
            BOTH,
            "Other\n\nFix it %o:agent @work^fix\n\n@work+ship More",
        ),
        // A subtask, and a task of a new project.
        (
            "Pack @work^pack\n- [ ] #task Fix it #agent",
            NAME,
            "Pack @work^pack\n- [ ] #task Fix it #agent ^fix",
        ),
        (
            "Move house @work^move@\n- Pack\n- Fix it #agent",
            NAME,
            "Move house @work^move@\n- Pack\n- Fix it #agent ^fix",
        ),
    ];
    std::thread::scope(|scope| {
        for (index, (draft, missing, wanted)) in cases.iter().enumerate() {
            scope.spawn(move || {
                let vault = vault(&format!("place-{index}"), "", SHIP);
                let preview = vault.json(&["--dry-run"], draft);
                let [need] = needs(&preview) else {
                    panic!("{draft}: {preview}");
                };
                assert_eq!(need["missing"], json!(missing), "{draft}");
                assert_eq!(
                    preview["agent_handoff"]["day_links"],
                    json!([]),
                    "{draft}"
                );
                let text = answered(draft, need, "work", "fix");
                assert_eq!(text, *wanted, "{draft}");
                refused(&vault, &[], draft, REQUIRED);

                // With the answer in it nothing asks again.
                let json = vault.capture(&text);
                assert_eq!(needs(&json), [] as [Value; 0], "{text}");
                let found = links(&json);
                assert_eq!(found.len(), 1, "{text}: {found:?}");
                assert!(found[0].0.ends_with(":fix"), "{text}: {found:?}");
                let inbox = vault.read("mac_inbox.md");
                assert!(!inbox.contains("#agent"), "{text}: {inbox}");
            });
        }
    });
}

#[test]
fn several_tasks_are_answered_one_at_a_time() {
    let vault = vault("several", "", SHIP);
    let draft = "Fix it %o:agent\n\nOther\n\n@work\n- Pack it %o:agent";
    let first = vault.json(&["--dry-run"], draft);
    let places: Vec<_> = needs(&first)
        .iter()
        .map(|need| (need["item"].as_u64(), need["line"].as_u64()))
        .collect();
    assert_eq!(places, [(Some(1), Some(1)), (Some(3), Some(6))]);
    let error = refused(&vault, &[], draft, REQUIRED);
    let message = error["error"].as_str().expect("message");
    let lines: Vec<&str> = message.lines().collect();
    assert_eq!(
        lines[..3],
        [
            "2 tasks need a home or a name before an agent can take them:",
            "  item 1: \"Fix it\" (line 1) needs a home and a name — add `@<area-or-project>^fix`",
            "  item 3: \"Pack it\" (line 6) needs a name — add `^pack`",
        ]
    );
    assert!(
        message.ends_with(
            " -- 'Fix it %o:agent @<area-or-project>^fix\n\nOther\n\n\
             @work\n- Pack it %o:agent ^pack'"
        ),
        "{message}"
    );

    let draft = answered(draft, &needs(&first)[0], "work", "fix");
    let second = vault.json(&["--dry-run"], &draft);
    assert_eq!(needs(&second).len(), 1, "{draft}");
    // What is ready shows its link already.
    assert_eq!(links(&second), [("work:fix", "linked", Some("FIX"))]);
    let draft = answered(&draft, &needs(&second)[0], "work", "pack");
    let json = vault.capture(&draft);
    assert_eq!(needs(&json), [] as [Value; 0]);
    assert_eq!(links(&json).len(), 2);
}

#[test]
fn an_answer_leaves_the_recipe_byte_for_byte() {
    let recipe = "#plan  two  spaces, `@mac_inbox` and @x ^y é ";
    let draft = format!("Fix it %o:agent %sase: {recipe}");
    let asked = vault("recipe", "", "");
    let preview = asked.json(&["--dry-run"], &draft);
    let text = answered(&draft, &needs(&preview)[0], "work", "fix");
    assert!(text.ends_with(&format!(" %sase: {recipe}")), "{text}");
    asked.capture(&text);

    let typed = vault("recipe-typed", "", "");
    typed.capture(&format!("@work^fix Fix it %o:agent %sase: {recipe}"));
    assert_eq!(asked.read("work.md"), typed.read("work.md"));
    assert!(asked.read("work.md").contains(recipe.trim_end()));
}

#[test]
fn some_drafts_have_no_safe_place() {
    let vault = vault("no-place", "", SHIP);
    let template = "Fix {0} @work %o:agent %t\n\nthis\nthat";
    let json = vault.json(&["--dry-run"], template);
    let found = needs(&json);
    assert_eq!(found.len(), 2, "{json}");
    assert!(found.iter().all(|need| need["splice"].is_null()), "{json}");
    assert_eq!(
        (&found[0]["line"], &found[1]["line"]),
        (&json!(3), &json!(4))
    );
    let error = refused(&vault, &[], template, REQUIRED);
    let message = error["error"].as_str().expect("message");
    assert!(message.contains("needs a name — add `^fix`"), "{message}");
    assert!(
        message.ends_with("type it with the task yourself"),
        "{message}"
    );
    assert!(!message.contains("bob capture"), "{message}");

    // `--route` keeps markers as text, so the finished draft does without.
    for (route, typed) in [("work", "work"), ("mac_inbox", "<area-or-project>")]
    {
        let flags = ["-r", route];
        let json = vault.json(&["-r", route, "--dry-run"], "Fix it %o:agent");
        assert!(needs(&json)[0]["splice"].is_null(), "{json}");
        let error = refused(&vault, &flags, "Fix it %o:agent", REQUIRED);
        let message = error["error"].as_str().expect("message");
        assert!(
            message.contains(&format!("add `@{typed}^fix`")),
            "{message}"
        );
        assert!(!message.contains("--route"), "{message}");
        assert!(
            message.ends_with(&format!(" -- 'Fix it %o:agent @{typed}^fix'")),
            "{message}"
        );
    }
}

#[test]
fn an_inbox_task_moves_and_is_tagged_and_linked_in_one_write() {
    let vault = vault("inbox", SHIP, "");
    let draft = "@mac_inbox+ship %o:agent";
    let preview = vault.json(&["--dry-run"], draft);
    assert_eq!(needs(&preview), [] as [Value; 0]);
    assert_eq!(links(&preview), []);
    let [candidate] = preview["inbox_route"]["candidates"]
        .as_array()
        .unwrap()
        .as_slice()
    else {
        panic!("{preview}");
    };
    assert_eq!(candidate["required"], true, "{candidate}");
    assert_eq!(candidate["block_id"], "ship");
    assert_eq!(candidate["outcome"], "pending");
    assert_eq!(candidate["previous_status_symbol"], " ");
    assert_eq!(candidate["status_symbol"], " ");

    let error = refused(&vault, &[], draft, REQUIRED);
    assert_eq!(error[REQUIRED]["items"], json!([]));
    assert_eq!(error["inbox_route"]["candidates"][0]["required"], true);
    let message = error["error"].as_str().expect("message");
    assert!(
        message.starts_with(
            "\"Ship it\" is still in mac_inbox, and an agent can take it \
             only from an area or a project — add `-i 1=<area-or-project>`\n\
             bob capture "
        ),
        "{message}"
    );
    assert!(
        message.ends_with(
            " --inbox-route '1=<area-or-project>' -- '@mac_inbox+ship %o:agent'"
        ),
        "{message}"
    );

    let json = vault.capture_with(&["-i", "1=work"], draft);
    assert_eq!(links(&json), [("work:ship", "linked", Some("FIX"))]);
    assert_eq!(json["inbox_route"]["routed_count"], 1);
    assert_eq!(vault.read(DAY), LINKED_DAY);
    let task = vault.task("work.md", "ship");
    assert!(task.starts_with("- [*] #task Ship it "), "{task}");
    assert!(task.contains(" #agent "), "{task}");
    assert!(!vault.read("mac_inbox.md").contains("Ship it"));
}

#[test]
fn an_agent_task_cannot_stay_in_an_inbox() {
    let draft = "@mac_inbox+ship %o:agent";
    for keep in ["keep", "1=", "mac_inbox.md#^ship="] {
        let vault = vault("keep", SHIP, "");
        for flags in [&["-i", keep][..], &["-i", keep, "--dry-run"]] {
            let error = refused(&vault, flags, draft, "inbox_route_refused");
            assert_eq!(error["refused"]["key"], "mac_inbox.md#^ship");
            let candidate = &error["inbox_route"]["candidates"][0];
            assert_eq!(candidate["outcome"], "pending", "{error}");
            assert_eq!(candidate["answer"], Value::Null, "{error}");
            let message = error["error"].as_str().expect("message");
            assert!(message.contains("cannot stay in mac_inbox"), "{message}");
        }
    }
    // Another inbox is no home either.
    let vault = vault("other-inbox", SHIP, "");
    refused(&vault, &["-i", "1=inbox"], draft, "inbox_route_refused");
}

#[test]
fn only_the_tasks_a_draft_tags_have_to_leave_the_inbox() {
    let tagged = "- [ ] #task Ship it #agent ^ship\n";
    // Tagged before, or not tagged at all: as it always was.
    for (inbox, draft) in [
        (tagged, "@mac_inbox+ship %o:agent"),
        (tagged, "@mac_inbox+ship %o:agent\n- See the epic."),
        (tagged, "@mac_inbox+ship %sase: #plan"),
        (tagged, "@mac_inbox:ship"),
        (tagged, "@mac_inbox:ship\n\n@work^pack Pack it %o:agent"),
        (SHIP, "@mac_inbox:ship"),
        (SHIP, "@mac_inbox+ship %o:off"),
        (SHIP, "Pack it %o:off"),
        (SHIP, "Say `#agent` to the team"),
    ] {
        let vault = vault("as-before", inbox, "");
        let json = vault.capture(draft);
        assert_eq!(needs(&json), [] as [Value; 0], "{draft}");
        for task in json["inbox_route"]["candidates"].as_array().unwrap() {
            assert!(task.get("required").is_none(), "{draft}: {task}");
        }
    }
    // The next occurrence of a tagged task keeps the tag where it is.
    let water = "- [ ] #task Water #agent [repeat:: every day] \
                 [scheduled:: 2026-12-22] ^water\n";
    let vault = vault("spawn", water, "");
    let json = vault.capture_with(&["-i", "keep"], "!mac_inbox:water");
    assert_eq!(needs(&json), [] as [Value; 0]);
    assert!(vault.read("mac_inbox.md").contains("^water-20261223"));
}

#[test]
fn the_questions_come_one_after_the_other() {
    // The draft tags one task without a name and one in an inbox, whose TODO
    // is open, and closes a task that hands work on.
    let inbox = "- [ ] #task Ship it ^ship\n\t- TODO: pick a host\n";
    let work = concat!(
        "- [ ] #task Draft it [id:: work__draft] ^draft\n",
        "- [?] #task Send it [dependsOn:: work__draft] ^send\n",
    );
    let vault = vault("order", inbox, work);
    let guards = ["--require-pull-in-choice", "--require-inbox-route-choice"];
    let rest = "\n\n@mac_inbox+ship %o:agent\n\n!work:draft";
    let nameless = format!("@work Pack it %o:agent{rest}");
    let named = format!("@work^pack Pack it %o:agent{rest}");

    // 1. No answer helps an agent.
    let output = vault.run_as(Some("k1"), &["-f", "json"], &nameless);
    let error: Value =
        serde_json::from_str(stdout(&output).trim()).expect("error JSON");
    assert_eq!(error["code"], "agent_request_refused", "{error}");
    // 2. The home and the name.
    let error = refused(&vault, &guards, &nameless, REQUIRED);
    assert_eq!(error[REQUIRED]["items"].as_array().unwrap().len(), 1);
    assert!(error.get("inbox_route").is_none(), "{error}");
    // 3. The cards there were before.
    refused(&vault, &guards, &named, "pull_in_choice_required");
    let answers = [&guards[..], &["-p", "none"]].concat();
    let error =
        refused(&vault, &answers, &named, "inbox_route_choice_required");
    assert_eq!(error["inbox_route"]["candidates"][0]["required"], true);
    // 4. The TODO, about the task in its new home.
    let answers = [&answers[..], &["-i", "1=work"]].concat();
    let error =
        refused(&vault, &answers, &named, "agent_todo_confirmation_required");
    let digest = error["agent_todo"]["digest"].as_str().expect("digest");
    let answers = [&answers[..], &["--agent-todos", digest]].concat();
    let json = vault.json(&answers, &named);
    assert_eq!(links(&json).len(), 2, "{json}");
    assert!(!vault.read("mac_inbox.md").contains("Ship it"));
}

#[test]
fn both_kinds_are_refused_together() {
    let vault = vault("both", SHIP, "");
    let draft = "Fix it %o:agent\n\n@mac_inbox+ship %o:agent";
    let error = refused(&vault, &[], draft, REQUIRED);
    assert_eq!(error[REQUIRED]["items"].as_array().unwrap().len(), 1);
    assert_eq!(error["inbox_route"]["candidate_count"], 1);
    let message = error["error"].as_str().expect("message");
    assert!(
        message.starts_with("2 tasks need a home or a name"),
        "{message}"
    );
    assert!(
        message.ends_with(
            " --inbox-route '1=<area-or-project>' -- \
             'Fix it %o:agent @<area-or-project>^fix\n\n\
             @mac_inbox+ship %o:agent'"
        ),
        "{message}"
    );
}

#[test]
fn the_terminal_shows_what_is_missing() {
    let vault = vault("human", SHIP, "");
    let human = vault.human(&["--dry-run"], "Fix it %o:agent");
    assert!(
        human.contains(
            "\n  🤖 Needs a home and a name · add @<area-or-project>^fix\n"
        ),
        "{human}"
    );
    let human = vault.human(&["--dry-run"], "@work Fix it %o:agent");
    assert!(
        human.contains("\n  🤖 Needs a name · add ^fix\n"),
        "{human}"
    );
    let human = vault.human(&["--dry-run"], "@mac_inbox+ship %o:agent");
    assert!(
        human.contains(
            "  would route  [ ] Ship it  mac_inbox.md ^ship · still in \
             mac_inbox · an agent needs it in an area or a project\n  \
             route with -i 1=<note>\n"
        ),
        "{human}"
    );
    assert_eq!(vault.read(DAY), OPEN_DAY);
}
