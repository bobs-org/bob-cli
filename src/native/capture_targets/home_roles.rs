//! Task-home roles for the `leaf`, `root`, and `project` route scopes.
//!
//! A home note's role comes from the shared [`HomeResolver`], run over an
//! [`IndexedHomeSource`] that borrows the snapshot the route inventory scan
//! already loaded. There is no second root algorithm: a project note is a
//! **leaf** exactly when keep-moving's `is_leaf_project` rule holds (its
//! home is itself and its Stats root parent is another note), and every
//! other home note is a **root**. Areas are roots by definition, so their
//! rows never pay for a resolver walk. A task's `[root::]` field never
//! affects a note's role.

use std::path::Path;

use crate::native::{
    notebooks::snapshot::VaultSnapshot,
    pomodoro_homes::{path_string, HomeKind, HomeResolver, IndexedHomeSource},
    vault_links::NoteIndex,
};

/// Bounded ancestor walk for scoped-row breadcrumbs, matching the
/// resolver's own project-depth bound.
const BREADCRUMB_MAX_DEPTH: usize = 16;

/// A task home's role: whether Bob reports it by itself or under another
/// project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HomeRole {
    Leaf,
    Root,
}

impl HomeRole {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Leaf => "leaf",
            Self::Root => "root",
        }
    }
}

/// Which note type backs a scoped home row. Classification follows the
/// row's note, not its presentation kind: the default inbox row is an
/// area home only when its note is an area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HomeNoteKind {
    Area,
    Project,
}

/// Role classifier over one already-loaded snapshot. Build it once per
/// request; the resolver memoizes facts and homes across rows.
pub(crate) struct HomeRoleClassifier<'a> {
    resolver: HomeResolver<IndexedHomeSource<'a>>,
}

impl<'a> HomeRoleClassifier<'a> {
    pub(crate) fn new(
        snapshot: &'a VaultSnapshot,
        index: &'a NoteIndex,
    ) -> Self {
        Self {
            resolver: HomeResolver::new(IndexedHomeSource::from_snapshot(
                index, snapshot,
            )),
        }
    }

    /// The role of the home note at `relative`. Areas are always roots. A
    /// project is a leaf when its resolved home is itself and its root
    /// parent is a different note; otherwise it is a root (a `root: true`
    /// project, a top-level project, an orphan, or a project directly under
    /// an area).
    pub(crate) fn role(
        &mut self,
        relative: &Path,
        note: HomeNoteKind,
    ) -> HomeRole {
        if note == HomeNoteKind::Area {
            return HomeRole::Root;
        }
        let home = self.resolver.resolve_note(relative);
        if home.kind == HomeKind::Project
            && home.key == path_string(relative)
            && home.root_parent != home.key
        {
            HomeRole::Leaf
        } else {
            HomeRole::Root
        }
    }
}

/// Ancestor stems for a scoped home row, from the top-level area down to
/// the immediate parent. `parent_of` maps an inventory route to its own
/// frontmatter parent route. The walk excludes the row itself and the vault
/// root, keeps a parent that is missing from the inventory and stops there,
/// stops on a cycle, and is bounded. `None` when there is no ancestor to
/// show (for example a top-level area).
pub(crate) fn home_breadcrumb<'r>(
    route: &str,
    parent_of: impl Fn(&str) -> Option<Option<&'r str>>,
) -> Option<Vec<String>> {
    let mut crumbs: Vec<String> = Vec::new();
    let mut seen = vec![route.to_string()];
    let mut next = parent_of(route).flatten();
    while let Some(parent) = next {
        if crumbs.len() >= BREADCRUMB_MAX_DEPTH
            || crate::native::vault_root::is_vault_root_route(parent)
            || seen.iter().any(|stem| stem == parent)
        {
            break;
        }
        crumbs.push(parent.to_string());
        seen.push(parent.to_string());
        let Some(grandparent) = parent_of(parent) else {
            break;
        };
        next = grandparent;
    }
    if crumbs.is_empty() {
        return None;
    }
    crumbs.reverse();
    Some(crumbs)
}

/// One display line from a frontmatter `summary:` value.
pub(crate) fn summary_line(raw: &str) -> Option<String> {
    let decoded = crate::native::notebooks::scan::decode_summary(raw);
    let line = decoded.lines().find(|line| !line.trim().is_empty())?;
    Some(line.trim().to_string())
}

/// One fixture vault with every task-home shape the scoped menus must
/// classify. Shared by the classifier parity tests and the capture-complete
/// domain tests.
#[cfg(test)]
pub(crate) mod fixture {
    use std::{fs, path::Path};

    /// Area notes that are capture rows (`mac_inbox` is the default inbox
    /// row). `root.md` carries a stray area type and is never a home.
    pub(crate) const AREAS: &[&str] = &[
        "cash",
        "dev",
        "dev_tools",
        "gkeep_inbox",
        "gtd",
        "inbox",
        "job",
        "mac_inbox",
    ];

    /// Open project notes that are their own Stats root parent.
    pub(crate) const ROOT_PROJECTS: &[&str] = &[
        "bob",
        "broken",
        "deep_00",
        "gkeep_gdocs_inbox_dump",
        "job_2026",
        "lonely",
        "sase",
        "sase_blog",
    ];

    /// Depth of the `deep_NN` project chain under `dev`; longer than the
    /// resolver's 16-note walk bound.
    pub(crate) const DEEP_CHAIN: usize = 18;

    /// Open project notes that report under another project.
    pub(crate) fn leaf_projects() -> Vec<String> {
        let mut leaves = [
            "bob_git",
            "cycle_a",
            "cycle_b",
            "job_email_recruiters",
            "sase_art",
            "sase_art_gallery",
            "sase_blog_post",
            "sase_monitor",
        ]
        .map(str::to_string)
        .to_vec();
        leaves.extend((1..DEEP_CHAIN).map(|index| format!("deep_{index:02}")));
        leaves.sort();
        leaves
    }

    fn area(parent: &str, summary: Option<&str>) -> String {
        let summary = summary
            .map(|summary| format!("summary: {summary}\n"))
            .unwrap_or_default();
        format!(
            "---\ntype: \"[[area]]\"\nparent: \"[[{parent}]]\"\n{summary}---\n"
        )
    }

    fn project(parent: Option<&str>, extra: &str) -> String {
        let parent = parent
            .map(|parent| format!("parent: \"[[{parent}]]\"\n"))
            .unwrap_or_default();
        format!(
            "---\ntype: \"[[project]]\"\n{parent}{extra}status: wip\n---\n- [ ] #task #prj Ship it ^prj\n"
        )
    }

    fn write(root: &Path, stem: &str, contents: &str) {
        fs::write(root.join(format!("{stem}.md")), contents)
            .unwrap_or_else(|error| panic!("write {stem}: {error}"));
    }

    pub(crate) fn write_vault(root: &Path) {
        fs::create_dir_all(root).expect("create fixture vault");
        // The vault root, with stray area frontmatter: never a home.
        write(
            root,
            "root",
            "---\ntype: \"[[area]]\"\nsummary: Vault root\n---\n# Root\n",
        );
        // Top-level areas, an area under an area, and the inbox areas.
        write(root, "gtd", &area("root", Some("Running GTD")));
        write(root, "dev", &area("root", Some("\"Software projects\"")));
        write(root, "cash", &area("root", None));
        write(root, "job", &area("root", None));
        write(root, "dev_tools", &area("dev", Some("Tooling")));
        write(root, "inbox", &area("gtd", None));
        write(
            root,
            "mac_inbox",
            &area("inbox", Some("Default capture target")),
        );
        write(root, "gkeep_inbox", &area("inbox", None));
        // An inbox-parented project is a root, not a leaf.
        write(
            root,
            "gkeep_gdocs_inbox_dump",
            &project(Some("mac_inbox"), ""),
        );
        // Top-level projects and their leaves.
        write(
            root,
            "sase",
            &project(Some("dev"), "summary: Agent tooling\n"),
        );
        write(root, "bob", &project(Some("dev"), ""));
        write(root, "bob_git", &project(Some("bob"), ""));
        write(root, "job_2026", &project(Some("job"), ""));
        write(root, "job_email_recruiters", &project(Some("job_2026"), ""));
        // A `root: true` sub-project (sase_blog) and a leaf under it.
        write(root, "sase_blog", &project(Some("sase"), "root: true\n"));
        write(root, "sase_blog_post", &project(Some("sase_blog"), ""));
        // A leaf with its own sub-project (sase_art).
        write(root, "sase_art", &project(Some("sase"), ""));
        write(root, "sase_art_gallery", &project(Some("sase_art"), ""));
        write(root, "sase_monitor", &project(Some("sase"), ""));
        // An orphan whose task borrows another root: the `[root::]` field
        // never changes the note's own role.
        write(
            root,
            "lonely",
            &format!(
                "{}- [ ] #task Borrowed [root:: sase] ^borrowed\n",
                project(None, "")
            ),
        );
        // A broken parent link.
        write(root, "broken", &project(Some("missing_note"), ""));
        // A parent cycle.
        write(root, "cycle_a", &project(Some("cycle_b"), ""));
        write(root, "cycle_b", &project(Some("cycle_a"), ""));
        // A chain deeper than the resolver's walk bound.
        write(root, "deep_00", &project(Some("dev"), ""));
        for index in 1..DEEP_CHAIN {
            write(
                root,
                &format!("deep_{index:02}"),
                &project(Some(&format!("deep_{:02}", index - 1)), ""),
            );
        }
        // A terminal project is never a capture destination.
        write(
            root,
            "shipped",
            "---\ntype: \"[[project]]\"\nparent: \"[[dev]]\"\nstatus: done\n---\n",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{
        capture_targets::{
            scan_completion_route_inventory, CompletionInventoryOptions,
        },
        pomodoro_homes::DiskHomeSource,
        task_complete::keep_moving::is_leaf_project,
    };
    use std::{
        collections::{BTreeSet, HashMap},
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempVault {
        path: PathBuf,
    }

    impl TempVault {
        fn new(prefix: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "{prefix}-{}-{nanos}-{}",
                std::process::id(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fixture::write_vault(&path);
            Self { path }
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn sorted(items: impl IntoIterator<Item = String>) -> Vec<String> {
        items
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn roles(
        vault: &Path,
    ) -> HashMap<String, crate::native::capture_targets::HomeRowFacts> {
        scan_completion_route_inventory(
            vault,
            CompletionInventoryOptions {
                with_roles: true,
                ..CompletionInventoryOptions::default()
            },
        )
        .homes
    }

    #[test]
    fn classifier_reports_the_fixture_roles() {
        let vault = TempVault::new("bob-cli-home-roles");
        let homes = roles(&vault.path);
        let areas = sorted(
            homes
                .iter()
                .filter(|(_, home)| home.note == HomeNoteKind::Area)
                .map(|(route, _)| route.clone()),
        );
        assert_eq!(areas, fixture::AREAS);
        let root_projects = sorted(
            homes
                .iter()
                .filter(|(_, home)| {
                    home.note == HomeNoteKind::Project
                        && home.role == Some(HomeRole::Root)
                })
                .map(|(route, _)| route.clone()),
        );
        assert_eq!(root_projects, fixture::ROOT_PROJECTS);
        let leaves = sorted(
            homes
                .iter()
                .filter(|(_, home)| home.role == Some(HomeRole::Leaf))
                .map(|(route, _)| route.clone()),
        );
        assert_eq!(leaves, fixture::leaf_projects());
        assert!(homes
            .iter()
            .filter(|(_, home)| home.note == HomeNoteKind::Area)
            .all(|(_, home)| home.role == Some(HomeRole::Root)));
        assert!(!homes.contains_key("root"), "root.md is never a home");
        assert!(!homes.contains_key("shipped"), "terminal projects stay out");
        assert_eq!(
            homes["mac_inbox"].summary.as_deref(),
            Some("Default capture target")
        );
        assert_eq!(homes["dev"].summary.as_deref(), Some("Software projects"));
        assert_eq!(homes["sase"].summary.as_deref(), Some("Agent tooling"));
        assert_eq!(homes["cash"].summary, None);
    }

    #[test]
    fn classifier_matches_keep_moving_leaf_rule_on_every_open_project() {
        let vault = TempVault::new("bob-cli-home-roles-keep-moving");
        let homes = roles(&vault.path);
        let index =
            crate::native::notebooks::snapshot::VaultSnapshot::load_read_only(
                &vault.path,
            )
            .index();
        let mut resolver =
            HomeResolver::new(DiskHomeSource::new(vault.path.clone()));
        let today =
            chrono::NaiveDate::from_ymd_opt(2026, 12, 10).expect("date");
        let mut checked = 0;
        for (route, home) in &homes {
            if home.note != HomeNoteKind::Project {
                continue;
            }
            let relative = PathBuf::from(format!("{route}.md"));
            let contents =
                fs::read_to_string(vault.path.join(&relative)).expect("read");
            let leaf = is_leaf_project(
                &mut resolver,
                &relative,
                &contents,
                today,
                &index,
            );
            assert_eq!(
                home.role == Some(HomeRole::Leaf),
                leaf,
                "keep-moving parity for {route}"
            );
            checked += 1;
        }
        assert_eq!(
            checked,
            fixture::ROOT_PROJECTS.len() + fixture::leaf_projects().len()
        );
    }

    #[test]
    fn every_reported_root_is_the_stats_root_parent_of_its_own_tasks() {
        let vault = TempVault::new("bob-cli-home-roles-stats");
        let homes = roles(&vault.path);
        let mut resolver =
            HomeResolver::new(DiskHomeSource::new(vault.path.clone()));
        for (route, home) in &homes {
            let relative = PathBuf::from(format!("{route}.md"));
            let placed = resolver.home_for_task(
                &relative,
                1,
                "- [ ] #task Placed here ^placed",
            );
            let own = path_string(&relative);
            match home.role {
                Some(HomeRole::Root) => assert_eq!(
                    placed.root_parent, own,
                    "Stats root parent for a task in {route}"
                ),
                Some(HomeRole::Leaf) => assert_ne!(
                    placed.root_parent, own,
                    "Stats root parent for a task in leaf {route}"
                ),
                None => panic!("{route} has no role"),
            }
        }
        // The borrowed `[root::]` task reports to sase, yet lonely stays a
        // root note: membership classifies notes, never task overrides.
        let borrowed = resolver.home_for_task(
            Path::new("lonely.md"),
            1,
            "- [ ] #task Borrowed [root:: sase] ^borrowed",
        );
        assert_eq!(borrowed.root_parent, "sase.md");
        assert_eq!(homes["lonely"].role, Some(HomeRole::Root));
    }

    #[test]
    fn parent_is_project_shortcut_fails_the_fixture() {
        let vault = TempVault::new("bob-cli-home-roles-naive");
        let homes = roles(&vault.path);
        let project_routes: BTreeSet<&str> = homes
            .iter()
            .filter(|(_, home)| home.note == HomeNoteKind::Project)
            .map(|(route, _)| route.as_str())
            .collect();
        let naive_leaf = |route: &str| {
            let contents =
                fs::read_to_string(vault.path.join(format!("{route}.md")))
                    .expect("read");
            contents
                .lines()
                .find_map(|line| line.strip_prefix("parent: \"[["))
                .and_then(|rest| rest.strip_suffix("]]\""))
                .is_some_and(|parent| project_routes.contains(parent))
        };
        let disagreements: Vec<&str> = project_routes
            .iter()
            .copied()
            .filter(|route| {
                naive_leaf(route)
                    != (homes[*route].role == Some(HomeRole::Leaf))
            })
            .collect();
        assert!(
            disagreements.contains(&"sase_blog"),
            "the root: true sub-project must defeat the shortcut: {disagreements:?}"
        );
    }

    #[test]
    fn roles_are_skipped_unless_requested() {
        let vault = TempVault::new("bob-cli-home-roles-optional");
        let inventory = scan_completion_route_inventory(
            &vault.path,
            CompletionInventoryOptions {
                with_homes: true,
                ..CompletionInventoryOptions::default()
            },
        );
        assert!(!inventory.homes.is_empty());
        assert!(inventory.homes.values().all(|home| home.role.is_none()));
        let plain = scan_completion_route_inventory(
            &vault.path,
            CompletionInventoryOptions::default(),
        );
        assert!(plain.homes.is_empty());
    }

    #[test]
    fn default_inbox_row_without_a_note_is_not_a_home() {
        let vault = TempVault::new("bob-cli-home-roles-no-inbox");
        fs::remove_file(vault.path.join("mac_inbox.md")).expect("remove");
        fs::remove_file(vault.path.join("gkeep_gdocs_inbox_dump.md"))
            .expect("remove");
        let homes = roles(&vault.path);
        assert!(!homes.contains_key("mac_inbox"));
        assert!(homes.contains_key("gkeep_inbox"));
    }

    fn crumbs(
        parents: &[(&'static str, Option<&'static str>)],
        route: &str,
    ) -> Option<Vec<String>> {
        let map: HashMap<&str, Option<&str>> =
            parents.iter().copied().collect();
        home_breadcrumb(route, |stem| map.get(stem).copied())
    }

    #[test]
    fn breadcrumb_walks_to_the_top_level_area_and_skips_the_vault_root() {
        let parents = [
            ("dev", Some("root")),
            ("sase", Some("dev")),
            ("sase_memory", Some("sase")),
        ];
        assert_eq!(
            crumbs(&parents, "sase_memory"),
            Some(vec!["dev".to_string(), "sase".to_string()])
        );
        assert_eq!(crumbs(&parents, "sase"), Some(vec!["dev".to_string()]));
        assert_eq!(crumbs(&parents, "dev"), None);
    }

    #[test]
    fn breadcrumb_keeps_a_missing_parent_and_stops_there() {
        let parents = [("orphan_child", Some("gone")), ("other", None)];
        assert_eq!(
            crumbs(&parents, "orphan_child"),
            Some(vec!["gone".to_string()])
        );
        assert_eq!(crumbs(&parents, "other"), None);
    }

    #[test]
    fn breadcrumb_stops_on_a_cycle_and_at_the_depth_bound() {
        let parents = [("a", Some("b")), ("b", Some("c")), ("c", Some("a"))];
        assert_eq!(
            crumbs(&parents, "a"),
            Some(vec!["c".to_string(), "b".to_string()])
        );

        let chain: Vec<(&'static str, Option<&'static str>)> = (0..40)
            .map(|index| {
                let name: &'static str =
                    Box::leak(format!("p{index}").into_boxed_str());
                let parent: &'static str =
                    Box::leak(format!("p{}", index + 1).into_boxed_str());
                (name, Some(parent))
            })
            .collect();
        let deep = crumbs(&chain, "p0").expect("crumbs");
        assert_eq!(deep.len(), BREADCRUMB_MAX_DEPTH);
        assert_eq!(deep.last().map(String::as_str), Some("p1"));
    }

    #[test]
    fn summary_line_trims_quotes_comments_and_extra_lines() {
        assert_eq!(
            summary_line("\"Ship the blog\"").as_deref(),
            Some("Ship the blog")
        );
        assert_eq!(
            summary_line("Write daily # note").as_deref(),
            Some("Write daily")
        );
        assert_eq!(summary_line("   ").as_deref(), None);
    }
}
