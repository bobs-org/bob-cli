use std::ffi::OsStr;

use super::*;
use crate::native::env::TestEnvGuard;

const AREA: &str = "plants.md";
const AGENT: &str = "agents/2026/k1.md";
const TASK: &str = "- [/] #task Repot [[agents/2026/k1|🤖 k1]] ^repot";

struct Vault {
    temp: tempfile::TempDir,
    _env: TestEnvGuard,
}

impl Vault {
    /// A vault with one agent note, under a config file beside it. `None`
    /// means there is no config file.
    fn new(config: Option<&str>) -> Self {
        let temp = tempfile::tempdir().expect("temporary vault");
        let path = temp.path().join("bob.yml");
        if let Some(config) = config {
            fs::write(&path, config).expect("write config");
        }
        let env =
            TestEnvGuard::set(&[("BOB_CONFIG_FILE", Some(path.as_os_str()))]);
        let vault = Self { temp, _env: env };
        vault.write(AREA, "---\ntype: \"[[area]]\"\n---\n");
        vault.write(AGENT, &agent("review"));
        vault
    }

    fn root(&self) -> PathBuf {
        self.temp.path().join("vault")
    }

    fn write(&self, note: &str, text: &str) {
        let path = self.root().join(note);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, text).expect("write note");
    }

    fn config(&self) -> PathBuf {
        self.temp.path().join("bob.yml")
    }

    fn facts(&self) -> LaneFacts<'static> {
        LaneFacts::new(&self.root())
    }
}

fn agent(state: &str) -> String {
    format!(
        "---\nagent: k1\nrun: run-k1\nstate: {state}\nevidence: 1\n---\n# k1\n"
    )
}

fn answer(facts: &LaneFacts<'_>) -> AgentAnswer {
    facts.answer(Path::new(AREA), TASK)
}

fn read_paths(facts: &LaneFacts<'_>) -> Vec<PathBuf> {
    facts.reads().into_iter().map(|read| read.path).collect()
}

#[test]
fn the_layout_comes_from_the_switch_alone() {
    let split = LayoutChoice::Use(Layout::Split);
    let joined = LayoutChoice::Use(Layout::Joined);
    for (config, expected) in [
        (None, LayoutChoice::Keep),
        (Some(""), LayoutChoice::Keep),
        (Some("plan: {}\n"), LayoutChoice::Keep),
        (
            Some("plan:\n  split_lane_sections: ~\n"),
            LayoutChoice::Keep,
        ),
        (Some("plan:\n  split_lane_sections: true\n"), split),
        (Some("plan:\n  split_lane_sections: false\n"), joined),
        // A mistake in another setting does not turn it off.
        (
            Some("plan:\n  split_lane_sections: true\n  work_days: 9\n"),
            split,
        ),
        (
            Some("properties: 3\nplan:\n  split_lane_sections: true\n"),
            split,
        ),
        (
            Some("plan:\n  split_lane_sections: \"yes\"\n"),
            LayoutChoice::Keep,
        ),
        (Some("plan: [\n"), LayoutChoice::Keep),
    ] {
        let vault = Vault::new(config);
        assert_eq!(vault.facts().layout(), expected, "{config:?}");
    }
}

#[test]
fn an_unreadable_config_keeps_the_layout_and_answers_nothing() {
    let vault = Vault::new(None);
    fs::create_dir(vault.config()).expect("a folder where the config goes");
    let facts = vault.facts();
    assert_eq!(facts.layout(), LayoutChoice::Keep);
    assert_eq!(answer(&facts), AgentAnswer::Unknown);
}

#[test]
fn an_answer_is_the_linked_agents_state() {
    let vault = Vault::new(None);
    assert_eq!(answer(&vault.facts()), AgentAnswer::Waiting);

    vault.write(AGENT, &agent("running"));
    assert_eq!(answer(&vault.facts()), AgentAnswer::NotWaiting);

    vault.write(AGENT, "no frontmatter\n");
    assert_eq!(answer(&vault.facts()), AgentAnswer::Unknown);

    fs::remove_file(vault.root().join(AGENT)).expect("remove agent note");
    assert_eq!(answer(&vault.facts()), AgentAnswer::Unknown);

    let unlinked = "- [/] #task Water ^water";
    assert_eq!(
        vault.facts().answer(Path::new(AREA), unlinked),
        AgentAnswer::NotWaiting
    );
}

#[test]
fn an_invalid_agents_block_answers_nothing_but_keeps_the_switch() {
    let vault = Vault::new(Some(
        "plan:\n  split_lane_sections: true\nagents:\n  folder: 3\n",
    ));
    let facts = vault.facts();
    assert_eq!(facts.layout(), LayoutChoice::Use(Layout::Split));
    assert_eq!(answer(&facts), AgentAnswer::Unknown);
}

#[test]
fn a_known_note_wins_over_the_disk_and_is_not_a_read() {
    let vault = Vault::new(None);
    let facts = LaneFacts::with_notes(&vault.root(), |note| {
        (note == Path::new(AGENT)).then(|| agent("running"))
    });
    assert_eq!(answer(&facts), AgentAnswer::NotWaiting);
    let config = vault.temp.path().canonicalize().unwrap().join("bob.yml");
    assert_eq!(read_paths(&facts).len(), 1);
    assert_eq!(read_paths(&facts)[0].file_name(), config.file_name());
}

#[test]
fn a_given_config_is_not_a_read() {
    let vault = Vault::new(Some("plan:\n  split_lane_sections: false\n"));
    let given = vault.temp.path().join("given.yml");
    fs::write(&given, "plan:\n  split_lane_sections: true\n").unwrap();
    let given = capture_optional(&given, InputKind::Config).unwrap();
    let facts = vault.facts().with_config(&given);
    assert_eq!(facts.layout(), LayoutChoice::Use(Layout::Split));
    assert_eq!(read_paths(&facts), Vec::<PathBuf>::new());
}

#[test]
fn each_file_is_read_once_and_only_when_asked_for() {
    let vault = Vault::new(None);
    let facts = vault.facts();
    assert_eq!(read_paths(&facts), Vec::<PathBuf>::new());
    facts.layout();
    assert_eq!(read_paths(&facts).len(), 1, "the config");
    for _ in 0..3 {
        answer(&facts);
    }
    assert_eq!(read_paths(&facts).len(), 2, "and the agent note");
}

#[test]
fn a_changed_read_is_refused() {
    let unchanged = Vault::new(None);
    let facts = unchanged.facts();
    answer(&facts);
    check_reads(&facts.reads()).expect("nothing changed");

    type Change = fn(&Vault);
    let changes: [(&str, Change); 4] = [
        ("the agent note changes", |vault| {
            vault.write(AGENT, &agent("running"));
        }),
        ("the agent note goes", |vault| {
            fs::remove_file(vault.root().join(AGENT)).unwrap();
        }),
        ("a config appears", |vault| {
            fs::write(vault.config(), "plan: {}\n").unwrap();
        }),
        ("a folder takes the place of the config", |vault| {
            fs::create_dir(vault.config()).unwrap();
        }),
    ];
    for (name, change) in changes {
        let vault = Vault::new(None);
        let facts = vault.facts();
        answer(&facts);
        change(&vault);
        let error = check_reads(&facts.reads()).expect_err(name);
        assert!(
            error.message.contains("changed on disk after planning"),
            "{name}: {}",
            error.message
        );
    }
}

#[test]
fn a_missing_agent_note_that_appears_is_refused() {
    let vault = Vault::new(None);
    fs::remove_file(vault.root().join(AGENT)).unwrap();
    let facts = vault.facts();
    assert_eq!(answer(&facts), AgentAnswer::Unknown);
    check_reads(&facts.reads()).expect("still missing");
    vault.write(AGENT, &agent("review"));
    check_reads(&facts.reads()).expect_err("it is there now");
}

#[cfg(unix)]
#[test]
fn a_linked_config_is_read_and_a_linked_agent_note_is_not() {
    use std::os::unix::fs::symlink;

    let vault = Vault::new(None);
    let real = vault.temp.path().join("dotfiles.yml");
    fs::write(&real, "plan:\n  split_lane_sections: true\n").unwrap();
    symlink(&real, vault.config()).unwrap();
    let agent_note = vault.root().join(AGENT);
    let elsewhere = vault.temp.path().join("k1.md");
    fs::rename(&agent_note, &elsewhere).unwrap();
    symlink(&elsewhere, &agent_note).unwrap();

    let facts = vault.facts();
    assert_eq!(facts.layout(), LayoutChoice::Use(Layout::Split));
    assert_eq!(answer(&facts), AgentAnswer::Unknown);
}

#[test]
fn a_unit_test_without_a_config_never_reads_this_machines() {
    let _env = TestEnvGuard::set(&[("BOB_CONFIG_FILE", None::<&OsStr>)]);
    let vault = tempfile::tempdir().unwrap();
    let facts = LaneFacts::new(vault.path());
    assert_eq!(facts.layout(), LayoutChoice::Keep);
    check_reads(&facts.reads()).expect("no such file, before and after");
}
