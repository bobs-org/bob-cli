//! Task-home `@4`–`@7` scoped menus in capture-complete: leaf projects,
//! root notes, projects, and areas.

use super::super::model::{Candidates, RouteCandidate, RouteCandidateKind};
use super::{
    result, result_with_config, write_file, CaptureCompleteResult, TempDir,
};
use crate::native::{
    capture_language::CompletionContext,
    capture_targets::home_scope_fixture as fixture,
};
use std::{collections::BTreeSet, path::PathBuf};

const HOME_CONFIG: &str = "capture:\n  route_scopes:\n    1: album\n    2: notebook\n    3: prose\n    4: leaf\n    5: root\n    6: project\n    7: area\n";

struct HomeVault {
    temp: TempDir,
    config: PathBuf,
}

impl HomeVault {
    fn new(prefix: &str) -> Self {
        Self::with_config(prefix, HOME_CONFIG)
    }

    fn with_config(prefix: &str, config_text: &str) -> Self {
        let temp = TempDir::new(prefix);
        fixture::write_vault(temp.path());
        let config = temp.path().join("bob-config.yml");
        write_file(&config, config_text);
        Self { temp, config }
    }

    fn complete(&self, raw: &str) -> CaptureCompleteResult {
        result_with_config(self.temp.path(), &self.config, raw, raw.len())
    }

    fn domain(&self, raw: &str) -> BTreeSet<String> {
        routes(&self.complete(raw))
            .iter()
            .map(|row| row.route.clone())
            .collect()
    }
}

fn routes(value: &CaptureCompleteResult) -> &[RouteCandidate] {
    let Candidates::Route(rows) = &value.candidates else {
        panic!("expected route candidates: {value:?}");
    };
    rows
}

fn row<'a>(
    value: &'a CaptureCompleteResult,
    route: &str,
) -> &'a RouteCandidate {
    routes(value)
        .iter()
        .find(|row| row.route == route)
        .unwrap_or_else(|| panic!("missing {route}: {:?}", routes(value)))
}

fn set(items: impl IntoIterator<Item = impl Into<String>>) -> BTreeSet<String> {
    items.into_iter().map(Into::into).collect()
}

#[test]
fn each_home_digit_lists_its_domain() {
    let vault = HomeVault::new("bob-cli-home-scope-domains");
    let leaves = set(fixture::leaf_projects());
    let areas = set(fixture::AREAS.iter().copied());
    let root_projects = set(fixture::ROOT_PROJECTS.iter().copied());

    assert_eq!(vault.domain("@4"), leaves);
    assert_eq!(
        vault.domain("@5"),
        areas.union(&root_projects).cloned().collect()
    );
    assert_eq!(
        vault.domain("@6"),
        leaves.union(&root_projects).cloned().collect()
    );
    assert_eq!(vault.domain("@7"), areas);

    // The default inbox row is in the area and root domains because its
    // note is an area, and it keeps its inbox presentation kind.
    let area_menu = vault.complete("@7");
    assert_eq!(row(&area_menu, "mac_inbox").kind, RouteCandidateKind::Inbox);
    // The vault root and terminal projects are never rows.
    for raw in ["@4", "@5", "@6", "@7"] {
        let domain = vault.domain(raw);
        assert!(!domain.contains("root"), "{raw}: {domain:?}");
        assert!(!domain.contains("shipped"), "{raw}: {domain:?}");
    }
}

#[test]
fn home_domains_keep_the_role_and_type_set_invariants() {
    let vault = HomeVault::new("bob-cli-home-scope-invariants");
    let leaf = vault.domain("@4");
    let root = vault.domain("@5");
    let project = vault.domain("@6");
    let area = vault.domain("@7");
    assert!(leaf.is_subset(&project));
    assert!(area.is_subset(&root));
    assert!(leaf.is_disjoint(&root));
    let expected_root: BTreeSet<String> = area
        .union(&project.difference(&leaf).cloned().collect())
        .cloned()
        .collect();
    assert_eq!(root, expected_root);
    // Every home appears in exactly one role menu and one type menu.
    for home in leaf.union(&root) {
        assert_eq!(
            usize::from(leaf.contains(home)) + usize::from(root.contains(home)),
            1
        );
        assert_eq!(
            usize::from(project.contains(home))
                + usize::from(area.contains(home)),
            1
        );
    }
}

#[test]
fn home_headers_carry_description_broader_and_legend() {
    let vault = HomeVault::new("bob-cli-home-scope-headers");
    for (raw, kind, label, description, broader) in [
        (
            "@4",
            "leaf",
            "Leaf projects",
            "Projects that report under another project",
            Some(("6", "Projects")),
        ),
        (
            "@5",
            "root",
            "Root notes",
            "Areas and root projects: the homes Bob reports by",
            None,
        ),
        ("@6", "project", "Projects", "Every open project note", None),
        (
            "@7",
            "area",
            "Areas",
            "Every area note, inboxes included",
            Some(("5", "Root notes")),
        ),
    ] {
        let value = vault.complete(raw);
        assert_eq!(value.context, Some(CompletionContext::Route), "{raw}");
        let scope = value.route_scope.as_ref().expect("route_scope");
        assert_eq!(scope.key, &raw[1..], "{raw}");
        assert_eq!(scope.kind.as_str(), kind);
        assert_eq!(scope.label, label);
        assert_eq!(scope.description, description);
        assert_eq!(
            scope
                .broader
                .as_ref()
                .map(|entry| (entry.key.as_str(), entry.label)),
            broader,
            "{raw}"
        );
        assert_eq!(
            scope
                .legend
                .iter()
                .map(|entry| (entry.key.as_str(), entry.label))
                .collect::<Vec<_>>(),
            [
                ("1", "Albums"),
                ("2", "Notebooks"),
                ("3", "Prose notes"),
                ("4", "Leaf projects"),
                ("5", "Root notes"),
                ("6", "Projects"),
                ("7", "Areas"),
            ]
        );
    }

    let json = serde_json::to_value(vault.complete("@4")).expect("JSON");
    assert_eq!(
        json["route_scope"],
        serde_json::json!({
            "key": "4",
            "kind": "leaf",
            "label": "Leaf projects",
            "description": "Projects that report under another project",
            "broader": {"key": "6", "label": "Projects"},
            "legend": [
                {"key": "1", "label": "Albums"},
                {"key": "2", "label": "Notebooks"},
                {"key": "3", "label": "Prose notes"},
                {"key": "4", "label": "Leaf projects"},
                {"key": "5", "label": "Root notes"},
                {"key": "6", "label": "Projects"},
                {"key": "7", "label": "Areas"},
            ],
        })
    );
    let root = serde_json::to_value(vault.complete("@5")).expect("JSON");
    assert!(root["route_scope"].get("broader").is_none(), "{root}");
}

#[test]
fn broader_is_omitted_when_the_superset_kind_is_unconfigured() {
    let vault = HomeVault::with_config(
        "bob-cli-home-scope-broader",
        "capture:\n  route_scopes:\n    4: leaf\n    7: area\n    8: area\n    9: project\n",
    );
    let leaf = vault.complete("@4");
    let scope = leaf.route_scope.as_ref().expect("route_scope");
    assert_eq!(
        scope.broader.as_ref().map(|entry| entry.key.as_str()),
        Some("9")
    );
    let area = vault.complete("@7");
    let scope = area.route_scope.as_ref().expect("route_scope");
    assert!(scope.broader.is_none());
    // Two digits for one kind keep both legend entries.
    assert_eq!(
        scope
            .legend
            .iter()
            .map(|entry| (entry.key.as_str(), entry.label))
            .collect::<Vec<_>>(),
        [
            ("4", "Leaf projects"),
            ("7", "Areas"),
            ("8", "Areas"),
            ("9", "Projects"),
        ]
    );
    assert_eq!(vault.domain("@8"), vault.domain("@7"));
}

#[test]
fn album_notebook_and_prose_headers_gain_description_and_legend_only() {
    let vault = HomeVault::new("bob-cli-home-scope-old-kinds");
    for (raw, description) in [
        ("@1", "Albums: accepting opens the record menu"),
        ("@2", "Notebooks that hold note bullets"),
        ("@3", "Prose notes: accepting opens the section menu"),
    ] {
        let value = vault.complete(raw);
        let scope = value.route_scope.as_ref().expect("route_scope");
        assert_eq!(scope.description, description);
        assert!(scope.broader.is_none());
        assert_eq!(scope.legend.len(), 7);
        assert!(routes(&value).iter().all(|row| row.role.is_none()));
    }
}

#[test]
fn home_rows_show_breadcrumb_summary_status_and_role() {
    let vault = HomeVault::new("bob-cli-home-scope-rows");
    let leaf = vault.complete("@4");
    let post = row(&leaf, "sase_blog_post");
    assert_eq!(
        post.breadcrumb.as_deref(),
        Some(
            &[
                "dev".to_string(),
                "sase".to_string(),
                "sase_blog".to_string()
            ][..]
        )
    );
    assert_eq!(post.role, Some("leaf"));
    assert_eq!(post.status.as_deref(), Some("wip"));
    assert_eq!(post.kind, RouteCandidateKind::Project);
    assert_eq!(post.label, "sase_blog_post.md");

    let root = vault.complete("@5");
    let sase = row(&root, "sase");
    assert_eq!(sase.breadcrumb.as_deref(), Some(&["dev".to_string()][..]));
    assert_eq!(sase.summary.as_deref(), Some("Agent tooling"));
    assert_eq!(sase.role, Some("root"));
    let dev = row(&root, "dev");
    assert_eq!(dev.role, Some("root"));
    assert_eq!(dev.breadcrumb, None, "a top-level area has no crumbs");
    assert_eq!(dev.summary.as_deref(), Some("Software projects"));
    assert_eq!(dev.status, None);

    let project = vault.complete("@6");
    assert_eq!(row(&project, "sase_blog").role, Some("root"));
    assert_eq!(row(&project, "sase_art").role, Some("leaf"));
    assert_eq!(
        row(&project, "broken").breadcrumb.as_deref(),
        Some(&["missing_note".to_string()][..]),
        "a parent missing from the inventory still shows, then stops"
    );
    assert_eq!(row(&project, "lonely").breadcrumb, None);
    assert_eq!(
        row(&project, "cycle_a").breadcrumb.as_deref(),
        Some(&["cycle_b".to_string()][..])
    );

    // `@7` rows skip the role pass but keep the other row detail.
    let area = vault.complete("@7");
    assert!(routes(&area).iter().all(|row| row.role.is_none()));
    let inbox = row(&area, "mac_inbox");
    assert_eq!(
        inbox.breadcrumb.as_deref(),
        Some(&["gtd".to_string(), "inbox".to_string()][..])
    );
    assert_eq!(inbox.summary.as_deref(), Some("Default capture target"));
    assert_eq!(
        row(&area, "dev_tools").breadcrumb.as_deref(),
        Some(&["dev".to_string()][..])
    );

    let json =
        serde_json::to_value(vault.complete("@6sase_blog_p")).expect("JSON");
    let first = &json["candidates"][0];
    assert_eq!(first["route"], "sase_blog_post");
    assert_eq!(first["role"], "leaf");
    assert_eq!(
        first["breadcrumb"],
        serde_json::json!(["dev", "sase", "sase_blog"])
    );
    assert!(first.get("continuation").is_none(), "{first}");
}

#[test]
fn home_rows_rank_by_rule_b() {
    let vault = HomeVault::new("bob-cli-home-scope-rank");
    let job = vault.complete("@5job");
    let names: Vec<&str> =
        routes(&job).iter().map(|row| row.route.as_str()).collect();
    assert_eq!(names, ["job", "job_2026"]);
    assert_eq!(routes(&job)[0].match_kind, Some("exact"));
    assert_eq!(routes(&job)[1].match_kind, Some("prefix"));
    assert_eq!(vault.complete("@5job").query.as_deref(), Some("job"));

    let monitor = vault.complete("@4mon");
    assert_eq!(routes(&monitor).len(), 1);
    assert_eq!(routes(&monitor)[0].route, "sase_monitor");
    assert_eq!(routes(&monitor)[0].match_kind, Some("segment"));

    let sase = vault.complete("@6sase");
    let rows = routes(&sase);
    assert_eq!(rows[0].route, "sase");
    assert_eq!(rows[0].match_kind, Some("exact"));
    assert!(rows[1..].iter().all(|row| row.match_kind == Some("prefix")));

    let cash = vault.complete("@7cash");
    assert_eq!(
        routes(&cash)
            .iter()
            .map(|row| row.route.as_str())
            .collect::<Vec<_>>(),
        ["cash"]
    );
    assert!(vault.domain("@6cash").is_empty());
    assert!(vault.domain("@4git").contains("bob_git"));
    assert!(vault.domain("@5git").is_empty());
}

#[test]
fn accepting_a_home_row_inserts_the_bare_stem() {
    let vault = HomeVault::new("bob-cli-home-scope-accept");
    let raw = "@4mon";
    let value = vault.complete(raw);
    let monitor = &routes(&value)[0];
    assert_eq!(monitor.replacement, "sase_monitor");
    assert!(monitor.continuation.is_none());
    let spliced = format!(
        "{}{}{}",
        &raw[..value.replacement.start],
        monitor.replacement,
        &raw[value.replacement.end..]
    );
    assert_eq!(spliced, "@sase_monitor");

    // `:`, `^`, `#`, and `+` behave after the accepted stem exactly as they
    // do after a typed one: the scope is a selection aid and is never kept.
    let plain = TempDir::new("bob-cli-home-scope-accept-plain");
    fixture::write_vault(plain.path());
    for suffix in [":", "^", "#", "+"] {
        let draft = format!("{spliced}{suffix}");
        let scoped = vault.complete(&draft);
        let unscoped = result(plain.path(), &draft, draft.len());
        assert!(scoped.route_scope.is_none(), "{draft}");
        assert_eq!(scoped.context, unscoped.context, "{draft}");
        assert_eq!(scoped.replacement, unscoped.replacement, "{draft}");
    }
}

#[test]
fn empty_home_domains_and_matches_return_the_header_with_zero_rows() {
    let vault = HomeVault::new("bob-cli-home-scope-empty");
    let none = vault.complete("@4zzz");
    assert!(none.route_scope.is_some());
    assert!(routes(&none).is_empty());
    assert_eq!(none.initial_selection, Some("none"));

    let bare = TempDir::new("bob-cli-home-scope-empty-vault");
    write_file(
        &bare.path().join("dev.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[root]]\"\n---\n",
    );
    let config = bare.path().join("bob-config.yml");
    write_file(&config, HOME_CONFIG);
    let leaf = result_with_config(bare.path(), &config, "@4", 2);
    assert_eq!(
        leaf.route_scope.as_ref().map(|scope| scope.label),
        Some("Leaf projects")
    );
    assert!(routes(&leaf).is_empty());
    assert_eq!(leaf.initial_selection, Some("none"));
}

#[test]
fn unconfigured_and_two_digit_forms_stay_unscoped() {
    let vault = HomeVault::with_config(
        "bob-cli-home-scope-unconfigured",
        "capture:\n  route_scopes:\n    1: album\n",
    );
    let four = vault.complete("@4");
    assert!(four.route_scope.is_none());
    let forty = HomeVault::new("bob-cli-home-scope-forty").complete("@40");
    assert!(forty.route_scope.is_none());
    assert_eq!(forty.context, Some(CompletionContext::Route));

    // With nothing configured, the unscoped `@` menu is unchanged: no row
    // carries home detail it did not carry before.
    let plain = TempDir::new("bob-cli-home-scope-plain");
    fixture::write_vault(plain.path());
    let value = result(plain.path(), "@sase", 5);
    assert!(value.route_scope.is_none());
    assert!(routes(&value).iter().all(|row| row.role.is_none()
        && row.breadcrumb.is_none()
        && row.summary.is_none()));
}

#[test]
fn home_scopes_never_auto_apply_or_carry_accelerators_yet() {
    let config = format!("{HOME_CONFIG}  route_scope_expand: unique\n");
    let vault = HomeVault::with_config("bob-cli-home-scope-expand", &config);
    for digit in ["4", "5", "6", "7"] {
        let bare = vault.complete(&format!("@{digit}"));
        assert!(bare.auto_apply.is_none(), "@{digit}: {bare:?}");
        let rows = routes(&bare);
        assert!(!rows.is_empty(), "@{digit}");
        assert!(
            rows.iter().all(|row| row.accelerator.is_none()),
            "@{digit}: {rows:?}"
        );
        for row in rows {
            let raw = format!("@{digit}{}", row.route);
            let typed = vault.complete(&raw);
            assert!(typed.auto_apply.is_none(), "{raw}: {typed:?}");
        }
    }
}
