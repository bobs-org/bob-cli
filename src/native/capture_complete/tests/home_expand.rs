//! Rule-B expansion in the task-home `@4`–`@7` scopes: the plan's worked
//! query table built as fixture shapes, full-domain uniqueness, and
//! inventories that can never prove a unique match.

use super::super::{
    auto_apply::{decorate_route_scope, RouteScopeExpansion},
    engine::build_result,
    model::{AutoApply, Candidates, RouteCandidate, RouteCandidateKind},
};
use super::{result_with_config, write_file, CaptureCompleteResult, TempDir};
use crate::native::{
    capture_language::{
        self, CompletionContext, EditorParseOptions, RouteScopeKind,
    },
    env::TestEnvGuard,
};
use std::{collections::BTreeMap, path::Path};

const EXPAND_CONFIG: &str = "capture:\n  route_scopes:\n    1: album\n    2: notebook\n    3: prose\n    4: leaf\n    5: root\n    6: project\n    7: area\n  route_scope_expand: unique\n";

fn area(parent: &str) -> String {
    format!("---\ntype: \"[[area]]\"\nparent: \"[[{parent}]]\"\n---\n")
}

fn project(parent: &str, extra: &str) -> String {
    format!(
        "---\ntype: \"[[project]]\"\nparent: \"[[{parent}]]\"\n{extra}status: wip\n---\n- [ ] #task #prj Ship it ^prj\n"
    )
}

fn write_note(root: &Path, stem: &str, contents: &str) {
    write_file(&root.join(format!("{stem}.md")), contents);
}

/// The live-vault shapes behind the plan's worked queries: 18 areas
/// (inboxes included), 7 root projects, and 38 leaves, 33 of which start
/// with `sase_`. Only the stems the table names share letters.
fn write_worked_vault(root: &Path) {
    write_note(root, "root", "---\ntype: \"[[area]]\"\n---\n# Root\n");
    for stem in [
        "dev", "job", "cash", "gtd", "health", "home", "family", "fitness",
        "music", "reading", "travel", "writing", "finance", "learning",
        "social",
    ] {
        write_note(root, stem, &area("root"));
    }
    write_note(root, "inbox", &area("gtd"));
    write_note(root, "mac_inbox", &area("inbox"));
    write_note(root, "gkeep_inbox", &area("inbox"));

    write_note(root, "bob", &project("dev", ""));
    write_note(root, "sase", &project("dev", ""));
    write_note(root, "dev_plex_hack_patch", &project("dev", ""));
    write_note(root, "sase_blog", &project("sase", "root: true\n"));
    write_note(root, "job_2026", &project("job", ""));
    write_note(root, "taxes_2026", &project("finance", ""));
    write_note(root, "garden", &project("home", ""));

    for stem in ["bob_git", "bob_plugins", "bob_mac_capture", "bob_docs"] {
        write_note(root, stem, &project("bob", ""));
    }
    write_note(root, "job_email_recruiters", &project("job_2026", ""));
    for stem in [
        "sase_blog_post",
        "sase_blog_series",
        "sase_blog_style",
        "sase_blog_tags",
    ] {
        write_note(root, stem, &project("sase_blog", ""));
    }
    write_note(root, "sase_monitor", &project("sase", ""));
    for index in 1..=28 {
        write_note(
            root,
            &format!("sase_tool_{index:02}"),
            &project("sase", ""),
        );
    }
}

struct WorkedVault {
    temp: TempDir,
}

impl WorkedVault {
    fn new(prefix: &str) -> Self {
        let temp = TempDir::new(prefix);
        write_worked_vault(temp.path());
        write_file(&temp.path().join("bob-config.yml"), EXPAND_CONFIG);
        Self { temp }
    }

    fn complete(&self, raw: &str) -> CaptureCompleteResult {
        result_with_config(
            self.temp.path(),
            &self.temp.path().join("bob-config.yml"),
            raw,
            raw.len(),
        )
    }
}

fn routes(value: &CaptureCompleteResult) -> &[RouteCandidate] {
    let Candidates::Route(rows) = &value.candidates else {
        panic!("expected route candidates: {value:?}");
    };
    rows
}

fn names(value: &CaptureCompleteResult) -> Vec<&str> {
    routes(value).iter().map(|row| row.route.as_str()).collect()
}

#[derive(Debug)]
enum Outcome {
    /// Auto-applies this stem with this overtype.
    Fires(&'static str, Option<&'static str>),
    /// Stays a menu of this many rows, led by these routes.
    Menu(usize, &'static [&'static str]),
    /// The scope header with zero rows.
    Empty,
}

#[test]
fn worked_query_table_matches_every_cell() {
    use Outcome::{Empty, Fires, Menu};

    let vault = WorkedVault::new("bob-cli-home-expand-worked");
    // Sanity: the fixture has the live vault's row counts.
    for (digit, count) in [("4", 38), ("5", 25), ("6", 45), ("7", 18)] {
        assert_eq!(routes(&vault.complete(&format!("@{digit}"))).len(), count);
    }

    let table: [(&str, [Outcome; 4]); 7] = [
        (
            "bob",
            [Menu(4, &[]), Fires("bob", None), Menu(5, &["bob"]), Empty],
        ),
        (
            "job",
            [
                Fires("job_email_recruiters", Some("_email_recruiters")),
                Menu(2, &["job", "job_2026"]),
                Menu(2, &[]),
                Fires("job", None),
            ],
        ),
        (
            "dev",
            [
                Empty,
                Menu(2, &["dev", "dev_plex_hack_patch"]),
                Fires("dev_plex_hack_patch", Some("_plex_hack_patch")),
                Fires("dev", None),
            ],
        ),
        (
            "blog",
            [Menu(4, &[]), Fires("sase_blog", None), Menu(5, &[]), Empty],
        ),
        (
            "cash",
            [Empty, Fires("cash", None), Empty, Fires("cash", None)],
        ),
        (
            "git",
            [Fires("bob_git", None), Empty, Fires("bob_git", None), Empty],
        ),
        (
            "sase",
            [
                Menu(33, &[]),
                Menu(2, &["sase", "sase_blog"]),
                Menu(35, &["sase"]),
                Empty,
            ],
        ),
    ];
    for (query, outcomes) in table {
        for (digit, outcome) in ["4", "5", "6", "7"].into_iter().zip(outcomes) {
            let raw = format!("@{digit}{query}");
            let value = vault.complete(&raw);
            assert!(value.route_scope.is_some(), "{raw}");
            match outcome {
                Fires(stem, overtype) => {
                    let proposal = value
                        .auto_apply
                        .as_ref()
                        .unwrap_or_else(|| panic!("{raw}: {value:?}"));
                    let row = &routes(&value)[proposal.index];
                    assert_eq!(row.route, stem, "{raw}");
                    assert_eq!(row.replacement, stem, "{raw}");
                    assert_eq!(proposal.overtype.as_deref(), overtype, "{raw}");
                }
                Menu(count, leading) => {
                    assert!(value.auto_apply.is_none(), "{raw}: {value:?}");
                    assert_eq!(routes(&value).len(), count, "{raw}");
                    assert_eq!(
                        &names(&value)[..leading.len()],
                        leading,
                        "{raw}"
                    );
                }
                Empty => {
                    assert!(value.auto_apply.is_none(), "{raw}: {value:?}");
                    assert!(routes(&value).is_empty(), "{raw}: {value:?}");
                }
            }
        }
    }
}

#[test]
fn docs_task_home_expansion_table_holds() {
    // The vault and table in docs/capture.md "Route scope expansion".
    let temp = TempDir::new("bob-cli-home-expand-docs");
    for stem in ["dev", "job", "cash"] {
        write_note(temp.path(), stem, &area("root"));
    }
    for (stem, parent, extra) in [
        ("bob", "dev", ""),
        ("sase", "dev", ""),
        ("sase_blog", "sase", "root: true\n"),
        ("job_2026", "job", ""),
        ("dev_plex_hack_patch", "dev", ""),
        ("bob_git", "bob", ""),
        ("job_email_recruiters", "job_2026", ""),
        ("sase_monitor", "sase", ""),
    ] {
        write_note(temp.path(), stem, &project(parent, extra));
    }
    let config = temp.path().join("bob-config.yml");
    write_file(&config, EXPAND_CONFIG);
    let fired = |raw: &str| {
        let value = result_with_config(temp.path(), &config, raw, raw.len());
        let rows = routes(&value);
        match value.auto_apply.as_ref() {
            Some(proposal) => format!("@{}", rows[proposal.index].route),
            None if rows.is_empty() => "Empty".to_string(),
            None => format!(
                "Menu: {}",
                rows.iter()
                    .map(|row| row.route.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    };
    for (query, cells) in [
        (
            "job",
            [
                "@job_email_recruiters",
                "Menu: job, job_2026",
                "Menu: job_2026, job_email_recruiters",
                "@job",
            ],
        ),
        (
            "dev",
            [
                "Empty",
                "Menu: dev, dev_plex_hack_patch",
                "@dev_plex_hack_patch",
                "@dev",
            ],
        ),
        ("git", ["@bob_git", "Empty", "@bob_git", "Empty"]),
        ("cash", ["Empty", "@cash", "Empty", "@cash"]),
        ("blog", ["Empty", "@sase_blog", "@sase_blog", "Empty"]),
    ] {
        for (digit, cell) in ["4", "5", "6", "7"].into_iter().zip(cells) {
            assert_eq!(
                fired(&format!("@{digit}{query}")),
                cell,
                "@{digit}{query}"
            );
        }
    }
}

#[test]
fn exact_stem_that_prefixes_another_root_stays_a_menu_with_it_first() {
    let vault = WorkedVault::new("bob-cli-home-expand-exact");
    let job = vault.complete("@5job");
    assert!(job.auto_apply.is_none(), "{job:?}");
    assert_eq!(routes(&job)[0].match_kind, Some("exact"));
    assert_eq!(routes(&job)[1].match_kind, Some("prefix"));
    // One more character selects the root project, and its digit-led
    // segment is never offered as the accelerator.
    let root = vault.complete("@5");
    let accelerator = |route: &str| {
        routes(&root)
            .iter()
            .find(|row| row.route == route)
            .and_then(|row| row.accelerator.clone())
    };
    assert_eq!(accelerator("job_2026").as_deref(), Some("job_"));
    // `t` also reaches the `travel` area.
    assert_eq!(accelerator("taxes_2026").as_deref(), Some("ta"));
    assert_eq!(accelerator("job"), None);
    let job_2026 = vault.complete("@5job_");
    let proposal = job_2026.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(routes(&job_2026)[proposal.index].route, "job_2026");
    assert_eq!(proposal.overtype.as_deref(), Some("2026"));
}

#[test]
fn hidden_home_competitor_beyond_visible_rows_blocks_expansion() {
    let temp = TempDir::new("bob-cli-home-expand-hidden");
    write_note(temp.path(), "dev", &area("root"));
    write_note(temp.path(), "lab", &project("dev", ""));
    // Thirty leaves ahead of the target in scan order, so a client that
    // shows the first dozen rows never sees `zz_zebra`.
    for index in 0..30 {
        write_note(
            temp.path(),
            &format!("alpha_{index:02}_zen"),
            &project("lab", ""),
        );
    }
    write_note(temp.path(), "zz_zebra", &project("lab", ""));
    let config = temp.path().join("bob-config.yml");
    write_file(&config, EXPAND_CONFIG);
    let complete =
        |raw: &str| result_with_config(temp.path(), &config, raw, raw.len());

    let unique = complete("@4zeb");
    let proposal = unique.auto_apply.as_ref().expect("auto_apply");
    assert_eq!(routes(&unique)[proposal.index].route, "zz_zebra");
    assert_eq!(proposal.overtype.as_deref(), Some("ra"));
    // `ze` is a segment prefix of all 31 leaves: the last is past any
    // visible truncation, and it still blocks.
    let shared = complete("@4ze");
    assert!(shared.auto_apply.is_none(), "{shared:?}");
    assert_eq!(routes(&shared).len(), 31);
    assert_eq!(routes(&shared)[30].route, "zz_zebra");
}

fn home_row(stem: &str) -> RouteCandidate {
    RouteCandidate {
        replacement: stem.to_string(),
        route: stem.to_string(),
        label: stem.to_string(),
        kind: RouteCandidateKind::Project,
        status: Some("wip".to_string()),
        match_kind: None,
        emoji: None,
        count: None,
        record_type: None,
        title: None,
        summary: None,
        owner: None,
        breadcrumb: None,
        role: Some("leaf"),
        continuation: None,
        accelerator: None,
        consequence: None,
    }
}

/// Runs the leaf scope's rule B over explicit `rows` and `domain`.
fn decorate_leaf(
    bob_dir: &Path,
    raw: &str,
    rows: Vec<RouteCandidate>,
    domain: &[&str],
) -> (Option<AutoApply>, Candidates) {
    let scopes = BTreeMap::from([('4', RouteScopeKind::Leaf)]);
    let options = EditorParseOptions {
        route_scopes: Some(&scopes),
        ..EditorParseOptions::routing_off()
    };
    let field =
        capture_language::completion_field_at_with(raw, raw.len(), None)
            .expect("route field");
    let domain = domain.iter().map(ToString::to_string).collect::<Vec<_>>();
    let mut candidates = Candidates::Route(rows);
    let proposal = decorate_route_scope(
        &mut candidates,
        &RouteScopeExpansion {
            bob_dir,
            key: "4",
            kind: RouteScopeKind::Leaf,
            domain: &domain,
            expand_unique: true,
        },
        CompletionContext::Route,
        raw,
        raw.len(),
        &field,
        None,
        &options,
    );
    (proposal, candidates)
}

#[test]
fn home_uniqueness_counts_the_domain_and_never_trusts_malformed_rows() {
    let temp = TempDir::new("bob-cli-home-expand-domain");
    let monitor = || vec![home_row("sase_monitor")];

    let (alone, _) = decorate_leaf(
        temp.path(),
        "@4mon",
        monitor(),
        &["sase_monitor", "sase_art"],
    );
    assert_eq!(alone.expect("auto_apply").overtype.as_deref(), Some("itor"));
    // The only row is still `sase_monitor`, but the domain holds an
    // unshown `sase_mongo` that `mon` also reaches.
    let (hidden, _) = decorate_leaf(
        temp.path(),
        "@4mon",
        monitor(),
        &["sase_monitor", "sase_mongo"],
    );
    assert!(hidden.is_none());
    // A stem listed twice, in any case, is two matches.
    for twin in ["sase_monitor", "SASE_Monitor"] {
        let (twice, _) = decorate_leaf(
            temp.path(),
            "@4mon",
            monitor(),
            &["sase_monitor", twin],
        );
        assert!(twice.is_none(), "{twin}");
    }
    // A unique domain stem with no row to accept proves nothing.
    let (rowless, _) = decorate_leaf(
        temp.path(),
        "@4mon",
        vec![home_row("sase_art")],
        &["sase_monitor", "sase_art"],
    );
    assert!(rowless.is_none());
    // A row whose kind the scope cannot offer never expands or hints.
    let mut album = home_row("sase_monitor");
    album.kind = RouteCandidateKind::Record;
    let (wrong_kind, candidates) =
        decorate_leaf(temp.path(), "@4mon", vec![album], &["sase_monitor"]);
    assert!(wrong_kind.is_none());
    let Candidates::Route(rows) = candidates else {
        panic!("route rows");
    };
    assert_eq!(rows[0].accelerator, None);
}

#[test]
fn unreadable_inventory_never_proposes() {
    let temp = TempDir::new("bob-cli-home-expand-unreadable");
    write_worked_vault(temp.path());
    let config = temp.path().join("bob-config.yml");
    write_file(&config, EXPAND_CONFIG);
    let locked = temp.path().join("locked.md");
    write_file(&locked, &area("root"));
    let run = || {
        let _guard =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(config.as_os_str()))]);
        build_result(temp.path(), "@7cash", 6, false, false)
    };
    let set_mode = |mode: u32| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                &locked,
                std::fs::Permissions::from_mode(mode),
            )
            .expect("set note permissions");
        }
        #[cfg(not(unix))]
        let _ = mode;
    };
    set_mode(0o000);
    let readable_anyway = std::fs::read(&locked).is_ok();
    let outcome = run();
    set_mode(0o644);
    if readable_anyway {
        // Privileges that ignore file permissions never produce a partial
        // inventory, so there is nothing to refuse.
        return;
    }
    // The inventory reports the unreadable note, so the menu fails as a
    // whole instead of proving `cash` unique among the notes it could read.
    if let Ok(value) = outcome {
        assert!(value.auto_apply.is_none(), "{value:?}");
    }
    // With the note readable again the same query expands.
    let value = run().expect("build result");
    assert!(value.auto_apply.is_some(), "{value:?}");
}
