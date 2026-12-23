//! The `questions:` block: which task type is a question and which album
//! keeps the answers. The contract is `docs/questions.md`.

use std::path::Path;

use super::{ConfigError, RawConfig, ThemesConfig};
use crate::native::{
    plan_budget::normalize_component, reserved_tags,
    task_fields::canonical_theme_name,
};

/// The parsed `questions:` block. A missing or null block means no task is a
/// question task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuestionsConfig {
    /// Canonical task type name, e.g. `QUESTION`.
    pub(crate) task_type: String,
    /// Route of the album that keeps answers, e.g. `question`.
    pub(crate) album: String,
}

/// Read the `questions:` block. `Ok(None)` is the off state; a broken block
/// is an error, so a caller that must refuse can refuse.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn load_questions_config(
    path: &Path,
) -> Result<Option<QuestionsConfig>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(ConfigError::Read(format!(
                "read {}: {error}",
                path.display()
            )));
        }
    };
    let config: RawConfig = serde_yaml::from_str(&text).map_err(|error| {
        ConfigError::Invalid(format!("parse {}: {error}", path.display()))
    })?;
    questions_config_from_value(config.questions.as_ref(), path)
}

/// Parse an already extracted `questions:` value.
pub(crate) fn questions_config_from_value(
    value: Option<&serde_yaml::Value>,
    path: &Path,
) -> Result<Option<QuestionsConfig>, ConfigError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let path_display = path.display();
    if !value.is_mapping() {
        return Err(ConfigError::Invalid(format!(
            "questions in {path_display} must be a mapping"
        )));
    }
    let Some(task_type) = question_type_from_value(Some(value)) else {
        return Err(ConfigError::Invalid(format!(
            "questions.type in {path_display} must be a single task type name"
        )));
    };
    let album = value
        .get("album")
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|album| is_album_route(album))
        .ok_or_else(|| {
            ConfigError::Invalid(format!(
                "questions.album in {path_display} must be an album's note name without .md, such as question"
            ))
        })?;
    Ok(Some(QuestionsConfig {
        task_type,
        album: album.to_string(),
    }))
}

/// Just the question type of a `questions:` value. Type protection needs
/// nothing else, so a broken `album` never switches it off.
pub(super) fn question_type_from_value(
    value: Option<&serde_yaml::Value>,
) -> Option<String> {
    value?
        .get("type")?
        .as_str()
        .and_then(canonical_theme_name)
        .filter(|name| !reserved_tags::is_reserved_type_name(name))
}

/// The warning a `questions:` block earns next to the `types:` vocabulary: a
/// broken block, or a question type that `types:` does not declare.
pub(super) fn questions_warning(
    value: Option<&serde_yaml::Value>,
    types: Option<&ThemesConfig>,
    path: &Path,
) -> Option<String> {
    let questions = match questions_config_from_value(value, path) {
        Ok(questions) => questions?,
        Err(error) => return Some(error.to_string()),
    };
    let name = questions.task_type;
    if types.is_some_and(|types| types.contains(&normalize_component(&name))) {
        return None;
    }
    Some(format!(
        "questions.type {name} is missing from types: in {}; add {name} there",
        path.display()
    ))
}

fn is_album_route(album: &str) -> bool {
    !album.is_empty()
        && !album.ends_with(".md")
        && !album.contains(['[', ']', '|', '#', '\\', '\n'])
        && album
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::config::{
        parse_plan_config, themes::theme_sources_from_text,
    };

    const BLOCK: &str = "questions:\n  type: question\n  album: question\n";

    fn path() -> &'static Path {
        Path::new("/config.yml")
    }

    fn parse(text: &str) -> Result<Option<QuestionsConfig>, ConfigError> {
        let raw: RawConfig = serde_yaml::from_str(text).expect("YAML");
        questions_config_from_value(raw.questions.as_ref(), path())
    }

    #[test]
    fn missing_file_and_block_are_off() {
        assert_eq!(
            load_questions_config(Path::new("/definitely/missing.yml"))
                .expect("missing file"),
            None
        );
        for text in ["plan:\n  max_links: 3\n", "questions:\n"] {
            assert_eq!(parse(text).expect(text), None, "{text}");
            assert_eq!(
                parse_plan_config(text, path()).expect(text).question_type(),
                None
            );
            assert_eq!(
                theme_sources_from_text(text, path()).questions_warning,
                None
            );
        }
    }

    #[test]
    fn parses_the_type_in_catalog_spelling() {
        assert_eq!(
            parse(BLOCK).expect("valid"),
            Some(QuestionsConfig {
                task_type: "QUESTION".to_string(),
                album: "question".to_string(),
            })
        );
        assert_eq!(
            parse_plan_config(BLOCK, path())
                .expect("plan parses")
                .question_type(),
            Some("QUESTION")
        );
    }

    #[test]
    fn rejects_broken_blocks_by_key() {
        for (text, key) in [
            ("questions: [QUESTION]\n", "questions in"),
            ("questions:\n  album: question\n", "questions.type"),
            (
                "questions:\n  type: 7\n  album: question\n",
                "questions.type",
            ),
            (
                "questions:\n  type: BUILD + FIX\n  album: question\n",
                "questions.type",
            ),
            (
                "questions:\n  type: OFF\n  album: question\n",
                "questions.type",
            ),
            ("questions:\n  type: QUESTION\n", "questions.album"),
            (
                "questions:\n  type: QUESTION\n  album: question.md\n",
                "questions.album",
            ),
            (
                "questions:\n  type: QUESTION\n  album: ../question\n",
                "questions.album",
            ),
        ] {
            let error = parse(text).expect_err(text);
            assert!(error.message().contains(key), "{text}: {error}");
            // The type catalog reports it, and `plan:` still loads.
            assert_eq!(
                theme_sources_from_text(text, path()).questions_warning,
                Some(error.to_string()),
                "{text}"
            );
            parse_plan_config(text, path()).expect(text);
        }
    }

    #[test]
    fn a_broken_album_keeps_the_type_protected() {
        let plan = parse_plan_config(
            "questions:\n  type: QUESTION\n  album: 7\n",
            path(),
        )
        .expect("plan parses");
        assert_eq!(plan.question_type(), Some("QUESTION"));
    }

    #[test]
    fn warns_when_types_does_not_declare_the_question_type() {
        for types in ["", "types:\n  BUILD: yellow\n"] {
            let text = format!("{types}{BLOCK}");
            let warning = theme_sources_from_text(&text, path())
                .questions_warning
                .expect("undeclared type warns");
            assert_eq!(
                warning,
                "questions.type QUESTION is missing from types: in /config.yml; add QUESTION there"
            );
        }
        let declared = format!("types:\n  Question: auto\n{BLOCK}");
        assert_eq!(
            theme_sources_from_text(&declared, path()).questions_warning,
            None
        );
        // A broken `types:` block already warns; one report is enough.
        let broken = format!("types: [QUESTION]\n{BLOCK}");
        let sources = theme_sources_from_text(&broken, path());
        assert!(sources.warning.is_some());
        assert_eq!(sources.questions_warning, None);
    }
}
