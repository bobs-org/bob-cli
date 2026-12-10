//! Scoped album, notebook, and prose menus in capture-complete.

use super::super::model::{Candidates, RouteCandidate, RouteCandidateKind};
use super::{
    result, result_with_config, write_file, CaptureCompleteResult, TempDir,
};
use crate::native::capture_language::CompletionContext;
use std::path::PathBuf;

const SCOPE_CONFIG: &str =
    "capture:\n  route_scopes:\n    1: album\n    2: notebook\n    3: prose\n";

const AREA: &str = "---\ntype: [[area]]\n---\n";

fn album_note(title: &str, noun: &str) -> String {
    format!(
        "---\nparent: \"[[body]]\"\ntype: [[album]]\nrecord: {{noun: {noun}}}\n---\n# {title}\n"
    )
}

struct ScopeVault {
    temp: super::TempDir,
    config: PathBuf,
}

impl ScopeVault {
    fn new(prefix: &str) -> Self {
        let temp = TempDir::new(prefix);
        write_file(&temp.path().join("body.md"), AREA);
        write_file(
            &temp.path().join("sase_blog_zettel.md"),
            &album_note("Zettel", "zettel"),
        );
        write_file(
            &temp.path().join("subscriptions.md"),
            &album_note("Subscriptions", "subscription"),
        );
        write_file(
            &temp.path().join("python.md"),
            "---\nparent: \"[[body]]\"\ntype: \"[[notebook]]\"\n---\n\n# **Python**\n",
        );
        write_file(
            &temp.path().join("vim.md"),
            "---\nparent: \"[[body]]\"\ntype: \"[[notebook]]\"\n---\n\n# **Vim**\n",
        );
        write_file(
            &temp.path().join("vim_plugins.md"),
            "---\nparent: \"[[vim]]\"\ntype: \"[[notebook]]\"\n---\n\n# **Vim** [[plugins]]\n",
        );
        write_file(
            &temp.path().join("sase_blog_contents.md"),
            "---\ntype: [[prose]]\n---\n# Contents\n\n## Intro\n",
        );
        write_file(
            &temp.path().join("word_of_day.md"),
            "---\ntype: [[article]]\n---\n# Word of the day\n\n## Today\n",
        );
        let config = temp.path().join("bob-config.yml");
        write_file(&config, SCOPE_CONFIG);
        Self { temp, config }
    }

    fn complete(&self, raw: &str, cursor: usize) -> CaptureCompleteResult {
        result_with_config(self.temp.path(), &self.config, raw, cursor)
    }
}

fn routes(value: &CaptureCompleteResult) -> &[RouteCandidate] {
    let Candidates::Route(rows) = &value.candidates else {
        panic!("expected route candidates: {value:?}");
    };
    rows
}

fn names(rows: &[RouteCandidate]) -> Vec<&str> {
    rows.iter().map(|row| row.route.as_str()).collect()
}

fn apply(
    raw: &str,
    value: &CaptureCompleteResult,
    replacement: &str,
) -> String {
    format!(
        "{}{}{}",
        &raw[..value.replacement.start],
        replacement,
        &raw[value.replacement.end..]
    )
}

#[test]
fn album_scope_lists_record_rows_with_header() {
    let vault = ScopeVault::new("bob-cli-scope-albums");
    let value = vault.complete("@1", 2);
    assert_eq!(value.context, Some(CompletionContext::Route));
    let scope = value.route_scope.as_ref().expect("route_scope");
    assert_eq!(scope.key, "1");
    assert_eq!(scope.kind.as_str(), "album");
    assert_eq!(scope.label, "Albums");
    assert_eq!(value.query.as_deref(), Some(""));
    let rows = routes(&value);
    assert_eq!(names(rows), ["sase_blog_zettel/", "subscriptions/"]);
    assert!(rows
        .iter()
        .all(|row| row.kind == RouteCandidateKind::Record));
    assert!(rows.iter().all(|row| row.match_kind.is_none()));
    assert!(rows.iter().all(|row| row.replacement.ends_with('/')
        && !row.replacement.ends_with("/ ")));
}

#[test]
fn album_scope_ranks_shared_prefix_and_segment() {
    let vault = ScopeVault::new("bob-cli-scope-album-rank");
    let prefix = vault.complete("@1s", 3);
    assert_eq!(prefix.query.as_deref(), Some("s"));
    let prefix_rows = routes(&prefix);
    assert_eq!(names(prefix_rows), ["sase_blog_zettel/", "subscriptions/"]);
    assert!(prefix_rows
        .iter()
        .all(|row| row.match_kind == Some("prefix")));

    let segment = vault.complete("@1z", 3);
    let segment_rows = routes(&segment);
    assert_eq!(names(segment_rows), ["sase_blog_zettel/"]);
    assert_eq!(segment_rows[0].match_kind, Some("segment"));
}

#[test]
fn ranking_tiers_keep_scan_order_inside_each_tier() {
    let temp = TempDir::new("bob-cli-scope-rank-tiers");
    write_file(&temp.path().join("body.md"), AREA);
    write_file(&temp.path().join("dog.md"), &album_note("Dog", "dog"));
    write_file(&temp.path().join("dog_x.md"), &album_note("Dog x", "dog_x"));
    write_file(
        &temp.path().join("hotdog.md"),
        &album_note("Hotdog", "hotdog"),
    );
    write_file(
        &temp.path().join("my_dog.md"),
        &album_note("My dog", "my_dog"),
    );
    let config = temp.path().join("bob-config.yml");
    write_file(&config, SCOPE_CONFIG);
    let value = result_with_config(temp.path(), &config, "@1dog", 5);
    let rows = routes(&value);
    assert_eq!(names(rows), ["dog/", "dog_x/", "my_dog/", "hotdog/"]);
    assert_eq!(rows[0].match_kind, Some("exact"));
    assert_eq!(rows[1].match_kind, Some("prefix"));
    assert_eq!(rows[2].match_kind, Some("segment"));
    assert_eq!(rows[3].match_kind, Some("substring"));
}

#[test]
fn notebook_scope_lists_nested_notebooks() {
    let vault = ScopeVault::new("bob-cli-scope-notebooks");
    let empty = vault.complete("@2", 2);
    let scope = empty.route_scope.as_ref().expect("route_scope");
    assert_eq!(scope.key, "2");
    assert_eq!(scope.label, "Notebooks");
    assert_eq!(names(routes(&empty)), ["python", "vim", "vim_plugins"]);
    assert!(routes(&empty)
        .iter()
        .all(|row| row.kind == RouteCandidateKind::Notebook));

    let vim = vault.complete("@2vim", 5);
    let rows = routes(&vim);
    assert_eq!(names(rows), ["vim", "vim_plugins"]);
    assert_eq!(rows[0].match_kind, Some("exact"));
    assert_eq!(rows[1].match_kind, Some("prefix"));
    assert!(rows.iter().all(|row| row.continuation.is_none()));
}

#[test]
fn prose_scope_lists_root_prose_and_legacy_article() {
    let vault = ScopeVault::new("bob-cli-scope-prose");
    let value = vault.complete("@3", 2);
    let scope = value.route_scope.as_ref().expect("route_scope");
    assert_eq!(scope.key, "3");
    assert_eq!(scope.kind.as_str(), "prose");
    assert_eq!(scope.label, "Prose notes");
    let rows = routes(&value);
    assert_eq!(names(rows), ["sase_blog_contents", "word_of_day"]);
    assert!(rows.iter().all(|row| row.kind == RouteCandidateKind::Prose));
    assert_eq!(rows[0].replacement, "sase_blog_contents#");
    assert_eq!(rows[1].replacement, "word_of_day#");

    let filtered = vault.complete("@3s", 3);
    let filtered_rows = routes(&filtered);
    assert_eq!(names(filtered_rows), ["sase_blog_contents"]);
    assert_eq!(filtered_rows[0].match_kind, Some("prefix"));
}

#[test]
fn album_accept_opens_record_target_after_slash() {
    let vault = ScopeVault::new("bob-cli-scope-album-accept");
    let raw = "@1";
    let value = vault.complete(raw, 2);
    let album = routes(&value)
        .iter()
        .find(|row| row.route == "sase_blog_zettel/")
        .expect("zettel album");
    assert_eq!(album.replacement, "sase_blog_zettel/");
    let continuation = album.continuation.as_ref().expect("continuation");
    assert!(!continuation.next_missing_field);
    let spliced = apply(raw, &value, &album.replacement);
    assert_eq!(spliced, "@sase_blog_zettel/");
    assert_eq!(
        continuation.cursor,
        value.replacement.start + album.replacement.len()
    );
    let next = vault.complete(&spliced, continuation.cursor);
    assert_eq!(next.context, Some(CompletionContext::RecordTarget));
    assert!(next.route_scope.is_none());
}

#[test]
fn prose_accept_opens_section_menu_after_hash() {
    let vault = ScopeVault::new("bob-cli-scope-prose-accept");
    let raw = "@3s";
    let value = vault.complete(raw, 3);
    let prose = &routes(&value)[0];
    assert_eq!(prose.replacement, "sase_blog_contents#");
    let continuation = prose.continuation.as_ref().expect("continuation");
    let spliced = apply(raw, &value, &prose.replacement);
    assert_eq!(spliced, "@sase_blog_contents#");
    let next = vault.complete(&spliced, continuation.cursor);
    assert_eq!(next.context, Some(CompletionContext::Section));
    assert!(next.route_scope.is_none());
}

#[test]
fn digit_followed_by_digit_stays_an_ordinary_route() {
    let vault = ScopeVault::new("bob-cli-scope-ten");
    let value = vault.complete("@10", 3);
    assert!(value.route_scope.is_none());
    assert_eq!(value.context, Some(CompletionContext::Route));
    assert!(routes(&value).is_empty());
}

#[test]
fn unconfigured_digit_keeps_unscoped_ranking() {
    let vault = ScopeVault::new("bob-cli-scope-unconfigured");
    write_file(&vault.temp.path().join("sase_blog_v1_draft.md"), AREA);
    let value = result(vault.temp.path(), "@1", 2);
    assert!(value.route_scope.is_none());
    let rows = routes(&value);
    assert!(
        rows.iter().any(|row| row.route == "sase_blog_v1_draft"),
        "{rows:?}"
    );
    assert!(
        rows.iter().all(|row| row.kind != RouteCandidateKind::Prose),
        "{rows:?}"
    );
}

#[test]
fn empty_domain_returns_route_scope_with_zero_rows() {
    let temp = TempDir::new("bob-cli-scope-empty-domain");
    write_file(&temp.path().join("body.md"), AREA);
    let config = temp.path().join("bob-config.yml");
    write_file(&config, SCOPE_CONFIG);
    let value = result_with_config(temp.path(), &config, "@1", 2);
    let scope = value.route_scope.as_ref().expect("route_scope");
    assert_eq!(scope.label, "Albums");
    assert!(routes(&value).is_empty());
    assert_eq!(value.initial_selection, Some("none"));
}

#[test]
fn empty_match_set_is_not_an_error() {
    let vault = ScopeVault::new("bob-cli-scope-empty-match");
    let value = vault.complete("@1zzz", 5);
    assert!(value.route_scope.is_some());
    assert!(routes(&value).is_empty());
    assert_eq!(value.initial_selection, Some("none"));
}

#[test]
fn trailing_album_scope_still_answers_from_the_album_domain() {
    let vault = ScopeVault::new("bob-cli-scope-trailing");
    let raw = "Make zettel @1s";
    let value = vault.complete(raw, raw.len());
    let scope = value.route_scope.as_ref().expect("route_scope");
    assert_eq!(scope.key, "1");
    assert_eq!(
        names(routes(&value)),
        ["sase_blog_zettel/", "subscriptions/"]
    );
}
