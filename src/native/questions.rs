//! The one rule for what counts as a question task, and the `bob questions`
//! commands.
//!
//! A question is a `#task` whose effective type is `questions.type`. Every
//! reader and writer that treats questions specially asks this module, so
//! they cannot disagree about which tasks are protected. The contract is
//! `docs/questions.md`.

mod album;
mod answer;
mod answers_block;
mod check;
pub(crate) mod cli;
pub(crate) mod close;
mod decline;
pub(crate) mod draft;
mod file;
pub(crate) mod lookup;
pub(crate) mod nest;
mod note_edit;
mod vault;

#[cfg(test)]
pub(crate) use file::FILINGS_PLANNED;

use std::path::Path;

use super::{
    collect_done::{has_task_tag, trailing_block_id_in_line},
    config::PlanConfig,
    event_task::parse_event_span,
    plan_budget::normalize_component,
    pomodoro_homes::{HomeResolver, HomeSource},
    pomodoro_themes::suggest::{effective_type_key, is_reading_task},
    project_dependencies::is_project_task_id,
    projects::contains_tag,
    ref_tasks::{strip_blockquote_prefix, task_mark},
    task_complete::is_recurring_task_line,
    task_status_hooks::canonical_daily_date,
};

/// Whether `line`, a task living in `residence_path`, is a question task.
///
/// Closed tasks count too: a Done question is still a question. Without a
/// `questions:` block the answer is always no, and no note is read.
pub(crate) fn is_question_task<S: HomeSource>(
    source: &mut HomeResolver<S>,
    cfg: &PlanConfig,
    residence_path: &Path,
    line: &str,
) -> bool {
    if cfg.question_type().is_none() || !can_be_question(residence_path, line) {
        return false;
    }
    let key = effective_type_key(
        source,
        cfg.reading_theme(),
        cfg.default_type(),
        residence_path,
        line,
    );
    is_question_of_type(cfg, residence_path, line, key.as_deref())
}

/// [`is_question_task`] for a caller that already resolved the task's
/// effective type key.
pub(crate) fn is_question_of_type(
    cfg: &PlanConfig,
    residence_path: &Path,
    line: &str,
    effective_key: Option<&str>,
) -> bool {
    let (Some(question), Some(key)) = (cfg.question_type(), effective_key)
    else {
        return false;
    };
    normalize_component(question) == key
        && can_be_question(residence_path, line)
}

/// Whether this kind of line may be a question at all. Recurring tasks,
/// Event Tasks, reading tasks, `^prj` lines, and `#gtd` checklist rows keep
/// their own close rules whatever their type is.
fn can_be_question(residence_path: &Path, line: &str) -> bool {
    let task = strip_blockquote_prefix(line);
    let is_event = canonical_daily_date(residence_path).is_some()
        && parse_event_span(task).is_some();
    let block_id = trailing_block_id_in_line(task);
    task_mark(task).is_some()
        && has_task_tag(task)
        && !is_recurring_task_line(task)
        && !is_event
        && !is_reading_task(task)
        && !is_project_task_id(block_id.as_deref())
        && !contains_tag(task, "#gtd")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::native::{
        config::parse_plan_config, pomodoro_homes::DiskHomeSource,
    };

    const NOTE: &str = "sase_bob.md";
    const DAY: &str = "2026/20261222.md";

    fn config(text: &str) -> PlanConfig {
        parse_plan_config(text, Path::new("/config.yml")).expect("config")
    }

    fn on() -> PlanConfig {
        config("questions:\n  type: QUESTION\n  album: question\n")
    }

    /// A vault whose `asks` area defaults its tasks to QUESTION.
    fn vault() -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("temp vault");
        for (name, frontmatter) in [
            (NOTE, "type: \"[[area]]\"\ntask_type: BUILD"),
            ("asks.md", "type: \"[[area]]\"\ntask_type: QUESTION"),
        ] {
            fs::write(
                temp.path().join(name),
                format!("---\n{frontmatter}\n---\n"),
            )
            .expect("write note");
        }
        temp
    }

    fn is_question(cfg: &PlanConfig, residence: &str, line: &str) -> bool {
        let vault = vault();
        let mut source = HomeResolver::new(DiskHomeSource::new(vault.path()));
        is_question_task(&mut source, cfg, Path::new(residence), line)
    }

    #[test]
    fn the_effective_type_decides() {
        for (residence, line, expected) in [
            (NOTE, "- [ ] #task Pair it? [type:: QUESTION] ^pair", true),
            (NOTE, "- [ ] #task Pair it [type:: question] ^pair", true),
            (NOTE, "- [ ] #task Pair it [theme:: QUESTION]", true),
            (NOTE, "  - [/] #task Pair it [type:: QUESTION] ^pair", true),
            (NOTE, "> - [ ] #task Pair it [type:: QUESTION]", true),
            // Inherited from the note.
            ("asks.md", "- [ ] #task Pair it ^pair", true),
            ("asks.md", "- [ ] #task Pair it [type:: BUILD] ^pair", false),
            // Done and cancelled questions are still questions.
            (NOTE, "- [x] #task Pair it [type:: QUESTION] ^pair", true),
            (NOTE, "- [-] #task Pair it [type:: QUESTION] ^pair", true),
            // A question mark means nothing.
            (NOTE, "- [ ] #task Pair it? ^pair", false),
        ] {
            assert_eq!(is_question(&on(), residence, line), expected, "{line}");
        }
    }

    #[test]
    fn a_default_type_can_be_the_question_type() {
        let cfg = config(
            "plan:\n  default_type: QUESTION\nquestions:\n  type: QUESTION\n  album: question\n",
        );
        assert!(is_question(&cfg, "loose.md", "- [ ] #task Pair it ^pair"));
        assert!(!is_question(&cfg, NOTE, "- [ ] #task Pair it ^pair"));
    }

    #[test]
    fn other_task_kinds_never_count() {
        for (residence, line) in [
            (
                NOTE,
                "- [ ] #task Ask [type:: QUESTION] [repeat:: every day]",
            ),
            (NOTE, "- [ ] #task Ask [type:: QUESTION] 🔁 every day"),
            (NOTE, "- [ ] #task #ref Ask [type:: QUESTION] ^ref-ask"),
            (NOTE, "- [ ] #task Ask [type:: QUESTION] ^ref-ask"),
            (NOTE, "- [ ] #task #prj Ask [type:: QUESTION] ^prj"),
            (NOTE, "- [ ] #task #gtd #pre Ask [type:: QUESTION]"),
            (DAY, "- [ ] #task **0900-0930** Ask [type:: QUESTION] ^ask"),
            // Not a task at all.
            (NOTE, "- [ ] Ask [type:: QUESTION] ^ask"),
            (NOTE, "- #task Ask [type:: QUESTION] ^ask"),
        ] {
            assert!(!is_question(&on(), residence, line), "{line}");
        }
        // Outside a daily note a leading span is ordinary prose.
        assert!(is_question(
            &on(),
            NOTE,
            "- [ ] #task **0900-0930** Ask [type:: QUESTION] ^ask"
        ));
    }

    #[test]
    fn nothing_is_a_question_while_the_block_is_absent() {
        let off = config("types:\n  QUESTION: auto\n");
        assert!(!is_question(
            &off,
            NOTE,
            "- [ ] #task Pair it? [type:: QUESTION] ^pair"
        ));
        assert!(!is_question(&off, "asks.md", "- [ ] #task Pair it ^pair"));
    }
}
