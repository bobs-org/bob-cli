//! Completion in front of an inline `%sase:` recipe. The recipe must not hide
//! the menu that its line would open without it, and no accepted row may touch
//! the recipe.

use std::ffi::OsStr;

use serde_json::Value;

use super::{super::engine::build_result, write_file, write_settings, TempDir};
use crate::native::env::TestEnvGuard;

const CONFIG: &str = concat!(
    "types:\n",
    "  QUESTION: auto\n",
    "agents:\n",
    "  writer: athena\n",
    "  machines:\n",
    "    - {name: athena, label: home server, color: blue}\n",
    "    - {name: mac, label: laptop, color: orange}\n",
);
const KEEP: &str = " %sase:mac keep ☃";

/// `(without a recipe, with one)`: only the recipe differs.
const ENDINGS: [(&str, &str); 2] = [
    ("  ", " %sase:mac Make it great. #research %m:@xlarge"),
    (" %o:agent", " %o:agent %sase: Say @dev ~x now"),
];

struct Vault(TempDir);

impl Vault {
    fn new() -> Self {
        let temp = TempDir::new("bob-cli-capture-complete-before-recipe");
        write_settings(temp.path());
        write_file(
            &temp.path().join("note.md"),
            "---\ntype: [[area]]\n---\n\n## Ideas\n\n- [ ] #task Foo target ^id\n",
        );
        write_file(
            &temp.path().join("lab.md"),
            "---\ntype: \"[[notebook]]\"\n---\n\n## Ideas\n",
        );
        write_file(&temp.path().join("config.yml"), CONFIG);
        Self(temp)
    }

    fn complete(&self, raw: &str, cursor: usize) -> Value {
        let vault = self.0.path();
        let config = vault.join("config.yml");
        let day = vault.join("day.md");
        let state = vault.join("state");
        let _guard = TestEnvGuard::set(&[
            ("BOB_CONFIG_FILE", Some(config.as_os_str())),
            ("BOB_DAY_FILE", Some(day.as_os_str())),
            ("XDG_STATE_HOME", Some(state.as_os_str())),
            ("BOB_NOW", Some(OsStr::new("2026-12-29 09:00:00"))),
        ]);
        let result = build_result(vault, raw, cursor, false, false)
            .unwrap_or_else(|error| panic!("{raw:?}: {error:?}"));
        serde_json::to_value(result).expect("completion JSON")
    }

    /// Complete `marked`, whose `‸` is the caret.
    fn at(&self, marked: &str) -> (String, Value) {
        let cursor = marked.find('‸').expect("caret");
        let raw = marked.replacen('‸', "", 1);
        let value = self.complete(&raw, cursor);
        (raw, value)
    }

    /// The draft after accepting the first row that can be picked.
    fn accept(&self, marked: &str) -> String {
        let (raw, value) = self.at(marked);
        apply(&raw, &value, first_row(marked, &value))
    }
}

fn rows(value: &Value) -> &[Value] {
    value["candidates"].as_array().map_or(&[], Vec::as_slice)
}

fn first_row<'a>(marked: &str, value: &'a Value) -> &'a Value {
    rows(value)
        .iter()
        .find(|row| {
            row["replacement"].as_str().is_some_and(|it| !it.is_empty())
                && row["disabled_reason"].is_null()
        })
        .unwrap_or_else(|| panic!("no row to pick for {marked:?}: {value}"))
}

fn apply(raw: &str, value: &Value, row: &Value) -> String {
    let (start, end) = range(&value["replacement"]);
    let text = row["replacement"].as_str().expect("replacement");
    format!("{}{text}{}", &raw[..start], &raw[end..])
}

fn range(value: &Value) -> (usize, usize) {
    let edge = |key: &str| value[key].as_u64().expect("byte offset") as usize;
    (edge("start"), edge("end"))
}

#[test]
fn a_recipe_does_not_change_the_menu_before_it() {
    let vault = Vault::new();
    // `‸` is the caret and `…` is where the line's ending goes.
    let cases = [
        ("Fix #‸…", "task_type"),
        ("Fix #ques‸…", "task_type"),
        ("Fix @‸…", "route"),
        ("Fix @no‸…", "route"),
        ("Fix @note:‸…", "pomodoro_block_id"),
        ("Fix @note:fo‸…", "pomodoro_block_id"),
        ("Fix @note^‸…", "task_block_id"),
        ("Fix @note^fo‸…", "task_block_id"),
        ("Fix @note+‸…", "task"),
        ("Fix @note#‸…", "section"),
        ("Fix ~‸…", "relation_to"),
        ("Fix ~foo‸…", "relation_to"),
        ("Fix ~~foo‸…", "relation_from"),
        ("Fix &foo‸…", "task_dependency"),
        ("Fix *foo‸…", "blocked_task"),
        ("Fix +fo‸…", "task_parent"),
        // The Mac app asks at the start of the token for an unfiltered list.
        ("Fix ‸~foo…", "relation_to"),
        ("Fix ‸&foo…", "task_dependency"),
        ("Fix ‸*foo…", "blocked_task"),
        ("Fix ‸+fo…", "task_parent"),
        ("Fix ~note:id|‸…", "relation_label"),
        ("Fix %p‸…", "directive"),
        ("Fix %s‸…", "directive"),
        ("Fix %z‸…", "snooze"),
        ("Fix %o:‸…", "task_tag"),
        ("@note+id > @no‸…", "route"),
        ("New @note < +fo‸…", "task_parent"),
        ("@note\n- Fix ~foo‸…", "relation_to"),
        ("@note\n- Fix it :‸…", "project_task_block_id"),
        ("@note\n- Fix it ^‸…", "project_task_block_id"),
        ("New proj @note^thing@\n- Step ~foo‸…", "relation_to"),
        ("New proj @note^thing@\n- Step #ques‸…", "task_type"),
        ("New proj @note^thing@\n- Step ^‸…", "project_task_block_id"),
        ("One\n\nFix @no‸…", "route"),
        ("Fïx ☃ ~foo‸…", "relation_to"),
        ("One\r\n\r\nFix ~foo‸…\r\n- child", "relation_to"),
        ("Fix it\n- Child @no‸…", "route"),
        ("Fix it\n- Why ^‸…", "project_task_block_id"),
        ("Fix @note\n- #WH‸…", "drawer"),
        ("@lab\n- #Id‸…", "notebook_section_bullet"),
        ("Fix [[no‸…", "wikilink_note"),
        ("Fix ((fo‸…", "wikilink_task"),
    ];
    for (case, context) in cases {
        for (plain, recipe) in ENDINGS {
            let (_, control) = vault.at(&case.replacen('…', plain, 1));
            assert_eq!(control["context"], context, "{case:?} {plain:?}");
            let (_, value) = vault.at(&case.replacen('…', recipe, 1));
            assert_eq!(value, control, "{case:?} {recipe:?}");
        }
    }
}

#[test]
fn the_recorded_relation_keeps_its_tag_and_recipe() {
    let vault = Vault::new();
    let raw = concat!(
        "#question What are the tasks for context. @note ~foo %o:agent ",
        "%sase:mac Make sure it works. #research %m:@xlarge",
    );
    let start = raw.find("~foo").expect("relation");
    for (cursor, query) in [(start + 4, "foo"), (start, "")] {
        let value = vault.complete(raw, cursor);
        assert_eq!(value["context"], "relation_to", "{value}");
        assert_eq!(value["query"], query, "{value}");
        assert_eq!(range(&value["replacement"]), (start, start + 4));
        let row = first_row(raw, &value);
        assert_eq!(row["block_id"], "id", "{row}");
        assert_eq!(
            apply(raw, &value, row),
            raw.replacen("~foo", "~note:id", 1)
        );
    }
}

#[test]
fn the_recipe_row_and_lead_need_the_end_of_the_line() {
    let vault = Vault::new();
    let offers_recipe = |value: &Value| {
        rows(value).iter().any(|row| {
            row["token"].as_str() == Some("%sase:")
                && row["replacement"]
                    .as_str()
                    .is_some_and(|it| it.trim_start().starts_with("%sase:"))
        })
    };
    let (_, open) = vault.at("Fix %‸");
    assert_eq!(open["context"], "directive");
    assert!(offers_recipe(&open), "{open}");
    let (_, before) = vault.at("Fix %‸ %sase:mac keep");
    assert_eq!(before["context"], "directive");
    assert!(!rows(&before).is_empty());
    assert!(!offers_recipe(&before), "{before}");

    let (raw, open) = vault.at("Fix %o:a‸");
    let row =
        &rows(&open)[open["auto_apply"]["index"].as_u64().unwrap() as usize];
    assert_eq!(apply(&raw, &open, row), "Fix %o:agent");
    assert_eq!(open["auto_apply"]["lead"]["text"], "%sase:", "{open}");
    let (raw, before) = vault.at("Fix %o:a‸ %sase:mac keep");
    let row = &rows(&before)
        [before["auto_apply"]["index"].as_u64().unwrap() as usize];
    assert_eq!(apply(&raw, &before, row), "Fix %o:agent %sase:mac keep");
    assert!(before["auto_apply"]["lead"].is_null(), "{before}");
}

#[test]
fn a_recipe_on_the_header_still_decides_who_owns_the_bullets() {
    let vault = Vault::new();
    let recipe = "@note %sase:mac word\n";
    let plain = "@note\n";

    let (_, value) = vault.at(&format!("{recipe}- #WH‸"));
    assert_eq!(value["context"], "drawer");
    let (_, value) = vault.at(&format!("{plain}- #WH‸"));
    assert!(value["context"].is_null(), "{value}");

    let (_, value) = vault.at(&format!("{recipe}- task :‸"));
    assert!(value["context"].is_null(), "{value}");
    let (_, value) = vault.at(&format!("{plain}- task :‸"));
    assert_eq!(value["context"], "project_task_block_id");

    for (header, route) in [(recipe, "mac_inbox"), (plain, "note")] {
        let (_, value) = vault.at(&format!("{header}- Why ^‸"));
        assert_eq!(value["context"], "project_task_block_id");
        assert_eq!(value["block_id"]["route"], route, "{header:?}");
    }
}

#[test]
fn a_selection_with_a_recipe_does_not_claim_its_task() {
    let vault = Vault::new();
    let (_, value) = vault.at("!note:id‸ %sase:mac keep");
    assert!(value["context"].is_null(), "{value}");
    assert!(value["picker"].is_null(), "{value}");

    let (_, value) = vault.at("!note:id %sase:mac keep\n\n!‸");
    assert_eq!(value["context"], "task_complete");
    assert_eq!(first_row("!", &value)["block_id"], "id");
    assert!(!value.to_string().contains("already_selected"), "{value}");
    let (_, value) = vault.at("!note:id\n\n!‸");
    assert_eq!(value["context"], "task_complete");
    assert!(value.to_string().contains("already_selected"), "{value}");
}

#[test]
fn section_rows_add_a_nested_line_only_at_the_end_of_the_line() {
    let vault = Vault::new();
    for (bullet, picked) in [
        ("Fix @note\n- #WH‸", "Fix @note\n- **WH**"),
        ("Fix @note\n- #\"WH‸", "Fix @note\n- **WH**"),
        ("@lab\n- #Id‸", "@lab\n- #Ideas"),
        ("@lab\n- #\"Id‸", "@lab\n- #Ideas"),
    ] {
        assert_eq!(
            vault.accept(&format!("{bullet}{KEEP}")),
            format!("{picked}{KEEP}"),
            "{bullet:?}"
        );
        assert_eq!(vault.accept(bullet), format!("{picked}\n  - "));
    }
}

#[test]
fn accepting_a_row_keeps_the_recipe() {
    let vault = Vault::new();
    // An unfinished quote owns the rest of its physical line.
    for (marked, token, picked) in [
        ("Fix #\"que‸", "#\"que", "Fix #question"),
        ("Fix ~\"fo‸", "~\"fo", "Fix ~note:id"),
        ("Fix ‸~\"fo", "~\"fo", "Fix ~note:id"),
        ("Fix ~note:id||\"fo‸", "||\"fo", "Fix ~note:id||fo"),
        ("Fix @note#\"‸", "\"", "Fix @note#Ideas"),
    ] {
        let marked = format!("{marked}{KEEP}");
        let (raw, value) = vault.at(&marked);
        let end = raw.find(KEEP).expect("recipe");
        assert_eq!(
            range(&value["replacement"]),
            (end - token.len(), end),
            "{marked:?}: {value}"
        );
        assert_eq!(vault.accept(&marked), format!("{picked}{KEEP}"));
    }
}

#[test]
fn an_em_space_before_the_recipe_stays_out_of_the_edit() {
    let vault = Vault::new();
    let (raw, value) = vault.at("Fix @note:‸\u{2003}%sase:mac keep");
    let (start, end) = range(&value["block_id"]["marker_range"]);
    assert_eq!(&raw[start..end], "@note:");

    let marked = "Owner ((foo‸\u{2003}%sase:mac keep";
    let (raw, value) = vault.at(marked);
    let (start, end) = range(&value["replacement"]);
    assert_eq!(&raw[start..end], "((foo");
    let (_, end) = range(&value["picker"]["marker_range"]);
    assert!(end <= raw.find('\u{2003}').unwrap(), "{value}");
    assert_eq!(
        vault.accept(marked),
        "Owner [[note#^id]]\u{2003}%sase:mac keep"
    );
}

#[test]
fn recipe_brackets_do_not_open_or_close_a_link() {
    let vault = Vault::new();
    let (_, control) = vault.at("Fix [[no‸");
    assert_eq!(control["context"], "wikilink_note");
    let marked = "Fix [[no‸ %sase:mac see [[x";
    let (_, value) = vault.at(marked);
    assert_eq!(value, control);
    assert_eq!(vault.accept(marked), "Fix [[note]] %sase:mac see [[x");

    assert_eq!(
        vault.accept("Owner ((fo‸ %sase:mac keep )) word"),
        "Owner [[note#^id]] %sase:mac keep )) word"
    );
    // A closed link holds its text, so there is no recipe here.
    assert_eq!(vault.accept("Fix [[no‸ %sase: x]] y"), "Fix [[note]] y");
}

#[test]
fn menus_on_line_one_and_notes_below_a_recipe_line_match_inline_recipe() {
    let vault = Vault::new();

    // Line-1 menus before a recipe line match the inline-recipe menus
    // (apart from the extra draft length after the caret, which does not change
    // the candidate rows, context, or replacement).
    for (inline, own_line, context) in [
        (
            "Fix @no‸ %sase:mac keep",
            "Fix @no‸\n  %sase:mac keep",
            "route",
        ),
        (
            "Fix #que‸ %sase:mac keep",
            "Fix #que‸\n  %sase:mac keep",
            "task_type",
        ),
        (
            "Fix %o:ag‸ %sase:mac keep",
            "Fix %o:ag‸\n  %sase:mac keep",
            "task_tag",
        ),
        (
            "Fix ~fo‸ %sase:mac keep",
            "Fix ~fo‸\n  %sase:mac keep",
            "relation_to",
        ),
        (
            "Fix &fo‸ %sase:mac keep",
            "Fix &fo‸\n  %sase:mac keep",
            "task_dependency",
        ),
        (
            "Fix [[no‸ %sase:mac keep",
            "Fix [[no‸\n  %sase:mac keep",
            "wikilink_note",
        ),
        (
            "Fix ((fo‸ %sase:mac keep",
            "Fix ((fo‸\n  %sase:mac keep",
            "wikilink_task",
        ),
        (
            "Fix @note^‸ %sase:mac keep",
            "Fix @note^‸\n  %sase:mac keep",
            "task_block_id",
        ),
    ] {
        let (_, inline_val) = vault.at(inline);
        let (_, own_val) = vault.at(own_line);
        assert_eq!(inline_val["context"], context, "{inline}");
        assert_eq!(own_val, inline_val, "{own_line}");
    }

    // Menus on notes BELOW a recipe line match the inline recipe above the
    // notes (comparing context, candidates, and block_id/route semantics;
    // offsets shift by the recipe-line length difference).
    for (inline, own_line, context) in [
        (
            "Fix @note %sase:mac keep\n- #WH‸",
            "Fix @note\n  %sase:mac keep\n- #WH‸",
            "drawer",
        ),
        (
            "Fix @note %sase:mac keep\n- [[no‸",
            "Fix @note\n  %sase:mac keep\n- [[no‸",
            "wikilink_note",
        ),
        (
            "Fix @note %sase:mac keep\n- ((fo‸",
            "Fix @note\n  %sase:mac keep\n- ((fo‸",
            "wikilink_task",
        ),
        (
            "Fix @note %sase:mac keep\n- note ^‸",
            "Fix @note\n  %sase:mac keep\n- note ^‸",
            "project_task_block_id",
        ),
        (
            "@note\n- Fix %sase:mac keep\n  - detail :‸",
            "@note\n- Fix\n  %sase:mac keep\n  - detail :‸",
            "project_task_block_id",
        ),
        (
            "@note\n- Task %sase:mac keep\n  - [[no‸",
            "@note\n- Task\n  %sase:mac keep\n  - [[no‸",
            "wikilink_note",
        ),
        (
            "@note\n- Task %sase:mac keep\n  - ((fo‸",
            "@note\n- Task\n  %sase:mac keep\n  - ((fo‸",
            "wikilink_task",
        ),
    ] {
        let (_, inline_val) = vault.at(inline);
        let (_, own_val) = vault.at(own_line);
        assert_eq!(inline_val["context"], context, "{inline}");
        assert_eq!(own_val["context"], context, "{own_line}: {own_val}");
        assert_eq!(
            rows(&own_val).len(),
            rows(&inline_val).len(),
            "{own_line}: {own_val}"
        );
        if context == "project_task_block_id" {
            assert_eq!(
                own_val["block_id"]["route"], inline_val["block_id"]["route"],
                "{own_line}"
            );
        }
    }

    // Notebook section bullet completion works below a recipe line too.
    let (_, value) = vault.at("@lab\n  %sase:mac keep\n- #Id‸");
    assert_eq!(value["context"], "notebook_section_bullet", "{value}");
    // Caret in indentation before the recipe marker offers nothing.
    let (_, indent_val) = vault.at("Fix @note\n ‸ %sase:mac keep\n- note");
    assert!(indent_val["context"].is_null(), "{indent_val}");
    assert!(rows(&indent_val).is_empty(), "{indent_val}");
}
