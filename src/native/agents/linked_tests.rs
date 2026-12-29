//! What `bob agents requests` says about a task's links: relation labels,
//! their sentences, text mentions, and tasks in the `done/` archive.

use std::{fs, path::PathBuf};

use chrono::NaiveDateTime;
use serde_json::{json, Value};

use super::waits::WaitRule;
use super::{
    anchor::{plan_anchor, AnchorInput},
    bind::{plan_bind, BindInput, ClaimInput},
    refuse::{plan_refuse, Refusal, RefuseInput},
    requests::{
        request_for_note_line, request_for_task, request_with_mail,
        scan_requests, ExportKind, Request, ARCHIVE_LISTINGS,
    },
    requests_tests::Fixture,
    store::AgentsVault,
};
use crate::native::note_tasks;

/// Sentences for `builds on` and `see`, as Bob journals them.
const JOURNAL: &str = concat!(
    r#"{"v":1,"ts":"2026-12-10T10:00:00-05:00","host":"apollo","kind":"relation_label.describe","key":"builds on","name":"builds on","description":"It starts from the other task's result.","via":"bob-cli"}"#,
    "\n",
    r#"{"v":1,"ts":"2026-12-10T10:01:00-05:00","host":"apollo","kind":"relation_label.describe","key":"see","name":"see","description":"Worth reading next to the other task.","via":"bob-cli"}"#,
    "\n",
);

const WORK: &str = concat!(
    "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\n---\n",
    "- [ ] #task Ship [[work_done#^old]] #agent ^ship\n",
    "  - 🪢 **LINKS:** builds on [[done/work_done#^old]]\n",
    "  - all of [[work_done]]\n",
    "- [ ] #task Live twin ^twin\n",
);

/// The archive of `work.md`, with a closed, an open, and a twin task.
const ARCHIVE: &str = concat!(
    "---\nparent: \"[[work]]\"\n---\n",
    "- [x] #task Old plan [[agents/2026/k3|🤖 k3]] ^old\n",
    "  - why it was done\n",
    "  - 🪢 **LINKS:** see [[#^open]] • [[work#^ship]]\n",
    "- [ ] #task Left open #agent ^open\n",
    "- [x] #task Archived twin ^twin\n",
);

fn archived() -> Fixture {
    let vault = Fixture::new();
    vault.write("dev.md", "---\ntype: \"[[area]]\"\n---\n");
    vault.write("work.md", WORK);
    vault.write("done/work_done.md", ARCHIVE);
    vault
}

fn root(vault: &Fixture) -> PathBuf {
    vault.dir.path().join("vault")
}

/// Every relation target of one kind of managed line.
fn targets(request: &Request, kind: &str) -> Vec<Value> {
    let snapshot = serde_json::to_value(&request.snapshot).expect("snapshot");
    snapshot["relations"]
        .as_array()
        .expect("relations")
        .iter()
        .filter(|relation| relation["kind"] == kind)
        .flat_map(|relation| relation["targets"].as_array().unwrap().clone())
        .collect()
}

/// `label`, `label_description`, and `mention` of a target, as reported.
fn words(target: &Value) -> Value {
    let mut words = json!({});
    for key in ["label", "label_description", "mention"] {
        if let Some(value) = target.get(key) {
            words[key] = value.clone();
        }
    }
    words
}

/// How often `run` listed the archive.
fn listings<T>(run: impl FnOnce() -> T) -> usize {
    let before = ARCHIVE_LISTINGS.with(std::cell::Cell::get);
    run();
    ARCHIVE_LISTINGS.with(std::cell::Cell::get) - before
}

#[test]
fn labels_sentences_and_mentions_are_reported_in_both_directions() {
    let vault = Fixture::new();
    vault.write(".bob/relations/apollo.jsonl", JOURNAL);
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Ship #agent ^ship\n",
            "  - ⛓️ **DEPENDS ON:** [[#^a]]\n",
            "  - 🪢 **LINKS:** Builds  on [[#^a]] • inspired by [[#^b]] • [[#^c]] • [[#^d|see]] • recurred from [[#^e]]\n",
            "  - 🪢 **LINKED FROM:** [[#^b]] (see) • [[#^c]] (💬 mentions) • [[#^d]] (inspired by) • [[#^e]]\n",
            "- [ ] #task A ^a\n- [ ] #task B ^b\n- [ ] #task C ^c\n",
            "- [ ] #task D ^d\n- [x] #task E ^e\n",
        ),
    );
    let request = vault.one("work:ship");
    let reported = |kind| -> Vec<Value> {
        targets(&request, kind).iter().map(words).collect()
    };
    assert_eq!(
        reported("links"),
        [
            // The spelling is the line's; the sentence goes by the key.
            json!({
                "label": "Builds on",
                "label_description": "It starts from the other task's result.",
            }),
            json!({"label": "inspired by"}),
            json!({}),
            json!({
                "label": "see",
                "label_description": "Worth reading next to the other task.",
            }),
            json!({
                "label": "recurred from",
                "label_description": "The other task is its previous occurrence.",
            }),
        ]
    );
    assert_eq!(
        reported("linked-from"),
        [
            json!({
                "label": "see",
                "label_description": "Worth reading next to the other task.",
            }),
            json!({"mention": true}),
            json!({"label": "inspired by"}),
            json!({}),
        ]
    );
    assert_eq!(reported("depends-on"), [json!({})]);
    // A label joins its target; nothing about the target itself moves.
    let first = &targets(&request, "links")[0];
    assert_eq!(first["display"], "work");
    assert_eq!(first["locator"], "work.md#^a");
}

#[test]
fn a_malformed_line_keeps_its_targets_and_gets_no_label() {
    let vault = Fixture::new();
    vault.write(".bob/relations/apollo.jsonl", JOURNAL);
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Ship #agent ^ship\n",
            "  - 🪢 **LINKS:** see [[#^a]] • builds on [[work]]\n",
            "  - 🪢 **LINKED FROM:** see [[#^a]] (see)\n",
            "- [ ] #task A ^a\n",
        ),
    );
    let request = vault.one("work:ship");
    let links = targets(&request, "links");
    assert_eq!(links.len(), 2);
    assert_eq!(links[0]["locator"], "work.md#^a");
    assert_eq!(links[1]["kind"], "note");
    let from = targets(&request, "linked-from");
    assert_eq!(from.len(), 1);
    for target in links.iter().chain(&from) {
        assert_eq!(words(target), json!({}), "{target}");
    }
}

#[test]
fn a_damaged_label_journal_warns_and_keeps_the_label() {
    let vault = Fixture::new();
    vault.write(".bob/relations/apollo.jsonl", "not json\n");
    vault.write(
        "work.md",
        "- [ ] #task Ship #agent ^ship\n  - 🪢 **LINKS:** see [[#^a]] • see [[#^b]]\n\
         - [ ] #task A ^a\n- [ ] #task B ^b\n",
    );
    let scan = scan_requests(&root(&vault), "agents", &WaitRule::default())
        .expect("scan");
    let links = targets(&scan.requests[0], "links");
    assert_eq!(words(&links[0]), json!({"label": "see"}));
    assert_eq!(scan.warnings.len(), 1, "{:?}", scan.warnings);
}

#[test]
fn an_archived_task_is_read_by_path_and_by_note_name() {
    let vault = archived();
    let request = vault.one("done/work_done.md#^old");
    assert!(request.archived);
    assert!(!request.eligible);
    assert_eq!(request.lane, "done");
    assert_eq!(request.locator, "done/work_done.md#^old");
    assert_eq!(request.residence, "done/work_done.md");
    assert_eq!(request.agent_links[0].stem, "k3");
    assert_eq!(request.snapshot.notes[0].text, "why it was done");
    let chain: Vec<_> = request
        .parent_chain
        .iter()
        .map(|entry| entry.stem.as_str())
        .collect();
    assert_eq!(chain, ["work_done", "work", "dev"]);
    for locator in ["work_done:old", "[[work_done#^old]]", "done/work_done:old"]
    {
        assert_eq!(vault.one(locator), request, "{locator}");
    }
    // An open lane does not make an archived task eligible.
    let open = vault.one("work_done:open");
    assert_eq!((open.lane, open.mode), ("ready", Some("agent")));
    assert!(open.archived && !open.eligible);
    // Its own links resolve among live and archived notes alike.
    let links = targets(&request, "links");
    assert_eq!(links[0]["locator"], "done/work_done.md#^open");
    assert_eq!(links[0]["archived"], true);
    assert_eq!(links[1]["locator"], "work.md#^ship");
    assert_eq!(links[1].get("archived"), None);

    let code = |locator: &str| {
        request_for_task(&root(&vault), "agents", &WaitRule::default(), locator)
            .expect_err(locator)
            .code
    };
    assert_eq!(code("work_done:zzz"), "task_not_found");
    assert_eq!(code("nowhere_done:old"), "task_not_found");
    vault.write("done/sub/work_done.md", ARCHIVE);
    assert_eq!(code("work_done:old"), "ambiguous_note");
    assert_eq!(vault.one("done/work_done.md#^old"), request);
}

#[test]
fn an_archived_task_keeps_its_email_flag() {
    let vault = Fixture::new();
    vault.write("mail/2026/thread.md", "");
    vault.write(
        "done/work_done.md",
        "- [x] #task Reply [[mail/2026/thread]] ^reply\n",
    );
    let (request, mail, _) = request_with_mail(
        &root(&vault),
        "agents",
        &WaitRule::default(),
        "work_done:reply",
    )
    .expect("archived task with mail");
    assert!(request.archived && request.flags.gmail);
    assert_eq!(mail.len(), 1);
}

#[test]
fn links_reach_archived_tasks_from_managed_lines_and_prose() {
    let vault = archived();
    let request = vault.one("work:ship");
    assert!(!request.archived);
    let links = targets(&request, "links");
    assert_eq!(
        links[0],
        json!({
            "display": "work_done", "label": "builds on", "kind": "task",
            "path": "done/work_done.md", "stem": "work_done",
            "fragment_kind": "block", "locator": "done/work_done.md#^old",
            "title": "Old plan", "lane": "done", "archived": true,
            "chain_stems": ["work_done", "work", "dev"],
            "agent_stems": ["k3"], "mail": false,
        })
    );
    let snapshot = serde_json::to_value(&request.snapshot).unwrap();
    let inline = &snapshot["title_parts"][1]["target"];
    assert_eq!(inline["locator"], "done/work_done.md#^old");
    assert_eq!(inline["archived"], true);
    let note = &snapshot["rows"][0]["parts"][1]["target"];
    assert_eq!(
        (&note["kind"], &note["archived"]),
        (&json!("note"), &json!(true))
    );
}

#[test]
fn a_live_note_wins_over_the_archive() {
    let vault = archived();
    let live = vault.one("work:twin");
    assert_eq!(live.snapshot.title, "Live twin");
    assert!(!live.archived);
    let old = vault.one("work_done:twin");
    assert_eq!(old.snapshot.title, "Archived twin");
    assert!(old.archived);

    // Once a live note has the archive's name, the bare name means it.
    vault.write("notes/work_done.md", "- [ ] #task Now live ^old\n");
    assert_eq!(vault.one("work_done:old").residence, "notes/work_done.md");
    let request = vault.one("work:ship");
    let snapshot = serde_json::to_value(&request.snapshot).unwrap();
    let inline = &snapshot["title_parts"][1]["target"];
    assert_eq!(inline["path"], "notes/work_done.md");
    assert_eq!(inline.get("archived"), None);
}

#[test]
fn the_archive_is_listed_once_and_only_after_a_live_miss() {
    let vault = archived();
    let root = root(&vault);
    assert_eq!(listings(|| vault.one("work:twin")), 0);
    assert_eq!(listings(|| vault.one("work:ship")), 1);
    assert_eq!(listings(|| vault.one("work_done:old")), 1);
    assert_eq!(
        listings(
            || scan_requests(&root, "agents", &WaitRule::default()).unwrap()
        ),
        1
    );
    vault.write("work.md", "- [ ] #task Alone [[#^two]] #agent ^one\n- [ ] #task Two [[dev]] #agent ^two\n");
    assert_eq!(
        listings(
            || scan_requests(&root, "agents", &WaitRule::default()).unwrap()
        ),
        0
    );
}

#[test]
fn archived_tasks_are_never_listed_and_digests_ignore_the_archive() {
    let vault = Fixture::new();
    vault.write("work.md", WORK);
    let digests = |vault: &Fixture| {
        let scan = scan_requests(&root(vault), "agents", &WaitRule::default())
            .expect("scan");
        scan.requests
            .iter()
            .map(|request| {
                (
                    request.locator.clone(),
                    request.digest.clone(),
                    request.intent_digest.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let before = digests(&vault);
    assert_eq!(before.len(), 1);
    vault.write("done/work_done.md", ARCHIVE);
    vault.write(".bob/relations/apollo.jsonl", JOURNAL);
    assert_eq!(digests(&vault), before);
}

#[test]
fn every_writer_and_file_read_refuses_an_archived_task() {
    let vault = archived();
    let root = root(&vault);
    let settings = note_tasks::read_settings(&root);
    let agents = AgentsVault::with_folder(root.clone(), "agents".to_owned());
    let now =
        NaiveDateTime::parse_from_str("2026-12-15 09:00", "%Y-%m-%d %H:%M")
            .unwrap();
    for locator in ["done/work_done.md#^open", "work_done:open"] {
        let request = vault.one(locator);
        let anchor = AnchorInput {
            locator: locator.to_owned(),
            expect: request.intent_digest.clone(),
            revision: request.note_revision.clone(),
            occurrence: request.occurrence,
        };
        let bind = BindInput {
            locator: locator.to_owned(),
            agent: "k4".to_owned(),
            ..BindInput::default()
        };
        let claim = BindInput {
            claim: Some(ClaimInput {
                request: "bob:req:1a2b3c4d5e6f".to_owned(),
                bead: "k4".to_owned(),
            }),
            ..bind.clone()
        };
        let refuse = RefuseInput {
            locator: locator.to_owned(),
            refusal: Some(Refusal {
                reason: "not open".to_owned(),
                fix: "reopen it".to_owned(),
            }),
        };
        let clear = RefuseInput {
            refusal: None,
            ..refuse.clone()
        };
        let refusals = [
            ("anchor", plan_anchor(&agents, &settings, &anchor).err()),
            ("bind", plan_bind(&agents, &settings, &bind, now).err()),
            ("claim", plan_bind(&agents, &settings, &claim, now).err()),
            ("refuse", plan_refuse(&agents, &settings, &refuse).err()),
            ("clear", plan_refuse(&agents, &settings, &clear).err()),
        ];
        for (writer, error) in refusals {
            let error = error.unwrap_or_else(|| panic!("{writer} {locator}"));
            assert_eq!(
                (error.code, error.exit_code),
                ("task_not_found", 2),
                "{writer} {locator}"
            );
        }
        for export in [ExportKind::Attachment, ExportKind::Image] {
            let error = export
                .read(
                    &root,
                    "agents",
                    &WaitRule::default(),
                    locator,
                    &request.digest,
                    1,
                )
                .expect_err("archived file read");
            assert_eq!(error.code, "task_not_found", "{locator}");
        }
    }
    let error = request_for_note_line(
        &root,
        "agents",
        &WaitRule::default(),
        "done/work_done.md",
        4,
    )
    .expect_err("a line names a live task only");
    assert_eq!(error.code, "task_not_found");
    assert_eq!(
        fs::read_to_string(root.join("done/work_done.md")).unwrap(),
        ARCHIVE
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_archive_never_looks_like_a_missing_task() {
    use std::os::unix::fs::PermissionsExt;

    let vault = archived();
    let done = root(&vault).join("done");
    let allow = |mode| {
        fs::set_permissions(&done, fs::Permissions::from_mode(mode))
            .expect("chmod done");
    };
    allow(0o000);
    let is_enforced = fs::read_dir(&done).is_err();
    let archived = request_for_task(
        &root(&vault),
        "agents",
        &WaitRule::default(),
        "work_done:old",
    );
    let live = request_for_task(
        &root(&vault),
        "agents",
        &WaitRule::default(),
        "work:ship",
    );
    allow(0o755);
    if !is_enforced {
        return; // Root reads everything.
    }
    let error = archived.expect_err("unreadable archive");
    assert_eq!((error.code, error.exit_code), ("io_error", 1));
    let (request, warnings) = live.expect("the live task is still read");
    assert_eq!(targets(&request, "links")[0]["kind"], "missing");
    let about = warnings.iter().filter(|text| text.contains("done/"));
    assert_eq!(about.count(), 1, "{warnings:?}");
}

const REPORT: &str = concat!(
    "---\ntype: \"[[ref]]\"\ntitle: Cache age\n",
    "captured: 2026-11-14T09:12-0500\nagent: atlas-42\n",
    "source_markdown: .bob/ref-sources/chat/cache--aaaaaaaaaaaa/source.md\n",
    "---\n# Cache age\n\n![[reading#^ref-cache]]\n\n",
    "## Highlights\n\nAn annotation stays private.\n",
);
const CATALOG: &str = ".bob/ref-sources/chat/cache--aaaaaaaaaaaa/code.json";

#[test]
fn a_report_and_its_reading_task_share_only_the_saved_address() {
    let vault = Fixture::new();
    vault.write("ref/chat/cache.md", REPORT);
    vault.write(
        "reading.md",
        concat!(
            "- [ ] #task #ref [[ref/chat/cache|Read this]] ^ref-cache\n",
            "- [ ] #task Compare [[ref/chat/cache]] ^compare\n",
        ),
    );
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Use [[cache]] #agent ^ship\n",
            "  - 🪢 **LINKS:** [[reading#^ref-cache]] • [[reading#^compare]] • [[#^ref-cache]]\n",
            "  - Also [[reading#^ref-cache]] and ![[cache]]\n",
            "- [ ] #task #ref [[cache]] ^ref-cache\n",
        ),
    );
    let before = vault.one("work:ship");
    let mut report = json!({
        "title": "Cache age", "agent": "atlas-42",
        "captured": "2026-11-14T09:12-0500",
    });
    assert_eq!(targets(&before, "links")[0]["report"], report);
    let repo = json!({
        "remote": "git@github.com:example/atlas--research.git",
        "path": "202611/cache_age/cache_age.md", "commit": "0123abc",
    });
    vault.write(
        CATALOG,
        &json!({
            "source": {"repo": repo, "origin": "/private/local/cache.md", "sha256": "a".repeat(64)},
            "blocks": [{"text": "private code"}],
        })
        .to_string(),
    );
    report["repo"] = repo;
    let request = vault.one("work:ship");
    assert_eq!(request.digest, before.digest);
    assert_eq!(request.intent_digest, before.intent_digest);
    let links = targets(&request, "links");
    assert_eq!(links[0]["report"], report);
    assert_eq!(links[0]["title"], "[[ref/chat/cache|Read this]]");
    // One task only mentions the note. The other has the right block ID
    // but lives in the wrong note.
    assert_eq!(links[1].get("report"), None);
    assert_eq!(links[2].get("report"), None);
    let snapshot = serde_json::to_value(&request.snapshot).unwrap();
    assert_eq!(snapshot["title_parts"][1]["target"]["report"], report);
    let parts = &snapshot["rows"][0]["parts"];
    assert_eq!(parts[1]["target"]["report"], report);
    assert_eq!(parts[3]["t"], "embed");
    assert_eq!(parts[3].get("target"), None);
    for private in ["private/local", "private code", "annotation stays"] {
        assert!(!snapshot.to_string().contains(private));
    }
    let scan = scan_requests(&root(&vault), "agents", &WaitRule::default())
        .expect("scan");
    assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
    assert_eq!(scan.requests, [request]);
}

#[test]
fn reports_include_archived_and_in_note_readings_but_no_other_refs() {
    let vault = Fixture::new();
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Ship #agent ^ship\n",
            "  - 🪢 **LINKED FROM:** [[reading_done#^old]] • [[legacy#^ref]] • [[legacy#^other]] • [[paper]] • [[article]]\n",
        ),
    );
    vault.write(
        "ref/other/past.md",
        "---\nref_type: chat\ntitle: Past\n---\n# Past\n\n![[done/reading_done#^old]]\n",
    );
    vault.write("done/reading_done.md", "- [x] #task [[past|Past]] ^old\n");
    vault.write(
        "ref/chat/legacy.md",
        concat!(
            "---\ntitle: Early\n---\n# Early\n\n",
            "- [x] #task Read the PDF ^ref\n",
            "- [ ] #task Follow up ^other\n",
        ),
    );
    for path in ["ref/papers/paper.md", "ref/articles/article.md"] {
        vault.write(path, "---\ntitle: External\nagent: atlas-42\n---\n");
    }
    let links = targets(&vault.one("work:ship"), "linked-from");
    assert_eq!(links.len(), 5);
    assert_eq!(links[0]["archived"], true);
    assert_eq!(links[0]["report"], json!({"title": "Past"}));
    assert_eq!(links[1]["report"], json!({"title": "Early"}));
    for other in &links[2..] {
        assert_eq!(other.get("report"), None, "{other}");
    }
}

#[test]
fn a_report_link_says_when_its_label_is_the_default() {
    let vault = Fixture::new();
    vault.write("ref/chat/cache.md", REPORT);
    vault.write("reading.md", "- [ ] #task #ref [[cache]] ^ref-cache\n");
    vault.write("ref/chat/legacy.md", "- [x] #task Read the PDF ^ref\n");
    vault.write(
        "work.md",
        concat!(
            "- [ ] #task Ship #agent ^ship\n",
            "  - 🪢 **LINKED FROM:** [[reading#^ref-cache]] (Closed  After) • [[legacy#^ref]] (cites) • [[#^other]] (closed after)\n",
            "- [ ] #task Other ^other\n",
        ),
    );
    let defaults = || -> Vec<bool> {
        targets(&vault.one("work:ship"), "linked-from")
            .iter()
            .map(|target| match target.get("default_label") {
                Some(value) => value.as_bool().unwrap(),
                None => false,
            })
            .collect()
    };
    let request = vault.one("work:ship");
    let links = targets(&request, "linked-from");
    let reports: Vec<_> = links
        .iter()
        .map(|link| link.get("report").is_some())
        .collect();
    assert_eq!(reports, [true, true, false]);
    // Only the setting makes it a default, however the line spells it, and
    // a link to a task that is no report never has one.
    assert_eq!(defaults(), [false; 3]);
    vault.configure("highlights: {report_task_relation: ' closed after: '}\n");
    assert_eq!(defaults(), [true, false, false]);
    assert_eq!(vault.one("work:ship").digest, request.digest);
    for unusable in ["''", "[closed after]", "null"] {
        vault.configure(&format!(
            "highlights: {{report_task_relation: {unusable}}}\n"
        ));
        assert_eq!(defaults(), [false; 3], "{unusable}");
    }
}

#[test]
fn an_unusable_catalog_silently_leaves_the_report_without_a_repo() {
    let vault = Fixture::new();
    vault.write("ref/chat/cache.md", REPORT);
    vault.write("work.md", "- [ ] #task Use [[cache]] #agent ^ship\n");
    let check = || {
        let (request, warnings) = request_for_note_line(
            &root(&vault),
            "agents",
            &WaitRule::default(),
            "work.md",
            1,
        )
        .expect("request");
        assert!(warnings.is_empty(), "{warnings:?}");
        let snapshot = serde_json::to_value(&request.snapshot).unwrap();
        let report = &snapshot["title_parts"][1]["target"]["report"];
        assert_eq!(report["title"], "Cache age");
        assert_eq!(report.get("repo"), None);
    };
    check();
    vault.write(CATALOG, "{broken");
    check();
    vault.write(CATALOG, r#"{"source":{"repo":{"path":false}}}"#);
    check();
    let valid = r#"{"source":{"repo":{"path":"a.md","commit":"abcdef0"}}}"#;
    vault.write(CATALOG, &format!("{valid}{}", " ".repeat(1024 * 1024)));
    check();
    vault.write(
        CATALOG,
        &json!({"source": {"repo": {"path": "a.md", "commit": "abcdef0"}, "sha256": "b".repeat(64)}}).to_string(),
    );
    check();
    vault.write("private/code.json", valid);
    vault.write(
        "ref/chat/cache.md",
        &REPORT.replace(
            ".bob/ref-sources/chat/cache--aaaaaaaaaaaa/source.md",
            "private/source.md",
        ),
    );
    check();
}
