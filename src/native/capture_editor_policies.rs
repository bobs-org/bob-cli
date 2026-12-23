//! The config and bounded route lookups behind one draft's editor parse.
//!
//! `capture-complete`'s `%` menu and `capture-rewrite`'s `%sa` expansion ask
//! the same question of the same line, so both load their policies here and
//! cannot answer it from different defaults. Only the notes a draft's routes
//! name are opened, and never the whole vault. Each config section costs a
//! YAML parse on a keystroke, so one that no token in the draft can consult
//! stays unread.

use std::{collections::HashSet, path::Path};

use super::{
    capture_language::{
        question_answer::QuestionPolicy, CaptureParseOptions,
        EditorParseOptions, NotebookRoutePolicy, RecordRoutePolicy,
    },
    capture_notebooks, capture_record,
    config::{
        self, agents::AgentsConfig, capture::RouteScopesConfig, TaskTagsConfig,
    },
    url_routing::UrlRoutingPolicy,
};

pub(crate) struct EditorPolicies {
    /// `None` also when the draft holds no URL.
    pub(crate) url_routing: Option<UrlRoutingPolicy>,
    pub(crate) record: RecordRoutePolicy,
    notebook: NotebookRoutePolicy,
    /// Empty until [`Self::with_questions`]: telling a question from another
    /// task opens the vault, and most callers get the same answer without it.
    questions: QuestionPolicy,
    /// `None` also when the draft holds no `$` token.
    priority_level_count: Option<u32>,
    route_scopes: RouteScopesConfig,
    task_tags: TaskTagsConfig,
    agents: Option<AgentsConfig>,
}

impl EditorPolicies {
    /// Read the config and the route heads `raw_text` names under `bob_dir`.
    pub(crate) fn load(bob_dir: &Path, raw_text: &str) -> Self {
        let config_path = config::config_path();
        let (route_scopes, task_tags) =
            config::load_route_scopes_and_task_tags(&config_path);
        Self {
            url_routing: may_hold_url(raw_text)
                .then(|| config::load_highlights_config(&config_path).ok())
                .flatten()
                .as_ref()
                .map(UrlRoutingPolicy::from_highlights),
            record: capture_record::record_policy_for_draft(bob_dir, raw_text),
            notebook: capture_notebooks::notebook_policy_for_draft(
                bob_dir, raw_text,
            ),
            questions: QuestionPolicy::default(),
            priority_level_count: raw_text
                .contains('$')
                .then(config::loaded_priority_level_count)
                .flatten(),
            route_scopes,
            task_tags,
            agents: config::load_agents_config(&config_path).ok(),
        }
    }

    /// The same policies, with these tasks of the draft taken as questions.
    pub(crate) fn with_questions(self, questions: QuestionPolicy) -> Self {
        Self { questions, ..self }
    }

    /// Whether `edited` names anything that policies loaded for `loaded` may
    /// not cover.
    pub(crate) fn may_read_more(edited: &str, loaded: &str) -> bool {
        let known = policy_words(loaded).collect::<HashSet<_>>();
        policy_words(edited).any(|word| !known.contains(word))
    }

    /// The same policies for a strict parse, as an unforced `bob capture` of
    /// the draft would build them.
    pub(crate) fn capture_options(&self) -> CaptureParseOptions<'_> {
        let options = self.options();
        CaptureParseOptions {
            url_routing: options.url_routing,
            record_policy: options.record_policy,
            question_policy: options.question_policy,
            notebook_policy: options.notebook_policy,
            explicit_destination: false,
            recognize_lists: true,
            has_global_destination: false,
            global_route: None,
            forced_task: None,
            forced_drawer: None,
            priority_level_count: options.priority_level_count,
            route_scopes: options.route_scopes,
            task_tags: options.task_tags,
            machines: options.machines,
            sase_blocks: options.sase_blocks,
            allow_empty_sase_preload: false,
        }
    }

    pub(crate) fn options(&self) -> EditorParseOptions<'_> {
        EditorParseOptions {
            url_routing: self.url_routing.as_ref(),
            has_global_destination: false,
            record_policy: Some(&self.record),
            question_policy: Some(&self.questions),
            notebook_policy: Some(&self.notebook),
            known_drawer_keys: None,
            global_route: None,
            priority_level_count: self.priority_level_count,
            route_scopes: Some(&self.route_scopes.scopes),
            task_tags: Some(&self.task_tags.catalog),
            machines: self.agents.as_ref().map(|agents| &agents.machines),
            sase_blocks: true,
        }
    }
}

/// The parts of a draft that [`EditorPolicies::load`] reads something for.
fn policy_words(raw_text: &str) -> impl Iterator<Item = &str> {
    raw_text
        .split_whitespace()
        .filter(|word| word.contains(['@', '$']) || may_hold_url(word))
}

/// URL routing admits only `http` and `https`, in any case.
fn may_hold_url(raw_text: &str) -> bool {
    raw_text
        .as_bytes()
        .windows(4)
        .any(|word| word.eq_ignore_ascii_case(b"http"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_is_read_only_for_a_token_that_consults_it() {
        let vault = Path::new("/nonexistent-vault");
        let plain = EditorPolicies::load(vault, "Fix @work:demo %o:agent %sa");
        assert!(plain.options().url_routing.is_none());
        assert!(plain.options().priority_level_count.is_none());
        assert!(plain.options().record_policy.is_some());
        assert!(plain.options().notebook_policy.is_some());
        for url in ["https://example.com/a %sa", "HTTP://example.com %sa"] {
            let policies = EditorPolicies::load(vault, url);
            assert!(policies.options().url_routing.is_some(), "{url}");
        }
        for (edited, more) in [
            ("Fix @work:demo\n- see left == right", false),
            ("Fix @work:demo\n- ask @dana", true),
            ("Fix @work:demo\n- HTTPS://example.com", true),
            ("Fix @work:demo\n- costs $3", true),
        ] {
            let loaded = "Fix @work:demo %c";
            assert_eq!(
                EditorPolicies::may_read_more(edited, loaded),
                more,
                "{edited}"
            );
        }
        let priority = EditorPolicies::load(vault, "Fix $1 %sa");
        assert_eq!(
            priority.options().priority_level_count,
            config::loaded_priority_level_count()
        );
    }
}
