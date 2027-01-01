//! `bob ref create -R`: a new reading task is born linked to the task that
//! asked for the reference.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

use serde_json::{json, Value};

use super::fake_clip::FakeClip;
use super::ingest::{create_command, create_fixture, seed_synced_vault};
use super::overwrite_local::write_bare_pdf;
use crate::support::*;

const ASKED: &str = "---
type: \"[[area]]\"
---

# SASE Bob

- [ ] #task Link the reports ^link-refs
- [x] #task Ship the first cut [completion:: 2026-10-01] ^shipped
- [ ] #task One of two ^twice
- [ ] #task Two of two ^twice
- Only a bullet ^plain
";
const TASK: &str = "sase_bob:link-refs";
const LINK: &str = "[[sase_bob#^link-refs]]";
const CHILD: &str = "  - 🪢 **LINKS:** [[sase_bob#^link-refs]]";
const EXISTS: &str =
    "warning: -R sase_bob:link-refs adds no link: the reading task already exists";
const NOT_KEPT: &str = "warning: -R sase_bob:link-refs adds no link: the link is not kept for the later scan; add it with `bob task relate`";
const NO_TASK: &str =
    "warning: -R sase_bob:link-refs adds no link: no reading task was created";
const OWN_LINKS: &str = "warning: -R sase_bob:link-refs adds no link: a book project or a meeting writes its own links";

struct Files {
    temp: TempDir,
    vault: PathBuf,
    pdf: PathBuf,
    pandoc: PathBuf,
}

fn files(name: &str) -> Files {
    let temp = TempDir::new(&format!("bob-cli-relate-to-{name}"));
    let (vault, _peer) = seed_synced_vault(&temp);
    let (pdf, pandoc) = create_fixture(&temp);
    write_file(&vault.join("sase_bob.md"), ASKED);
    let files = Files {
        temp,
        vault,
        pdf,
        pandoc,
    };
    files.commit();
    files
}

impl Files {
    fn config(&self, contents: &str) {
        write_file(&self.temp.path().join("config.yml"), contents);
    }

    fn create_from(&self, source: &Path, args: &[&str]) -> Output {
        create_command(&self.temp, &self.vault, source, &self.pdf, &self.pandoc)
            .env("NO_COLOR", "1")
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .args(args)
            .output()
            .expect("run bob ref create")
    }

    fn create(&self, args: &[&str]) -> Output {
        let source = self.temp.path().join("report.md");
        write_file(&source, "# Report\n\nCaptured report.\n");
        self.create_from(&source, args)
    }

    /// What `-d -j` says about `-R task`.
    fn preview(&self, args: &[&str]) -> Value {
        let output = self.create(&[&["-d", "-j"], args].concat());
        assert_success(&output);
        parsed(&output)["relate_to"].clone()
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.vault.join(path)).unwrap()
    }

    fn commit(&self) {
        git_in(&self.vault, ["add", "-A"]);
        git_in(&self.vault, ["commit", "-q", "-m", "notes"]);
        git_in(&self.vault, ["push", "-q", "origin", "master"]);
    }

    fn status(&self) -> String {
        stdout(&git_in(&self.vault, ["status", "--porcelain"]))
    }
}

const LABEL_CONFIG: &str = "\
highlights:
  report_task_relation: '  closed   after: '
relations:
  close_after_labels: [closed after]
questions:
  type: QUESTION
  album: question
";

#[test]
fn a_report_gets_the_label_even_when_the_asking_task_is_done() {
    for (id, link) in
        [(TASK, LINK), ("sase_bob:shipped", "[[sase_bob#^shipped]]")]
    {
        let files = files("labeled");
        files.config(LABEL_CONFIG);
        assert_eq!(
            files.preview(&["-R", id]),
            json!({"requested": id, "link": link, "label": "closed after", "problem": null})
        );
        let dry = files.create(&["-d", "-R", id]);
        assert_success(&dry);
        assert!(
            stdout(&dry).contains(&format!("relate_to: closed after {link}\n"))
        );
        let output = files.create(&["-R", id]);
        assert_success(&output);
        assert!(warnings(&output).is_empty(), "{}", stderr(&output));
        assert!(
            stdout(&output).contains(&format!("linked: closed after {link}\n"))
        );
        let note = files.read("sase.md");
        assert!(
            note.contains("- [ ] #task #ref [[ref/chat/report|"),
            "{note}"
        );
        assert!(
            note.ends_with(&format!(
                " ^ref-report\n  - 🪢 **LINKS:** closed after {link}\n"
            )),
            "{note}"
        );
        assert_eq!(files.read("sase_bob.md"), ASKED);
    }
}

#[test]
fn a_question_gets_the_report_label_even_when_its_type_is_inherited() {
    let files = files("question");
    files.config(LABEL_CONFIG);
    write_file(
        &files.vault.join("sase_bob.md"),
        &ASKED.replace("type: ", "task_type: QUESTION\ntype: "),
    );
    files.commit();
    assert_eq!(
        files.preview(&["-R", TASK]),
        json!({"requested": TASK, "link": LINK, "label": "closed after", "problem": null})
    );
    let output = files.create(&["-R", TASK]);
    assert_success(&output);
    assert!(warnings(&output).is_empty(), "{}", stderr(&output));
    assert!(stdout(&output).contains(&format!("linked: closed after {LINK}\n")));
    let note = files.read("sase.md");
    assert!(
        note.ends_with(&format!(
            " ^ref-report\n  - 🪢 **LINKS:** closed after {LINK}\n"
        )),
        "{note}"
    );
}

#[test]
fn the_report_label_is_independent_of_the_close_after_list() {
    let files = files("report-config");
    for off in ["null", "''", "'   '"] {
        files.config(&format!("highlights: {{report_task_relation: {off}}}\n"));
        let output = files.create(&["-d", "-j", "-R", TASK]);
        assert_success(&output);
        assert!(warnings(&output).is_empty(), "{}", stderr(&output));
        assert_eq!(
            parsed(&output)["relate_to"],
            json!({"requested": TASK, "link": LINK, "problem": null})
        );
    }
    files.config("highlights: {report_task_relation: research for}\n");
    assert_eq!(files.preview(&["-R", TASK])["label"], "research for");
}

#[test]
fn an_invalid_or_immediate_label_warns_once_and_keeps_the_link() {
    let files = files("bad-label");
    for label in [
        "'bad | name'",
        "[bad]",
        "recurred from",
        "CANCEL",
        "finish",
        "merged into",
    ] {
        files.config(&format!(
            "highlights: {{report_task_relation: {label}}}\n\
             relations: {{cancel_labels: [cancel], complete_labels: [finish], merge_labels: [merged into]}}\n"
        ));
        let output = files.create(&["-d", "-j", "-R", TASK]);
        assert_success(&output);
        assert_eq!(
            parsed(&output)["relate_to"],
            json!({"requested": TASK, "link": LINK, "problem": null}),
            "{label}"
        );
        let problems = warnings(&output);
        assert_eq!(problems.len(), 1, "{label}: {problems:?}");
        assert!(problems[0].contains("highlights.report_task_relation"));
    }
    let output = files.create(&["-R", TASK]);
    assert_success(&output);
    assert_eq!(warnings(&output).len(), 1, "{}", stderr(&output));
    assert_eq!(linked_tasks(&files.read("sase.md")).len(), 1);
}

fn parsed(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(output)))
}

/// The warnings about `-R`.
fn warnings(output: &Output) -> Vec<String> {
    stderr(output)
        .lines()
        .filter(|line| line.starts_with("warning: -R "))
        .map(str::to_string)
        .collect()
}

/// The line above each link to the task that asked.
fn linked_tasks(text: &str) -> Vec<&str> {
    let lines = text.lines().collect::<Vec<_>>();
    lines
        .windows(2)
        .filter(|pair| pair[1] == CHILD)
        .map(|pair| pair[0])
        .collect()
}

#[test]
fn a_new_reading_task_is_born_linked_to_the_task_that_asked() {
    let files = files("born");
    let output = files.create(&["-R", TASK]);
    assert_success(&output);
    assert_eq!(warnings(&output), [] as [&str; 0]);
    let report = stdout(&output);
    let lines = report.lines().collect::<Vec<_>>();
    let filed = lines
        .iter()
        .position(|line| line.starts_with("ingested: "))
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(lines[filed + 1], format!("linked: {LINK}"), "{report}");

    let sase = files.read("sase.md");
    assert!(
        sase.ends_with(&format!(" ^ref-report\n{CHILD}\n")),
        "{sase}"
    );
    assert_eq!(files.read("sase_bob.md"), ASKED, "reconcile mirrors it");
    assert_eq!(files.status(), "", "everything is committed");

    // The link closes nothing, and its mirror comes once.
    let day = files.vault.join("2026/20261106.md");
    write_file(&day, "## Pomodoros\n\n- [ ] Current (1200-1230)\n");
    for _ in 0..2 {
        let output = bob_command()
            .args(["task", "reconcile", "-r", "0", "--bob-dir"])
            .arg(&files.vault)
            .env("BOB_DAY_FILE", &day)
            .env("BOB_NOW", "2026-11-06 12:05:00")
            .env("XDG_STATE_HOME", files.temp.path().join("reconcile"))
            .output()
            .expect("run bob task reconcile");
        assert_success(&output);
        let asked = files.read("sase_bob.md");
        assert!(asked.contains("- [ ] #task Link the reports"), "{asked}");
        assert_eq!(asked.matches("LINKED FROM").count(), 1, "{asked}");
        assert!(asked.contains("[[sase#^ref-report]]"), "{asked}");
        let sase = files.read("sase.md");
        assert!(
            sase.contains("- [ ] #task #ref [[ref/chat/report|"),
            "{sase}"
        );
        assert_eq!(linked_tasks(&sase).len(), 1, "{sase}");
    }
}

#[test]
fn the_link_names_the_task_wherever_it_is() {
    let files = files("targets");
    let sase = files.read("sase.md");
    write_file(
        &files.vault.join("sase.md"),
        &format!("{sase}\n- [ ] #task Plan it ^plan-it\n"),
    );
    write_file(
        &files.vault.join("done/sase_bob_done.md"),
        "---\nparent: \"[[sase_bob]]\"\n---\n\n- [x] #task Old ^old-refs\n",
    );
    files.commit();
    for (value, link) in [
        (TASK, LINK),
        (LINK, LINK),
        ("sase_bob:shipped", "[[sase_bob#^shipped]]"),
        (
            "done/sase_bob_done:old-refs",
            "[[done/sase_bob_done#^old-refs]]",
        ),
        ("sase:plan-it", "[[sase#^plan-it]]"),
    ] {
        assert_eq!(
            files.preview(&["-R", value]),
            json!({"requested": value, "link": link, "problem": null})
        );
    }

    // The Mac may add the reading task to another note, so a link to a task
    // in the same note names the note too.
    assert_success(&files.create(&["-R", "sase:plan-it"]));
    let sase = files.read("sase.md");
    assert!(
        sase.contains(" ^ref-report\n  - 🪢 **LINKS:** [[sase#^plan-it]]\n"),
        "{sase}"
    );
}

#[test]
fn a_task_that_cannot_be_linked_holds_nothing_back() {
    let files = files("problems");
    for folder in ["east", "west"] {
        write_file(
            &files.vault.join(folder).join("garden.md"),
            "- [ ] #task Water it ^water\n",
        );
    }
    files.commit();
    for (value, problem) in [
        ("gone:link-refs", "no note matches `gone`"),
        ("sase_bob:gone", "no task `^gone` in `sase_bob.md`"),
        ("garden:water", "`garden` matches more than one note"),
        (
            "sase_bob:plain",
            "`^plain` in `sase_bob.md` is not a task (line 11: - Only a bullet ^plain)",
        ),
        (
            "sase_bob:twice",
            "`^twice` in `sase_bob.md` is ambiguous (2 block IDs); make it unique",
        ),
    ] {
        assert_eq!(
            files.preview(&["-R", value]),
            json!({"requested": value, "link": null, "problem": problem})
        );
    }

    let output = files.create(&["-R", "sase_bob:gone"]);
    assert_success(&output);
    assert_eq!(
        warnings(&output),
        ["warning: -R sase_bob:gone adds no link: no task `^gone` in `sase_bob.md`"]
    );
    let report = stdout(&output);
    assert!(report.contains("ingested: "), "{report}");
    assert!(!report.contains("linked: "), "{report}");
    let sase = files.read("sase.md");
    assert!(sase.ends_with(" ^ref-report\n"), "{sase}");
    assert_eq!(files.status(), "");
}

#[test]
fn a_malformed_task_exits_2_before_anything_is_written() {
    let files = files("malformed");
    let head = stdout(&git_in(&files.vault, ["rev-parse", "HEAD"]));
    for value in ["", "sase_bob", "[[sase_bob]]", "sase_bob:two words"] {
        for extra in [&[][..], &["-d"]] {
            let output = files.create(&[&["-R", value], extra].concat());
            assert_eq!(
                output.status.code(),
                Some(2),
                "{value}: {}",
                format_output(&output)
            );
            let error = stderr(&output);
            assert!(
                error.contains("is not a task")
                    && error.contains("note:block-id"),
                "{error}"
            );
        }
    }
    assert!(!files.vault.join("xlib").exists());
    assert!(!files.vault.join("lib").exists());
    assert_eq!(stdout(&git_in(&files.vault, ["rev-parse", "HEAD"])), head);
    assert_eq!(files.status(), "");
}

#[test]
fn a_reading_task_that_is_there_already_is_left_alone() {
    let overwritten = files("overwrite");
    assert_success(&overwritten.create(&[]));
    let before = overwritten.read("sase.md");
    let output = overwritten.create(&["-f=overwrite", "-R", TASK]);
    assert_success(&output);
    assert_eq!(warnings(&output), [EXISTS]);
    assert!(!stdout(&output).contains("linked: "));
    assert_eq!(overwritten.read("sase.md"), before);
    let output = overwritten.create(&["-f=overwrite", "-R", TASK, "-d"]);
    assert_success(&output);
    assert_eq!(warnings(&output), [EXISTS]);
    assert_eq!(
        overwritten.preview(&["-f=overwrite", "-R", TASK]),
        json!({
            "requested": TASK, "link": null,
            "problem": "the reading task already exists",
        })
    );

    let adopted = files("adopt");
    let sase = format!(
        "{}\n- [ ] #task #ref [[ref/chat/report]] ^ref-report\n",
        adopted.read("sase.md")
    );
    write_file(&adopted.vault.join("sase.md"), &sase);
    adopted.commit();
    let output = adopted.create(&["-R", TASK]);
    assert_success(&output);
    assert!(stdout(&output).contains("(adopted)"));
    assert_eq!(warnings(&output), [EXISTS]);
    assert!(!adopted.read("sase.md").contains("LINKS"));
}

#[test]
fn a_reread_links_only_the_task_it_adds() {
    let files = files("reread");
    assert_success(&files.create(&["-R", TASK]));
    let first = files.read("sase.md");
    assert_eq!(linked_tasks(&first).len(), 1, "{first}");

    // The new reading does not take the link of the one before.
    assert_success(&files.create(&["-f"]));
    let second = files.read("sase.md");
    assert!(second.contains("[[ref/chat/report__v2|"), "{second}");
    assert_eq!(linked_tasks(&second), linked_tasks(&first));

    let output = files.create(&["-f", "-R", TASK]);
    assert_success(&output);
    assert!(stdout(&output).contains(&format!("\nlinked: {LINK}\n")));
    let third = files.read("sase.md");
    let linked = linked_tasks(&third);
    assert_eq!(linked.len(), 2, "{third}");
    for reading in ["[[ref/chat/report|", "[[ref/chat/report__v3|"] {
        assert!(
            linked.iter().any(|task| task.contains(reading)),
            "{reading}: {third}"
        );
    }
}

#[test]
fn a_pdf_that_is_not_filed_now_gets_no_link() {
    let files = files("kept");
    for args in [
        &["-k", "-R", TASK][..],
        &["-k", "-R", TASK, "-d", "-N", "other"],
    ] {
        let output = files.create(args);
        assert_success(&output);
        assert_eq!(warnings(&output), [NOT_KEPT], "{args:?}");
    }
    // The scan files it, as the warning says, without the link.
    let output = bob_command()
        .args(["ref", "scan", "-i", "-b"])
        .arg(&files.vault)
        .env("BOB_DIR", &files.vault)
        .env("BOB_NOW", "2026-11-06 12:10:00")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            files.temp.path().join("bob_sync.lock"),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            files.temp.path().join("vault-sync.json"),
        )
        .env("XDG_STATE_HOME", files.temp.path().join("state"))
        .output()
        .expect("run bob ref scan");
    assert_success(&output);
    let sase = files.read("sase.md");
    assert!(
        sase.contains(" ^ref-report") && !sase.contains("LINKS"),
        "{sase}"
    );

    let source = files.temp.path().join("export.md");
    write_file(&source, "# Export\n\nOnly a file.\n");
    let export = files.temp.path().join("copy.pdf");
    let export = ["-o", path_str(&export), "-R", TASK];
    for args in [&[&export[..], &["-d"]].concat(), &export.to_vec()] {
        let output = files.create_from(&source, args);
        assert_success(&output);
        assert_eq!(warnings(&output), [NO_TASK], "{args:?}");
    }
}

#[test]
fn a_book_project_keeps_its_own_links() {
    let files = files("books");
    let chapters = files.temp.path().join("chapters.txt");
    write_file(&chapters, "Soil\nSeeds\n");
    let book = ["-t", "books", "-c", path_str(&chapters), "-R", TASK];
    for args in [&[&book[..], &["-d"]].concat(), &book.to_vec()] {
        let output = files.create(args);
        assert_success(&output);
        assert_eq!(warnings(&output), [OWN_LINKS], "{args:?}");
    }
    assert!(!files.read("book_report.md").contains(LINK));

    // A whole book has an ordinary reading task.
    let whole = ["-t", "books", "-W", "-N", "whole", "-R", TASK];
    assert_eq!(files.preview(&whole)["link"], LINK);
    let output = files.create(&whole);
    assert_success(&output);
    assert_eq!(warnings(&output), [] as [&str; 0]);
    assert_eq!(linked_tasks(&files.read("sase.md")).len(), 1);
}

#[test]
fn a_dry_run_says_what_the_link_would_be() {
    let files = files("preview");
    let pdf = files.temp.path().join("paper.pdf");
    write_bare_pdf(&pdf, Some("Paper"));
    let markdown = files.temp.path().join("report.md");
    write_file(&markdown, "# Report\n\nCaptured report.\n");
    for source in [&markdown, &pdf] {
        let plain = files.create_from(source, &["-d"]);
        assert_success(&plain);
        assert!(!format_output(&plain).contains("relate_to"));

        let linked = files.create_from(source, &["-d", "-R", TASK]);
        assert_success(&linked);
        assert_eq!(warnings(&linked), [] as [&str; 0]);
        let line = format!("relate_to: {LINK}\n");
        let report = stdout(&linked);
        assert_eq!(report.matches(&line).count(), 1, "{report}");
        assert_eq!(report.replace(&line, ""), stdout(&plain));

        let missing = files.create_from(source, &["-d", "-R", "gone:x"]);
        assert_success(&missing);
        assert_eq!(stdout(&missing), stdout(&plain));
        assert_eq!(
            warnings(&missing),
            ["warning: -R gone:x adds no link: no note matches `gone`"]
        );

        let agent = ["-d", "-j", "-g", "research.9n.final"];
        let output = files.create_from(source, &agent);
        assert_success(&output);
        let plain = parsed(&output);
        assert_eq!(plain.get("relate_to"), None);
        let output =
            files.create_from(source, &[&agent[..], &["-R", TASK]].concat());
        assert_success(&output);
        let mut linked = parsed(&output);
        assert_eq!(
            linked["relate_to"],
            json!({"requested": TASK, "link": LINK, "problem": null})
        );
        linked.as_object_mut().unwrap().remove("relate_to");
        assert_eq!(linked, plain);
    }
    // Without a flag of its own, Markdown has no JSON.
    let output = files.create(&["-d", "-j"]);
    assert_success(&output);
    assert!(!stdout(&output).starts_with('{'));
    assert_eq!(files.status(), "");
    assert!(!files.vault.join("xlib").exists());
}

#[test]
fn web_articles_preview_the_link_too() {
    let files = files("web");
    let adapter = FakeClip::new(&files.temp, "adapter");
    let curl = files.temp.path().join("curl.sh");
    write_executable(
        &curl,
        r#"#!/bin/sh
dest=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then dest="$arg"; fi
  prev="$arg"
done
printf '<html><body>article</body></html>' > "$dest"
printf '200\ntext/html; charset=utf-8\n\n'
"#,
    );
    let parts = [
        "https://example.com/2024/01/tokio-internals-part-1",
        "https://example.com/2024/02/tokio-internals-part-2",
    ];
    for targets in [&parts[..1], &parts] {
        let run = |args: &[&str]| {
            let output = bob_command()
                .args(["ref", "create"])
                .args(targets)
                .args(["-P", "sase", "-d", "-R", TASK])
                .args(args)
                .arg("-b")
                .arg(&files.vault)
                .env("BOB_DIR", &files.vault)
                .env("BOB_HIGHLIGHTS_INGEST_ON_CREATE", "1")
                .env("BOB_WEB_CLIP_ADAPTER", &adapter.path)
                .env("BOB_HIGHLIGHTS_CURL", &curl)
                .env("NO_COLOR", "1")
                .output()
                .expect("preview web articles");
            assert_success(&output);
            output
        };
        let report = stdout(&run(&[]));
        assert!(
            report.contains(&format!("\nrelate_to: {LINK}\n"))
                && report.contains("writes: none"),
            "{report}"
        );
        assert_eq!(parsed(&run(&["-j"]))["relate_to"]["link"], LINK);
        assert_eq!(warnings(&run(&["-k"])), [NOT_KEPT]);
    }
}

#[test]
fn a_parked_task_is_linked_in_its_idea_note() {
    let files = files("parked");
    let keyed =
        "---\ntype: \"[[project]]\"\nidea_note: \"[[bob_ideas]]\"\n---\n";
    write_file(&files.vault.join("sase_bob.md"), keyed);
    write_file(
        &files.vault.join("bob_ideas.md"),
        "---\ntype: \"[[idea_note]]\"\nparent: \"[[sase_bob]]\"\n---\n\
         - [ ] #task Link the reports ^link-refs\n",
    );
    files.commit();
    let report = files.preview(&["-R", TASK]);
    assert_eq!(report["link"], "[[bob_ideas#^link-refs]]", "{report}");
}
