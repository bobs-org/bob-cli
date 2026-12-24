//! TODO marks and pills in the agenda payload.

use std::path::Path;

use serde_json::{json, Value};

use super::{
    super::capture_pomodoros::{next_future_pomodoro, scan, PomodoroState},
    tests::{write_file, TempDir},
    *,
};

const VECTORS: &str =
    include_str!("../../../tests/fixtures/task_todos/vectors.json");

/// The entries of `day` over a vault whose Tasks settings hold only the
/// global filter, so every status keeps its default type.
fn entries(
    vault: &Path,
    day: &str,
    filter: &str,
    mail: &str,
) -> Vec<AgendaEntry> {
    write_file(
        &vault.join(".obsidian/plugins/obsidian-tasks-plugin/data.json"),
        &json!({ "globalFilter": filter }).to_string(),
    );
    let day_path = vault.join("2026/20261223.md");
    let found = scan(day);
    let next = next_future_pomodoro(&found).map(|entry| entry.line);
    let mut notes = AgendaNotes::new(vault, &day_path, day);
    // Unit tests never read the Gmail config, so a case sets its folder here.
    notes.settings.gmail_folder = mail.to_owned();
    let listed: Vec<_> = found
        .entries
        .into_iter()
        .filter(|entry| entry.state == PomodoroState::Open)
        .collect();
    let date = agenda_date(&day_path);
    agenda_entries(&mut notes, day, &listed, next, date, &day_path, None, false)
}

/// The one item of a day that links `tasks.md#^t` with `link`, plus the day's
/// other rows.
fn entry_for(note: &str, links: &str) -> AgendaEntry {
    let temp = TempDir::new("bob-cli-agenda-todos");
    write_file(&temp.path().join("tasks.md"), note);
    let day = format!("## Pomodoros\n- [ ] (0900-0930) — FIX\n{links}");
    entries(temp.path(), &day, "#task", "mail").remove(0)
}

fn item_for(note: &str) -> AgendaItem {
    entry_for(note, "\t- [[tasks#^t]]\n").items.remove(0)
}

fn slices<'a>(text: &'a str, ranges: &[[usize; 2]]) -> Vec<&'a str> {
    ranges.iter().map(|[from, to]| &text[*from..*to]).collect()
}

/// Each mark as `(header, body parts, faded)`, sliced out of `text`.
fn shown<'a>(
    text: &'a str,
    marks: &[TodoMark],
) -> Vec<(&'a str, Vec<&'a str>, bool)> {
    marks
        .iter()
        .map(|mark| {
            let [from, to] = mark.header_range;
            (&text[from..to], slices(text, &mark.body_ranges), mark.faded)
        })
        .collect()
}

fn line_marks(item: &AgendaItem) -> Vec<(&str, Vec<&str>, bool)> {
    item.lines
        .iter()
        .flat_map(|line| shown(&line.text, &line.todo_marks))
        .collect()
}

fn title_marks(item: &AgendaItem) -> Vec<(&str, Vec<&str>, bool)> {
    shown(item.text.as_deref().expect("title"), &item.todo_marks)
}

fn pill(count: usize, armed: bool) -> Option<TodoPill> {
    Some(TodoPill { count, armed })
}

/// Vector markers no agenda row can show, as `(case, line)`: this one is far
/// past the line cut. Its pill still counts it.
const UNREACHED_MARKERS: &[(&str, u64)] = &[("TT36", 902)];

/// Vector tasks without a block ID, as `(case, line)`: nothing can link them.
const UNLINKED_TASKS: &[(&str, u64)] = &[("TT37", 3)];

#[test]
fn every_vector_reaches_the_agenda() {
    let fixture: Value = serde_json::from_str(VECTORS).expect("vectors");
    let mut unreached = Vec::new();
    let mut unlinked = Vec::new();
    for case in fixture["cases"].as_array().expect("cases") {
        let id = case["id"].as_str().expect("id");
        let eol = if case["eol"] == "crlf" { "\r\n" } else { "\n" };
        let mut lines = Vec::new();
        for line in case["source_lines"].as_array().expect("lines") {
            match line.as_str() {
                Some(text) => lines.push(text),
                None => {
                    lines.extend(vec![
                        line["repeat"].as_str().expect("repeat");
                        line["times"].as_u64().expect("times")
                            as usize
                    ])
                }
            }
        }
        let contents: String =
            lines.iter().map(|line| format!("{line}{eol}")).collect();
        let filter = case["global_filter"].as_str().unwrap_or("#task");
        let mail = case["gmail_folder"].as_str().unwrap_or("mail");
        let tasks = case["expect"]["tasks"].as_array().expect("tasks");
        let linked: Vec<&Value> = tasks
            .iter()
            .filter(|task| {
                let found = task["block_id"].is_string();
                if !found {
                    unlinked.push((id, task["line"].as_u64().expect("line")));
                }
                found
            })
            .collect();
        let links: String = linked
            .iter()
            .map(|task| {
                format!(
                    "\t- [[tasks#^{}]]\n",
                    task["block_id"].as_str().unwrap()
                )
            })
            .collect();
        let temp = TempDir::new("bob-cli-agenda-todo-vectors");
        write_file(&temp.path().join("tasks.md"), &contents);
        let day = format!("## Pomodoros\n- [ ] (0900-0930) — FIX\n{links}");
        let items = entries(temp.path(), &day, filter, mail).remove(0).items;
        assert_eq!(items.len(), linked.len(), "{id}");

        // Every marker of the note, by line, with what a mark must slice to.
        let mut markers = Vec::new();
        for task in tasks {
            for (list, faded) in [("items", false), ("faded", true)] {
                for item in task[list].as_array().expect("markers") {
                    let line = item["line"].as_u64().expect("line");
                    let raw = lines[line as usize - 1];
                    let body: Vec<&str> = item["paint_spans"]
                        .as_array()
                        .expect("paint spans")
                        .iter()
                        .map(|span| {
                            let at =
                                |i: usize| span[i].as_u64().unwrap() as usize;
                            &raw[at(0)..at(1)]
                        })
                        .collect();
                    let header = item["header"].as_str().expect("header");
                    markers.push((line, header, body.join(" "), faded));
                }
            }
        }
        markers.sort_by_key(|marker| marker.0);
        let settings = {
            let mut settings = note_tasks::read_settings(temp.path());
            settings.gmail_folder = mail.to_owned();
            settings
        };
        let note = note_tasks::scan(&contents, &settings);
        let spans = line_spans(&contents);
        for (item, task) in items.iter().zip(&linked) {
            assert_eq!(item.resolution, AgendaResolution::Resolved, "{id}");
            let line = task["line"].as_u64().expect("line");
            let count = task["count"].as_u64().expect("count") as usize;
            assert_eq!(
                item.todo.map_or(0, |todo| todo.count),
                count,
                "{id}: the pill of line {line}"
            );
            assert_eq!(item.todo.is_none(), count == 0, "{id}");
            // A row also shows its nested tasks, so its marks are those of
            // its whole block.
            let end = note.task_at(line as usize - 1).expect("task").block_end;
            let mut expected = Vec::new();
            for (at, header, body, faded) in &markers {
                if *at < line || spans[*at as usize - 1].end > end {
                    continue;
                }
                if UNREACHED_MARKERS.contains(&(id, *at)) {
                    unreached.push((id, *at));
                    continue;
                }
                expected.push((*header, body.clone(), *faded));
            }
            let mut actual = title_marks(item);
            actual.extend(line_marks(item));
            let actual: Vec<_> = actual
                .into_iter()
                .map(|(header, body, faded)| (header, body.join(" "), faded))
                .collect();
            assert_eq!(actual, expected, "{id} {}", case["title"]);
        }
    }
    assert_eq!(unreached, UNREACHED_MARKERS);
    assert_eq!(unlinked, UNLINKED_TASKS);
}

#[test]
fn a_stamped_note_marks_its_header_and_body() {
    let item = item_for(concat!(
        "- [*] #task Set up the fleet ^t\n",
        "\t- *2026-12-23 17:12* — TODO: athena + apollo configured\n",
    ));
    assert_eq!(item.todo, pill(1, false));
    assert!(item.todo_marks.is_empty());
    assert_eq!(
        serde_json::to_value(&item.lines[0]).unwrap(),
        json!({
            "text": "*2026-12-23 17:12* — TODO: athena + apollo configured",
            "depth": 1,
            "kind": "bullet",
            "status_symbol": null,
            "log": null,
            "todo_marks": [
                { "header_range": [23, 28], "body_ranges": [[29, 55]] }
            ],
        })
    );
}

#[test]
fn a_title_that_only_mentions_a_todo_stays_plain() {
    let item = item_for(concat!(
        "- [*] #task Fix highlighting of TODO in the capture panel so it ",
        "looks like it does in Obsidian! ^t\n",
        "\t- write `TODO: x` in backticks\n",
    ));
    let json = serde_json::to_value(&item).unwrap();
    assert!(json.get("todo").is_none());
    assert!(json.get("todo_marks").is_none());
    assert!(json["lines"][0].get("todo_marks").is_none());
}

#[test]
fn owners_multibyte_text_and_two_headers_slice_cleanly() {
    let item = item_for(concat!(
        "- [ ] #task Neighbors ^t\n",
        "\t- café 🍅 TODO(zoë): añadir ☕ más\n",
        "\t- TODO: pick a host, TODO(bryan): name it\n",
    ));
    assert_eq!(
        line_marks(&item),
        [
            ("TODO(zoë):", vec!["añadir ☕ más"], false),
            ("TODO:", vec!["pick a host,"], false),
            ("TODO(bryan):", vec!["name it"], false),
        ]
    );
    assert_eq!(item.todo, pill(3, false));
}

#[test]
fn a_cleaned_title_keeps_its_marks_on_the_right_words() {
    let note = concat!(
        "- [*] #task TODO: choose [[bob|a host]] [priority:: high] for ",
        "#infra [[agents/202612/bob-cli-x1|🤖 bob-cli-x1]] ",
        "[created:: 2026-12-22] ^t\n",
    );
    let item = item_for(note);
    assert_eq!(
        item.text.as_deref(),
        Some(concat!(
            "TODO: choose [[bob|a host]] for #infra ",
            "[[agents/202612/bob-cli-x1|🤖 bob-cli-x1]]"
        ))
    );
    assert_eq!(
        title_marks(&item),
        [("TODO:", vec!["choose", "for #infra"], false)]
    );
    // An embedded link drops the agent link from the title as well.
    let embedded = entry_for(note, "\t- ![[tasks#^t]]\n").items.remove(0);
    assert_eq!(
        embedded.text.as_deref(),
        Some("TODO: choose [[bob|a host]] for #infra")
    );
    assert_eq!(title_marks(&embedded), title_marks(&item));
    assert_eq!(embedded.todo, pill(1, false));
}

#[test]
fn requirements_keep_their_marks_without_the_birth_minute() {
    let item = item_for(concat!(
        "- [ ] #task Reqs ^t\n",
        "\t- [ ] TODO(bryan): pick the copy [created_at:: 2026-12-22T09:15]\n",
        "\t- [ ] TODO [created_at:: 2026-12-22T09:16]\n",
        "\t- [ ] *2026-12-22 09:17* — TODO: converted ^r3\n",
    ));
    let texts: Vec<&str> =
        item.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "[ ] TODO(bryan): pick the copy",
            "[ ] TODO",
            "[ ] TODO: converted"
        ]
    );
    assert_eq!(
        line_marks(&item),
        [
            ("TODO(bryan):", vec!["pick the copy"], false),
            ("TODO", vec![], false),
            ("TODO:", vec!["converted"], false),
        ]
    );
}

#[test]
fn a_closed_nested_task_is_faded_and_uncounted() {
    let item = item_for(concat!(
        "- [ ] #task Parent ^t\n",
        "\t- [x] #task Child TODO: shipped [completion:: 2026-12-22]\n",
        "\t\t- TODO\n",
        "\t- TODO: still open\n",
    ));
    assert_eq!(item.todo, pill(1, false));
    assert_eq!(
        line_marks(&item),
        [
            ("TODO:", vec!["shipped"], true),
            ("TODO", vec![], true),
            ("TODO:", vec!["still open"], false),
        ]
    );
    let json = serde_json::to_value(&item.lines[0].todo_marks[0]).unwrap();
    assert_eq!(json["faded"], true);

    let closed = item_for("- [x] #task Done TODO: title ^t\n");
    assert_eq!(title_marks(&closed), [("TODO:", vec!["title"], true)]);
    assert_eq!(closed.todo, None);
}

#[test]
fn an_embedded_checkbox_that_is_no_task_stays_plain() {
    let entry = entry_for(
        concat!("- [ ] TODO: not a task ^t\n", "\t- TODO: nor its note\n"),
        "\t- ![[tasks#^t]]\n",
    );
    let item = &entry.items[0];
    assert_eq!(item.resolution, AgendaResolution::Resolved);
    assert_eq!(item.text.as_deref(), Some("TODO: not a task"));
    assert!(item.todo_marks.is_empty() && item.todo.is_none());
    assert!(line_marks(item).is_empty());
}

#[test]
fn session_and_ledger_notes_stay_plain() {
    let entry = entry_for(
        "- [ ] #task Real ^t\n\t- TODO: mine\n",
        concat!(
            "\t- TODO: a session note\n",
            "\t- [[tasks#^t]]\n",
            "\t\t- TODO: a ledger note\n",
        ),
    );
    assert_eq!(entry.notes[0].text, "TODO: a session note");
    assert!(entry.notes[0].todo_marks.is_empty());
    let item = &entry.items[0];
    assert_eq!(item.ledger_notes[0].text, "TODO: a ledger note");
    assert!(item.ledger_notes[0].todo_marks.is_empty());
    assert_eq!(line_marks(item), [("TODO:", vec!["mine"], false)]);
}

#[test]
fn an_armed_recipe_marks_its_lines() {
    let item = item_for(concat!(
        "- [*] #task Ship it #agent ^t\n",
        "\t```sase\n",
        "\t  TODO: pick a model\n",
        "\t```\n",
        "\t- TODO: and a host\n",
    ));
    assert_eq!(item.todo, pill(2, true));
    assert_eq!(item.lines[0].kind, AgendaLineKind::Code);
    assert_eq!(
        line_marks(&item),
        [
            ("TODO:", vec!["pick a model"], false),
            ("TODO:", vec!["and a host"], false),
        ]
    );
}

#[test]
fn the_pill_counts_rows_past_the_line_cut() {
    let note = format!(
        "- [ ] #task Long ^t\n\t- TODO: first\n{}\t- TODO: last\n",
        "\t- filler\n".repeat(MAX_TASK_BLOCK_LINES)
    );
    let item = item_for(&note);
    assert_eq!(item.lines.len(), MAX_TASK_BLOCK_LINES);
    assert_eq!(item.lines_truncated, 2);
    assert_eq!(line_marks(&item), [("TODO:", vec!["first"], false)]);
    assert_eq!(item.todo, pill(2, false));
}

#[test]
fn marks_that_cannot_be_placed_are_left_out() {
    let todos = NoteTodos::read(
        "- [ ] #task A TODO: one, TODO(b): two ^t\n",
        None,
        &note_tasks::read_settings(Path::new("/no-bob-vault")),
    );
    assert_eq!(todos.marks(0, "A TODO: one, TODO(b): two").len(), 2);
    // A text without every header, in order, is not this line's text.
    for shown in ["A TODO: one", "TODO(b): two TODO: one", "A", ""] {
        assert!(todos.marks(0, shown).is_empty(), "{shown}");
    }
    assert!(todos.marks(1, "A TODO: one").is_empty());
}
