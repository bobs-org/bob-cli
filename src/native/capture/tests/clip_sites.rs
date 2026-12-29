//! Line-owned clip sites through the task and ordinary-note planners.
//!
//! Each site lands after its anchor's complete authored subtree (or in
//! its slot), and `preview_rows` join to the exact block.

use super::*;
use std::ffi::OsStr;

const TASKS_SETTINGS: &str = r##"{
  "globalFilter": "#task",
  "taskFormat": "dataview",
  "statusSettings": {
    "coreStatuses": [
      {"symbol":" ","name":"Ready","nextStatusSymbol":"x","availableAsCommand":true,"type":"TODO"},
      {"symbol":"x","name":"Done","nextStatusSymbol":" ","availableAsCommand":true,"type":"DONE"}
    ],
    "customStatuses": [
      {"symbol":"/","name":"In Progress","nextStatusSymbol":"x","availableAsCommand":true,"type":"IN_PROGRESS"},
      {"symbol":"*","name":"Next","nextStatusSymbol":"x","availableAsCommand":true,"type":"ON_HOLD"},
      {"symbol":"?","name":"Blocked","nextStatusSymbol":" ","availableAsCommand":true,"type":"ON_HOLD"},
      {"symbol":"-","name":"Canceled","nextStatusSymbol":" ","availableAsCommand":true,"type":"CANCELLED"}
    ]
  }
}"##;

const CREATED: &str = "[created::2026-07-15]";
/// A captured task's birth: the companion from the test clock, then
/// `created` (docs/task-instants.md §Witness rule).
const BORN: &str = "[created_at:: 2026-07-15T10:00] [created::2026-07-15]";

/// A temp vault plus scripted live/history clipboard commands that log
/// every invocation, so tests can prove how often each provider ran.
struct ClipFixture {
    _temp: tempfile::TempDir,
    vault: PathBuf,
    live_log: PathBuf,
    history_log: PathBuf,
    _env: crate::native::env::TestEnvGuard,
}

impl ClipFixture {
    fn new(live: &str, history: &[&str]) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        let settings = vault.join(".obsidian/plugins/obsidian-tasks-plugin");
        fs::create_dir_all(&settings).expect("settings dir");
        fs::write(settings.join("data.json"), TASKS_SETTINGS)
            .expect("tasks settings");
        let scripts = temp.path().join("scripts");
        fs::create_dir_all(&scripts).expect("scripts dir");
        let live_log = temp.path().join("live.log");
        let history_log = temp.path().join("history.log");
        let live_value = scripts.join("live.txt");
        fs::write(&live_value, live).expect("live value");
        let live_script = scripts.join("live.sh");
        fs::write(
            &live_script,
            format!(
                "echo read >> '{}'\ncat '{}'\n",
                live_log.display(),
                live_value.display()
            ),
        )
        .expect("live script");
        let history_value = scripts.join("history.json");
        fs::write(
            &history_value,
            serde_json::to_string(history).expect("history json"),
        )
        .expect("history value");
        let history_script = scripts.join("history.sh");
        fs::write(
            &history_script,
            format!(
                "echo \"$1\" >> '{}'\ncat '{}'\n",
                history_log.display(),
                history_value.display()
            ),
        )
        .expect("history script");
        let config = temp.path().join("config.yml");
        fs::write(&config, "").expect("config");
        let live_command = format!("sh {}", live_script.display());
        let history_command = format!("sh {}", history_script.display());
        let env = crate::native::env::TestEnvGuard::set(&[
            ("BOB_CLIPBOARD_CMD", Some(OsStr::new(&live_command))),
            (
                "BOB_CLIPBOARD_HISTORY_CMD",
                Some(OsStr::new(&history_command)),
            ),
            ("BOB_NOW", Some(OsStr::new("2026-07-15 10:00:00"))),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", None),
        ]);
        Self {
            _temp: temp,
            vault,
            live_log,
            history_log,
            _env: env,
        }
    }

    fn write_note(&self, name: &str, contents: &str) {
        fs::write(self.vault.join(name), contents).expect("write note");
    }

    fn request(&self) -> CaptureRequest {
        CaptureRequest {
            bob_dir: self.vault.clone(),
            dry_run: true,
            copy_text: false,
            forced_clip: None,
            forced_destination_flags: Vec::new(),
            forced_route: None,
            forced_section: None,
            forced_sub_bullet_target: None,
            forced_drawer: None,
            inbox_routes: Vec::new(),
            move_in: None,
            mail_close: None,
            agent_todos: None,
            expect_clip_sha256: None,
            no_clip: false,
            no_ref: true,
            pull_in: None,
            jump_offer: None,
            complete_offers: Vec::new(),
            cancel_offers: Vec::new(),
            offer_verdicts: Vec::new(),
            carry: Vec::new(),
            refuse_override: false,
            require_inbox_route_choice: false,
            require_pull_in_choice: false,
            expect_past_windows: None,
            expect_took_zero: None,
            took: None,
            took_raw: None,
            argv: false,
            template_origin: None,
            raw_text: String::new(),
            req_choice: false,
            req_selection: None,
            gap_note: None,
            selection: crate::native::task_complete::SuccessorSelection::None,
        }
    }

    fn live_reads(&self) -> usize {
        fs::read_to_string(&self.live_log)
            .map(|log| log.lines().count())
            .unwrap_or(0)
    }

    fn history_reads(&self) -> Vec<String> {
        fs::read_to_string(&self.history_log)
            .map(|log| log.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Plan `raw` parsed with line-owned clip ownership.
    fn plan(
        &self,
        request: &CaptureRequest,
        raw: &str,
    ) -> Result<PlannedCaptureBatch, CaptureError> {
        plan_capture_batch_from_items(request, line_owned_items(raw))
    }

    fn draft(&self, raw: &str) -> Result<PlannedCaptureBatch, CaptureError> {
        let mut request = self.request();
        request.raw_text = raw.to_string();
        plan_capture_batch(&request, None)
    }

    /// Plan `raw` with line-owned ownership and return the staged bytes of
    /// `note`.
    fn staged(&self, raw: &str, note: &str) -> (PlannedCaptureBatch, String) {
        let batch = self.plan(&self.request(), raw).expect("plan capture");
        let target = self.vault.join(note);
        let staged = batch
            .text_files
            .iter()
            .find(|file| file.target == target)
            .map(|file| file.updated_target.clone())
            .unwrap_or_else(|| panic!("{note} was not staged"));
        (batch, staged)
    }
}

fn line_owned_items(raw: &str) -> Vec<ParsedCaptureItem> {
    crate::native::capture_language::parse_capture_draft_line_owned(raw)
        .expect("line-owned parse")
}

fn preview_text(item: &PlannedCaptureItem) -> String {
    item.result
        .preview_rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn preview_roles(item: &PlannedCaptureItem) -> Vec<&'static str> {
    item.result
        .preview_rows
        .iter()
        .map(|row| match row.role {
            output::PreviewRowRole::Section => "section",
            output::PreviewRowRole::Parent => "parent",
            output::PreviewRowRole::Authored => "authored",
            output::PreviewRowRole::Clip => "clip",
            output::PreviewRowRole::Log => "log",
            output::PreviewRowRole::Managed => "managed",
        })
        .collect()
}

fn block(lines: &[&str]) -> String {
    lines.join("\n")
}

#[test]
fn child_site_nests_under_its_note_and_preview_rows_match() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, inbox) =
        fixture.staged("Fix thing\n- child note %c\n- sibling", INBOX_FILE);
    let expected = block(&[
        &format!("- [ ] #task Fix thing {BORN}"),
        "\t- child note",
        "\t\t- pasted",
        "\t- sibling",
    ]);
    assert_eq!(inbox.trim_end(), expected);
    let item = &batch.items[0];
    assert_eq!(preview_text(item), expected);
    assert_eq!(
        preview_roles(item),
        ["parent", "authored", "clip", "authored"]
    );
    assert_eq!(item.result.sub_bullets, ["\t- child note", "\t- sibling"]);
    assert_eq!(item.clip_plans.len(), 1);
    assert_eq!(fixture.live_reads(), 1);
}

#[test]
fn moving_the_site_to_the_child_nests_it_under_the_note() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (_, parent_bytes) =
        fixture.staged("Fix thing %c\n- child note", INBOX_FILE);
    let expected_parent = block(&[
        &format!("- [ ] #task Fix thing {BORN}"),
        "\t- child note",
        "\t- pasted",
    ]);
    assert_eq!(parent_bytes.trim_end(), expected_parent);
    let mut request = fixture.request();
    request.raw_text = "Fix thing\n- child note %c".to_string();
    let public = plan_capture_batch(&request, None).expect("public plan");
    let public_inbox = public.text_files[0].updated_target.clone();
    let expected_child = block(&[
        &format!("- [ ] #task Fix thing {BORN}"),
        "\t- child note",
        "\t\t- pasted",
    ]);
    assert_eq!(public_inbox.trim_end(), expected_child);
}

#[test]
fn site_follows_its_anchors_complete_subtree() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, inbox) = fixture.staged(
        "Plan trip %c\n- book flights %c\n  - window seat\n  - aisle backup\n- reserve hotel",
        INBOX_FILE,
    );
    let expected = block(&[
        &format!("- [ ] #task Plan trip {BORN}"),
        "\t- book flights",
        "\t\t- window seat",
        "\t\t- aisle backup",
        "\t\t- pasted",
        "\t- reserve hotel",
        "\t- pasted",
    ]);
    assert_eq!(inbox.trim_end(), expected);
    assert_eq!(preview_text(&batch.items[0]), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        [
            "parent", "authored", "authored", "authored", "clip", "authored",
            "clip"
        ]
    );
    assert_eq!(batch.items[0].clip_plans.len(), 2);
    assert_eq!(fixture.live_reads(), 1, "one live read serves both sites");
}

#[test]
fn nested_sites_close_deepest_first() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (_, inbox) = fixture
        .staged("Plan trip\n- outer %c\n  - inner %c\n- next", INBOX_FILE);
    assert_eq!(
        inbox.trim_end(),
        block(&[
            &format!("- [ ] #task Plan trip {BORN}"),
            "\t- outer",
            "\t\t- inner",
            "\t\t\t- pasted",
            "\t\t- pasted",
            "\t- next",
        ])
    );
}

#[test]
fn slots_splice_in_place_at_their_own_depth() {
    let fixture = ClipFixture::new("- one\n- two", &[]);
    let (batch, inbox) = fixture.staged(
        "Plan trip\n- first\n- %c\n- middle\n  - %c\n- last",
        INBOX_FILE,
    );
    let expected = block(&[
        &format!("- [ ] #task Plan trip {BORN}"),
        "\t- first",
        "\t- one",
        "\t- two",
        "\t- middle",
        "\t\t- one",
        "\t\t- two",
        "\t- last",
    ]);
    assert_eq!(inbox.trim_end(), expected);
    assert_eq!(preview_text(&batch.items[0]), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        [
            "parent", "authored", "clip", "clip", "authored", "clip", "clip",
            "authored"
        ]
    );
    // Slots leave no empty wrapper and no authored `sub_bullets` entry.
    assert_eq!(
        batch.items[0].result.sub_bullets,
        ["\t- first", "\t- middle", "\t- last"]
    );
}

#[test]
fn new_anchors_escape_checkboxes_while_the_parent_keeps_its_bytes() {
    let fixture =
        ClipFixture::new("[ ] looks like a req\n**Future Work**", &[]);
    let (_, inbox) = fixture.staged("Plan trip\n- context %c", INBOX_FILE);
    assert_eq!(
        inbox.trim_end(),
        block(&[
            &format!("- [ ] #task Plan trip {BORN}"),
            "\t- context",
            "\t\t- \\[ ] looks like a req",
            "\t\t- __Future Work__",
        ])
    );

    let fixture = ClipFixture::new("[x] done already", &[]);
    let (_, inbox) = fixture.staged("Plan trip %c", INBOX_FILE);
    assert!(
        inbox.contains("\t- [x] done already"),
        "parent site keeps today's checkbox bytes: {inbox}"
    );
}

#[test]
fn requirement_sites_stay_below_their_requirement_and_parent_files_into_notes()
{
    // Clipboard text equal to an authored note: roles still follow rows.
    let fixture = ClipFixture::new("same words", &[]);
    let (batch, inbox) = fixture.staged(
        "Ship exporter %c\n- same words\n- [ ] Handles CRLF %c\n  - same words",
        INBOX_FILE,
    );
    let expected = block(&[
        &format!("- [ ] #task Ship exporter {BORN}"),
        "\t- [ ] Handles CRLF",
        "\t\t- same words",
        "\t\t- same words",
        "\t- **Notes**",
        "\t\t- same words",
        "\t\t- same words",
    ]);
    assert_eq!(inbox.trim_end(), expected);
    let item = &batch.items[0];
    assert_eq!(preview_text(item), expected);
    assert_eq!(
        preview_roles(item),
        [
            "parent", "authored", "authored", "clip", "managed", "authored",
            "clip"
        ]
    );
    assert_eq!(item.result.requirements.len(), 1);
    assert_eq!(item.result.requirements[0].added, 1);
    assert_eq!(item.result.requirements[0].notes_filed, 2);
}

#[test]
fn drawer_sites_become_drawer_entries() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, inbox) = fixture.staged(
        "Plan trip\n- **Future Work** %c\n  - later\n- note",
        INBOX_FILE,
    );
    let expected = block(&[
        &format!("- [ ] #task Plan trip {BORN}"),
        "\t- note",
        "\t- **Future Work**",
        "\t\t- later",
        "\t\t- pasted",
    ]);
    assert_eq!(inbox.trim_end(), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "managed", "authored", "clip"]
    );

    // A drawer holding only a clip is not empty: the parsed header
    // already carries the drawer assignment and clip site.
    let fixture = ClipFixture::new("pasted", &[]);
    let items = line_owned_items("Plan trip\n- **Future Work** %c");
    assert!(items[0].parsed.sub_bullets[0].drawer.is_some());
    assert!(items[0].parsed.sub_bullets[0].clip.is_some());
    let batch = plan_capture_batch_from_items(&fixture.request(), items)
        .expect("plan clip-only drawer");
    let inbox = batch.text_files[0].updated_target.clone();
    assert_eq!(
        inbox.trim_end(),
        block(&[
            &format!("- [ ] #task Plan trip {BORN}"),
            "\t- **Future Work**",
            "\t\t- pasted",
        ])
    );
}

#[test]
fn a_repeated_drawer_headers_site_follows_the_merged_entries() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, inbox) = fixture.staged(
        "Plan trip\n- **Future Work**\n  - a\n- note\n- **Future Work** %c\n  - b",
        INBOX_FILE,
    );
    assert_eq!(
        inbox.trim_end(),
        block(&[
            &format!("- [ ] #task Plan trip {BORN}"),
            "\t- note",
            "\t- **Future Work**",
            "\t\t- a",
            "\t\t- b",
            "\t\t- pasted",
        ])
    );
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "managed", "authored", "authored", "clip"]
    );
}

#[test]
fn parent_clip_follows_loose_note_before_drawer_and_drawer_clip_stays_nested() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, inbox) = fixture.staged(
        "Plan trip %c\n- note\n- **Future Work** %c\n  - later",
        INBOX_FILE,
    );
    let expected = block(&[
        &format!("- [ ] #task Plan trip {BORN}"),
        "\t- note",
        "\t- pasted",
        "\t- **Future Work**",
        "\t\t- later",
        "\t\t- pasted",
    ]);
    assert_eq!(inbox.trim_end(), expected);
    assert_eq!(preview_text(&batch.items[0]), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "clip", "managed", "authored", "clip"]
    );
}

#[test]
fn existing_task_notes_and_same_line_requirements_place_child_sites() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");
    let (_, work) =
        fixture.staged("@work+parent Called Morgan\n- detail %c", "work.md");
    assert_eq!(
        work.trim_end(),
        block(&[
            "- [ ] #task Parent ^parent",
            "\t- *2026-07-15 10:00* — Called Morgan",
            "\t\t- detail",
            "\t\t\t- pasted",
        ])
    );

    let fixture = ClipFixture::new("[ ] pasted", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");
    let (_, work) =
        fixture.staged("@work+parent [ ] Fix issue %c\n- detail %c", "work.md");
    assert_eq!(
        work.trim_end(),
        block(&[
            "- [ ] #task Parent ^parent",
            "\t- [ ] Fix issue [created_at:: 2026-07-15T10:00]",
            "\t\t- detail",
            "\t\t\t- \\[ ] pasted",
            "\t\t- [ ] pasted",
        ])
    );
}

#[test]
fn sites_share_one_live_read_and_one_largest_history_read() {
    let fixture = ClipFixture::new("newest", &["newest", "older", "oldest"]);
    let batch = fixture
        .plan(
            &fixture.request(),
            "First %c2\n- note %c\n\nSecond\n- detail %c3",
        )
        .expect("plan");
    assert_eq!(fixture.live_reads(), 1);
    assert_eq!(fixture.history_reads(), ["3"]);
    let first = &batch.items[0];
    let second = &batch.items[1];
    assert_eq!(
        preview_text(first),
        block(&[
            &format!("- [ ] #task First {BORN}"),
            "\t- note",
            "\t\t- newest",
            "\t- newest",
            "\t- older",
        ])
    );
    assert_eq!(
        preview_text(second),
        block(&[
            &format!("- [ ] #task Second {BORN}"),
            "\t- detail",
            "\t\t- newest",
            "\t\t- older",
            "\t\t- oldest",
        ])
    );

    // A draft with only `%c` sites never consults history.
    let fixture = ClipFixture::new("newest", &["newest"]);
    fixture
        .plan(&fixture.request(), "First %c\n- note %c")
        .expect("plan");
    assert_eq!(fixture.live_reads(), 1);
    assert!(fixture.history_reads().is_empty());
}

#[test]
fn no_clip_reports_every_site_not_read_and_refuses_a_real_capture() {
    let fixture = ClipFixture::new("pasted", &[]);
    let mut request = fixture.request();
    request.no_clip = true;
    let batch = fixture
        .plan(&request, "Plan trip %c\n- note %c3\n- %c")
        .expect("dry run");
    let plans = &batch.items[0].clip_plans;
    assert_eq!(plans.len(), 3);
    assert!(plans
        .iter()
        .all(|plan| plan.output.status == capture_clip::ClipStatus::NotRead));
    assert_eq!(
        preview_text(&batch.items[0]),
        block(&[&format!("- [ ] #task Plan trip {BORN}"), "\t- note"])
    );

    request.dry_run = false;
    let error = fixture
        .plan(&request, "Plan trip\n- note %c")
        .err()
        .expect("real no-clip refuses");
    assert_eq!(error.code.as_deref(), Some("clip_not_read"));
    assert_eq!(fixture.live_reads(), 0, "no provider ran");
}

#[test]
fn forced_clip_adds_no_parent_site_when_a_child_has_one() {
    let fixture = ClipFixture::new("pasted", &[]);
    let mut request = fixture.request();
    request.forced_clip = Some(ClipRequest::current());
    let batch = fixture
        .plan(&request, "Plan trip\n- note %c")
        .expect("plan");
    assert_eq!(batch.items[0].clip_plans.len(), 1);
    assert_eq!(
        preview_text(&batch.items[0]),
        block(&[
            &format!("- [ ] #task Plan trip {BORN}"),
            "\t- note",
            "\t\t- pasted",
        ])
    );

    let batch = fixture.plan(&request, "Plan trip\n- note").expect("plan");
    assert_eq!(batch.items[0].clip_plans.len(), 1);
    assert_eq!(
        preview_text(&batch.items[0]),
        block(&[
            &format!("- [ ] #task Plan trip {BORN}"),
            "\t- note",
            "\t- pasted",
        ])
    );
}

#[test]
fn multi_note_child_sites_place_under_their_own_note() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");
    let batch = fixture
        .plan(&fixture.request(), "@work+parent\n- first\n- second %c")
        .expect("multi-note child site places");
    assert_eq!(batch.items[0].clip_plans.len(), 1);
    assert_eq!(fixture.live_reads(), 1);
    let notes: Vec<_> = batch.items[0]
        .result
        .notes
        .iter()
        .filter(|note| !note.print_only)
        .map(|note| note.text.as_str())
        .collect();
    assert_eq!(notes, ["first", "second"]);
}

#[test]
fn committed_bytes_equal_the_joined_preview_rows() {
    let fixture = ClipFixture::new("pasted", &[]);
    let mut request = fixture.request();
    request.dry_run = false;
    let raw = "Ship exporter %c\n- [ ] Handles CRLF %c\n  - detail\n- loose";
    let mut batch = fixture.plan(&request, raw).expect("plan");
    let preview = preview_text(&batch.items[0]);
    commit_capture_batch(&mut batch, &fixture.vault).expect("commit");
    let inbox =
        fs::read_to_string(fixture.vault.join(INBOX_FILE)).expect("inbox");
    assert_eq!(inbox.trim_end(), preview);
}

#[test]
fn roles_survive_reorder_when_identical_text_moves() {
    use output::PreviewRowRole::{Authored, Clip, Managed, Parent};
    let before = block(&[
        "- [ ] #task T",
        "\t- same",
        "\t\t- same",
        "\t- [ ] req",
        "\t\t- same",
    ]);
    let after = block(&[
        "- [ ] #task T",
        "\t- [ ] req",
        "\t\t- same",
        "\t- **Notes**",
        "\t\t- same",
        "\t\t\t- same",
    ]);
    let roles = roles_after_reorder(
        &before,
        &after,
        &[Parent, Authored, Clip, Authored, Clip],
    )
    .expect("roles");
    assert_eq!(roles, [Parent, Authored, Clip, Managed, Authored, Clip]);
}

#[test]
fn section_bullets_place_child_sites() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("notes.md", "# Notes\n## Ideas\n");
    let (batch, notes) = fixture
        .staged("@notes#Ideas jot idea %c\n- angle %c\n- other", "notes.md");
    let expected = block(&[
        &format!("- jot idea {CREATED}"),
        "\t- angle",
        "\t\t- pasted",
        "\t- other",
        "\t- pasted",
    ]);
    assert!(
        notes.trim_end().ends_with(&expected),
        "section bullet block: {notes}"
    );
    assert_eq!(preview_text(&batch.items[0]), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "clip", "authored", "clip"]
    );
}

#[test]
fn pomodoro_notes_and_linked_tasks_place_child_sites() {
    let fixture = ClipFixture::new("pasted", &[]);
    let day_file = fixture.vault.join("day.md");
    fs::write(
        &day_file,
        "## Pomodoros\n\n- [ ] Current (0900-0930)\n  - existing child\n",
    )
    .expect("day file");
    let _day = crate::native::env::TestEnvGuard::set(&[(
        "BOB_DAY_FILE",
        Some(day_file.as_os_str()),
    )]);
    let (batch, day) =
        fixture.staged("remember this %n\n- context %c", "day.md");
    assert_eq!(
        day,
        concat!(
            "## Pomodoros\n\n",
            "- [ ] Current (0900-0930)\n",
            "  - existing child\n",
            "  - remember this\n",
            "    - context\n",
            "      - pasted\n",
        )
    );
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "clip"]
    );

    fixture.write_note("dev.md", "# Dev\n## Tasks\n");
    let (batch, dev) =
        fixture.staged("Linked work @dev:linked-id\n- step %c", "dev.md");
    let expected = block(&[
        &format!(
            "- [*] #task Linked work [fresh:: 2026-07-15] {BORN} ^linked-id"
        ),
        "\t- step",
        "\t\t- pasted",
    ]);
    assert_eq!(dev, format!("# Dev\n## Tasks\n\n{expected}\n"));
    assert_eq!(preview_text(&batch.items[0]), expected);
}

#[test]
fn one_site_keeps_legacy_clip_byte_identical_and_emits_clips() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, _) = fixture.staged("Fix thing %c\n- child note", INBOX_FILE);
    let item = &batch.items[0];
    let clip = item.result.clip.as_ref().expect("legacy clip");
    assert_eq!(item.result.clips.len(), 1);
    assert_eq!(&item.result.clips[0].clip, clip);
    assert_eq!(item.result.clips[0].site, 0);
    assert_eq!(
        item.result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::Task
    );
    assert_eq!(item.result.clips[0].anchor.text, "Fix thing");
    assert_eq!(item.result.clips[0].anchor.line, 1);
}

#[test]
fn many_sites_aggregate_legacy_clip_and_list_each_site() {
    let fixture = ClipFixture::new("pasted", &[]);
    let (batch, inbox) =
        fixture.staged("Plan trip %c\n- book flights %c", INBOX_FILE);
    let item = &batch.items[0];
    assert_eq!(item.result.clips.len(), 2);
    assert_eq!(item.result.clips[0].site, 0);
    assert_eq!(item.result.clips[1].site, 1);
    assert_eq!(
        item.result.clips[1].anchor.kind,
        capture_language::ClipAnchorKind::Note
    );
    let clip = item.result.clip.as_ref().expect("aggregate clip");
    let expected_lines: Vec<String> = item
        .result
        .clips
        .iter()
        .flat_map(|site| site.clip.lines.iter().cloned())
        .collect();
    assert_eq!(clip.lines, expected_lines);
    assert!(clip.entries.is_empty());
    assert!(
        inbox.contains("\t- pasted"),
        "parent and child rows both land: {inbox}"
    );
}

#[test]
fn notebook_child_sites_land_under_their_anchors() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note(
        "notes.md",
        "---\ntype: \"[[notebook]]\"\n---\n\n# Notes\n",
    );
    // Notebook claiming still resolves `%c` item-wide (grammar 40). Build
    // the plural-site item from a parent-site notebook parse plus a
    // line-owned child bullet so the writer adapter is what we test.
    let raw = "jot idea @notes %c";
    let mut request = fixture.request();
    request.raw_text = raw.to_string();
    let policy = crate::native::capture_notebooks::notebook_policy_for_draft(
        &fixture.vault,
        raw,
    );
    let mut options = CaptureParseOptions::routing_off();
    options.notebook_policy = Some(&policy);
    let mut items =
        crate::native::capture_language::parse_capture_draft_line_owned_with(
            &options, raw,
        )
        .expect("notebook line-owned parse");
    assert!(
        matches!(items[0].parsed.kind, CaptureKind::NotebookNote { .. }),
        "{:?}",
        items[0].parsed.kind
    );
    let child = line_owned_items("Fix thing\n- angle %c")
        .remove(0)
        .parsed
        .sub_bullets
        .remove(0);
    items[0].parsed.sub_bullets.push(child);
    let batch =
        plan_capture_batch_from_items(&request, items).expect("plan notebook");
    let expected = block(&[
        &format!("- jot idea {CREATED}"),
        "\t- angle",
        "\t\t- pasted",
        "\t- pasted",
    ]);
    assert_eq!(preview_text(&batch.items[0]), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "clip", "clip"]
    );
    assert_eq!(batch.items[0].result.clips.len(), 2);
    assert_eq!(
        batch.items[0].result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::Note
    );
}

#[test]
fn notebook_child_only_clip_plans_a_single_child_site() {
    // Grammar 41: a child-only notebook `%c` owns one site on the child.
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note(
        "notes.md",
        "---\ntype: \"[[notebook]]\"\n---\n\n# Notes\n",
    );
    let mut request = fixture.request();
    request.raw_text = "jot idea @notes\n- angle %c".to_string();
    let batch =
        plan_capture_batch(&request, None).expect("plan notebook child clip");
    assert_eq!(batch.items.len(), 1);
    let item = &batch.items[0];
    assert_eq!(item.result.clips.len(), 1, "only the child site plans");
    assert_eq!(item.result.clips[0].site, 1);
    assert_eq!(
        item.result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::Note
    );
    assert_eq!(item.result.clips[0].anchor.text, "angle");
    assert_eq!(preview_roles(item), ["parent", "authored", "clip"]);
    assert_eq!(
        preview_text(item),
        block(&[
            &format!("- jot idea {CREATED}"),
            "\t- angle",
            "\t\t- pasted",
        ])
    );
}

#[test]
fn fanout_clones_keep_child_clip_sites() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("alpha.md", "# Alpha\n");
    fixture.write_note("beta.md", "# Beta\n");
    let mut items = line_owned_items("Fix thing\n- child %c");
    assert_eq!(items.len(), 1);
    let mut second = items[0].clone();
    items[0].parsed.route = Some("alpha".to_string());
    items[0].fanout = Some(capture_language::FanoutContext {
        line: 1,
        position: 1,
        count: 2,
        marker: "@alpha".to_string(),
    });
    second.index = 1;
    second.parsed.route = Some("beta".to_string());
    second.fanout = Some(capture_language::FanoutContext {
        line: 1,
        position: 2,
        count: 2,
        marker: "@beta".to_string(),
    });
    items.push(second);
    let batch = plan_capture_batch_from_items(&fixture.request(), items)
        .expect("plan fan-out clones");
    assert_eq!(batch.items.len(), 2);
    for item in &batch.items {
        assert_eq!(item.result.clips.len(), 1);
        assert_eq!(item.result.clips[0].site, 1);
        assert_eq!(preview_roles(item), ["parent", "authored", "clip"]);
    }
    assert_eq!(fixture.live_reads(), 1, "clones share one live read");
}

#[test]
fn merge_in_keeps_clip_sites() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("a.md", "- [ ] #task Source ^s\n");
    let mut request = fixture.request();
    request.raw_text = "Combined %c < @a+s".to_string();
    let batch = plan_capture_batch(&request, None).expect("merge-in with clip");
    let item = &batch.items[0];
    assert!(item.result.clip.is_some(), "merge-in keeps legacy clip");
    assert_eq!(item.result.clips.len(), 1);
    assert_eq!(item.result.clips[0].site, 0);
}

#[test]
fn public_parse_keeps_child_sites_on_their_own_anchor() {
    let fixture = ClipFixture::new("pasted", &[]);
    let mut request = fixture.request();
    request.raw_text = "Fix thing\n- child note %c".to_string();
    let public = plan_capture_batch(&request, None).expect("public plan");
    assert_eq!(public.items[0].result.clips.len(), 1);
    assert_eq!(public.items[0].result.clips[0].site, 1);
    assert_eq!(
        public.items[0].result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::Note
    );
    assert_eq!(public.items[0].result.clips[0].anchor.text, "child note");
    assert_eq!(
        preview_roles(&public.items[0]),
        ["parent", "authored", "clip"]
    );
}

#[test]
fn list_items_keep_independent_clip_sites() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("dev.md", "# Dev\n");
    let items = line_owned_items("@dev\n- First %c\n- Second %c");
    assert_eq!(items.len(), 2, "list expansion keeps one item per bullet");
    let batch = plan_capture_batch_from_items(&fixture.request(), items)
        .expect("plan list clips");
    assert_eq!(batch.items.len(), 2);
    for (item, body) in batch.items.iter().zip(["First", "Second"]) {
        assert_eq!(item.result.clips.len(), 1);
        assert_eq!(item.result.clips[0].site, 0);
        assert_eq!(
            item.result.clips[0].anchor.kind,
            capture_language::ClipAnchorKind::Task
        );
        assert_eq!(item.result.clips[0].anchor.text, body);
        assert_eq!(
            &item.result.clips[0].clip,
            item.result.clip.as_ref().expect("legacy clip")
        );
        assert_eq!(preview_roles(item), ["parent", "clip"]);
    }
    assert_eq!(fixture.live_reads(), 1, "list items share one live read");
}

#[test]
fn list_child_sites_land_under_their_anchors() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("dev.md", "# Dev\n");
    let items = line_owned_items("@dev\n- First\n  - child %c\n- Second");
    assert_eq!(items.len(), 2);
    let batch = plan_capture_batch_from_items(&fixture.request(), items)
        .expect("plan list child clip");
    assert_eq!(batch.items[0].result.clips.len(), 1);
    assert_eq!(batch.items[0].result.clips[0].site, 1);
    assert_eq!(
        batch.items[0].result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::Note
    );
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "clip"]
    );
    assert!(batch.items[1].result.clips.is_empty());
    assert_eq!(fixture.live_reads(), 1);

    let mut request = fixture.request();
    request.raw_text = "@dev\n- First\n  - child %c".to_string();
    let public = plan_capture_batch(&request, None).expect("public list");
    assert_eq!(public.items[0].result.clips.len(), 1);
    assert_eq!(public.items[0].result.clips[0].site, 1);
    assert_eq!(
        preview_roles(&public.items[0]),
        ["parent", "authored", "clip"]
    );
}

#[test]
fn clipboard_notes_keep_legacy_clip_and_emit_clips() {
    let fixture = ClipFixture::new("hello", &[]);
    fixture.write_note("cash.md", "- [ ] #task Parent ^goog-exit\n");
    let mut request = fixture.request();
    request.raw_text = "@cash+goog-exit %c".to_string();
    let batch = plan_capture_batch(&request, None).expect("clipboard notes");
    let item = &batch.items[0];
    let clip = item.result.clip.as_ref().expect("legacy clip");
    assert_eq!(item.result.clips.len(), 1);
    assert_eq!(&item.result.clips[0].clip, clip);
    assert_eq!(item.result.clips[0].site, 0);
    assert_eq!(
        item.result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::ExistingTask
    );
    let cash = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("cash.md"))
        .map(|file| file.updated_target.clone())
        .expect("cash.md staged");
    assert!(
        cash.contains("- *2026-07-15 10:00* — hello"),
        "clipboard notes file as direct children: {cash}"
    );
}

#[test]
fn capture_stamps_single_existing_task_note_but_keeps_typed_text() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");

    let (batch, work) = fixture.staged("Call Alice @work+parent", "work.md");

    assert!(
        work.contains("\t- *2026-07-15 10:00* — Call Alice\n"),
        "{work}"
    );
    assert_eq!(batch.items[0].result.text, "Call Alice");
    assert_eq!(
        batch.items[0].result.task_line,
        "- *2026-07-15 10:00* — Call Alice"
    );
}

#[test]
fn capture_stamps_each_top_level_multi_note_and_leaves_nested_rows_plain() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");

    let (batch, work) = fixture
        .staged("@work+parent\n- first\n  - nested\n- second", "work.md");

    assert!(
        work.contains(
            "\t- *2026-07-15 10:00* — first\n\t\t- nested\n\t- *2026-07-15 10:00* — second\n"
        ),
        "{work}"
    );
    let notes = &batch.items[0].result.notes;
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].text, "first");
    assert_eq!(notes[0].task_line, "- *2026-07-15 10:00* — first");
    assert_eq!(notes[0].sub_bullets, ["\t- nested"]);
    assert_eq!(notes[1].task_line, "- *2026-07-15 10:00* — second");
    assert_eq!(notes[0].rows[0].role, output::PreviewRowRole::Authored);
}

#[test]
fn capture_keeps_requirements_born_with_their_task_plain() {
    let fixture = ClipFixture::new("unused", &[]);

    let (_, inbox) = fixture.staged(
        "Plan trip\n- [ ] Need a review\n  - [ ] Cover edge cases\n  - Include edge cases\n- context",
        INBOX_FILE,
    );

    assert!(
        inbox.contains(&format!("- [ ] #task Plan trip {BORN}\n")),
        "{inbox}"
    );
    assert!(inbox.contains("\t- [ ] Need a review\n"), "{inbox}");
    assert!(inbox.contains("\t\t- [ ] Cover edge cases\n"), "{inbox}");
    assert!(inbox.contains("\t\t- Include edge cases\n"), "{inbox}");
    assert!(inbox.contains("\t\t- context\n"), "{inbox}");
    assert_eq!(inbox.matches("2026-07-15T10:00").count(), 1, "{inbox}");
}

#[test]
fn capture_stamps_a_requirement_root_on_an_existing_task_and_the_following_note(
) {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");

    let (_, work) = fixture.staged(
        "@work+parent\n- [ ] Need a review\n  - [ ] Cover edge cases\n  - Include edge cases\n- context",
        "work.md",
    );

    assert!(
        work.contains(
            "\t- [ ] Need a review [created_at:: 2026-07-15T10:00]\n\t\t- [ ] Cover edge cases\n\t\t- Include edge cases\n"
        ),
        "{work}"
    );
    assert!(work.contains("\t- **Notes**\n"), "{work}");
    assert!(
        work.contains("\t\t- *2026-07-15 10:00* — context\n"),
        "{work}"
    );
}

#[test]
fn a_requirement_preview_shows_the_stamped_head_the_commit_writes() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");

    let (batch, work) = fixture
        .staged("@work+parent\n- [ ] Handles CRLF %c\n  - detail", "work.md");

    let head = "- [ ] Handles CRLF [created_at:: 2026-07-15T10:00]";
    assert_eq!(
        work.trim_end(),
        block(&[
            "- [ ] #task Parent ^parent",
            &format!("\t{head}"),
            "\t\t- detail",
            "\t\t- pasted",
        ])
    );
    let preview = batch.items[0]
        .result
        .notes
        .iter()
        .find(|note| note.print_only)
        .expect("requirement preview with clip rows");
    assert_eq!(
        preview
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>(),
        [head, "\t- detail", "\t- pasted"]
    );
}

#[test]
fn capture_preserves_backdated_note_forms_and_stamps_bold_note_text() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");

    let (_, work) = fixture.staged(
        "@work+parent\n- 2026-12-01: backdated\n- 2026-12-01 18:30: dinner",
        "work.md",
    );

    assert!(
        work.contains("\t- *2026-12-01 00:00* — backdated\n"),
        "{work}"
    );
    assert!(work.contains("\t- *2026-12-01 18:30* — dinner\n"), "{work}");
    let (_, bold_work) = fixture.staged("**Bold** @work+parent", "work.md");
    assert!(
        bold_work.contains("\t- *2026-07-15 10:00* — **Bold**\n"),
        "{bold_work}"
    );
}

#[test]
fn capture_leaves_gmail_wires_plain_and_stamps_other_notes_in_the_drawer() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note(
        "work.md",
        "- [ ] #task Parent ^parent\n  - **Future Work**\n",
    );
    let gmail_url = "https://mail.google.com/mail/u/0/#all/1a0b9eb2cc26ab96";

    let (_, work) = fixture.staged(
        concat!(
            "@work+parent\n",
            "- [[mail/dana|✉️ Dana]]\n",
            "- https://mail.google.com/mail/u/0/#all/1a0b9eb2cc26ab96\n",
            "- **Future Work**\n",
            "  - [[mail/dana|✉️ Dana]]\n",
            "  - https://mail.google.com/mail/u/0/#all/1a0b9eb2cc26ab96\n",
            "  - follow up",
        ),
        "work.md",
    );

    assert_eq!(work.matches("- [[mail/dana|✉️ Dana]]").count(), 2, "{work}");
    assert_eq!(work.matches(gmail_url).count(), 2, "{work}");
    assert!(
        work.contains("    - *2026-07-15 10:00* — follow up\n"),
        "{work}"
    );
}

#[test]
fn multi_target_task_notes_share_one_stamp() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note(
        "work.md",
        "- [ ] #task First ^first\n- [ ] #task Second ^second\n",
    );

    let batch = fixture
        .draft("@work+first @work+second Shared note")
        .expect("fan-out task note");
    let work = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work.md"))
        .map(|file| file.updated_target.as_str())
        .expect("work.md staged");

    assert_eq!(
        work.matches("*2026-07-15 10:00* — Shared note").count(),
        2,
        "{work}"
    );
    assert_eq!(batch.items[0].result.text, "Shared note");
}

#[test]
fn task_note_and_work_log_in_one_draft_share_the_write_minute() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");
    let day = fixture.vault.join("2026/20260715.md");
    fs::create_dir_all(day.parent().expect("day directory"))
        .expect("create day directory");
    fs::write(
        &day,
        "## Pomodoros\n- [ ] (**0900-0930**) Current\n  - [[work#^parent]]\n",
    )
    .expect("write day");
    let _day_env = crate::native::env::TestEnvGuard::set(&[(
        "BOB_DAY_FILE",
        Some(day.as_os_str()),
    )]);

    let batch = fixture
        .draft("@work+parent\n- first note\n- second note\n\nx * Worked today")
        .expect("note and close plans");
    let work = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work.md"))
        .map(|file| file.updated_target.as_str())
        .expect("work.md staged");
    let stamp = "*2026-07-15 10:00* — ";

    assert!(work.contains(&format!("{stamp}first note")), "{work}");
    assert!(work.contains(&format!("{stamp}second note")), "{work}");
    assert!(work.contains(&format!("{stamp}Worked today")), "{work}");
}

#[test]
fn dry_run_and_commit_write_the_same_stamped_task_note_bytes() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\n");
    let raw = "Call Alice @work+parent";

    let mut dry_request = fixture.request();
    dry_request.raw_text = raw.to_string();
    let dry = plan_capture_batch(&dry_request, None).expect("dry plan");
    let dry_bytes = dry
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work.md"))
        .expect("dry work.md")
        .updated_target
        .clone();

    let mut real_request = fixture.request();
    real_request.dry_run = false;
    real_request.raw_text = raw.to_string();
    let real = plan_capture_batch(&real_request, None).expect("real plan");
    let real_bytes = real
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work.md"))
        .expect("real work.md")
        .updated_target
        .clone();
    assert_eq!(dry_bytes, real_bytes);

    super::super::commit::write_staged_files(&real.text_files)
        .expect("write real capture");
    assert_eq!(
        fs::read_to_string(fixture.vault.join("work.md")).unwrap(),
        dry_bytes
    );
}

#[test]
fn capture_stamps_notes_in_crlf_files_without_changing_their_line_endings() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Parent ^parent\r\n");

    let (_, work) = fixture.staged("Call Alice @work+parent", "work.md");

    assert!(
        work.contains(
            "- [ ] #task Parent ^parent\r\n\t- *2026-07-15 10:00* — Call Alice\r\n"
        ),
        "{work:?}"
    );
}

#[test]
fn task_created_earlier_in_the_draft_keeps_its_note_plain() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "- [ ] #task Container ^container\n");

    let batch = fixture
        .draft("New thing @work^newt\n\nchild note @work+newt")
        .expect("create a task and add its note");
    let work = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work.md"))
        .map(|file| file.updated_target.as_str())
        .expect("work.md staged");

    assert!(work.contains("- [ ] #task New thing"), "{work}");
    assert!(work.contains("- child note\n"), "{work}");
    assert!(!work.contains("*2026-07-15 10:00* — child note"), "{work}");
}

#[test]
fn a_task_moved_earlier_in_the_draft_is_still_an_existing_task() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("source.md", "- [ ] #task Moved ^moved\n");
    fixture.write_note(
        "work.md",
        "---\ntype: \"[[area]]\"\n---\n# Work\n\n## Tasks\n",
    );

    let batch = fixture
        .draft("@source+moved > @work\n\nFollow up @work+moved")
        .expect("move existing task, then add a note");
    let work = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work.md"))
        .map(|file| file.updated_target.as_str())
        .expect("work.md staged");

    assert!(
        work.contains("\t- *2026-07-15 10:00* — Follow up\n"),
        "{work}"
    );
}

#[test]
fn a_project_note_created_earlier_in_the_draft_keeps_its_notes_plain() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note("work.md", "---\ntype: \"[[area]]\"\n---\n# Work\n");

    let batch = fixture
        .draft("Project @work^project@\n\nFirst note @work_project+prj")
        .expect("create a project note and add a note");
    let project = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work_project.md"))
        .map(|file| file.updated_target.as_str())
        .expect("project note staged");

    assert!(project.contains("- First note\n"), "{project}");
    assert!(
        !project.contains("*2026-07-15 10:00* — First note"),
        "{project}"
    );
}

#[test]
fn a_new_project_notes_own_tasks_stay_plain_while_a_moved_task_is_stamped() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note(
        "work.md",
        concat!(
            "---\ntype: \"[[area]]\"\n---\n# Work\n\n## Tasks\n\n",
            "- [ ] #task Moved [created::2026-07-01] ^moved\n",
        ),
    );

    let batch = fixture
        .draft(concat!(
            "Project @work^project@\n",
            "- Kid ^kid\n",
            "- ^moved\n\n",
            "born note @work_project+kid\n\n",
            "later note @work_project+moved",
        ))
        .expect("create a project note, then note its tasks");
    let project = batch
        .text_files
        .iter()
        .find(|file| file.target.ends_with("work_project.md"))
        .map(|file| file.updated_target.as_str())
        .expect("project note staged");

    assert!(project.contains("^kid\n\t- born note\n"), "{project}");
    assert!(
        project.contains("^moved\n\t- *2026-07-15 10:00* — later note\n"),
        "{project}"
    );
}

#[test]
fn capture_stamps_notes_in_an_existing_project_note_section() {
    let fixture = ClipFixture::new("unused", &[]);
    fixture.write_note(
        "work_project.md",
        concat!(
            "---\n",
            "parent: \"[[work]]\"\n",
            "template: \"[[new_project]]\"\n",
            "type: \"[[project]]\"\n",
            "status: wip\n",
            "created: 2026-07-15T10:00:00-0400\n",
            "---\n\n",
            "- [ ] #task #prj Project #hide ^prj\n\n",
            "## Notes\n\n",
            "## Tasks\n\n",
            "- [ ] #task Existing task [created::2026-07-15] ^child\n",
        ),
    );

    let (_, project) = fixture.staged(
        "@work_project+prj#notes\n- Existing note",
        "work_project.md",
    );

    assert!(
        project.contains("## Notes\n\n- *2026-07-15 10:00* — Existing note\n"),
        "{project}"
    );
}

#[test]
fn notebook_sub_note_child_sites_land_under_their_anchors() {
    let fixture = ClipFixture::new("pasted", &[]);
    fixture.write_note(
        "notes.md",
        "---\ntype: \"[[notebook]]\"\n---\n\n# Notes\n\n- parent idea [created::2026-07-15] ^parent\n",
    );
    let raw = "jot idea @notes+parent %c";
    let mut request = fixture.request();
    request.raw_text = raw.to_string();
    let policy = crate::native::capture_notebooks::notebook_policy_for_draft(
        &fixture.vault,
        raw,
    );
    let mut options = CaptureParseOptions::routing_off();
    options.notebook_policy = Some(&policy);
    let mut items =
        crate::native::capture_language::parse_capture_draft_line_owned_with(
            &options, raw,
        )
        .expect("notebook sub-note line-owned parse");
    assert!(
        matches!(items[0].parsed.kind, CaptureKind::NotebookSubNote { .. }),
        "{:?}",
        items[0].parsed.kind
    );
    let child = line_owned_items("Fix thing\n- angle %c")
        .remove(0)
        .parsed
        .sub_bullets
        .remove(0);
    items[0].parsed.sub_bullets.push(child);
    let batch = plan_capture_batch_from_items(&request, items)
        .expect("plan notebook sub-note");
    let expected = block(&[
        "\t- jot idea",
        "\t\t- angle",
        "\t\t\t- pasted",
        "\t\t- pasted",
    ]);
    assert_eq!(preview_text(&batch.items[0]), expected);
    assert_eq!(
        preview_roles(&batch.items[0]),
        ["parent", "authored", "clip", "clip"]
    );
    assert_eq!(batch.items[0].result.clips.len(), 2);
    assert_eq!(
        batch.items[0].result.clips[0].anchor.kind,
        capture_language::ClipAnchorKind::Note
    );
}
