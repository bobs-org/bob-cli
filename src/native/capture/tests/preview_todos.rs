//! TODO marks and pills on the task text a capture shows.
//!
//! Each case previews a draft, writes it, and compares every mark and pill
//! with the detector's own records of the note that was written.
use super::{
    sase_blocks::{make_request, TASKS_PLUGIN_DATA_JSON},
    *,
};
use crate::native::{
    capture::request_context::RequestScope, env::TestEnvGuard,
    markdown::test_structure_passes, note_tasks, task_todos,
};
use serde_json::{json, Value};
use std::ffi::OsStr;

const CONFIG: &str = concat!(
    "agent:\n  name_env:\n    - BOB_TEST_AGENT_NAME\n",
    "themes:\n  BUILD: yellow\n",
);
const AREA: &str = "---\ntype: \"[[area]]\"\n---\n## Tasks\n";

struct Fixture {
    vault: PathBuf,
    _env: TestEnvGuard,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new(notes: &[(&str, &str)]) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let vault = temp.path().join("vault");
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            fs::write(path, text).expect("write");
        };
        let plugin = ".obsidian/plugins/obsidian-tasks-plugin/data.json";
        write(vault.join(plugin), TASKS_PLUGIN_DATA_JSON);
        let day = vault.join("2026/20261222.md");
        write(day.clone(), "## Pomodoros\n- [ ] () — WORK\n");
        for (note, text) in notes {
            write(vault.join(note), text);
        }
        let config = temp.path().join("config.yml");
        write(config.clone(), CONFIG);
        let clip = temp.path().join("clip");
        write(clip.clone(), "TODO: from the clip\n");
        let clip = format!("cat {}", clip.display());
        let state = temp.path().join("state");
        let env = TestEnvGuard::set(&[
            ("XDG_STATE_HOME", Some(state.as_os_str())),
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", Some(day.as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-12-22 10:00:00"))),
            ("TZ", Some(OsStr::new("UTC0"))),
            ("BOB_TEST_AGENT_NAME", None),
            ("HOSTNAME", Some(OsStr::new("apollo"))),
            ("BOB_CLIPBOARD_CMD", Some(OsStr::new(&clip))),
        ]);
        Self {
            vault,
            _env: env,
            _temp: temp,
        }
    }

    fn request(&self, draft: &str, dry_run: bool) -> CaptureRequest {
        CaptureRequest {
            no_clip: false,
            ..make_request(&self.vault, draft, dry_run)
        }
    }

    fn run(&self, draft: &str, dry_run: bool) -> Value {
        let result = capture_with_sase_blocks(self.request(draft, dry_run))
            .unwrap_or_else(|error| panic!("{draft}: {error:?}"));
        serde_json::to_value(result).expect("capture JSON")
    }

    fn read(&self, note: &str) -> String {
        fs::read_to_string(self.vault.join(note)).expect("read note")
    }

    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut folders = vec![self.vault.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).expect("read folder") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = fs::read(&path).expect("read file");
                    files.insert(path, bytes);
                }
            }
        }
        files
    }

    /// Preview `draft`, write it, and check both. Returns what is marked, one
    /// line per row: `i0.1` is row 1 of item 0 and `b0.1` that of card 0.
    fn marks(&self, draft: &str) -> Vec<String> {
        self.capture(draft).1
    }

    /// [`marks`](Self::marks), and the JSON of the preview.
    fn capture(&self, draft: &str) -> (Value, Vec<String>) {
        let before = self.files();
        let preview = self.run(draft, true);
        assert_eq!(self.files(), before, "{draft}: a preview wrote");
        let written = self.run(draft, false);
        let marked = self.check(&preview);
        assert_eq!(marked, self.check(&written), "{draft}");
        for field in ["preview_rows", "task_line_todo_marks", "todo"] {
            assert_eq!(preview[field], written[field], "{draft}: {field}");
            if let Some(first) = preview["captures"].get(0) {
                assert_eq!(preview[field], first[field], "{draft}: {field}");
            }
        }
        assert_eq!(preview["task_blocks"], written["task_blocks"], "{draft}");
        (preview, marked)
    }

    /// Compare every annotation in `json` with the notes on disk.
    fn check(&self, json: &Value) -> Vec<String> {
        let mut marked = Vec::new();
        // Where a card shows a task: its note and 0-based line.
        let mut carded = Vec::new();
        for (at, block) in list(&json["task_blocks"]).iter().enumerate() {
            let note = text(block, "relative_target");
            let truth = Truth::read(&self.read(note));
            let mut line = block["line"].as_u64().expect("line") as usize - 1;
            for (row_at, row) in list(&block["lines"]).iter().enumerate() {
                if row["change"] == "removed" {
                    assert!(row.get("todo_marks").is_none(), "{row}");
                    assert!(row.get("todo").is_none(), "{row}");
                    continue;
                }
                assert_eq!(text(row, "text"), truth.lines[line], "{row}");
                assert_eq!(row["todo_marks"], truth.marks(line), "{row}");
                assert_eq!(row["todo"], truth.pill(line), "{row}");
                carded.push((note.to_owned(), line));
                describe(&mut marked, format!("b{at}.{row_at}"), row);
                line += 1;
            }
        }
        let items = match list(&json["captures"]) {
            [] => std::slice::from_ref(json),
            items => items,
        };
        for (at, item) in items.iter().enumerate() {
            self.check_item(item, &carded);
            for (row_at, row) in list(&item["preview_rows"]).iter().enumerate()
            {
                describe(&mut marked, format!("i{at}.{row_at}"), row);
            }
            let title = json!({
                "text": item["task_line"],
                "todo_marks": item["task_line_todo_marks"],
                "todo": item["todo"],
            });
            describe(&mut marked, format!("i{at}"), &title);
        }
        marked
    }

    fn check_item(&self, item: &Value, carded: &[(String, usize)]) {
        let rows = list(&item["preview_rows"]);
        let annotated = |row: &Value| {
            row.get("todo_marks").is_some() || row.get("todo").is_some()
        };
        let note = text(item, "relative_target");
        if !self.vault.join(note).is_file() {
            assert!(!rows.iter().any(annotated), "{item}");
            return;
        }
        let truth = Truth::read(&self.read(note));
        let shown: Vec<&str> = match rows {
            [] => vec![text(item, "task_line")],
            rows => rows.iter().map(|row| text(row, "text")).collect(),
        };
        let first = truth.lines.iter().position(|line| line == shown[0]);
        let Some(first) = first else {
            assert!(!rows.iter().any(annotated), "{item}");
            return;
        };
        let pill = |line: usize| {
            let place = (note.to_owned(), line);
            Some(truth.pill(line))
                .filter(|_| !carded.contains(&place))
                .unwrap_or_default()
        };
        if rows.is_empty() {
            if item.get("task_line_todo_marks").is_some() {
                let marks = &item["task_line_todo_marks"];
                assert_eq!(*marks, truth.marks(first), "{item}");
            }
            if item.get("todo").is_some() {
                assert_eq!(item["todo"], pill(first), "{item}");
            }
            return;
        }
        assert!(item.get("task_line_todo_marks").is_none(), "{item}");
        assert!(item.get("todo").is_none(), "{item}");
        let whole = truth.lines[first..].iter().take(rows.len()).eq(&shown);
        for (at, row) in rows.iter().enumerate() {
            if whole && truth.is_task(first) {
                assert_eq!(row["todo_marks"], truth.marks(first + at), "{row}");
                assert_eq!(row["todo"], pill(first + at), "{row}");
            } else if annotated(row) {
                let mut same = (first..truth.lines.len())
                    .filter(|line| truth.lines[*line] == shown[at]);
                assert!(
                    same.any(|line| row["todo_marks"] == truth.marks(line)
                        && row["todo"] == pill(line)),
                    "{row}"
                );
            }
        }
    }

    /// The notes whose TODOs one preview reads.
    fn reads(&self, draft: &str) -> Vec<String> {
        self.work(draft).todo_reads
    }

    fn work(&self, draft: &str) -> Work {
        let _scope = RequestScope::enter();
        let request = self.request(draft, true);
        let before = test_structure_passes();
        let batch = plan_capture_batch_with_sase_blocks(&request, None)
            .unwrap_or_else(|error| panic!("{draft}: {error:?}"));
        let passes = test_structure_passes() - before;
        let relative = |notes: &[PathBuf]| {
            let mut notes: Vec<String> = notes
                .iter()
                .map(|note| {
                    let note = note.strip_prefix(&self.vault);
                    note.expect("a vault note").display().to_string()
                })
                .collect();
            notes.sort();
            notes
        };
        Work {
            passes,
            opens: relative(&batch.note_opens),
            snapshot_reads: batch.snapshot_read_counts.values().sum(),
            todo_reads: relative(&batch.todo_reads),
        }
    }
}

/// What planning one preview read.
#[derive(Debug, PartialEq, Eq)]
struct Work {
    /// How often it took any text apart into its Markdown structure.
    passes: usize,
    /// The notes the planner opened, one entry per read.
    opens: Vec<String>,
    /// The files the relation and dependency pass opened.
    snapshot_reads: usize,
    /// The notes whose TODOs it read, one entry per read.
    todo_reads: Vec<String>,
}

/// What the detector says about a note on disk.
struct Truth {
    lines: Vec<String>,
    tasks: Vec<task_todos::TaskTodos>,
    /// 0-based lines of the tasks tagged `#agent`.
    armed: Vec<usize>,
    every_task: Vec<usize>,
}

impl Truth {
    fn read(contents: &str) -> Self {
        let mut settings =
            crate::native::task_status_hooks::parse_tasks_settings(
                Path::new("/no-bob-vault"),
                None,
            );
        settings.global_filter = "#task".to_owned();
        let lines: Vec<String> = contents.lines().map(str::to_owned).collect();
        let scan = note_tasks::scan(contents, &settings);
        let every_task: Vec<usize> =
            scan.tasks().iter().map(|task| task.line_index).collect();
        let armed = every_task
            .iter()
            .copied()
            .filter(|line| lines[*line].contains("#agent"))
            .collect();
        Self {
            tasks: task_todos::note_todos(contents, &settings),
            lines,
            armed,
            every_task,
        }
    }

    fn is_task(&self, line: usize) -> bool {
        self.every_task.contains(&line)
    }

    fn marks(&self, line: usize) -> Value {
        let mut marks = Vec::new();
        for task in &self.tasks {
            for (items, faded) in [(&task.items, false), (&task.faded, true)] {
                for item in items.iter().filter(|item| item.line_index == line)
                {
                    let pair = |span: &std::ops::Range<usize>| {
                        json!([span.start, span.end])
                    };
                    let bodies: Vec<_> =
                        item.paint_spans.iter().map(pair).collect();
                    let mut mark = json!({
                        "header_range": pair(&item.header_span),
                        "body_ranges": bodies,
                    });
                    if faded {
                        mark["faded"] = true.into();
                    }
                    marks.push(mark);
                }
            }
        }
        // A line without marks has no field at all.
        if marks.is_empty() {
            Value::Null
        } else {
            marks.into()
        }
    }

    fn pill(&self, line: usize) -> Value {
        let task = self.tasks.iter().find(|task| task.line_index == line);
        match task.map_or(0, |task| task.items.len()) {
            0 => Value::Null,
            count => {
                json!({"count": count, "armed": self.armed.contains(&line)})
            }
        }
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("no {field}: {value}"))
}

/// Add `row` to `marked` when it has annotations: the marked words, `~` for
/// faded ones, then the pill, with `!` when it is armed.
fn describe(marked: &mut Vec<String>, place: String, row: &Value) {
    let shown = text(row, "text");
    let cut = |range: &Value| {
        let at = |end: usize| range[end].as_u64().expect("offset") as usize;
        &shown[at(0)..at(1)]
    };
    let mut line = place.clone();
    for mark in list(&row["todo_marks"]) {
        line += if mark["faded"] == true { " ~" } else { " " };
        line += cut(&mark["header_range"]);
        for body in list(&mark["body_ranges"]) {
            line += &format!(" <{}>", cut(body));
        }
    }
    if row["todo"].is_object() {
        let armed = if row["todo"]["armed"] == true {
            "!"
        } else {
            ""
        };
        line += &format!(" ({}{armed})", row["todo"]["count"]);
    }
    if line != place {
        marked.push(line);
    }
}

#[test]
fn a_new_task_without_an_id_or_a_card_is_marked() {
    let fx = Fixture::new(&[("work.md", AREA)]);
    let (json, marked) =
        fx.capture("Ship it @work\n- TODO: pick a host\n- no marker");
    assert_eq!(marked, ["i0.0 (1)", "i0.1 TODO: <pick a host>"]);
    assert!(json.get("task_blocks").is_none(), "{json}");
    assert!(!fx.read("work.md").contains('^'));
    // The marks point into the row as shown, tab and bullet included.
    assert_eq!(
        json["preview_rows"][1]["todo_marks"],
        json!([{"header_range": [3, 8], "body_ranges": [[9, 20]]}])
    );
    assert_eq!(
        json["preview_rows"][0]["todo"],
        json!({"count": 1, "armed": false})
    );
}

#[test]
fn every_kind_of_new_task_is_marked() {
    for draft in [
        "TODO(bryan): name it @work",
        "#BUILD TODO(bryan): name it @work",
        "TODO(bryan): name it @work^ship",
        "TODO(bryan): name it @work:ship",
        "TODO(bryan): name it @fresh",
        "TODO(bryan): name it",
    ] {
        let fx = Fixture::new(&[("work.md", AREA)]);
        let marked = fx.marks(draft);
        assert_eq!(marked.len(), 1, "{draft}: {marked:?}");
        assert_eq!(marked[0], "i0.0 TODO(bryan): <name it> (1)", "{draft}");
    }
}

#[test]
fn a_marker_in_a_child_a_requirement_or_a_recipe_counts() {
    let fx = Fixture::new(&[("work.md", AREA)]);
    let marked = fx.marks(concat!(
        "Ship it @work\n- a plain note\n  - TODO: deep é one\n",
        "- [ ] TODO: a requirement",
    ));
    assert_eq!(marked[0], "i0.0 (2)", "{marked:?}");
    assert!(marked[1..].iter().any(|row| row.ends_with("<deep é one>")));
    assert!(marked[1..]
        .iter()
        .any(|row| row.ends_with("<a requirement>")));

    let fx = Fixture::new(&[("work.md", AREA)]);
    let marked = fx.marks("Ship it @work\n```sase\nTODO: say what\n```");
    assert_eq!(marked, ["i0.0 (1)", "i0.2 TODO: <say what>"]);
}

#[test]
fn clipboard_lines_are_marked_where_they_land() {
    let fx = Fixture::new(&[("work.md", AREA)]);
    let marked = fx.marks("Ship that @work %c");
    assert_eq!(marked, ["i0.0 (1)", "i0.1 TODO: <from the clip>"]);

    let ship = format!("{AREA}- [ ] #task Ship ^ship\n");
    let fx = Fixture::new(&[("work.md", &ship)]);
    let marked = fx.marks("@work+ship\n- %c");
    assert_eq!(marked, ["b0.0 (1)", "b0.1 TODO: <from the clip>"]);
}

#[test]
fn an_agent_tag_arms_the_pill() {
    let fx = Fixture::new(&[("work.md", AREA), ("host.md", "# Host\n")]);
    let draft = "Ship 🚀 TODO: pick [[host]] @work %o:agent\n- [ ] TODO";
    let json = fx.run(draft, true);
    let rows = &json["preview_rows"];
    assert_eq!(
        rows[0]["todo"],
        json!({"count": 2, "armed": true}),
        "{json}"
    );
    // A write would ask first, so check the same text without the tag.
    let marked = fx.marks(&draft.replace(" %o:agent", ""));
    assert_eq!(marked, ["i0.0 TODO: <pick> (2)", "i0.1 TODO"]);
}

#[test]
fn a_comment_around_the_task_decides_what_counts() {
    // An open comment above hides the TODO of the new task.
    let hidden = "---\ntype: \"[[area]]\"\n---\n%%\n## Tasks\n";
    let fx_hidden = |draft: &str| {
        let fx = Fixture::new(&[("work.md", hidden)]);
        fx.marks(draft)
    };
    assert_eq!(fx_hidden("Ship it @work\n- TODO: hidden"), [""; 0]);
    // Its own `%%` closes that comment, so what follows counts. Read alone,
    // the block would open one there and hide it.
    let marked = fx_hidden("Ship it @work\n- TODO: hidden %% TODO: seen");
    assert_eq!(marked, ["i0.0 (1)", "i0.1 TODO: <seen>"]);
    // Later items move an ID-less task, and its line is followed.
    let marked = fx_hidden(concat!(
        "Ship it @work\n- TODO: hidden %% TODO: seen\n\n",
        "Second @work\n- TODO: also seen",
    ));
    assert_eq!(
        marked,
        [
            "i0.0 (1)",
            "i0.1 TODO: <seen>",
            "i1.0 (1)",
            "i1.1 TODO: <also seen>"
        ]
    );
}

#[test]
fn a_card_marks_the_final_lines_only() {
    let work = format!(
        "{AREA}- [ ] #task Ship ^ship\n\t```sase\n\tTODO: same\n\tgone \
         TODO: old\n\tTODO: same\n\t```\n\t- TODO: hidden by a fold\n"
    );
    let fx = Fixture::new(&[("work.md", &work)]);
    let (json, marked) =
        fx.capture("@work+ship\n```sase\nTODO: same\nTODO: same\n```");
    let same = marked.iter().filter(|row| row.ends_with("TODO: <same>"));
    assert_eq!(same.count(), 2, "{marked:?}");
    assert_eq!(marked[0], "b0.0 (3)");
    assert!(marked.last().is_some_and(|row| row.contains("by a fold")));
    let removed: Vec<_> = list(&json["task_blocks"][0]["lines"])
        .iter()
        .filter(|row| row["change"] == "removed")
        .collect();
    assert!(!removed.is_empty(), "{json}");
}

#[test]
fn a_long_unchanged_run_keeps_its_marks() {
    let notes: String = (0..40)
        .map(|at| format!("\t- TODO: step {at}\n\t- plain {at}\n"))
        .collect();
    let work = format!("{AREA}- [ ] #task Ship ^ship\n{notes}");
    let fx = Fixture::new(&[("work.md", &work)]);
    let marked = fx.marks("@work+ship\n- one more");
    assert_eq!(marked[0], "b0.0 (40)");
    assert_eq!(marked.len(), 41);
}

#[test]
fn nested_tasks_keep_their_own_pills() {
    let work = format!(
        "{AREA}- [ ] #task Outer ^outer\n\t- TODO: mine\n\
         \t- [ ] #task Inner ^inner\n\t\t- TODO: its\n\t\t- TODO: too\n"
    );
    let fx = Fixture::new(&[("work.md", &work)]);
    let marked = fx.marks("@work+outer\n- a note");
    assert!(marked.contains(&"b0.0 (1)".to_owned()), "{marked:?}");
    let inner = marked.iter().filter(|row| row.ends_with(" (2)"));
    assert_eq!(inner.count(), 1, "{marked:?}");
}

#[test]
fn a_moved_task_is_marked_where_it_lands() {
    let work = format!("{AREA}- [ ] #task Ship ^ship\n\t- TODO: pick a host\n");
    let fx = Fixture::new(&[("work.md", &work), ("job.md", AREA)]);
    let (json, marked) = fx.capture("@work+ship > @job");
    assert_eq!(marked, ["b0.0 (1)", "b0.1 TODO: <pick a host>"], "{json}");
    assert_eq!(json["task_blocks"][0]["relative_target"], "job.md");
}

#[test]
fn a_closed_task_has_faded_marks_and_no_pill() {
    let work = format!("{AREA}- [ ] #task Ship ^ship\n\t- TODO: pick a host\n");
    let fx = Fixture::new(&[("work.md", &work)]);
    assert_eq!(fx.marks("!work:ship"), ["b0.1 ~TODO: <pick a host>"]);
}

#[test]
fn a_new_project_marks_its_own_headline() {
    let home = "---\ntype: \"[[area]]\"\n---\n## Tasks\n";
    let fx = Fixture::new(&[("home.md", home)]);
    let (json, marked) = fx.capture("TODO: launch it @home^launch@");
    assert_eq!(marked, ["i0 TODO: <launch it #hide> (1)"], "{json}");
    assert!(json.get("preview_rows").is_none(), "{json}");
    assert_eq!(json["todo"], json!({"count": 1, "armed": false}));

    // A row of the project is a task of its own.
    let fx = Fixture::new(&[("home.md", home)]);
    let (json, marked) = fx.capture("Launch it @home^launch@\n- TODO: a row");
    assert!(json.get("todo").is_none(), "{marked:?} {json}");
}

#[test]
fn a_later_item_can_add_the_only_todo() {
    let fx = Fixture::new(&[("work.md", AREA)]);
    let (json, marked) =
        fx.capture("Ship it @work^ship\n\nTODO: pick a host @work+ship");
    let pills = marked.iter().filter(|row| row.ends_with("(1)"));
    assert_eq!(pills.count(), 1, "{marked:?} {json}");
}

#[test]
fn tasks_that_wait_for_each_other_keep_one_count_each() {
    // The first task gets an ID and a BLOCKS row after it was written.
    let fx = Fixture::new(&[("work.md", AREA)]);
    let (json, marked) =
        fx.capture("TODO: first @work\n\nTODO: second @work &-");
    for title in ["<first>", "<second>"] {
        let counted =
            |row: &&String| row.contains(title) && row.ends_with(" (1)");
        let counts = marked.iter().filter(counted);
        assert_eq!(counts.count(), 1, "{title}: {marked:?} {json}");
    }
}

#[test]
fn a_created_merge_target_is_marked() {
    let work = format!("{AREA}- [ ] #task Ship ^ship\n\t- TODO: pick a host\n");
    let fx = Fixture::new(&[("work.md", &work)]);
    let (json, marked) = fx.capture("New outcome @work^great < @work+ship");
    let pills = marked.iter().filter(|row| row.ends_with("(1)"));
    assert_eq!(pills.count(), 1, "{marked:?} {json}");
    let marks = marked.iter().filter(|row| row.contains("<pick a host>"));
    assert!(marks.count() >= 1, "{marked:?} {json}");
}

#[test]
fn text_without_a_todo_adds_no_field() {
    let work = format!(
        "{AREA}- [ ] #task Ship ^ship\n- [ ] #task Else ^else\n\
         \t- TODO: elsewhere\n"
    );
    for draft in [
        "Ship it @work\n- a note",
        "@work+ship\n- a note",
        "Ship it @work^new\n- `TODO: code`",
        "Launch it @work^launch@",
        "a TODO and a todo: here @work",
    ] {
        let fx = Fixture::new(&[("work.md", &work)]);
        let (json, marked) = fx.capture(draft);
        assert_eq!(marked, [""; 0], "{draft}");
        for field in ["\"todo\"", "\"todo_marks\"", "task_line_todo_marks"] {
            assert!(!json.to_string().contains(field), "{draft}: {json}");
        }
    }
}

#[test]
fn each_note_is_read_at_most_once() {
    let tasks: String = (0..60)
        .map(|at| format!("- [ ] #task Task {at} ^t{at}\n\t- TODO: {at}\n"))
        .collect();
    let work = format!("{AREA}{tasks}");
    let targets: Vec<String> =
        (0..60).map(|at| format!("@work+t{at}")).collect();
    let many = format!("{}\n- TODO: one more", targets.join(" "));
    let fx = Fixture::new(&[("work.md", &work), ("job.md", AREA)]);
    assert_eq!(fx.reads(&many), ["work.md"]);
    // New tasks beside a card reuse that card's reading.
    let mixed = "@work+t1\n- TODO: more\n\nNew one @work\n- TODO: x\n\n\
                 Another @job\n- TODO: y\n\nThird @job^third\n- TODO: z";
    assert_eq!(fx.reads(mixed), ["job.md", "work.md"]);
    // A note full of TODOs costs nothing while none of them is shown.
    assert_eq!(fx.reads("New one @work\n- a note"), [""; 0]);
    assert_eq!(fx.reads("New one @job"), [""; 0]);

    let marked = fx.marks(&many);
    let pills = marked.iter().filter(|row| row.ends_with(" (2)"));
    assert_eq!(pills.count(), 60);
}

#[test]
fn an_edit_costs_the_same_reads_however_many_siblings_it_has() {
    let work = |siblings: usize| {
        let rows: String = (0..siblings)
            .map(|at| {
                format!(
                    "- [ ] #task Sibling {at} ^s{at}\n\t- TODO: {at}\n\
                     \t- [ ] a requirement\n\t- **Notes**\n\t\t- a note\n"
                )
            })
            .collect();
        let note = format!("{AREA}- [ ] #task Ship ^ship\n{rows}");
        let fx = Fixture::new(&[("work.md", &note)]);
        fx.work("@work+ship\n- TODO: verify")
    };
    let few = work(5);
    assert_eq!(few, work(80));
    assert_eq!(few.opens, ["work.md"]);
    assert_eq!(few.todo_reads, ["work.md"]);
}

#[test]
fn marking_many_new_tasks_adds_one_reading_of_their_note() {
    let work = |word: &str, target: &dyn Fn(usize) -> String, count: usize| {
        let items: Vec<String> = (0..count)
            .map(|at| format!("New {at} {}\n- {word}: {at}", target(at)))
            .collect();
        let fx = Fixture::new(&[("work.md", AREA)]);
        fx.work(&items.join("\n\n"))
    };
    let named = |at: usize| format!("@work^n{at}");
    let unnamed = |_: usize| "@work".to_owned();
    for target in [&named as &dyn Fn(usize) -> String, &unnamed] {
        let extra = |count: usize| {
            let (marked, plain) =
                (work("TODO", target, count), work("TADO", target, count));
            assert_eq!(marked.opens, ["work.md"]);
            assert_eq!(marked.opens, plain.opens);
            assert_eq!(marked.snapshot_reads, plain.snapshot_reads);
            assert_eq!(marked.todo_reads, ["work.md"]);
            assert_eq!(plain.todo_reads, [""; 0]);
            marked.passes - plain.passes
        };
        assert_eq!(extra(2), extra(24));
        assert!(extra(24) <= 2, "{}", extra(24));
    }
}

#[test]
fn line_endings_and_equal_lines_move_no_marks() {
    let edit = "Ship it @work\n- TODO: same\n- TODO: same\n\n\
                Ship more @work\n- TODO: same\n\n@work+old\n- TODO: same";
    let old = "- [ ] #task Old ^old\n\t- TODO: same\n\t- TODO: same";
    let expected = |fx: &Fixture| {
        let marked = fx.marks(edit);
        let pills: Vec<_> =
            marked.iter().filter(|row| row.ends_with(')')).collect();
        assert_eq!(pills, ["b0.0 (3)", "i0.0 (2)", "i1.0 (1)"], "{marked:?}");
        let marks = marked.iter().filter(|row| row.ends_with("TODO: <same>"));
        assert_eq!(marks.count(), 6, "{marked:?}");
    };
    let lf = format!("{AREA}{old}");
    for note in [
        lf.clone(),
        format!("{lf}\n"),
        lf.replace('\n', "\r\n"),
        format!("{lf}\n").replace('\n', "\r\n"),
    ] {
        expected(&Fixture::new(&[("work.md", &note)]));
    }
    // Two tasks that are equal down to the title keep their own counts.
    let fx = Fixture::new(&[("work.md", &lf)]);
    let twins =
        "Ship it @work\n- TODO: a\n- TODO: b\n\nShip it @work\n- TODO: a";
    let json = fx.run(twins, true);
    let mut marked = Vec::new();
    for (at, item) in list(&json["captures"]).iter().enumerate() {
        for (row_at, row) in list(&item["preview_rows"]).iter().enumerate() {
            describe(&mut marked, format!("i{at}.{row_at}"), row);
        }
    }
    assert_eq!(
        marked,
        [
            "i0.0 (2)",
            "i0.1 TODO: <a>",
            "i0.2 TODO: <b>",
            "i1.0 (1)",
            "i1.1 TODO: <a>",
        ]
    );
    // Under an open comment, only the task that closes it can count.
    let hidden = format!("%%\n{lf}");
    let fx = Fixture::new(&[("work.md", &hidden)]);
    assert_eq!(fx.marks("Ship it @work\n- TODO: same"), [""; 0]);
}

#[test]
fn a_moved_task_takes_the_marks_of_a_later_edit() {
    let work = format!(
        "{AREA}- [ ] #task Else ^else\n- [ ] #task Ship ^ship\n\
         \t- TODO: pick a host\n"
    );
    let fx = Fixture::new(&[("work.md", &work), ("job.md", AREA)]);
    let (json, marked) = fx.capture(
        "New one @job\n- TODO: first\n\n@work+ship > @job\n\n\
         @job+ship\n- TODO: and a day",
    );
    let block = &json["task_blocks"][0];
    assert_eq!(block["relative_target"], "job.md", "{json}");
    assert_eq!(block["moved_from"]["relative_target"], "work.md", "{json}");
    assert_eq!(
        marked,
        [
            "b0.0 (2)",
            "b0.1 TODO: <pick a host>",
            "b0.2 TODO: <and a day>",
            "i0.0 (1)",
            "i0.1 TODO: <first>",
        ]
    );
}

#[test]
fn a_task_that_moves_into_a_notebook_fades_where_it_was() {
    let work = format!("{AREA}- [ ] #task Ship ^ship\n\t- TODO: pick a host\n");
    let ideas = "---\ntype: \"[[notebook]]\"\n---\n\n# Notes\n";
    let fx = Fixture::new(&[("work.md", &work), ("ideas.md", ideas)]);
    let (json, marked) = fx.capture("@work+ship > @ideas");
    // The closed source keeps its marker, faded. A notebook holds no tasks,
    // so the text it gained is plain.
    assert_eq!(marked, ["b0.3 ~TODO: <pick a host>"], "{json}");
    assert!(fx.read("ideas.md").contains("TODO: pick a host"), "{json}");
    let sections = json["section_blocks"].to_string();
    assert!(sections.contains("TODO: pick a host"), "{json}");
    assert!(!sections.contains("todo"), "{sections}");
}

#[test]
fn a_described_relation_changes_no_count() {
    let work = format!("{AREA}- [ ] #task Host ^host\n\t- TODO: its own\n");
    let sentence = "TODO: words about the label.";
    let journal = json!({
        "v": 1, "ts": "2026-12-22T09:00:00+00:00", "host": "apollo",
        "kind": "relation_label.describe", "key": "part of",
        "name": "part of", "description": sentence, "via": "test",
    });
    let fx = Fixture::new(&[
        ("work.md", &work),
        (".bob/relations/apollo.jsonl", &format!("{journal}\n")),
    ]);
    let (json, marked) =
        fx.capture("Ship it @work ~work:host|\"part of\"\n- TODO: pick a day");
    let update = &json["relation_updates"][0];
    assert_eq!(update["label_description"], sentence, "{json}");
    assert_eq!(marked, ["i0.0 (1)", "i0.1 TODO: <pick a day>"], "{json}");
}

#[test]
fn bobs_warning_rows_never_count() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/task_todos/vectors.json"
    ))
    .expect("vectors.json parses");
    let case = list(&vectors["cases"])
        .iter()
        .find(|case| case["id"] == "TT41")
        .expect("the shared Keep warning case");
    let lines: Vec<&str> = list(&case["source_lines"])
        .iter()
        .map(|line| line.as_str().expect("line"))
        .collect();
    let fx =
        Fixture::new(&[("work.md", &format!("{AREA}{}\n", lines.join("\n")))]);
    let marked = fx.marks("@work+fix\n- a note");
    assert_eq!(marked, ["b0.0 (1)", "b0.4 TODO: <mine>"]);

    for marker in ["⚠️ AGENT:", "⚠️ **GMAIL ROUTE:**", "⚠️ **KEEP ROUTE:**"]
    {
        let work = format!(
            "{AREA}- [ ] #task Ship ^ship\n\t- {marker} TODO: Bob's words\n\
             \t\t- TODO: under them\n\t- TODO: mine\n"
        );
        let fx = Fixture::new(&[("work.md", &work)]);
        let marked = fx.marks("@work+ship\n- TODO: one more");
        assert_eq!(
            marked,
            ["b0.0 (2)", "b0.3 TODO: <mine>", "b0.4 TODO: <one more>"],
            "{marker}"
        );
    }
}
