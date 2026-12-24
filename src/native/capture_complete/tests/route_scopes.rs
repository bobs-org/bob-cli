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

// ---- Rule-B unique route-scope auto-apply (`route_scope_expand: unique`).

const EXPAND_CONFIG: &str = "capture:\n  route_scopes:\n    1: album\n    2: notebook\n    3: prose\n  route_scope_expand: unique\n";

impl ScopeVault {
    fn expanding(prefix: &str) -> Self {
        let vault = Self::new(prefix);
        write_file(&vault.config, EXPAND_CONFIG);
        vault
    }
}

fn row<'a>(
    value: &'a CaptureCompleteResult,
    route: &str,
) -> &'a RouteCandidate {
    routes(value)
        .iter()
        .find(|row| row.route == route)
        .unwrap_or_else(|| panic!("{route} row: {value:?}"))
}

fn expanded<'a>(value: &'a CaptureCompleteResult) -> &'a RouteCandidate {
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    &routes(value)[proposal.index]
}

#[test]
fn bare_scope_digit_never_expands_but_rows_carry_accelerators() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-bare");
    let albums = vault.complete("@1", 2);
    assert!(albums.auto_apply.is_none(), "{albums:?}");
    assert_eq!(
        row(&albums, "sase_blog_zettel/").accelerator.as_deref(),
        Some("b")
    );
    assert_eq!(
        row(&albums, "subscriptions/").accelerator.as_deref(),
        Some("su")
    );

    let notebooks = vault.complete("@2", 2);
    assert!(notebooks.auto_apply.is_none(), "{notebooks:?}");
    assert_eq!(row(&notebooks, "python").accelerator.as_deref(), Some("py"));
    // Every query reaching `vim` also reaches `vim_plugins`.
    assert_eq!(row(&notebooks, "vim").accelerator, None);
    assert_eq!(
        row(&notebooks, "vim_plugins").accelerator.as_deref(),
        Some("pl")
    );

    let prose = vault.complete("@3", 2);
    assert!(prose.auto_apply.is_none(), "{prose:?}");
    assert_eq!(
        row(&prose, "sase_blog_contents").accelerator.as_deref(),
        Some("s")
    );
    assert_eq!(row(&prose, "word_of_day").accelerator.as_deref(), Some("w"));
}

#[test]
fn album_segment_and_prefix_queries_expand_to_the_record_route() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-album");
    for (raw, peel) in [("@1z", "1"), ("@1sa", "1s")] {
        let value = vault.complete(raw, raw.len());
        let proposal = value.auto_apply.as_ref().expect("auto_apply");
        let album = expanded(&value);
        assert_eq!(album.route, "sase_blog_zettel/", "{raw}");
        assert_eq!(album.replacement, "sase_blog_zettel/", "{raw}");
        assert_eq!(proposal.peel.text, peel, "{raw}");
        assert_eq!(proposal.peel.cursor_after, 1 + peel.len(), "{raw}");
        assert_eq!(proposal.overtype, None, "{raw}");

        let spliced = apply(raw, &value, &album.replacement);
        assert_eq!(spliced, "@sase_blog_zettel/");
        let continuation = album.continuation.as_ref().expect("continuation");
        assert_eq!(continuation.cursor, spliced.len());
        let next = vault.complete(&spliced, continuation.cursor);
        assert_eq!(next.context, Some(CompletionContext::RecordTarget));
    }
}

#[test]
fn shared_album_prefix_stays_a_menu() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-album-menu");
    let value = vault.complete("@1s", 3);
    assert!(value.auto_apply.is_none(), "{value:?}");
    assert_eq!(
        names(routes(&value)),
        ["sase_blog_zettel/", "subscriptions/"]
    );
}

#[test]
fn notebook_prefix_expands_with_overtype() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-notebook");
    let raw = "@2py";
    let value = vault.complete(raw, raw.len());
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    let notebook = expanded(&value);
    assert_eq!(notebook.route, "python");
    assert_eq!(notebook.replacement, "python");
    assert_eq!(proposal.peel.text, "2p");
    assert_eq!(proposal.peel.cursor_after, 3);
    assert_eq!(proposal.overtype.as_deref(), Some("thon"));
    assert_eq!(apply(raw, &value, &notebook.replacement), "@python");

    // A one-letter `p` reaches `python` and the `plugins` segment.
    assert!(vault.complete("@2p", 3).auto_apply.is_none());

    // Exact `python` still expands (the token changes) with nothing left
    // to absorb.
    let exact = vault.complete("@2python", 8);
    let proposal = exact.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(expanded(&exact).route, "python");
    assert_eq!(proposal.overtype, None);
}

#[test]
fn lone_notebook_header_expands_wherever_it_sits_in_the_draft() {
    // The expanded header's next step is its note, so nothing after or
    // before it may stop the expansion.
    let vault = ScopeVault::expanding("bob-cli-scope-expand-notebook-lone");
    for (raw, cursor, after) in [
        ("@2py", 4, "@python"),
        ("@2py\n", 4, "@python\n"),
        ("@2py\n- ", 4, "@python\n- "),
        ("@2py\n\nNext task @body", 4, "@python\n\nNext task @body"),
        (
            "First task @body\n\n@2py",
            22,
            "First task @body\n\n@python",
        ),
    ] {
        let value = vault.complete(raw, cursor);
        let notebook = expanded(&value);
        assert_eq!(notebook.route, "python", "{raw:?}");
        assert_eq!(apply(raw, &value, &notebook.replacement), after);
    }

    // A task row under the header still cannot land on a notebook.
    for raw in ["@2py\n- [ ] task", "@2py\n- [ ] "] {
        let value = vault.complete(raw, 4);
        assert!(value.auto_apply.is_none(), "{raw:?}: {value:?}");
    }
}

#[test]
fn notebook_segment_match_overtypes_the_rest_of_its_segment() {
    // A notebook row has no continuation, so a segment match absorbs the
    // stem letters after the matched segment prefix, just as a stem
    // prefix does.
    let vault = ScopeVault::expanding("bob-cli-scope-expand-notebook-seg");
    let value = vault.complete("@2pl", 4);
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(expanded(&value).route, "vim_plugins");
    assert!(expanded(&value).continuation.is_none());
    assert_eq!(proposal.overtype.as_deref(), Some("ugins"));
}

#[test]
fn rows_that_continue_into_a_menu_never_overtype() {
    // Album and prose rows continue into the record or section menu, so
    // the next letters filter that menu instead, prefix or segment alike.
    let vault = ScopeVault::expanding("bob-cli-scope-expand-continuing");
    for raw in ["@1z", "@1sa", "@1sub", "@3s", "@3con"] {
        let value = vault.complete(raw, raw.len());
        let proposal = value.auto_apply.as_ref().expect("auto_apply");
        assert!(expanded(&value).continuation.is_some(), "{raw}");
        assert_eq!(proposal.overtype, None, "{raw}");
    }
}

#[test]
fn overtype_starts_after_the_leftmost_matching_segment() {
    use super::super::auto_apply::{decorate_route_scope, RouteScopeExpansion};
    use crate::native::capture_language::{
        self, EditorParseOptions, RouteScopeKind,
    };
    use std::collections::BTreeMap;

    // A bare-stem project row needs no vault read to prove its route.
    let vault = ScopeVault::expanding("bob-cli-scope-expand-overtype-seg");
    let scopes = BTreeMap::from([('6', RouteScopeKind::Project)]);
    let options = EditorParseOptions {
        route_scopes: Some(&scopes),
        ..EditorParseOptions::routing_off()
    };
    let overtype = |stem: &str, raw: &str| {
        let field =
            capture_language::completion_field_at_with(raw, raw.len(), None)
                .expect("route field");
        let row = RouteCandidate {
            replacement: stem.to_string(),
            route: stem.to_string(),
            label: stem.to_string(),
            kind: RouteCandidateKind::Project,
            status: None,
            match_kind: None,
            emoji: None,
            count: None,
            record_type: None,
            title: None,
            summary: None,
            owner: None,
            breadcrumb: None,
            role: None,
            continuation: None,
            accelerator: None,
            consequence: None,
        };
        let mut candidates = Candidates::Route(vec![row]);
        let domain = [stem.to_string()];
        decorate_route_scope(
            &mut candidates,
            &RouteScopeExpansion {
                bob_dir: vault.temp.path(),
                key: "6",
                kind: RouteScopeKind::Project,
                domain: &domain,
                expand_unique: true,
            },
            CompletionContext::Route,
            raw,
            raw.len(),
            &field,
            None,
            &options,
        )
        .map(|proposal| proposal.overtype)
    };
    // `set` begins two segments; the leftmost one is the match.
    assert_eq!(
        overtype("sase_set_settings", "@6set"),
        Some(Some("_settings".to_string()))
    );
    // A mixed-case stem keeps its own letters, matched ignoring case.
    assert_eq!(
        overtype("Vim-Plugins", "@6plu"),
        Some(Some("gins".to_string()))
    );
    // The last segment typed in full leaves nothing to absorb.
    assert_eq!(overtype("vim_plugins", "@6plugins"), Some(None));
}

#[test]
fn exact_stem_that_prefixes_another_stem_stays_a_menu() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-vim");
    let vim = vault.complete("@2vim", 5);
    assert!(vim.auto_apply.is_none(), "{vim:?}");
    assert_eq!(names(routes(&vim)), ["vim", "vim_plugins"]);
    assert_eq!(routes(&vim)[0].match_kind, Some("exact"));

    let temp = TempDir::new("bob-cli-scope-expand-dog");
    write_file(&temp.path().join("body.md"), AREA);
    write_file(&temp.path().join("dog.md"), &album_note("Dog", "dog"));
    write_file(&temp.path().join("dog_x.md"), &album_note("Dog x", "dog_x"));
    let config = temp.path().join("bob-config.yml");
    write_file(&config, EXPAND_CONFIG);
    let dog = result_with_config(temp.path(), &config, "@1dog", 5);
    assert!(dog.auto_apply.is_none(), "{dog:?}");
    assert_eq!(names(routes(&dog)), ["dog/", "dog_x/"]);
    let dog_x = result_with_config(temp.path(), &config, "@1dog_", 6);
    assert_eq!(expanded(&dog_x).route, "dog_x/");
}

#[test]
fn prose_prefix_expands_to_the_section_menu() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-prose");
    let raw = "@3s";
    let value = vault.complete(raw, raw.len());
    let proposal = value.auto_apply.as_ref().expect("auto_apply");
    let prose = expanded(&value);
    assert_eq!(prose.replacement, "sase_blog_contents#");
    assert_eq!(proposal.peel.text, "3");
    assert_eq!(proposal.overtype, None);
    let spliced = apply(raw, &value, &prose.replacement);
    let continuation = prose.continuation.as_ref().expect("continuation");
    let next = vault.complete(&spliced, continuation.cursor);
    assert_eq!(next.context, Some(CompletionContext::Section));
}

#[test]
fn trailing_scope_expands_at_the_item_end() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-trailing");
    let raw = "Make zettel @1z";
    let value = vault.complete(raw, raw.len());
    let album = expanded(&value);
    assert_eq!(album.route, "sase_blog_zettel/");
    assert_eq!(
        apply(raw, &value, &album.replacement),
        "Make zettel @sase_blog_zettel/"
    );
    let prose_raw = "Contents idea @3s";
    let prose = vault.complete(prose_raw, prose_raw.len());
    assert_eq!(expanded(&prose).replacement, "sase_blog_contents#");
}

#[test]
fn dot_alias_reaches_the_scope_and_pasted_dot_stays_literal() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-dot");
    let rewrite = crate::native::capture_language::rewrite_draft(".", Some(1));
    assert_eq!(rewrite.text, "@");
    let typed = format!("{}1z", rewrite.text);
    let value = vault.complete(&typed, typed.len());
    assert_eq!(expanded(&value).route, "sase_blog_zettel/");

    let pasted = vault.complete(".1z", 3);
    assert!(pasted.auto_apply.is_none(), "{pasted:?}");
    assert!(pasted.route_scope.is_none(), "{pasted:?}");
}

#[test]
fn expansion_is_off_unless_configured_unique() {
    let vault = ScopeVault::new("bob-cli-scope-expand-off");
    let value = vault.complete("@1z", 3);
    assert!(value.route_scope.is_some());
    assert!(value.auto_apply.is_none(), "{value:?}");
    assert!(routes(&value).iter().all(|row| row.accelerator.is_none()));

    write_file(
        &vault.config,
        "capture:\n  route_scopes:\n    1: album\n  route_scope_expand: off\n",
    );
    let off = vault.complete("@1z", 3);
    assert!(off.auto_apply.is_none(), "{off:?}");
    assert!(routes(&off).iter().all(|row| row.accelerator.is_none()));
}

#[test]
fn caret_inside_token_or_unparseable_destination_never_expands() {
    let vault = ScopeVault::expanding("bob-cli-scope-expand-guards");
    // Caret after `z` with more token text behind it.
    let inside = vault.complete("@1zq", 3);
    assert!(inside.auto_apply.is_none(), "{inside:?}");
    // A typed task cannot land on an album: the reparse gains
    // `record_marker_unsupported`, so the menu stays.
    let typed = "#fix Title @1z";
    let task = vault.complete(typed, typed.len());
    assert!(task.route_scope.is_some(), "{task:?}");
    assert!(task.auto_apply.is_none(), "{task:?}");
}

#[test]
fn hidden_competitor_beyond_visible_rows_blocks_expansion() {
    let temp = TempDir::new("bob-cli-scope-expand-hidden");
    write_file(&temp.path().join("body.md"), AREA);
    // Thirty albums ahead of the target in scan order, so a client that
    // shows the first dozen rows never sees `zz_zebra/`.
    for index in 0..30 {
        let stem = format!("album_{index:02}_zen");
        write_file(
            &temp.path().join(format!("{stem}.md")),
            &album_note(&stem, &stem),
        );
    }
    write_file(
        &temp.path().join("zz_zebra.md"),
        &album_note("Zebra", "zebra"),
    );
    let config = temp.path().join("bob-config.yml");
    write_file(&config, EXPAND_CONFIG);
    // `zeb` matches only the hidden last row: it expands.
    let unique = result_with_config(temp.path(), &config, "@1zeb", 5);
    assert_eq!(expanded(&unique).route, "zz_zebra/");
    // `ze` is a segment prefix of all 31 albums: no proposal.
    let shared = result_with_config(temp.path(), &config, "@1ze", 4);
    assert!(shared.auto_apply.is_none(), "{shared:?}");
}

#[test]
fn uniqueness_is_proved_against_the_full_domain_not_the_rows() {
    use super::super::auto_apply::{decorate_route_scope, RouteScopeExpansion};
    use crate::native::capture_language::{
        self, EditorParseOptions, RouteScopeKind,
    };
    use std::collections::BTreeMap;

    let vault = ScopeVault::expanding("bob-cli-scope-expand-domain");
    let raw = "@1z";
    let full = vault.complete(raw, raw.len());
    let zettel = row(&full, "sase_blog_zettel/").clone();

    let scopes = BTreeMap::from([('1', RouteScopeKind::Album)]);
    let options = EditorParseOptions {
        route_scopes: Some(&scopes),
        ..EditorParseOptions::routing_off()
    };
    let field = capture_language::completion_field_at_with(raw, 3, None)
        .expect("route field");
    let decorate = |domain: &[String]| {
        let mut candidates = Candidates::Route(vec![zettel.clone()]);
        decorate_route_scope(
            &mut candidates,
            &RouteScopeExpansion {
                bob_dir: vault.temp.path(),
                key: "1",
                kind: RouteScopeKind::Album,
                domain,
                expand_unique: true,
            },
            CompletionContext::Route,
            raw,
            3,
            &field,
            None,
            &options,
        )
    };
    let alone = ["sase_blog_zettel".to_string(), "subscriptions".to_string()];
    assert!(decorate(&alone).is_some());
    // The only visible row is still `sase_blog_zettel/`, but the domain
    // holds an unshown `zines` album that `z` also reaches.
    let hidden = [
        "sase_blog_zettel".to_string(),
        "subscriptions".to_string(),
        "zines".to_string(),
    ];
    assert!(decorate(&hidden).is_none());
}
