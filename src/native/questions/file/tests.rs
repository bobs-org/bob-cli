//! Failures and edits that land while an answer is being filed. The CLI
//! rules are covered end to end in `tests/cli/question_filing.rs`.

use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{super::lookup::QuestionState, *};
use crate::native::{capture::test_fail_rename_at, env::TestEnvGuard};

const DEV: &str = "\
---
type: \"[[area]]\"
---
- [ ] #task Which port? [type:: QUESTION] ^port
- [/] #task How do I pair it? [type:: QUESTION] ^pair
\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run it.
- [ ] #task No ID yet? [type:: QUESTION]
";

const ALBUM: &str = "\
---
parent: \"[[root]]\"
type: \"[[album]]\"
title: Questions
record:
  noun: question
  label: Question
  dated_notes: true
  fields:
    root:
      label: Root
      values: root
      required: true
    ask:
      label: Ask
      required: true
    answer:
      label: Answer
---

## Records

> [!records] 0 questions
";

struct Fixture {
    temp: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp vault");
        let config = temp.path().join("config.yml");
        fs::write(&config, "questions:\n  type: QUESTION\n  album: question\n")
            .expect("write config");
        let env =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        let fixture = Self { temp, _env: env };
        fs::create_dir(fixture.root()).expect("vault");
        fixture.write("root.md", "---\ntype: \"[[root]]\"\n---\n");
        fixture.write("dev.md", DEV);
        fixture.write("home.md", "---\ntype: \"[[area]]\"\n---\n");
        fixture.write("question.md", ALBUM);
        fixture
    }

    fn root(&self) -> PathBuf {
        self.temp.path().join("vault")
    }

    fn write(&self, note: &str, contents: &str) {
        fs::write(self.root().join(note), contents).expect("write note");
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.root().join(note)).expect("read note")
    }

    /// Every file and folder in the vault. A folder has no text.
    fn vault(&self) -> BTreeMap<PathBuf, Option<String>> {
        fn walk(folder: &Path, seen: &mut BTreeMap<PathBuf, Option<String>>) {
            for entry in fs::read_dir(folder).expect("read folder") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    walk(&path, seen);
                    seen.insert(path, None);
                } else {
                    let text = fs::read_to_string(&path).expect("read note");
                    seen.insert(path, Some(text));
                }
            }
        }
        let mut seen = BTreeMap::new();
        walk(&self.root(), &mut seen);
        seen
    }

    fn records(&self) -> usize {
        fs::read_dir(self.root().join("question"))
            .map_or(0, |entries| entries.count())
    }

    fn file(
        &self,
        input: &FileInput,
        before_write: impl FnMut(),
    ) -> Result<Filed, AgentsError> {
        let vault = QuestionVault::open(self.root()).expect("open vault");
        let mut questions = QuestionLookup::load(&self.root())
            .expect("config")
            .expect("questions are on");
        file_answer(&vault, &mut questions, input, now(), before_write)
    }
}

fn now() -> NaiveDateTime {
    "2026-12-22T19:30:00".parse().expect("time")
}

fn input(locator: &str, answer: Option<&str>) -> FileInput {
    FileInput {
        locator: locator.to_owned(),
        answer: answer.map(str::to_owned),
        ..FileInput::default()
    }
}

#[test]
fn a_failure_at_any_file_leaves_every_file_unchanged() {
    let fixture = Fixture::new();
    let detailed = FileInput {
        details: vec!["A detail.".to_owned()],
        ..input("dev:port", Some("8080."))
    };
    // The first record also creates the album's folder. The second changes
    // its neighbour's walk line.
    for (input, written) in [
        (
            input("dev:pair", None),
            vec!["question/how_do_i_pair_it.md", "question.md", "dev.md"],
        ),
        (
            detailed,
            vec![
                "question/which_port.md",
                "question.md",
                "question/how_do_i_pair_it.md",
                "dev.md",
            ],
        ),
    ] {
        let before = fixture.vault();
        for target in &written {
            test_fail_rename_at(Some(&fixture.root().join(target)));
            let error =
                fixture.file(&input, || {}).expect_err("the write fails");
            assert_eq!((error.code, error.exit_code), ("io_error", 1));
            assert_eq!(fixture.vault(), before, "failed at {target}");
        }
        test_fail_rename_at(None);
        let filed = fixture.file(&input, || {}).expect("filed");
        let paths: Vec<&str> = filed
            .form
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, written, "every written file was tried");
    }
    assert_eq!(fixture.records(), 2);
}

#[test]
fn an_edit_during_the_write_is_kept() {
    // Whichever file changes, Bob plans again from its new bytes.
    for (note, old, new) in [
        ("dev.md", "Which port?", "Which port now?"),
        ("question.md", "title: Questions", "title: My questions"),
    ] {
        let fixture = Fixture::new();
        let edits = Cell::new(0);
        let filed = fixture
            .file(&input("dev:pair", None), || {
                if edits.replace(edits.get() + 1) == 0 {
                    fixture.write(note, &fixture.read(note).replace(old, new));
                }
            })
            .expect("filed");
        assert_eq!(filed.action, FileAction::Filed);
        assert_eq!(edits.get(), 2, "{note}");
        assert!(fixture.read(note).contains(new), "{note}");
        assert!(fixture.read("dev.md").contains("❓ record"));
        assert_eq!(fixture.records(), 1);
    }
}

/// Only the project's own note changes, which filing reads but never writes.
#[test]
fn a_project_moved_during_the_write_is_noticed() {
    let project = |parent: &str| {
        format!("---\nparent: \"[[{parent}]]\"\ntype: \"[[project]]\"\n---\n")
    };
    for (note, moved, root) in [
        // The question's own note leaves its project.
        ("sase_goals.md", "home", "[[sase_goals]]"),
        // The note above it does.
        ("sase.md", "home_lab", "[[home_lab]]"),
    ] {
        let fixture = Fixture::new();
        fixture.write("home_lab.md", &project("home"));
        fixture.write("sase.md", &project("dev"));
        let ask = "- [ ] #task Ask? [type:: QUESTION] ^ask\n";
        fixture.write("sase_goals.md", &format!("{}{ask}", project("sase")));
        let runs = Cell::new(0);
        let filed = fixture
            .file(&input("sase_goals:ask", Some("Yes.")), || {
                if runs.replace(runs.get() + 1) == 0 {
                    let text = fixture.read(note);
                    let (parent, _) =
                        text.split_once("\"\ntype").expect("a parent");
                    let text = text.replacen(
                        parent,
                        &format!("---\nparent: \"[[{moved}]]"),
                        1,
                    );
                    fixture.write(note, &text);
                }
            })
            .expect("filed");
        assert_eq!(runs.get(), 2, "{note}");
        let stored = filed.form.root.expect("root");
        assert_eq!(stored.link, root, "{note}");
        assert_eq!(stored.source, RootSource::Task);
        let record = fixture.read("question/ask.md");
        assert!(record.contains(&format!("root: \"{root}\"\n")), "{record}");
        assert_eq!(fixture.records(), 1);
    }
}

#[test]
fn an_answer_filed_during_the_write_is_not_filed_again() {
    let fixture = Fixture::new();
    let input = input("dev:pair", None);
    let runs = Cell::new(0);
    let filed = fixture
        .file(&input, || {
            if runs.replace(runs.get() + 1) == 0 {
                fixture.file(&input, || {}).expect("the other run files it");
            }
        })
        .expect("filed");
    assert_eq!(filed.action, FileAction::Unchanged);
    assert_eq!(fixture.records(), 1);
}

#[test]
fn a_vault_that_never_settles_is_left_alone() {
    let fixture = Fixture::new();
    let edits = Cell::new(0);
    let error = fixture
        .file(&input("dev:pair", None), || {
            edits.set(edits.get() + 1);
            fixture.write("dev.md", &format!("{DEV}- line {}\n", edits.get()));
        })
        .expect_err("the note keeps changing");
    assert_eq!((error.code, error.exit_code), ("stale_note", 1));
    assert_eq!(fixture.read("dev.md"), format!("{DEV}- line 5\n"));
    assert_eq!(fixture.read("question.md"), ALBUM);
    assert_eq!(fixture.records(), 0);
}

#[test]
fn filing_gives_a_question_the_block_id_its_record_links_to() {
    let fixture = Fixture::new();
    let vault = QuestionVault::open(fixture.root()).expect("open vault");
    let mut questions = QuestionLookup::load(&fixture.root())
        .expect("config")
        .expect("questions are on");
    let today = now().date();
    let open = vault.open_questions(&mut questions, today).expect("open");
    let key = open
        .questions
        .iter()
        .find(|question| question.block_id.is_none())
        .map(|question| question.locator.clone())
        .expect("a question without an ID");
    let filed = fixture
        .file(&input(&key, Some("Yes.")), || {})
        .expect("filed");
    let (_, id) = filed.question.locator.split_once("#^").expect("block ID");
    let note = fixture.read("dev.md");
    assert!(
        note.contains(&format!("No ID yet? [type:: QUESTION] ^{id}\n")),
        "{note}"
    );
    let path = filed.form.record.path.expect("record");
    assert!(fixture.read(&path).contains(&format!("[[dev#^{id}]]")));
}

#[test]
fn a_note_keeps_its_own_style() {
    let fixture = Fixture::new();
    // Windows line ends, two-space indents, no lead, a live tag, and no
    // final line end.
    let note = "---\r\ntype: \"[[area]]\"\r\n---\r\n\
                - [ ] #task Which port? [type:: QUESTION] ^port\r\n  \
                - 🅰️ **ANSWER:** Ask #athena.\r\n    \
                - Or #home.";
    fixture.write("dev.md", note);
    // The form sends the text back as it showed it, and that is no edit.
    let filed = FileInput {
        details: vec!["Or #home.".to_owned(), "Or me.".to_owned()],
        ..input("dev:port", Some("Ask #athena."))
    };
    let first = fixture.file(&filed, || {}).expect("filed");
    assert_eq!(first.action, FileAction::Filed);
    assert_eq!(
        fixture.read("dev.md"),
        note.replace(
            "Ask #athena.",
            "Ask #athena. · [[question/which_port|❓ record]]"
        ) + "\r\n    - *2026-12-22 19:30* — Or me."
    );
    let record = fixture.read("question/which_port.md");
    assert!(record.contains("answer: \"Ask #athena.\"\n"), "{record}");
    assert!(
        record.ends_with(
            "- *2026-12-22 19:30* — Answers [[dev#^port]].\n  \
               - Or \\#home.\n  \
               - Or me.\n"
        ),
        "{record}"
    );
    let again = fixture.file(&filed, || {}).expect("filed again");
    assert_eq!(again.action, FileAction::Unchanged);
}

const AGENT: &str = "*2026-12-21 08:00 · 🤖 athena.k3* — ";
const NOW: &str = "*2026-12-22 19:30* — ";
const PORT_RECORD: &str = "question/which_port.md";

impl Fixture {
    /// `^port` with an answer whose lead is `lead`.
    fn answered(lead: &str, details: &[&str]) -> Self {
        let fixture = Self::new();
        let rows: String = details
            .iter()
            .map(|detail| format!("\t\t- {detail}\n"))
            .collect();
        fixture.write(
            "dev.md",
            &DEV.replace(
                "^port\n",
                &format!("^port\n\t- 🅰️ **ANSWER:** {lead}8080.\n{rows}"),
            ),
        );
        fixture
    }

    /// What the record of `^port` holds under `## Notes`.
    fn port_notes(&self) -> String {
        let record = self.read(PORT_RECORD);
        let (_, notes) = record.split_once("## Notes\n\n").expect("notes");
        notes.to_owned()
    }

    /// Put `notes` into the record of `^port`, as Bryan edits it.
    fn edit_port_notes(&self, notes: &str) {
        let record = self.read(PORT_RECORD);
        let (head, _) = record.split_once("## Notes\n\n").expect("notes");
        self.write(PORT_RECORD, &format!("{head}## Notes\n\n{notes}"));
    }
}

fn port(answer: Option<&str>, details: &[&str]) -> FileInput {
    FileInput {
        details: details.iter().map(|text| (*text).to_owned()).collect(),
        ..input("dev:port", answer)
    }
}

#[test]
fn an_answer_says_its_time_and_author_once() {
    let explicit = "*2026-12-20 10:00 · 🤖 athena.z9* — Theirs.";
    let same = format!("{AGENT}Same.");
    let kept = ["Kept.", explicit, &same];
    let answers = "Answers [[dev#^port]].";
    // What the task holds, what is filed, and the record's notes.
    for (lead, held, input, notes) in [
        // The agent's answer as it is, or sent back by a form.
        (AGENT, &kept[..], port(None, &[]), {
            format!(
                "- {AGENT}{answers}\n  - Kept.\n  - {explicit}\n  - Same.\n"
            )
        }),
        (AGENT, &kept[..1], port(Some("8080."), &["Mine."]), {
            format!("- {AGENT}{answers}\n  - Kept.\n  - {NOW}Mine.\n")
        }),
        // Bryan replaces the text.
        (AGENT, &kept[..], port(Some("9090."), &["Mine."]), {
            format!(
                "- {NOW}{answers}\n  - {AGENT}Kept.\n  - {explicit}\n  \
                 - {AGENT}Same.\n  - Mine.\n"
            )
        }),
        // An answer typed without a lead has the time of the filing.
        ("", &kept[..2], port(None, &["Mine."]), {
            format!("- {NOW}{answers}\n  - Kept.\n  - {explicit}\n  - Mine.\n")
        }),
        // An answer without details is one line.
        (AGENT, &[], port(None, &[]), format!("- {AGENT}{answers}\n")),
        ("", &[], port(None, &[]), format!("- {NOW}{answers}\n")),
    ] {
        let fixture = Fixture::answered(lead, held);
        let filed = fixture.file(&input, || {}).expect("filed");
        assert_eq!(filed.action, FileAction::Filed);
        assert_eq!(fixture.port_notes(), notes);
        let again = fixture.file(&input, || {}).expect("filed again");
        assert_eq!(again.action, FileAction::Unchanged, "{notes}");
    }
    // Bryan writes the whole answer.
    let fixture = Fixture::new();
    let input = port(Some("8080."), &["One.", "Two."]);
    fixture.file(&input, || {}).expect("filed");
    assert_eq!(
        fixture.port_notes(),
        format!("- {NOW}{answers}\n  - One.\n  - Two.\n")
    );
}

#[test]
fn filing_again_adds_beneath_the_answers_bullet() {
    let answers = format!("- {AGENT}Answers [[dev#^port]].\n");
    let mine = "- *2026-12-23 09:00* — Mine.\n";
    let new = format!("- {NOW}New.\n");
    // The record's notes, and what one new detail makes of them.
    for (notes, expected) in [
        (
            format!("{answers}  - Kept.\n{mine}"),
            format!("{answers}  - Kept.\n  {new}{mine}"),
        ),
        // Bryan deleted the row, so it comes back with the new one.
        (
            format!("{answers}{mine}"),
            format!("{answers}  - Kept.\n  {new}{mine}"),
        ),
        (
            format!("{answers}\t- Kept.\n"),
            format!("{answers}\t- Kept.\n\t{new}"),
        ),
        // Bullets that are there never move, however they got there.
        (
            format!("- {NOW}Answers [[dev#^port]].\n- {AGENT}Kept.\n{mine}"),
            format!(
                "- {NOW}Answers [[dev#^port]].\n  - New.\n\
                 - {AGENT}Kept.\n{mine}"
            ),
        ),
        // Without a lead above it, a row has to say its own.
        (
            format!("- Answers [[dev#^port]].\n{mine}"),
            format!(
                "- Answers [[dev#^port]].\n  - {AGENT}Kept.\n  {new}{mine}"
            ),
        ),
        // In a note of Bryan's own, the link gets no details.
        (
            format!("This answers [[dev#^port]].\n\n{mine}"),
            format!(
                "This answers [[dev#^port]].\n\n{mine}- {AGENT}Kept.\n{new}"
            ),
        ),
        (
            "- See [[dev#^port]].\n  - Kept.\n".to_owned(),
            format!("- See [[dev#^port]].\n  - Kept.\n{new}"),
        ),
        // The link is gone, and an example of it in a fence is no link. The
        // detail that is still there does not come back.
        (
            format!("```md\n{answers}```\n- {AGENT}Kept.\n"),
            format!("```md\n{answers}```\n- {AGENT}Kept.\n{answers}  {new}"),
        ),
    ] {
        let fixture = Fixture::answered(AGENT, &["Kept."]);
        fixture.file(&port(None, &[]), || {}).expect("filed");
        fixture.edit_port_notes(&notes);
        let input = port(None, &["New."]);
        let filed = fixture.file(&input, || {}).expect("filed again");
        assert_eq!(filed.action, FileAction::Updated, "{notes}");
        assert_eq!(fixture.port_notes(), expected);
        assert_eq!(
            filed.form.record.markdown,
            Some(fixture.read(PORT_RECORD)),
            "the form shows what was written"
        );
        let again = fixture.file(&input, || {}).expect("filed once more");
        assert_eq!(again.action, FileAction::Unchanged, "{notes}");
        assert_eq!(fixture.records(), 1);
    }
}

#[test]
fn an_edit_of_the_record_during_a_refile_is_kept() {
    let fixture = Fixture::answered(AGENT, &["Kept."]);
    fixture.file(&port(None, &[]), || {}).expect("filed");
    let answers = format!("- {AGENT}Answers [[dev#^port]].\n  - Kept.\n");
    let runs = Cell::new(0);
    let filed = fixture
        .file(&port(None, &["New."]), || {
            if runs.replace(runs.get() + 1) == 0 {
                // The bytes above and below the new row both move.
                fixture.edit_port_notes(&format!(
                    "- Before.\n{answers}- After.\n"
                ));
            }
        })
        .expect("filed");
    assert_eq!((filed.action, runs.get()), (FileAction::Updated, 2));
    assert_eq!(
        fixture.port_notes(),
        format!("- Before.\n{answers}  - {NOW}New.\n- After.\n")
    );
}

#[test]
fn a_question_reads_as_plain_text() {
    for (title, expected) in [
        ("How do I pair the #gateway?", "How do I pair the gateway?"),
        ("Is [[sase_bob|SASE Bob]] done?", "Is SASE Bob done?"),
        ("Read [the docs](https://x.y/z)?", "Read the docs?"),
        ("Is \\#1 a tag?", "Is #1 a tag?"),
        ("Why `#[test]`?", "Why `#[test]`?"),
        ("What is C# for?", "What is C# for?"),
        ("Fix #123?", "Fix #123?"),
    ] {
        assert_eq!(question_text(title), expected, "{title}");
    }
}

/// Bob writes the record and stops there. The next filing finds that record.
#[test]
fn a_filing_that_leaves_the_note_can_be_finished_later() {
    let fixture = Fixture::new();
    let input = FileInput {
        leave_note: true,
        ..input("dev:pair", None)
    };
    let filed = fixture.file(&input, || {}).expect("filed");
    assert_eq!(filed.action, FileAction::Filed);
    assert_eq!(filed.question.state, QuestionState::Answered);
    assert_eq!(fixture.read("dev.md"), DEV);
    assert_eq!(fixture.records(), 1);
    let files: Vec<&str> =
        filed.form.files.iter().map(|file| &*file.path).collect();
    assert_eq!(files, ["question/how_do_i_pair_it.md", "question.md"]);

    // Obsidian never made the change, so the next call returns it again.
    let vault = fixture.vault();
    let again = fixture.file(&input, || {}).expect("filed again");
    assert_eq!(again.action, FileAction::Updated);
    assert_eq!(again.note_edit, filed.note_edit);
    assert_eq!(fixture.vault(), vault);

    let whole = FileInput {
        leave_note: false,
        ..input.clone()
    };
    fixture.file(&whole, || {}).expect("filed whole");
    assert!(fixture.read("dev.md").contains("❓ record]]"));
    assert_eq!(fixture.records(), 1);
    let last = fixture.file(&input, || {}).expect("nothing is left");
    assert_eq!(last.action, FileAction::Unchanged);
    assert_eq!(last.note_edit, None);
}

#[test]
fn a_note_edit_follows_an_edit_during_the_write() {
    let fixture = Fixture::new();
    let input = FileInput {
        leave_note: true,
        ..input("dev:pair", None)
    };
    let runs = Cell::new(0);
    let filed = fixture
        .file(&input, || {
            if runs.replace(runs.get() + 1) == 0 {
                fixture.write("dev.md", &DEV.replace("Run it.", "Run it now."));
            }
        })
        .expect("filed");
    assert_eq!(runs.get(), 2);
    let edit = serde_json::to_value(filed.note_edit).expect("edit");
    assert_eq!(
        edit["before"][1],
        "\t- 🅰️ **ANSWER:** *2026-12-21 08:00 · 🤖 athena.k3* — Run it now."
    );
    assert!(fixture
        .read("question/how_do_i_pair_it.md")
        .contains("answer: \"Run it now.\""));
}

/// The root or the record of the form changes while Bob writes.
#[test]
fn a_guard_rejects_another_root_or_record() {
    let fixture = Fixture::new();
    let guard = |input: &FileInput| {
        let vault = QuestionVault::open(fixture.root()).expect("open vault");
        let mut questions = QuestionLookup::load(&fixture.root())
            .expect("config")
            .expect("questions are on");
        plan_filing(&vault, &mut questions, input, now())
            .expect("form")
            .guard
    };
    let plain = input("dev:pair", None);
    let read = guard(&plain);
    // The answer has its own digest.
    assert_eq!(guard(&input("dev:pair", Some("Another."))), read);
    let guarded = |guard: &str| FileInput {
        guard: Some(guard.to_owned()),
        ..plain.clone()
    };
    let project = "---\nparent: \"[[home]]\"\ntype: \"[[project]]\"\n---\n";
    fixture.write("tool.md", project);
    let moved = DEV.replace(
        "it? [type:: QUESTION] ^pair",
        "it? [root:: [[tool]]] [type:: QUESTION] ^pair",
    );
    let before = fixture.records();
    let error = fixture
        .file(&guarded(&read), || fixture.write("dev.md", &moved))
        .expect_err("another root");
    assert_eq!((error.code, error.exit_code), ("form_changed", 3));
    assert_eq!(fixture.records(), before);

    let read = guard(&plain);
    fixture
        .file(&guarded(&read), || {})
        .expect("the root it showed");
    let error = fixture
        .file(&guarded(&read), || {})
        .expect_err("there is a record now");
    assert_eq!(error.code, "form_changed");

    let read = guard(&plain);
    fixture.file(&guarded(&read), || {}).expect("unchanged");
    let record = "question/how_do_i_pair_it.md";
    let edited = format!("{}- Mine.\n", fixture.read(record));
    fixture.write(record, &edited);
    let error = fixture
        .file(&guarded(&read), || {})
        .expect_err("the record was edited");
    assert_eq!(error.code, "form_changed");
    assert_eq!(fixture.read(record), edited);
}

mod queue;
