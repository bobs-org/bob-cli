use super::*;
use crate::native::{
    config::{
        parse_plan_config,
        relations::{parse_relations_config, LabelEffect},
    },
    task_complete::{tests::test_settings, tree::replace_line},
    task_relations::label::inverse_phrase,
};
use serde::Deserialize;
use serde_json::{json, Value};

const VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/close_after/vectors.json"
));

#[derive(Deserialize)]
struct Fixture {
    defaults: Defaults,
    settings: Vec<Setting>,
    words: Value,
    vectors: Vec<Case>,
}

#[derive(Deserialize)]
struct Defaults {
    config: String,
    day_path: PathBuf,
    minute: String,
}

#[derive(Deserialize)]
struct Setting {
    yaml: String,
    keys: Vec<String>,
    warnings: usize,
    #[serde(default)]
    kept: Vec<String>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    name: String,
    notes: BTreeMap<PathBuf, String>,
    events: Vec<String>,
    #[serde(default)]
    unreadable: Vec<PathBuf>,
    config: Option<String>,
    day: Option<String>,
    closed: Vec<String>,
    held: BTreeMap<String, String>,
    waiting: Vec<String>,
    message: Option<String>,
    after: Option<String>,
}

fn fixture() -> Fixture {
    serde_json::from_str(VECTORS).unwrap()
}

#[test]
fn the_new_list_never_closes_on_add_or_displaces_an_existing_effect() {
    for case in fixture().settings {
        let yaml = &case.yaml;
        let policy =
            parse_relations_config(yaml, Path::new("config.yml")).unwrap();
        assert_eq!(
            policy.warnings.len(),
            case.warnings,
            "{yaml}: {:?}",
            policy.warnings
        );
        assert_eq!(policy.agent_wait_error, None, "{yaml}");
        let keys: Vec<_> = policy
            .close_after_labels
            .iter()
            .map(|label| &label.key)
            .collect();
        assert_eq!(keys, case.keys.iter().collect::<Vec<_>>(), "{yaml}");
        for key in keys {
            assert_eq!(policy.label_effect(key), Some(LabelEffect::CloseAfter));
            assert!(policy.has_effect(key));
            assert!(policy.effect_labels().any(|label| &label.key == key));
            assert_eq!(policy.close_effect(key), None);
            assert_eq!(policy.dependents_policy(key), None);
        }
        for (list, labels) in [
            ("cancel_labels", &policy.cancel_labels),
            ("complete_labels", &policy.complete_labels),
            ("successor_labels", &policy.successor_labels),
            ("merge_labels", &policy.merge_labels),
            ("agent_wait_labels", &policy.agent_wait_labels),
        ] {
            assert_eq!(
                labels.iter().any(|label| label.key == "closed after"),
                case.kept.iter().any(|key| key == list),
                "{yaml} {list}"
            );
        }
    }
}

#[test]
fn inverse_and_authoring_words() {
    let fixture = fixture();
    let words = &fixture.words;
    let label = words["label"].as_str().unwrap();
    let inverse = inverse_phrase(label).unwrap();
    let policy = parse_relations_config(
        &fixture.defaults.config,
        Path::new("config.yml"),
    )
    .unwrap();
    assert_eq!(
        policy.label_for_inverse(&inverse),
        Some((label, LabelEffect::CloseAfter))
    );
    assert_eq!(policy.close_label_for_inverse(&inverse), None);
    assert_eq!(words["inverse"], inverse);
    assert_eq!(words["badge"], words::BADGE);
    assert_eq!(
        words["list"],
        format!("{label}   {}   ⇄ {inverse}", words::BADGE)
    );
    let before = |replacement, closed| {
        words::before_adding("Some report", "Build it", replacement, closed)
    };
    assert_eq!(words["before"], before(None, false));
    assert_eq!(words["replaced"], before(Some("Build it v2"), false));
    assert_eq!(words["already_closed"], before(None, true));
}

#[test]
fn accept_preview_names_two_then_counts_only_other_finishes() {
    let fixture = fixture();
    let case = fixture.vectors.iter().find(|c| c.id == "CA1").unwrap();
    let mut plan = case.run(&fixture.defaults, &case.notes);
    assert_eq!(fixture.words["accept"], plan.accept_message().unwrap());
    for title in ["Second", "Third", "Fourth", "Fifth"] {
        let mut row = plan.closed[0].clone();
        row.task.title = title.to_string();
        plan.closed.push(row);
    }
    assert_eq!(
        plan.accept_message().unwrap(),
        "Accepting also closes “Some report”, “Second” and 3 more"
    );
}

fn location(row: &Row) -> String {
    format!("{}:{}", row.path.display(), row.line)
}

impl Case {
    fn run(
        &self,
        defaults: &Defaults,
        notes: &BTreeMap<PathBuf, String>,
    ) -> Plan {
        let yaml = self.config.as_ref().unwrap_or(&defaults.config);
        let config = Path::new("config.yml");
        let events: Vec<_> = self
            .events
            .iter()
            .map(|event| {
                let (path, line) = event.rsplit_once(':').unwrap();
                Place::new(Path::new(path), line.parse::<usize>().unwrap() - 1)
            })
            .collect();
        plan(Input {
            notes,
            index: &NoteIndex::from_paths(
                notes.keys().chain(&self.unreadable).cloned(),
            ),
            settings: &test_settings(),
            config: &parse_plan_config(yaml, config).unwrap(),
            relations: &parse_relations_config(yaml, config).unwrap(),
            agents_folder: "agents",
            day_path: &defaults.day_path,
            day_text: self
                .day
                .as_ref()
                .or_else(|| notes.get(&defaults.day_path))
                .map_or("", String::as_str),
            closed: &events,
            minute: NaiveDateTime::parse_from_str(
                &defaults.minute,
                "%Y-%m-%dT%H:%M",
            )
            .unwrap(),
        })
    }
}

#[test]
fn results_and_exact_edits_match_the_shared_vectors() {
    let fixture = fixture();
    let mut errors = Vec::new();
    for case in fixture.vectors {
        let result = case.run(&fixture.defaults, &case.notes);
        let id = format!("{} {}", case.id, case.name);
        let closed: Vec<_> = result
            .closed
            .iter()
            .map(|row| location(&row.task))
            .collect();
        let held: BTreeMap<_, _> = result
            .held
            .iter()
            .map(|row| (location(&row.task), row.reason))
            .collect();
        let waiting: Vec<_> = result.waiting.iter().map(location).collect();
        if closed != case.closed
            || json!(held) != json!(case.held)
            || waiting != case.waiting
            || case
                .message
                .as_ref()
                .is_some_and(|text| *text != result.message)
        {
            errors.push(format!("{id}: {result:?}"));
            continue;
        }
        let mut staged = case.notes.clone();
        for edit in &result.closed {
            let text = staged.get_mut(&edit.task.path).unwrap();
            let at = edit.task.line - 1;
            assert_eq!(
                text.lines().nth(at),
                Some(edit.before.as_str()),
                "{id}"
            );
            assert!(
                edit.after.contains(&format!(
                    "[closed_at:: {}]",
                    fixture.defaults.minute
                )),
                "{id} {edit:?}"
            );
            assert!(edit.after.contains("[completion:: 2026-12-28]"), "{id}");
            if let Some(after) = &case.after {
                assert_eq!(&edit.after, after, "{id}");
            }
            *text = replace_line(text, at, &edit.after).unwrap();
        }
        for row in result
            .held
            .iter()
            .map(|row| &row.task)
            .chain(&result.waiting)
        {
            assert_eq!(
                staged[&row.path].lines().nth(row.line - 1),
                case.notes[&row.path].lines().nth(row.line - 1),
                "{id}"
            );
        }
        assert!(
            case.run(&fixture.defaults, &staged).closed.is_empty(),
            "{id} closed twice"
        );
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
