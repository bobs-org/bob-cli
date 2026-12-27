//! `task_templates`: named capture drafts for `bob templates`.
//!
//! One broken entry warns and is skipped, and the others keep working. The
//! block is read on its own, so a mistake elsewhere in the config never hides
//! the templates. What a draft says is judged by `task_templates`, not here.

use std::path::Path;

use serde::Deserialize;
use serde_yaml::Value;

use super::ConfigError;

/// Letters no template may take: `q` closes the surfaces that list them
/// (`decisions:q-and-ctrl-bracket-mirror-esc`), and `e` edits the config.
const RESERVED_KEYS: [char; 2] = ['q', 'e'];

/// One named capture draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskTemplate {
    pub(crate) id: String,
    /// What people read. The ID, when the entry gives no name.
    pub(crate) name: String,
    /// The one lowercase letter that picks this template.
    pub(crate) key: Option<char>,
    /// The draft as written, with its date names still in it.
    pub(crate) draft: String,
}

/// The usable entries in config order, and one warning per mistake.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TaskTemplatesConfig {
    pub(crate) templates: Vec<TaskTemplate>,
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawTaskTemplates {
    #[serde(default)]
    task_templates: Option<Value>,
}

pub(crate) fn load_task_templates_config(
    path: &Path,
) -> Result<TaskTemplatesConfig, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(TaskTemplatesConfig::default());
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    parse_task_templates_config(&text, path)
}

fn parse_task_templates_config(
    text: &str,
    path: &Path,
) -> Result<TaskTemplatesConfig, ConfigError> {
    let raw: Option<RawTaskTemplates> =
        serde_yaml::from_str(text).map_err(|error| {
            ConfigError::Invalid(format!("parse {}: {error}", path.display()))
        })?;
    let entries = match raw.and_then(|raw| raw.task_templates) {
        None | Some(Value::Null) => return Ok(TaskTemplatesConfig::default()),
        Some(Value::Sequence(entries)) => entries,
        Some(_) => {
            return Err(ConfigError::Invalid(format!(
                "task_templates in {} must be a list",
                path.display()
            )));
        }
    };
    let mut config = TaskTemplatesConfig::default();
    for (index, entry) in entries.iter().enumerate() {
        let place = place_of(index, entry);
        let template = parse_entry(entry, &mut config.warnings, &place)
            .and_then(|template| {
                refuse_duplicate(&config.templates, &template)?;
                Ok(template)
            });
        match template {
            Ok(template) => config.templates.push(template),
            Err(problem) => {
                config
                    .warnings
                    .push(format!("{place} is skipped: {problem}"));
            }
        }
    }
    Ok(config)
}

/// How a warning names an entry: `task_templates[2] (week-review)`.
fn place_of(index: usize, entry: &Value) -> String {
    let id = entry.get("id").and_then(Value::as_str).unwrap_or_default();
    match id.trim() {
        "" => format!("task_templates[{index}]"),
        id => format!("task_templates[{index}] ({id})"),
    }
}

fn parse_entry(
    entry: &Value,
    warnings: &mut Vec<String>,
    place: &str,
) -> Result<TaskTemplate, String> {
    let Value::Mapping(fields) = entry else {
        return Err("it must be a mapping with `id` and `draft`".into());
    };
    let text = |key: &str| match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!("`{key}` must be text")),
    };
    let id = text("id")?.map(str::trim).unwrap_or_default();
    if id.is_empty() {
        return Err("it has no `id`".into());
    }
    if !is_template_id(id) {
        return Err(format!(
            "`id` takes lowercase letters, digits and hyphens, not {id:?}"
        ));
    }
    let name = text("name")?.map(str::trim).unwrap_or_default();
    if name.contains(['\n', '\r']) {
        return Err("`name` must be one line".into());
    }
    let key = text("key")?.map(|key| parse_key(key.trim())).transpose()?;
    let draft = text("draft")?.unwrap_or_default();
    if draft.trim().is_empty() {
        return Err("it has no `draft`".into());
    }
    for field in fields.keys() {
        let known = field.as_str().is_some_and(|field| {
            matches!(field, "id" | "name" | "key" | "draft")
        });
        if !known {
            let field = serde_yaml::to_string(field).unwrap_or_default();
            warnings.push(format!(
                "{place}: unknown key `{}` is ignored",
                field.trim()
            ));
        }
    }
    Ok(TaskTemplate {
        id: id.to_owned(),
        name: if name.is_empty() { id } else { name }.to_owned(),
        key,
        draft: draft.to_owned(),
    })
}

/// Whether `id` is lowercase letters, digits and hyphens.
fn is_template_id(id: &str) -> bool {
    !id.is_empty()
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
        })
}

fn parse_key(key: &str) -> Result<char, String> {
    let mut letters = key.chars();
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return Err(format!("`key` must be one letter, not {key:?}"));
    };
    if !letter.is_ascii_alphabetic() {
        return Err(format!("`key` must be one letter, not {key:?}"));
    }
    let letter = letter.to_ascii_lowercase();
    if RESERVED_KEYS.contains(&letter) {
        let use_ = if letter == 'q' {
            "closes the list"
        } else {
            "edits the config"
        };
        return Err(format!("`key: {letter}` is taken; it {use_}"));
    }
    Ok(letter)
}

fn refuse_duplicate(
    earlier: &[TaskTemplate],
    template: &TaskTemplate,
) -> Result<(), String> {
    if earlier.iter().any(|other| other.id == template.id) {
        return Err(format!("an earlier template is `{}` too", template.id));
    }
    let Some(key) = template.key else {
        return Ok(());
    };
    match earlier.iter().find(|other| other.key == Some(key)) {
        Some(other) => Err(format!("`key: {key}` belongs to `{}`", other.id)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> TaskTemplatesConfig {
        parse_task_templates_config(text, Path::new("config.yml"))
            .expect("task templates")
    }

    fn ids(config: &TaskTemplatesConfig) -> Vec<&str> {
        config.templates.iter().map(|entry| &*entry.id).collect()
    }

    #[test]
    fn no_block_means_no_templates() {
        for text in ["", "timezone: UTC\n", "task_templates:\n"] {
            assert_eq!(parse(text), TaskTemplatesConfig::default(), "{text:?}");
        }
        let missing = Path::new("/definitely/missing/bob-config.yml");
        assert_eq!(
            load_task_templates_config(missing).expect("missing file"),
            TaskTemplatesConfig::default()
        );
    }

    #[test]
    fn an_entry_keeps_its_draft_byte_for_byte() {
        let config = parse(
            "task_templates:\n  - id: week-review\n    name: Week review\n    key: W\n    draft: |\n      One {today}\n\n      Two {{ bead_id }}\n",
        );
        assert_eq!(config.warnings, Vec::<String>::new());
        assert_eq!(
            config.templates,
            [TaskTemplate {
                id: "week-review".into(),
                name: "Week review".into(),
                key: Some('w'),
                draft: "One {today}\n\nTwo {{ bead_id }}\n".into(),
            }]
        );
    }

    /// `y` and `n` are booleans in YAML 1.1, and `y` is a natural key.
    #[test]
    fn a_bare_y_is_a_key() {
        let config = parse(
            "task_templates:\n  - {id: year-review, key: y, draft: Year}\n",
        );
        assert_eq!(config.templates[0].key, Some('y'));
        assert_eq!(config.templates[0].name, "year-review");
    }

    #[test]
    fn a_broken_entry_is_skipped_and_the_others_keep_working() {
        let good = "  - {id: day, key: d, draft: Day}\n";
        for (broken, says) in [
            ("just text", "must be a mapping"),
            ("{name: No id, draft: x}", "no `id`"),
            ("{id: Week_Review, draft: x}", "lowercase letters"),
            ("{id: 7, draft: x}", "`id` must be text"),
            ("{id: x}", "no `draft`"),
            ("{id: x, draft: '  '}", "no `draft`"),
            ("{id: x, draft: [a, b]}", "`draft` must be text"),
            ("{id: x, name: \"a\\nb\", draft: x}", "one line"),
            ("{id: x, key: ab, draft: x}", "one letter"),
            ("{id: x, key: '1', draft: x}", "one letter"),
            ("{id: x, key: 1, draft: x}", "`key` must be text"),
            ("{id: x, key: q, draft: x}", "closes the list"),
            ("{id: x, key: E, draft: x}", "edits the config"),
            ("{id: x, key: D, draft: x}", "belongs to `day`"),
            ("{id: day, draft: x}", "earlier template"),
        ] {
            let config = parse(&format!(
                "task_templates:\n{good}  - {broken}\n  - {{id: last, draft: Last}}\n"
            ));
            assert_eq!(ids(&config), ["day", "last"], "{broken}");
            assert_eq!(config.warnings.len(), 1, "{broken}");
            let warning = &config.warnings[0];
            assert!(warning.starts_with("task_templates[1]"), "{warning}");
            assert!(warning.contains(says), "{broken}: {warning}");
        }
    }

    #[test]
    fn an_unknown_key_warns_and_the_template_still_works() {
        let config =
            parse("task_templates:\n  - {id: day, draft: Day, icon: sun}\n");
        assert_eq!(ids(&config), ["day"]);
        assert_eq!(
            config.warnings,
            ["task_templates[0] (day): unknown key `icon` is ignored"]
        );
    }

    #[test]
    fn a_block_that_is_no_list_is_an_error() {
        let error = parse_task_templates_config(
            "task_templates: {day: Day}\n",
            Path::new("config.yml"),
        )
        .expect_err("not a list")
        .to_string();
        assert!(error.contains("must be a list"), "{error}");
    }

    #[test]
    fn a_mistake_elsewhere_does_not_hide_the_templates() {
        let config = parse(
            "properties: nonsense\ntask_templates:\n  - {id: day, draft: Day}\n",
        );
        assert_eq!(ids(&config), ["day"]);
    }
}
