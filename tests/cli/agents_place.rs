//! `bob agents place` on one machine that writes its notes itself: the pick,
//! its fallbacks, every refusal, and what stays as it was. The ones that are
//! queued are in `agents_queue.rs`.

use std::{fs, process::Output};

use serde_json::{json, Value};

use crate::support::*;

const CONFIG: &str = "\
agents:
  writer: athena
  capacity_pacing: true
  machines:
    - {name: athena, label: home, color: blue, gateway_url: https://athena.example}
    - {name: apollo, label: server, color: orange, gateway_url: https://apollo.example}
relations:
  agent_wait_labels: [starts after]
";

/// `fix` has an open TODO and waits for nothing that is unfinished.
const WORK: &str = "\
---
type: \"[[area]]\"
---
- [ ] #task Fix it #agent ^fix
\t- 🪢 **LINKS:** starts after [[work#^parser]]
\t- TODO: say which one
\t```SASE  @Auto
\t#plan Fix @auto it.
\t```
- [x] #task Parser ^parser
";

struct Rig {
    temp: TempDir,
}

impl Rig {
    fn new(work: &str) -> Self {
        let temp = TempDir::new("bob-cli-agents-place");
        let rig = Self { temp };
        rig.write("vault/work.md", work);
        rig.write("config.yml", CONFIG);
        write_executable(&rig.temp.path().join("curl"), "#!/bin/sh\nexit 7\n");
        rig
    }

    fn write(&self, path: &str, text: &str) {
        write_file(&self.temp.path().join(path), text);
    }

    fn work(&self) -> String {
        fs::read_to_string(self.temp.path().join("vault/work.md")).unwrap()
    }

    /// A reading of both machines from ten seconds ago.
    fn free(&self, athena: u64, apollo: u64) {
        let row = |name: &str, free: u64| {
            json!({
                "name": name, "gateway_url": format!("https://{name}.example"),
                "last_good": {
                    "as_of": "2026-12-22T09:59:50Z", "state": "ok",
                    "limit": 5, "used": 5 - free, "free": free, "room": free,
                    "queued": 0, "warnings": []
                }
            })
        };
        let doc = json!({
            "cache_version": 1, "fetched_at": "2026-12-22T09:59:50Z",
            "machines": [row("athena", athena), row("apollo", apollo)]
        });
        self.write("state/bob-cli/agents/capacity.json", &doc.to_string());
    }

    fn agents(&self, host: &str, args: &[&str]) -> Output {
        let root = self.temp.path();
        bob_command()
            .arg("agents")
            .args(args)
            .env("BOB_DIR", root.join("vault"))
            .env("BOB_CONFIG_FILE", root.join("config.yml"))
            .env("BOB_VAULT_SYNC_LOCK_FILE", root.join("vault.lock"))
            .env("BOB_AGENTS_CURL", root.join("curl"))
            .env("BOB_NOW", "2026-12-22 10:00:00")
            .env("HOSTNAME", host)
            .env("NO_COLOR", "1")
            .env("TZ", "UTC0")
            .env("XDG_STATE_HOME", root.join("state"))
            .output()
            .expect("run bob agents")
    }

    fn digest(&self, id: &str) -> String {
        let locator = format!("work.md#^{id}");
        let args = ["requests", "-t", &locator, "-f", "json"];
        let output = self.agents("athena", &args);
        assert_success(&output);
        let record = parsed(&output)["request"].clone();
        record["intent_digest"].as_str().unwrap().to_owned()
    }

    fn place_as(&self, host: &str, id: &str, digest: &str) -> Output {
        let locator = format!("work.md#^{id}");
        let args = [
            "place", "-t", &locator, "-e", digest, "-o", "dispatch", "-f",
            "json",
        ];
        self.agents(host, &args)
    }

    fn place(&self, id: &str) -> Value {
        let output = self.place_as("athena", id, &self.digest(id));
        assert_success(&output);
        parsed(&output)
    }

    /// The machine and the reason of a pick.
    fn pick(&self, id: &str) -> (Value, Value) {
        let placed = self.place(id);
        assert_eq!(placed["changed"], true);
        let reason = placed["machine_pick"]["reason"].clone();
        (placed["machine"].clone(), reason)
    }
}

fn parsed(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", format_output(output)))
}

/// The exit status, code and message of a command that refuses.
fn refusal(output: &Output) -> (i32, String, String) {
    let error = parsed(output)["error"].clone();
    let text = |key: &str| error[key].as_str().unwrap().to_owned();
    (output.status.code().unwrap(), text("code"), text("message"))
}

#[test]
fn a_released_task_gets_the_freest_machine_and_nothing_else() {
    let rig = Rig::new(WORK);
    rig.free(1, 2);
    let before = rig.digest("fix");
    let placed = rig.place("fix");
    assert_eq!(rig.work(), WORK.replace("SASE  @Auto", "SASE  @apollo"));
    let digest = rig.digest("fix");
    assert_ne!(digest, before);
    assert_eq!(placed["intent_digest"], digest);
    assert_eq!(placed["changed"], true);
    assert_eq!(placed["queued"], false);
    assert_eq!(placed["locator"], "work.md#^fix");
    assert_eq!(placed["line"], 4);
    assert_eq!(placed["machine"], "apollo");
    assert_eq!(
        placed["machine_pick"],
        json!({"source": "auto", "reason": "room", "hue": "orange",
            "summary": "auto · 40% free"})
    );
    // Trying again, with what was known before or after, changes nothing.
    for digest in [before, digest] {
        let again = parsed(&rig.place_as("athena", "fix", &digest));
        assert_eq!(again["changed"], false);
        assert_eq!(again["machine"], "apollo");
        assert_eq!(again["machine_pick"], Value::Null);
    }

    rig.write("vault/work.md", WORK);
    let digest = rig.digest("fix");
    let args = ["place", "-t", "work:fix", "-e", &digest, "-o", "dispatch"];
    let output = rig.agents("athena", &args);
    assert_success(&output);
    let said = stdout(&output);
    assert!(
        said.ends_with("work.md#^fix runs on ● apollo · auto · 40% free\n"),
        "{said}"
    );
    let said = stdout(&rig.agents("athena", &args));
    assert!(
        said.ends_with("already names apollo; nothing to do\n"),
        "{said}"
    );
}

#[test]
fn agents_released_together_spread_out() {
    let block = |id: &str, machine: &str| {
        format!(
            "- [ ] #task Do {id} #agent ^{id}\n\t```sase @{machine}\n\t#plan\n\t```\n"
        )
    };
    let two = block("one", "auto") + &block("two", "auto");
    let rig = Rig::new(&two);
    rig.free(3, 3);
    let on = |machine: &str| (json!(machine), json!("room"));
    assert_eq!(rig.pick("one"), on("athena"));
    assert_eq!(rig.pick("two"), on("apollo"));

    // A task that cannot start takes no room from one that can.
    let idle = [
        block("other", "athena").replace("[ ]", "[?]"),
        block("other", "athena").replace(" #agent", ""),
        block("other", "athena").replace(
            "\t```sase",
            "\t- 🪢 **LINKS:** starts after [[work#^two]]\n\t```sase",
        ),
        block("other", "auto"),
    ];
    for other in idle {
        rig.write("vault/work.md", &(two.clone() + &other));
        assert_eq!(rig.pick("one"), on("athena"), "{other}");
    }
}

#[test]
fn without_pacing_or_a_reading_the_fallback_gets_it() {
    let off = CONFIG.replace("pacing: true", "pacing: false");
    let manual =
        |text: &str| text.replace("blue,", "blue, capacity_pacing: false,");
    for (config, machine, reason) in [
        (off.clone(), "athena", "pacing_off"),
        (manual(&off), "apollo", "pacing_off"),
        (CONFIG.to_owned(), "athena", "unchecked"),
        (manual(CONFIG), "apollo", "unchecked"),
    ] {
        let rig = Rig::new(WORK);
        rig.write("config.yml", &config);
        assert_eq!(rig.pick("fix"), (json!(machine), json!(reason)));
    }
}

#[test]
fn what_cannot_be_placed_is_refused_and_stays_as_it_is() {
    let refused = |work: &str, config: &str, host: &str| {
        let rig = Rig::new(work);
        rig.free(3, 3);
        let digest = rig.digest("fix");
        rig.write("config.yml", config);
        let found = refusal(&rig.place_as(host, "fix", &digest));
        assert_eq!(rig.work(), work);
        found
    };
    let held = |work: String, problem: &str| {
        let (status, code, message) = refused(&work, CONFIG, "athena");
        assert_eq!((status, code.as_str()), (2, "task_held"), "{message}");
        assert!(message.ends_with(problem), "{message}");
    };
    held(WORK.replace("[ ]", "[?]"), "is Blocked");
    held(WORK.replace(" #agent", ""), "is not tagged #agent");
    held(
        WORK.replace("#agent", "#agent_plan"),
        "is not tagged #agent",
    );
    held(WORK.replace("[x]", "[ ]"), "waits for “Parser”");
    held(WORK.replace("[x]", "[-]"), "waits for “Parser”");

    let excluded = CONFIG.replace("label:", "capacity_pacing: false, label:");
    for (work, config, host, status, code) in [
        (WORK.to_owned(), CONFIG, "apollo", 2, "wrong_machine"),
        (WORK.to_owned(), CONFIG, "zeus", 2, "not_writer"),
        (
            WORK.to_owned(),
            &excluded,
            "athena",
            2,
            "capacity_pacing_excluded",
        ),
        (
            WORK.replace("[ ]", "[x]"),
            CONFIG,
            "athena",
            2,
            "task_closed",
        ),
        (WORK.replace("  @Auto", ""), CONFIG, "athena", 2, "not_auto"),
    ] {
        let found = refused(&work, config, host);
        assert_eq!((found.0, found.1.as_str()), (status, code), "{}", found.2);
        if code == "capacity_pacing_excluded" {
            assert!(found.2.contains("capacity_pacing"), "{}", found.2);
        }
    }

    let rig = Rig::new(WORK);
    let old = rig.digest("fix");
    let edited = WORK.replace("Fix it #", "Fix both #");
    rig.write("vault/work.md", &edited);
    let found = refusal(&rig.place_as("athena", "fix", &old));
    assert_eq!((found.0, found.1.as_str()), (3, "digest_mismatch"));
    let missing = refusal(&rig.place_as("athena", "gone", &old));
    assert_eq!((missing.0, missing.1.as_str()), (2, "task_not_found"));
    rig.write("vault/work.md", &edited.replace(" ^fix", ""));
    let listed = parsed(&rig.agents("athena", &["requests", "-f", "json"]));
    let record = &listed["requests"][0];
    let (locator, digest) = (
        record["locator"].as_str().unwrap(),
        record["intent_digest"].as_str().unwrap(),
    );
    let args = [
        "place", "-t", locator, "-e", digest, "-o", "dispatch", "-f", "json",
    ];
    let bare = refusal(&rig.agents("athena", &args));
    assert_eq!((bare.0, bare.1.as_str()), (2, "task_not_anchored"));
}
