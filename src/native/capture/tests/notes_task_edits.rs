//! Notes on an existing task whose item also edits that task's tags or
//! recipe. One item writes exactly what an edit item and a notes item write
//! in turn, or it writes nothing.
use super::{
    sase_blocks::{make_request, TASKS_PLUGIN_DATA_JSON},
    *,
};
use crate::native::{
    capture_language::{ClipRequest, Severity},
    env::TestEnvGuard,
};
use std::{collections::BTreeMap, ffi::OsStr};

const CONFIG: &str = concat!(
    "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
    "agents:\n",
    "  writer: athena\n",
    "  machines:\n",
    "    - {name: athena, label: home, color: blue}\n",
    "    - {name: apollo, label: rendezvous, color: orange}\n",
    "themes:\n  FIX: blue\n",
);

const WORK: &str = concat!(
    "# Tasks\n",
    "- [ ] #task Pre ^pre\n",
    "- [ ] #task Ship ^ship\n",
    "- [ ] #task Run #agent ^run\n",
    "\t```sase @athena\n",
    "\t#old\n",
    "\t```\n",
    "\t- old note\n",
    "- [ ] #task Away #agent ^away\n",
    "\t```sase @apollo\n",
    "\t#old\n",
    "\t```\n",
    "- [ ] #task Off #off ^off\n",
    "- [ ] #task Bad ^bad\n",
    "\t```sase\n",
    "\tunclosed\n",
);

/// A scratch vault with a fixed clock, clipboard, and machine list.
struct Fixture {
    temp: tempfile::TempDir,
    vault: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        let fixture = Self { temp, vault };
        fixture.write(
            ".obsidian/plugins/obsidian-tasks-plugin/data.json",
            TASKS_PLUGIN_DATA_JSON,
        );
        fixture.write("work.md", WORK);
        fixture.write(
            "other.md",
            "# Tasks\n- [ ] #task Dep ^dep\n- [x] #task Done ^done\n- plain ^plain\n",
        );
        fs::write(fixture.temp.path().join("config.yml"), CONFIG)
            .expect("config");
        fs::write(fixture.temp.path().join("clip"), "clip one\nclip two\n")
            .expect("clip");
        fixture
    }

    fn write(&self, note: &str, text: &str) {
        let path = self.vault.join(note);
        fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        fs::write(path, text).expect("write note");
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }

    /// Every note, so a test can prove which ones a capture touched.
    fn notes(&self) -> BTreeMap<String, String> {
        ["work.md", "other.md"]
            .into_iter()
            .map(|note| (note.to_string(), self.read(note)))
            .collect()
    }

    fn env(&self, agent: Option<&str>) -> TestEnvGuard {
        let clip = format!("cat {}", self.temp.path().join("clip").display());
        self.env_with_clip(agent, &clip)
    }

    fn env_with_clip(&self, agent: Option<&str>, clip: &str) -> TestEnvGuard {
        let state = self.temp.path().join("state");
        TestEnvGuard::set(&[
            ("XDG_STATE_HOME", Some(state.as_os_str())),
            (
                "BOB_CONFIG_FILE",
                Some(self.temp.path().join("config.yml").as_os_str()),
            ),
            ("BOB_NOW", Some(OsStr::new("2026-10-07 13:40:00"))),
            ("TZ", Some(OsStr::new("UTC0"))),
            ("BOB_TEST_AGENT_NAME", agent.map(OsStr::new)),
            ("HOSTNAME", Some(OsStr::new("Apollo Test"))),
            ("BOB_CLIPBOARD_CMD", Some(OsStr::new(clip))),
        ])
    }

    fn request(&self, draft: &str, dry_run: bool) -> CaptureRequest {
        CaptureRequest {
            no_clip: false,
            ..make_request(&self.vault, draft, dry_run)
        }
    }

    fn capture(&self, draft: &str, dry_run: bool) -> serde_json::Value {
        self.run(self.request(draft, dry_run))
            .unwrap_or_else(|error| panic!("{draft}: {error:?}"))
    }

    fn run(
        &self,
        request: CaptureRequest,
    ) -> Result<serde_json::Value, CaptureError> {
        capture_with_sase_blocks(request)
            .map(|result| serde_json::to_value(result).expect("capture JSON"))
    }

    /// Refuse `draft` on preview and submit, and prove neither wrote.
    fn refuses(&self, draft: &str) -> CaptureError {
        let before = self.notes();
        let preview = self
            .run(self.request(draft, true))
            .expect_err(&format!("{draft} previews"));
        let submit = self
            .run(self.request(draft, false))
            .expect_err(&format!("{draft} submits"));
        assert_eq!(preview.code, submit.code, "{draft}");
        assert_eq!(self.notes(), before, "{draft}: a refusal wrote");
        submit
    }
}

/// What one draft commits in a fresh vault.
fn committed(draft: &str) -> BTreeMap<String, String> {
    let fixture = Fixture::new();
    let _env = fixture.env(None);
    fixture.capture(draft, false);
    fixture.notes()
}

/// The first line of a notes item, with `{}` for its edit, and its rows.
const NOTES: [(&str, &[&str]); 13] = [
    ("@work+ID{}", &["- First", "- Second"]),
    ("@work+ID{}", &["- First", "  - Deep", "- Second"]),
    ("@work+ID{}", &["- #ideas", "  - Deep"]),
    ("@work+ID{}", &["- [ ] A req", "- Second"]),
    ("@work+ID{}", &["- [ ] ", "- Second"]),
    ("@work+ID#ideas{}", &["- First", "- Second"]),
    ("Note about #agent work @work+ID{}", &[]),
    ("Note @work+ID{}", &["- First"]),
    ("@work+ID %c{}", &[]),
    ("@work+ID %c{}", &["- First"]),
    ("@work+ID #FIX{}", &["- First"]),
    ("@work+ID &other:dep{}", &["- First"]),
    ("@work+ID *work:pre{}", &["- First"]),
];

#[test]
fn one_item_writes_what_an_edit_item_and_a_notes_item_write() {
    let draft = |head: &str, rows: &[&str]| [&[head], rows].concat().join("\n");
    for (head, rows) in NOTES {
        let head =
            |id: &str, edit: &str| head.replace("ID", id).replace("{}", edit);
        for (id, edit) in [
            ("ship", " %o:agent"),
            ("ship", " %o:off %o:hide"),
            ("ship", " %sase: #plan %o:agent %c"),
            ("ship", " %o:agent %sase:apollo #plan"),
            ("run", " %sase:apollo"),
            ("run", " %o:agent %sase: #new"),
            ("run", " %sase!"),
        ] {
            let one = draft(&head(id, edit), rows);
            let two =
                format!("@work+{id}{edit}\n\n{}", draft(&head(id, ""), rows));
            assert_eq!(committed(&one), committed(&two), "{one:?}");
        }
        // A child fence sits before, between, or after the notes.
        for (tag, at) in [("", 0), (" %o:agent", 1), ("", rows.len())] {
            let fence = "```sase @apollo\n#fenced\n```";
            let (before, after) = rows.split_at(at.min(rows.len()));
            let one =
                draft(&head("run", tag), &[before, &[fence], after].concat());
            let two = format!(
                "@work+run{tag}\n{fence}\n\n{}",
                draft(&head("run", ""), rows)
            );
            assert_eq!(committed(&one), committed(&two), "{one:?}");
        }
    }
}

#[test]
fn a_tag_and_a_recipe_beside_notes_report_one_edited_task() {
    let fixture = Fixture::new();
    let _env = fixture.env(None);
    // `pre` sits above `ship`, so its new mirror line moves `ship` down.
    let draft = "@work+ship &work:pre %o:agent %sase: #plan\n- See the epic.\n- Think hard.";
    let preview = fixture.capture(draft, true);
    assert_eq!(fixture.read("work.md"), WORK, "a dry run wrote");
    let commit = fixture.capture(draft, false);
    let lines = fixture.read("work.md");
    let ship = lines.lines().position(|line| line.ends_with("^ship"));
    assert_eq!(ship, Some(3), "{lines}");
    for (json, summary) in [
        (
            &preview,
            "would add #agent and update SASE block on `@work+ship`",
        ),
        (
            &commit,
            "added #agent and updated SASE block on `@work+ship`",
        ),
    ] {
        assert_eq!(json["kind"], "sub_bullet", "{json}");
        assert_eq!(json["block_id"], "ship");
        assert_eq!(json["notes"].as_array().expect("notes").len(), 2);
        assert_eq!(json["previous_task_line"], "- [ ] #task Ship ^ship");
        assert_eq!(
            json["task_edit"],
            serde_json::json!({
                "summary": summary,
                "added_tags": ["#agent"],
                "sase_block": "updated",
            })
        );
        let blocks = json["task_blocks"].as_array().expect("task blocks");
        let ship = blocks
            .iter()
            .filter(|block| block["block_id"] == "ship")
            .collect::<Vec<_>>();
        assert_eq!(ship.len(), 1, "{json}");
        assert_eq!(ship[0]["line"], 4, "{json}");
        for role in ["tag_edited", "sase_block_edited", "sub_bullet"] {
            assert!(
                ship[0]["roles"]
                    .as_array()
                    .expect("roles")
                    .contains(&role.into()),
                "{role}: {json}"
            );
        }
    }
    assert_eq!(preview["inferred_route"], "work");
    assert_eq!(preview["existing_sase_block"]["state"], "absent");
    assert_eq!(lines.matches("```sase\n\t#plan\n\t```").count(), 1);
}

#[test]
fn task_edit_reports_what_the_edit_did_and_notes_are_filed_anyway() {
    let fixture = Fixture::new();
    let _env = fixture.env(None);
    for (draft, added, sase_block) in [
        ("@work+ship %o:agent\n- One", vec!["#agent"], None),
        // Already done: the notes still land.
        ("@work+ship %o:agent\n- Two", vec![], None),
        ("@work+ship %sase: #plan\n- Three", vec![], Some("updated")),
        (
            "@work+ship %o:agent %sase: #plan\n- Four",
            vec![],
            Some("unchanged"),
        ),
        ("@work+ship %sase!\n- Five", vec![], Some("removed")),
        ("@work+ship %sase!\n- Six", vec![], Some("unchanged")),
    ] {
        let json = fixture.capture(draft, false);
        let edit = &json["task_edit"];
        assert_eq!(edit["added_tags"], serde_json::json!(added), "{draft}");
        assert_eq!(
            edit.get("sase_block").and_then(|state| state.as_str()),
            sase_block,
            "{draft}: {json}"
        );
    }
    let work = fixture.read("work.md");
    for note in ["One", "Two", "Three", "Four", "Five", "Six"] {
        assert!(work.contains(&format!("— {note}\n")), "{note}: {work}");
    }

    // Plain notes and marker-only edits report no `task_edit`.
    for draft in ["@work+ship\n- Plain", "@work+run %o:hide"] {
        let json = fixture.capture(draft, true);
        assert!(json.get("task_edit").is_none(), "{draft}: {json}");
    }

    // An empty `%sase:` previews the notes and the stored recipe, but it is
    // not an edit anyone can submit.
    let before = fixture.notes();
    let draft = "@work+run %sase:\n- Note";
    let preview = fixture.capture(draft, true);
    assert_eq!(preview["task_edit"]["sase_block"], "preloaded");
    assert_eq!(preview["existing_sase_block"]["text"], "#old");
    assert_eq!(preview["notes"].as_array().expect("notes").len(), 1);
    let error = fixture
        .run(fixture.request(draft, false))
        .expect_err("an empty recipe refuses on submit");
    assert_eq!(error.code.as_deref(), Some("incomplete_sase_block"));
    assert_eq!(fixture.notes(), before);
}

#[test]
fn a_refused_edit_or_note_leaves_every_file_alone() {
    let fixture = Fixture::new();
    let _env = fixture.env(None);
    for (draft, code) in [
        // The task itself refuses, though plain notes may be allowed.
        ("@other+done %o:agent\n- Note", Some("task_tag_closed")),
        (
            "@other+done %sase: #x\n- Note",
            Some("task_sase_block_closed"),
        ),
        (
            "Note @other+done %o:agent %sase!",
            Some("task_sase_block_closed"),
        ),
        ("@other+plain %o:agent\n- Note", None),
        ("@other+nope %sase: #x\n- Note", None),
        ("@work+off %o:on\n- Note", Some("tag_conflict")),
        ("@work+bad %o:agent %sase: #x\n- Note", Some("sase_invalid")),
        (
            "@work+away %sase!\n- Note",
            Some("sase_machine_clear_would_unroute"),
        ),
        // The edit may stage first; a later refusal still undoes it.
        ("@work+ship &other:nope %o:agent %sase: #x\n- Note", None),
        ("@work+ship @work+off %o:on\n- Note", Some("tag_conflict")),
        (
            "@work+ship %o:agent %sase: #x\n- Note\n\n@other+nope\n- x",
            None,
        ),
        // Forms that still never mix.
        (
            "@work+ship %o:off %sase: #x\n- Note",
            Some("unsupported_sase_block"),
        ),
        (
            "@work+ship @work+run %sase: #x\n- Note",
            Some("unsupported_sase_block"),
        ),
        (
            "@work+ship %s2 %o:agent\n- One\n- Two",
            Some("multi_note_marker"),
        ),
        ("@work+ship %f %o:agent\n- Note", None),
        ("@work+ship! %o:agent\n- Note", None),
        ("@work:ship %o:agent\n- Note", None),
        ("@work+ship &other:dep %o:agent", None),
        ("@work+ship#ideas %o:agent", None),
        (
            "@work+ship %sase: #x\n- Note\n```sase\n#y\n```",
            Some("duplicate_sase_block"),
        ),
        ("@work+ship\n- Note %sase: #x", Some("invalid_sase_block")),
    ] {
        let error = fixture.refuses(draft);
        assert_eq!(error.code.as_deref(), code, "{draft}: {error:?}");
    }

    // A forced target names the task twice.
    for draft in ["Note %o:agent", "Note %sase: #x"] {
        let error = fixture
            .run(CaptureRequest {
                forced_route: Some("work".into()),
                forced_sub_bullet_target: Some(SubBulletTarget::BlockId(
                    "ship".into(),
                )),
                ..fixture.request(draft, false)
            })
            .expect_err(draft);
        assert!(!error.message.is_empty());
        assert_eq!(fixture.read("work.md"), WORK, "{draft}");
    }
}

#[test]
fn a_failed_clipboard_read_undoes_the_task_edit() {
    let fixture = Fixture::new();
    let _env = fixture.env_with_clip(None, "false");
    let before = fixture.notes();
    fixture
        .run(fixture.request("@work+ship %o:agent %sase: #x %c", false))
        .expect("`%c` after the marker is recipe text");
    fixture.write("work.md", WORK);
    fixture
        .run(fixture.request("@work+ship %c %o:agent %sase: #x", false))
        .expect_err("the clipboard command fails");
    assert_eq!(fixture.notes(), before);
}

#[test]
fn a_signed_agent_may_file_notes_but_not_request_an_agent() {
    let fixture = Fixture::new();
    let _env = fixture.env(Some("worker.42"));
    for draft in [
        "@work+ship %o:agent\n- Note",
        "@work+ship %sase: #x\n- Note",
        "Note @work+run %sase!",
        "@work+run\n- Note\n```sase\n#x\n```",
    ] {
        let error = fixture.refuses(draft);
        assert_eq!(
            error.code.as_deref(),
            Some(crate::native::agent_tags::AGENT_REQUEST_REFUSED),
            "{draft}: {error:?}"
        );
    }
    fixture.capture("@work+ship %o:hide\n- Note", false);
}

#[test]
fn the_clip_flag_files_notes_beside_a_tag_or_recipe() {
    let clip_flag = |draft: &str| {
        let fixture = Fixture::new();
        let _env = fixture.env(None);
        let request = CaptureRequest {
            forced_clip: Some(ClipRequest::current()),
            ..fixture.request(draft, false)
        };
        let json = fixture.run(request).expect(draft);
        assert_eq!(json["kind"], "sub_bullet", "{draft}: {json}");
        assert!(json["task_edit"].is_object(), "{draft}: {json}");
        fixture.notes()
    };
    for (flagged, typed) in [
        ("@work+ship %o:agent", "@work+ship %c %o:agent"),
        ("@work+run %sase!", "@work+run %c %sase!"),
        (
            "@work+ship %o:agent %sase: #x",
            "@work+ship %c %o:agent %sase: #x",
        ),
        (
            "@work+ship %o:agent\n- One",
            "@work+ship %c %o:agent\n- One",
        ),
        // A site the draft already has is the only one.
        (
            "@work+ship %o:agent\n- One %c",
            "@work+ship %o:agent\n- One %c",
        ),
    ] {
        assert_eq!(clip_flag(flagged), committed(typed), "{flagged}");
    }

    // An unread clipboard still previews the edit.
    let fixture = Fixture::new();
    let _env = fixture.env_with_clip(None, "false");
    let json = fixture
        .run(CaptureRequest {
            no_clip: true,
            ..fixture.request("@work+ship %c %o:agent %sase: #x", true)
        })
        .expect("a dry run without the clipboard");
    assert_eq!(json["kind"], "sub_bullet");
    assert_eq!(json["task_edit"]["added_tags"][0], "#agent");
    assert_eq!(json["previous_task_line"], "- [ ] #task Ship ^ship");
}

#[test]
fn crlf_notes_and_a_run_of_targets_take_the_edit() {
    let fixture = Fixture::new();
    let _env = fixture.env(None);
    let crlf = WORK.replace('\n', "\r\n");
    fixture.write("work.md", &crlf);
    fixture.capture("@work+ship %o:agent %sase: #plan\r\n- Note\r\n", false);
    let work = fixture.read("work.md");
    assert!(
        work.contains("- [ ] #task Ship #agent ^ship\r\n\t```sase\r\n\t#plan\r\n\t```\r\n\t- "),
        "{work:?}"
    );
    assert_eq!(
        work.matches('\n').count(),
        work.matches("\r\n").count(),
        "{work:?}"
    );

    // Each task of a run takes the tag and the notes.
    fixture.write("work.md", WORK);
    let json =
        fixture.capture("@work+ship @other+dep %o:agent\n- Shared", false);
    let items = json["captures"].as_array().expect("captures");
    assert_eq!(items.len(), 2, "{json}");
    for item in items {
        assert_eq!(item["task_edit"]["added_tags"][0], "#agent", "{item}");
    }
    for (note, task) in [("work.md", "Ship"), ("other.md", "Dep")] {
        let text = fixture.read(note);
        assert!(text.contains(&format!("#task {task} #agent ^")), "{text}");
        assert!(text.contains("— Shared"), "{text}");
    }
}

/// The editor shows an error exactly when capture refuses a draft for its
/// text alone.
#[test]
fn the_editor_and_capture_agree_on_complete_drafts() {
    let fixture = Fixture::new();
    let _env = fixture.env(None);
    let edits = [
        "",
        " %o:agent",
        " %o:off %o:hide",
        " %o:on %o:off",
        " %o:agent %o:agent",
        " %sase: #plan",
        " %sase!",
        " %o:agent %sase: #plan",
        " %o:off %sase: #plan",
        " %o:agent %sase!",
    ];
    let heads = [
        "@work+ship{}\n- One\n- Two",
        "@work+ship{}\n- ",
        "@work+ship{}\n- [ ] ",
        "@work+ship{}\n- [ ] \n- One",
        "@work+ship{}\n- #ideas\n  - Deep",
        "@work+ship#ideas{}\n- One",
        "Note on #agent @work+ship{}",
        "@work+ship %c{}",
        "@work+ship &other:dep{}\n- One",
        "@work+ship &other:dep{}",
        "@work+ship &other:dep %c{}",
        "@work+ship #FIX{}\n- One",
        "@work+ship %s2{}\n- One\n- Two",
        "Note @work+ship %s2{}",
        "@work+ship %z:2d{}\n- One",
        "@work+ship!{}\n- One",
        "@work+ship @work+pre{}\n- One",
        "@work:ship{}\n- One",
        "^work:ship{}\n- One",
    ];
    for head in heads {
        for edit in edits {
            // A marker-only toggle needs a Pomodoro this vault lacks.
            if edit.is_empty() {
                continue;
            }
            let draft = head.replace("{}", edit);
            let editor =
                crate::native::capture_language::parse_for_editor(&draft)
                    .items
                    .into_iter()
                    .flat_map(|item| item.diagnostics)
                    .filter(|diagnostic| diagnostic.severity == Severity::Error)
                    .map(|diagnostic| diagnostic.code)
                    .collect::<Vec<_>>();
            let strict = fixture.run(CaptureRequest {
                no_clip: true,
                ..fixture.request(&draft, true)
            });
            assert_eq!(
                editor.is_empty(),
                strict.is_ok(),
                "{draft:?}: {editor:?} vs {:?}",
                strict.err()
            );
        }
    }
}
