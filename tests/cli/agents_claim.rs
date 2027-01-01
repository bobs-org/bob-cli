//! `bob agents bind` claim mode and dispatch-origin `bob agents update`
//! against a fixture vault: the `agents.writer` pin, the plugins-off
//! Markdown of a claimed line, exact retry, adoption, `request_conflict`,
//! crash convergence, reserved states, reasons, and true run facts.

use crate::support::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

const REQUEST: &str = "6f1c2d3e-4b5a-4c6d-8e9f-0a1b2c3d4e5f";
const OTHER_REQUEST: &str = "0b9e8d7c-6a5f-4e3d-9c2b-1a0f9e8d7c6b";
const NOTE: &str = "agents/2026/sase-k3.md";
const PINNED: &str = "agents:\n  writer: athena\n";

const WORK: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [ ] #task Fix images from Google Keep! #agent ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
- [ ] #task Untouched neighbor ^neighbor
";

/// The plugins-off Markdown of a claimed line: a working link, the raised
/// lane, and one pickup that names no host.
const CLAIMED: &str = "\
---
type: \"[[area]]\"
---

## Tasks

- [/] #task Fix images from Google Keep! [[agents/2026/sase-k3|🤖 sase-k3]] ^gkeep-images
  - The image should be rendered (like `%c` does) and `Z` should work on that line!
  - 🛠️ **WORK LOG**
    - *2026-12-14 19:05* — 🤖 sase-k3 picked up
- [ ] #task Untouched neighbor ^neighbor
";

const CLAIM_ARGS: &[&str] = &[
    "bind",
    "-t",
    "work.md#^gkeep-images",
    "-a",
    "sase-k3",
    "-s",
    "claimed",
    "-o",
    "dispatch",
    "-q",
    REQUEST,
    "-B",
    "sase-k3",
    "-p",
    "Bob CLI",
    "-m",
    "direct",
    "-f",
    "json",
];

fn vault(tag: &str) -> TempDir {
    let vault = TempDir::new(&format!("bob-cli-agents-claim-{tag}"));
    write_note(vault.path(), "work.md", WORK);
    vault
}

fn write_note(vault: &Path, relative: &str, contents: &str) {
    let path = vault.join(relative);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, contents).expect("write note");
}

fn read(vault: &Path, relative: &str) -> String {
    fs::read_to_string(vault.join(relative)).expect("read note")
}

/// Run `bob agents` as `host` with `config` as the Bob config file.
fn agents_on(
    vault: &Path,
    host: &str,
    config: &str,
    env: &[(&str, &str)],
    args: &[&str],
) -> std::process::Output {
    let config_path = vault.join(".bob-config.yml");
    fs::write(&config_path, config).expect("config");
    let mut command = bob_command();
    command
        .arg("agents")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_CONFIG_FILE", &config_path)
        .env("HOSTNAME", host)
        .env("BOB_NOW", "2026-12-14 19:05")
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("BOB_VAULT_SYNC_LOCK_FILE", vault.join("vault.lock"));
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run bob agents")
}

/// Run `bob agents` on the pinned writer host.
fn writer(vault: &Path, args: &[&str]) -> std::process::Output {
    agents_on(vault, "athena", PINNED, &[], args)
}

fn json(output: &std::process::Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}):\n{}", format_output(output))
    })
}

fn agent_notes(vault: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(vault.join("agents/2026"))
        .expect("agents dir")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names
}

fn update(args: &[&str]) -> Vec<String> {
    let mut all = vec!["update", "-a", "sase-k3", "-r", REQUEST, "-f", "json"];
    all.extend(args);
    all.into_iter().map(str::to_owned).collect()
}

fn strs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn claimed_vault(tag: &str) -> TempDir {
    let vault = vault(tag);
    let output = writer(vault.path(), CLAIM_ARGS);
    assert_success(&output);
    vault
}

#[test]
fn captured_recipe_survives_a_guarded_dispatch_claim_until_explicit_clear() {
    let temp = TempDir::new("bob-cli-capture-recipe-claim");
    let vault = temp.path();
    write_note(
        vault,
        "work.md",
        "---\ntype: \"[[area]]\"\n---\n\n## Tasks\n",
    );
    let config = vault.join(".bob-config.yml");
    fs::write(&config, PINNED).unwrap();
    let capture = |draft: &str, preview: bool| {
        let mut command = bob_command();
        command.arg("capture").args(["--no-clip", "-f", "json"]);
        if preview {
            command.arg("--dry-run");
        }
        let output = command
            .args(["--", draft])
            .env("BOB_DIR", vault)
            .env("BOB_CONFIG_FILE", &config)
            .env("BOB_NOW", "2026-12-14 19:05")
            .env("TZ", "UTC")
            .output()
            .expect("capture recipe");
        assert_success(&output);
        json(&output)
    };
    let requests = |args: &[&str]| {
        let mut cmd = vec!["requests", "-f", "json"];
        cmd.extend_from_slice(args);
        let output = writer(vault, &cmd);
        assert_success(&output);
        let value = json(&output);
        assert_eq!(value["schema_version"], 3);
        value
    };
    let lookup = || requests(&["-t", "work:gkeep-images"])["request"].clone();
    capture("@work^gkeep-images Fix images %sase: draft", false);
    assert_eq!(requests(&[])["count"], 0);
    assert_eq!(lookup()["sase_block"]["text"], "draft");
    let preview = capture("@work+gkeep-images %sase:", true);
    assert_eq!(preview["inferred_route"], "work");
    assert_eq!(preview["existing_sase_block"]["text"], "draft");
    assert_eq!(preview["placement"], "unchanged");

    capture("@work+gkeep-images %o:agent %sase: +demo #plan", false);
    let armed = requests(&[]);
    assert_eq!(armed["count"], 1);
    let original = &armed["requests"][0];
    assert_eq!(original["sase_block"]["text"], "+demo #plan");
    let claim = |record: &Value| {
        let mut args = CLAIM_ARGS.to_vec();
        args.extend(["--expect", record["digest"].as_str().unwrap()]);
        writer(vault, &args)
    };

    capture("@work+gkeep-images %sase: +demo #plan ", false);
    let current = lookup();
    assert_eq!(current["sase_block"]["text"], "+demo #plan ");
    assert_ne!(
        current["sase_block"]["revision"],
        original["sase_block"]["revision"]
    );
    let before = read(vault, "work.md");
    let stale = claim(original);
    assert_eq!(stale.status.code(), Some(3), "{}", format_output(&stale));
    assert_eq!(json(&stale)["error"]["code"], "digest_mismatch");
    assert_eq!(read(vault, "work.md"), before);
    assert!(!vault.join(NOTE).exists());

    let bound = claim(&current);
    assert_success(&bound);
    let recipe = "\t```sase\n\t+demo #plan \n\t```\n";
    assert!(before.contains(recipe), "{before}");
    let after = read(vault, "work.md");
    assert!(after.contains(recipe), "{after}");
    assert!(!after.contains("#agent"));
    assert_eq!(requests(&[])["count"], 0);
    assert_eq!(lookup()["sase_block"], current["sase_block"]);

    let clear = "@work+gkeep-images %sase!";
    let preview = capture(clear, true);
    assert_eq!(preview["existing_sase_block"], current["sase_block"]);
    assert_eq!(read(vault, "work.md"), after);
    let cleared = capture(clear, false);
    assert_eq!(cleared["task_blocks"], preview["task_blocks"]);
    assert_eq!(lookup()["sase_block"]["state"], "absent");

    // Bind raised the lane without grouping the area. Capture settles the
    // heading and badge on its next write. Only the fence leaves the task.
    let settled = after.replacen(
        "## Tasks\n",
        concat!(
            "## Tasks\n",
            "[`⚪ 0 open`](#Tasks) · [`🔵 1 next/wip`](#Tasks#Next%20&%20In%20Progress) · ",
            "`🔴 0 blocked` · `🟢 0 done/canceled`\n\n",
            "### Next & In Progress\n",
        ),
        1,
    );
    assert_eq!(read(vault, "work.md"), settled.replacen(recipe, "", 1));
}

/// [`WORK`] whose first task owns this `sase` fence.
fn work_with(fence: &str) -> String {
    WORK.replace(
        "^gkeep-images\n",
        &format!("^gkeep-images\n{}", fence.replace('|', "  ")),
    )
}

fn shown(vault: &Path) -> Value {
    let output = writer(vault, &["show", "-a", "sase-k3", "-f", "json"]);
    assert_success(&output);
    json(&output)["agent_note"].clone()
}

#[test]
fn a_claim_saves_the_block_that_runs() {
    let work = work_with("|```sase @athena\n|#plan\n|\n|  Build it. \n|```\n");
    let vault = TempDir::new("bob-cli-agents-claim-recipe");
    write_note(vault.path(), "work.md", &work);
    let task = ["requests", "-t", "work:gkeep-images", "-f", "json"];
    let block =
        json(&writer(vault.path(), &task))["request"]["sase_block"].clone();
    let claimed = writer(vault.path(), CLAIM_ARGS);
    assert_success(&claimed);
    let note = read(vault.path(), NOTE);
    assert!(
        note.contains(
            "\n**SASE block**\n\n```sase @athena\n#plan\n\n  Build it. \n```\n"
        ),
        "{note}"
    );
    let view = shown(vault.path());
    assert_eq!(json(&claimed)["agent_note"], view);
    assert_eq!(view["recipe"], block["revision"]);
    for key in ["text", "revision"] {
        assert_eq!(view["saved_recipe"][key], block[key], "{key}");
    }
    assert_eq!(view["saved_recipe"]["machine"], "athena");
    let listed = json(&writer(vault.path(), &["list", "-f", "json"]));
    assert_eq!(listed["agents"][0]["recipe"], block["revision"]);
    assert_eq!(listed["agents"][0].get("saved_recipe"), None);
    let text = writer(vault.path(), &["show", "-a", "sase-k3"]);
    assert!(
        stdout(&text)
            .contains("SASE block @athena\n  #plan\n  \n    Build it. \n"),
        "{}",
        stdout(&text)
    );

    // The next draft on the task is not what ran, also not for a retry.
    let edited = read(vault.path(), "work.md").replace("Build it.", "Test it.");
    write_note(vault.path(), "work.md", &edited);
    assert_eq!(json(&writer(vault.path(), CLAIM_ARGS))["changed"], false);
    assert_eq!(read(vault.path(), NOTE), note);
    let running = update(&["-O", "dispatch", "-s", "running", "-k", "true"]);
    assert_success(&writer(vault.path(), &strs(&running)));
    assert_eq!(shown(vault.path())["saved_recipe"], view["saved_recipe"]);
}

#[test]
fn a_claim_without_a_block_or_from_before_saves_none() {
    for (tag, work) in [
        ("none", WORK.to_owned()),
        ("empty", work_with("|```sase\n|```\n")),
    ] {
        let vault = TempDir::new(&format!("bob-cli-agents-claim-{tag}"));
        write_note(vault.path(), "work.md", &work);
        assert_success(&writer(vault.path(), CLAIM_ARGS));
        let note = read(vault.path(), NOTE);
        assert!(note.contains("\nrecipe: none\n---\n"), "{note}");
        assert!(!note.contains("SASE block"), "{note}");
        let view = shown(vault.path());
        assert_eq!(view["recipe"], "none");
        for key in [
            "saved_recipe",
            "logged_at",
            "logged_state",
            "log_settled_at",
        ] {
            assert_eq!(view.get(key), Some(&Value::Null), "{key}");
        }
        let text = writer(vault.path(), &["show", "-a", "sase-k3"]);
        assert_success(&text);
        assert!(!stdout(&text).contains("SASE block"), "{}", stdout(&text));
        // A retried claim after a draft is added changes nothing.
        let bound = read(vault.path(), "work.md").replace(
            "^gkeep-images\n",
            "^gkeep-images\n  ```sase\n  #plan\n  ```\n",
        );
        write_note(vault.path(), "work.md", &bound);
        assert_eq!(json(&writer(vault.path(), CLAIM_ARGS))["changed"], false);
        assert_eq!(read(vault.path(), NOTE), note);
    }

    // An older Bob wrote no `recipe` key; retrying when the task now has a
    // block must not add one or pretend it ran.
    let vault = TempDir::new("bob-cli-agents-claim-older");
    write_note(vault.path(), "work.md", WORK);
    assert_success(&writer(vault.path(), CLAIM_ARGS));
    let legacy = read(vault.path(), NOTE).replace("\nrecipe: none\n", "\n");
    write_note(vault.path(), NOTE, &legacy);
    let view = shown(vault.path());
    assert_eq!(view["recipe"], Value::Null);
    assert_eq!(view["saved_recipe"], Value::Null);
    let text = writer(vault.path(), &["show", "-a", "sase-k3"]);
    assert_success(&text);
    assert!(!stdout(&text).contains("SASE block"), "{}", stdout(&text));
    let bound = read(vault.path(), "work.md").replace(
        "^gkeep-images\n",
        "^gkeep-images\n  ```sase\n  #plan\n  ```\n",
    );
    write_note(vault.path(), "work.md", &bound);
    assert_eq!(json(&writer(vault.path(), CLAIM_ARGS))["changed"], false);
    assert_eq!(read(vault.path(), NOTE), legacy);
}

#[test]
fn a_bind_by_hand_saves_no_block() {
    let vault = TempDir::new("bob-cli-agents-bind-recipe");
    write_note(
        vault.path(),
        "work.md",
        &work_with("|```sase\n|#plan\n|```\n"),
    );
    let bind = ["bind", "-t", "work:gkeep-images", "-a", "sase-k3"];
    assert_success(&writer(vault.path(), &bind));
    assert_eq!(shown(vault.path())["recipe"], Value::Null);
}

#[test]
fn only_the_owner_settles_a_logged_run_and_nobody_accepts_it() {
    let vault = claimed_vault("log-settled");
    let settle = update(&["-O", "dispatch", "-q", REQUEST, "--log-settled"]);
    let settle = strs(&settle);
    let returned = update(&["-O", "dispatch", "-s", "review"]);
    assert_success(&writer(vault.path(), &strs(&returned)));
    let early = writer(vault.path(), &settle);
    assert_eq!(early.status.code(), Some(2));
    assert_eq!(json(&early)["error"]["code"], "invalid_value");

    let logged = read(vault.path(), NOTE).replacen(
        "\n---\n<!--",
        "\nlogged_at: \"2026-12-14T19:01:00+00:00\"\nlogged_state: review\n---\n<!--",
        1,
    );
    write_note(vault.path(), NOTE, &logged);
    let feedback = vault.path().join("feedback.txt");
    fs::write(&feedback, "Add tests").unwrap();
    let feedback = feedback.to_str().unwrap();
    for args in [
        vec!["accept", "-a", "sase-k3", "-f", "json"],
        vec!["redo", "-a", "sase-k3", "-F", feedback, "-f", "json"],
    ] {
        let output = writer(vault.path(), &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(json(&output)["error"]["code"], "run_logged", "{args:?}");
    }
    let no_origin = writer(vault.path(), &strs(&update(&["-L"])));
    assert_eq!(no_origin.status.code(), Some(2));
    assert!(stderr(&no_origin).contains("--origin"));
    let elsewhere = agents_on(vault.path(), "apollo", PINNED, &[], &settle);
    assert_eq!(elsewhere.status.code(), Some(2));
    assert_eq!(json(&elsewhere)["error"]["code"], "not_writer");
    assert_eq!(read(vault.path(), NOTE), logged);

    // A run that was dropped before is settled the same way.
    let dropped = update(&["-O", "dispatch", "-s", "dropped"]);
    assert_success(&writer(vault.path(), &strs(&dropped)));
    let settled = writer(vault.path(), &settle);
    assert_success(&settled);
    assert_eq!(json(&settled)["changed"], true);
    let note = read(vault.path(), NOTE);
    let listed = json(&writer(vault.path(), &["list", "-f", "json"]));
    for view in [&shown(vault.path()), &listed["agents"][0]] {
        assert_eq!(view["state"], "dropped");
        assert_eq!(view["logged_at"], "2026-12-14T19:01:00+00:00");
        assert_eq!(view["logged_state"], "review");
        assert_eq!(view["log_settled_at"], "2026-12-14T19:05:00+00:00");
    }
    let later = [("BOB_NOW", "2026-12-14 21:00")];
    let again = agents_on(vault.path(), "athena", PINNED, &later, &settle);
    assert_success(&again);
    assert_eq!(json(&again)["changed"], false);
    assert_eq!(read(vault.path(), NOTE), note);
    let text = writer(vault.path(), &["show", "-a", "sase-k3"]);
    assert!(
        stdout(&text).contains(
            "2026-12-14 19:01 · was review · settled 2026-12-14 19:05"
        ),
        "{}",
        stdout(&text)
    );
}

#[test]
fn a_claim_is_pinned_to_agents_writer_and_fails_closed() {
    let vault = vault("pin");
    for (config, host, needle) in [
        ("", "athena", "agents.writer is unset"),
        (PINNED, "apollo", "agents.writer is athena"),
    ] {
        let output = agents_on(vault.path(), host, config, &[], CLAIM_ARGS);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let payload = json(&output);
        assert_eq!(payload["error"]["code"], "not_writer");
        let message = payload["error"]["message"].as_str().expect("message");
        assert!(message.contains(needle), "{message}");
        assert_eq!(read(vault.path(), "work.md"), WORK);
        assert!(!vault.path().join("agents").exists());
    }
}

/// The Mac's hostname follows its network, so its row lists every one.
#[test]
fn a_machine_dispatches_under_every_hostname_in_its_hosts() {
    let machines = "\
agents:
  writer: athena
  machines:
    - {name: athena, label: home, color: blue}
    - {name: mac, hosts: [kellys-macbook-pro-local, kellys-mbp], label: MacBook, color: green}
";
    let work = WORK.replace(
        "^gkeep-images\n",
        "^gkeep-images\n  ```sase @mac\n  #plan\n  ```\n",
    );
    let refuse: &[&str] = &[
        "refuse",
        "-t",
        "work.md#^gkeep-images",
        "-r",
        "why",
        "-F",
        "fix",
        "-o",
        "dispatch",
        "-f",
        "json",
    ];
    let queue =
        update(&["-O", "dispatch", "-q", REQUEST, "-s", "queued", "-R", ""]);
    let requests: &[&str] = &["requests", "-f", "json"];
    for host in ["mac", "Kellys-MacBook-Pro.local", "kellys-mbp"] {
        let vault = vault("hosts");
        write_note(vault.path(), "work.md", &work);
        let on = |host: &str, args: &[&str]| {
            let output = agents_on(vault.path(), host, machines, &[], args);
            (output.status.code(), json(&output))
        };
        let refused = |host: &str, args: &[&str]| {
            let (code, payload) = on(host, args);
            assert_eq!(code, Some(2), "{host}: {payload}");
            let error = |key: &str| payload["error"][key].as_str();
            let part = |key| error(key).expect("an error").to_string();
            (part("code"), part("message"))
        };
        let (_, listed) = on(host, requests);
        assert_eq!(listed["machines"]["current_host"], "mac", "{host}");
        assert_eq!(listed["machines"]["configured"][1], "mac");
        assert_eq!(listed["requests"][0]["machine"]["owned"], true);
        // The same computer on a network that nobody listed.
        let (_, listed) = on("kellys-macbook-air", requests);
        assert_eq!(listed["machines"]["current_host"], "kellys-macbook-air");
        assert_eq!(listed["requests"][0]["machine"]["owned"], false);

        for args in [refuse, CLAIM_ARGS] {
            assert_eq!(refused("athena", args).0, "wrong_machine");
            let (code, message) = refused("kellys-macbook-air", args);
            assert_eq!(code, "not_writer");
            assert!(
                message
                    .contains("add kellys-macbook-air to the hosts of its row"),
                "{message}"
            );
        }
        assert_eq!(read(vault.path(), "work.md"), work);

        let (code, payload) = on(host, refuse);
        assert_eq!(code, Some(0), "{host}: {payload}");
        assert_eq!(payload["action"], "added");
        let (code, payload) = on(host, CLAIM_ARGS);
        assert_eq!(code, Some(0), "{host}: {payload}");
        let note = read(vault.path(), NOTE);
        assert!(note.contains("\ndispatch_host: mac\n"), "{host}: {note}");

        let queue = strs(&queue);
        assert_eq!(refused("athena", &queue).0, "wrong_machine");
        assert_eq!(refused("kellys-macbook-air", &queue).0, "not_writer");
        let (code, payload) = on(host, &queue);
        assert_eq!(code, Some(0), "{host}: {payload}");
        assert_eq!(payload["state"], "queued");
    }
}

/// The Mac's row gets a new name while a task and a run still have the old one.
#[test]
fn work_addressed_to_a_machine_goes_on_after_its_rename() {
    let config = |row: &str| {
        format!(
            "agents:\n  writer: athena\n  machines:\n    \
             - {{name: athena, label: Home, color: blue}}\n    \
             - {{{row}, label: MacBook, color: green}}\n"
        )
    };
    let old = config("name: mac, hosts: [kellys-mbp]");
    let new = config("name: hypnos, hosts: [mac, kellys-mbp]");
    let fence = |machine: &str| {
        WORK.replace(
            "^gkeep-images\n",
            &format!("^gkeep-images\n  ```sase @{machine}\n  #plan\n  ```\n"),
        )
    };
    let on = |vault: &TempDir, host: &str, config: &str, args: &[&str]| {
        let output = agents_on(vault.path(), host, config, &[], args);
        let payload = json(&output);
        match output.status.code() {
            Some(0) => Ok(payload),
            _ => Err(payload["error"]["code"].as_str().unwrap().to_string()),
        }
    };
    let update = |state: &'static str| {
        update(&["-O", "dispatch", "-q", REQUEST, "-s", state, "-R", ""])
    };
    let wrong = || Err("wrong_machine".to_string());

    // Claimed before the rename, updated and listed after it.
    let running = vault("rename-running");
    write_note(running.path(), "work.md", &fence("mac"));
    on(&running, "kellys-mbp", &old, CLAIM_ARGS).expect("claim");
    assert!(read(running.path(), NOTE).contains("\ndispatch_host: mac\n"));
    let queue = update("queued");
    assert_eq!(on(&running, "athena", &new, &strs(&queue)), wrong());
    let updated = on(&running, "kellys-mbp", &new, &strs(&queue));
    assert_eq!(updated.expect("update")["state"], "queued");
    assert!(read(running.path(), "work.md").contains("```sase @mac\n"));

    // Read before the rename, claimed after it.
    let waiting = vault("rename-waiting");
    write_note(waiting.path(), "work.md", &fence("mac"));
    let requests: &[&str] = &["requests", "-f", "json"];
    let before = on(&waiting, "athena", &old, requests).expect("requests");
    let after = on(&waiting, "athena", &new, requests).expect("requests");
    let digest =
        |listed: &Value| listed["requests"][0]["intent_digest"].clone();
    assert!(digest(&before).is_string());
    assert_eq!(digest(&before), digest(&after));
    let machine = &after["requests"][0]["machine"];
    assert_eq!(
        *machine,
        serde_json::json!({
            "name": "hypnos",
            "source": "block",
            "known": true,
            "owner": "hypnos",
            "owned": false,
        })
    );
    assert_eq!(on(&waiting, "athena", &new, CLAIM_ARGS), wrong());
    on(&waiting, "kellys-mbp", &new, CLAIM_ARGS).expect("claim");
    let note = read(waiting.path(), NOTE);
    assert!(note.contains("\ndispatch_host: hypnos\n"), "{note}");

    // A name that no row has goes to the default machine alone.
    let unknown = vault("rename-unknown");
    write_note(unknown.path(), "work.md", &fence("macs"));
    assert_eq!(on(&unknown, "kellys-mbp", &new, CLAIM_ARGS), wrong());
    let listed = on(&unknown, "athena", &new, requests).expect("requests");
    let machine = &listed["requests"][0]["machine"];
    assert_eq!(machine["name"], "macs");
    assert_eq!(machine["known"], false);
    assert_eq!(machine["owned"], true);
}

#[test]
fn a_claim_writes_plain_markdown_and_replays_byte_identically() {
    let vault = vault("write");
    let output = writer(vault.path(), CLAIM_ARGS);
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["note_created"], true);
    assert_eq!(payload["adopted"], false);
    assert_eq!(payload["link"], "[[agents/2026/sase-k3|🤖 sase-k3]]");
    assert_eq!(payload["lane"], "in_progress");
    assert_eq!(
        payload["work_log"],
        "*2026-12-14 19:05* — 🤖 sase-k3 picked up"
    );
    let note = &payload["agent_note"];
    assert_eq!(note["state"], "claimed");
    assert_eq!(note["origin"], "dispatch");
    assert_eq!(note["run"], REQUEST);
    assert_eq!(note["request"], REQUEST);
    assert_eq!(note["bead"], "sase-k3");
    assert_eq!(note["project"], "Bob CLI");
    assert_eq!(note["mode"], "direct");
    assert_eq!(note["host"], Value::Null);
    assert_eq!(note["launched_at"], Value::Null);
    assert_eq!(note["reason"], Value::Null);
    assert_eq!(note["terminal"], false);
    // Plugins off, the claimed line still reads as Markdown with a working
    // link to the note.
    assert_eq!(read(vault.path(), "work.md"), CLAIMED);
    assert!(vault.path().join(NOTE).exists());
    let note_bytes = read(vault.path(), NOTE);

    let replay = writer(vault.path(), CLAIM_ARGS);
    assert_success(&replay);
    let replayed = json(&replay);
    assert_eq!(replayed["changed"], false);
    assert_eq!(replayed["note_created"], false);
    assert!(replayed["work_log"].is_null());
    assert_eq!(read(vault.path(), "work.md"), CLAIMED);
    assert_eq!(read(vault.path(), NOTE), note_bytes);

    let text: Vec<&str> = CLAIM_ARGS
        .iter()
        .copied()
        .filter(|arg| *arg != "-f" && *arg != "json")
        .collect();
    let again = writer(vault.path(), &text);
    assert_success(&again);
    assert!(
        stdout(&again).contains("already links 🤖 sase-k3"),
        "{}",
        format_output(&again)
    );
}

#[test]
fn adoption_keeps_one_note_and_one_pickup() {
    let vault = claimed_vault("adopt");
    let note_bytes = read(vault.path(), NOTE);

    // A claim retried by request through another locator form adopts it.
    let mut by_request = CLAIM_ARGS.to_vec();
    by_request[2] = "[[work#^gkeep-images]]";
    let retry = writer(vault.path(), &by_request);
    assert_success(&retry);
    assert_eq!(json(&retry)["changed"], false);

    // A later manual bind of the same agent to the same task adopts the
    // claimed note on any host, without the pin.
    let manual = agents_on(
        vault.path(),
        "apollo",
        "",
        &[],
        &[
            "bind",
            "-t",
            "work:gkeep-images",
            "-a",
            "sase-k3",
            "-r",
            "202612141910",
            "-f",
            "json",
        ],
    );
    assert_success(&manual);
    let adopted = json(&manual);
    assert_eq!(adopted["adopted"], true);
    assert_eq!(adopted["changed"], false);
    assert_eq!(adopted["agent_note"]["path"], NOTE);
    assert_eq!(adopted["agent_note"]["state"], "claimed");
    assert_eq!(read(vault.path(), "work.md"), CLAIMED);
    assert_eq!(read(vault.path(), NOTE), note_bytes);
    assert_eq!(agent_notes(vault.path()), vec!["sase-k3.md"]);
    assert_eq!(CLAIMED.matches("picked up").count(), 1);
}

#[test]
fn another_request_for_the_task_and_agent_conflicts() {
    let vault = claimed_vault("conflict");
    let mut other = CLAIM_ARGS.to_vec();
    other[10] = OTHER_REQUEST;
    let output = writer(vault.path(), &other);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json(&output)["error"]["code"], "request_conflict");
    assert_eq!(read(vault.path(), "work.md"), CLAIMED);
    assert_eq!(agent_notes(vault.path()), vec!["sase-k3.md"]);
}

#[test]
fn claim_flags_are_only_valid_together() {
    let vault = vault("flags");
    for drop in ["-s", "-o", "-q", "-B"] {
        let at = CLAIM_ARGS
            .iter()
            .position(|arg| *arg == drop)
            .expect("flag");
        let mut args = CLAIM_ARGS.to_vec();
        args.drain(at..=at + 1);
        let output = writer(vault.path(), &args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{drop}: {}",
            format_output(&output)
        );
        assert!(
            stderr(&output).contains("required"),
            "{}",
            format_output(&output)
        );
    }
    let mut hosted = CLAIM_ARGS.to_vec();
    hosted.extend(["-H", "athena"]);
    let output = writer(vault.path(), &hosted);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let mut run = CLAIM_ARGS.to_vec();
    run.extend(["-r", "202612141910"]);
    let output = writer(vault.path(), &run);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert_eq!(json(&output)["error"]["code"], "invalid_value");
    assert_eq!(read(vault.path(), "work.md"), WORK);
    assert!(!vault.path().join("agents").exists());
}

#[test]
fn a_fault_between_the_claims_two_writes_converges_on_retry() {
    let vault = vault("fault");
    let crashed = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[("BOB_AGENTS_TEST_FAIL_AFTER_NOTE_WRITE", "1")],
        CLAIM_ARGS,
    );
    assert_eq!(
        crashed.status.code(),
        Some(1),
        "{}",
        format_output(&crashed)
    );
    assert_eq!(json(&crashed)["error"]["code"], "fault_injected");
    assert!(vault.path().join(NOTE).exists());
    assert_eq!(read(vault.path(), "work.md"), WORK);

    let retry = writer(vault.path(), CLAIM_ARGS);
    assert_success(&retry);
    assert_eq!(json(&retry)["changed"], true);
    assert_eq!(json(&retry)["note_created"], false);
    assert_eq!(read(vault.path(), "work.md"), CLAIMED);
    assert_eq!(agent_notes(vault.path()), vec!["sase-k3.md"]);
    let again = writer(vault.path(), CLAIM_ARGS);
    assert_eq!(json(&again)["changed"], false);
}

#[test]
fn reserved_states_need_a_pinned_dispatch_update() {
    let vault = claimed_vault("reserved");
    let before = read(vault.path(), NOTE);
    let plain = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &[],
        &strs(&update(&["-s", "queued"])),
    );
    assert_eq!(plain.status.code(), Some(2), "{}", format_output(&plain));
    let payload = json(&plain);
    assert_eq!(payload["error"]["code"], "reserved_state");
    assert!(
        payload["error"]["message"]
            .as_str()
            .expect("message")
            .contains("--origin dispatch"),
        "{payload}"
    );

    // Dispatch-only options are usage errors without --origin.
    let reason = writer(vault.path(), &strs(&update(&["-R", "changed"])));
    assert_eq!(reason.status.code(), Some(2), "{}", format_output(&reason));
    assert!(
        stderr(&reason).contains("--origin"),
        "{}",
        format_output(&reason)
    );

    // The pin fails closed for dispatch updates.
    for (config, host) in [("", "athena"), (PINNED, "apollo")] {
        let output = agents_on(
            vault.path(),
            host,
            config,
            &[],
            &strs(&update(&["-O", "dispatch", "-q", REQUEST, "-s", "queued"])),
        );
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        assert_eq!(json(&output)["error"]["code"], "not_writer");
    }
    assert_eq!(read(vault.path(), NOTE), before);

    let held = writer(
        vault.path(),
        &strs(&update(&[
            "-O", "dispatch", "-q", REQUEST, "-s", "held", "-R", "changed",
        ])),
    );
    assert_success(&held);
    let payload = json(&held);
    assert_eq!(payload["state_before"], "claimed");
    assert_eq!(payload["state"], "held");
    assert_eq!(payload["agent_note"]["reason"], "changed");
    assert!(read(vault.path(), NOTE).contains("> **Reason:** changed\n"));
    // Dispatch updates never touch the task line.
    assert_eq!(read(vault.path(), "work.md"), CLAIMED);
}

#[test]
fn an_older_request_never_regresses_state() {
    let vault = claimed_vault("older");
    let review = writer(
        vault.path(),
        &strs(&update(&["-O", "dispatch", "-q", REQUEST, "-s", "review"])),
    );
    assert_success(&review);
    let stale = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-q",
            OTHER_REQUEST,
            "-s",
            "queued",
            "-e",
            "late heartbeat",
        ])),
    );
    assert_success(&stale);
    let payload = json(&stale);
    assert_eq!(payload["stale_run"], true);
    assert_eq!(payload["state"], "review");
    assert!(read(vault.path(), NOTE).contains(&format!(
        "— older request {OTHER_REQUEST} · queued · late heartbeat\n"
    )));

    // A newer worker run of the same request is not older.
    let vault = claimed_vault("newer-run");
    let running = writer(
        vault.path(),
        &[
            "update",
            "-a",
            "sase-k3",
            "-r",
            "202612141906",
            "-s",
            "running",
            "-f",
            "json",
        ],
    );
    assert_success(&running);
    assert_eq!(json(&running)["stale_run"], false);
    assert_eq!(json(&running)["state"], "running");
}

#[test]
fn dispatch_updates_record_true_run_facts() {
    let vault = claimed_vault("facts");
    let running = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-q",
            REQUEST,
            "-s",
            "running",
            "-H",
            "apollo",
            "-M",
            "opus",
            "-l",
            "2026-12-14T19:06:10Z",
            "-w",
            "2026-12-14T19:08:00Z",
        ])),
    );
    assert_success(&running);
    let failed = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-q",
            REQUEST,
            "-s",
            "failed",
            "-R",
            "agent exited 1",
            "-d",
            "2026-12-14T19:20:00Z",
            "-x",
            "failed",
            "-C",
            "0",
            "-A",
            "2",
        ])),
    );
    assert_success(&failed);
    let show = agents_on(
        vault.path(),
        "apollo",
        "",
        &[],
        &["show", "-a", "sase-k3", "-f", "json"],
    );
    assert_success(&show);
    let note = &json(&show)["agent_note"];
    assert_eq!(note["state"], "failed");
    assert_eq!(note["reason"], "agent exited 1");
    assert_eq!(note["host"], "apollo");
    assert_eq!(note["model"], "opus");
    assert_eq!(note["launched_at"], "2026-12-14T19:06:10Z");
    assert_eq!(note["ended_at"], "2026-12-14T19:20:00Z");
    assert_eq!(note["observed_at"], "2026-12-14T19:08:00Z");
    assert_eq!(note["host_outcome"], "failed");
    assert_eq!(note["host_commits"], 0);
    assert_eq!(note["host_artifacts"], 2);

    let list =
        agents_on(vault.path(), "apollo", "", &[], &["list", "-f", "json"]);
    assert_success(&list);
    let row = &json(&list)["agents"][0];
    assert_eq!(row["request"], REQUEST);
    assert_eq!(row["bead"], "sase-k3");
    assert_eq!(row["reason"], "agent exited 1");
    assert_eq!(row["host_artifacts"], 2);

    let text =
        agents_on(vault.path(), "apollo", "", &[], &["show", "-a", "sase-k3"]);
    assert_success(&text);
    let printed = stdout(&text);
    assert!(printed.contains("agent exited 1"), "{printed}");
    assert!(
        printed.contains("failed · 0 commits · 2 artifacts"),
        "{printed}"
    );
}

#[test]
fn dispatch_values_are_validated() {
    let vault = claimed_vault("validate");
    let before = read(vault.path(), NOTE);
    let long = "x".repeat(61);
    for args in [
        vec!["-O", "dispatch", "-s", "held", "-R", long.as_str()],
        vec!["-O", "dispatch", "-w", "yesterday"],
        vec!["-l", "2026-12-14 19:06"],
        vec!["-O", "dispatch", "-q", " "],
    ] {
        let output = writer(vault.path(), &strs(&update(&args)));
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            format_output(&output)
        );
        assert_eq!(json(&output)["error"]["code"], "invalid_value", "{args:?}");
    }
    let sixty = "x".repeat(60);
    let ok = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-s",
            "held",
            "-R",
            sixty.as_str(),
        ])),
    );
    assert_success(&ok);
    assert_ne!(read(vault.path(), NOTE), before);

    let before = read(vault.path(), NOTE);
    for args in [
        vec!["-O", "dispatch", "-g", "https://example.com/gate"],
        vec!["-O", "dispatch", "-g", "agents/2026/sase-k3.md"],
        vec!["-O", "dispatch", "-s", "held", "-g", "ntf-1"],
    ] {
        let output = writer(vault.path(), &strs(&update(&args)));
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            format_output(&output)
        );
        assert_eq!(json(&output)["error"]["code"], "invalid_value", "{args:?}");
    }
    assert_eq!(read(vault.path(), NOTE), before);
}

#[test]
fn dispatch_gate_id_round_trips_and_clears_when_leaving_needs_you() {
    let vault = claimed_vault("gate-id");
    let missing_origin = writer(vault.path(), &strs(&update(&["-g", "ntf-1"])));
    assert_eq!(
        missing_origin.status.code(),
        Some(2),
        "{}",
        format_output(&missing_origin)
    );
    assert!(
        stderr(&missing_origin).contains("--origin"),
        "{}",
        format_output(&missing_origin)
    );

    let needs_you = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-q",
            REQUEST,
            "-s",
            "needs_you",
            "-R",
            "launch",
            "-g",
            "ntf.A0_-1",
        ])),
    );
    assert_success(&needs_you);
    let payload = json(&needs_you);
    assert_eq!(payload["state"], "needs_you");
    assert_eq!(payload["agent_note"]["gate_id"], "ntf.A0_-1");
    assert_eq!(payload["events_added"], 1);
    let note = read(vault.path(), NOTE);
    assert!(note.contains("gate_id: ntf.A0_-1\n"), "{note}");

    let shown = writer(vault.path(), &["show", "-a", "sase-k3", "-f", "json"]);
    assert_success(&shown);
    assert_eq!(json(&shown)["agent_note"]["gate_id"], "ntf.A0_-1");
    let listed = writer(vault.path(), &["list", "-f", "json"]);
    assert_success(&listed);
    assert_eq!(json(&listed)["agents"][0]["gate_id"], "ntf.A0_-1");

    let replay = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-q",
            REQUEST,
            "-s",
            "needs_you",
            "-R",
            "launch",
            "-g",
            "ntf.A0_-1",
        ])),
    );
    assert_success(&replay);
    assert_eq!(json(&replay)["changed"], false);

    let running = writer(
        vault.path(),
        &strs(&update(&["-O", "dispatch", "-q", REQUEST, "-s", "running"])),
    );
    assert_success(&running);
    assert_eq!(json(&running)["agent_note"]["gate_id"], Value::Null);
    let after = read(vault.path(), NOTE);
    assert!(!after.contains("ntf.A0_-1"), "{after}");
}

#[test]
fn dispatch_records_what_became_of_changes_to_the_task() {
    let vault = claimed_vault("task-changes");
    let run = |args: &[&str]| {
        let mut all = vec!["-O", "dispatch", "-q", REQUEST];
        all.extend(args);
        writer(vault.path(), &strs(&update(&all)))
    };
    let facts = [
        "--task-changes-sent",
        "2",
        "--task-changes-at",
        "2026-12-14T19:19:00Z",
        "--task-changes-read-at",
        "2026-12-14T19:21:00Z",
        "--task-changes-missed",
        "1",
        "--task-changes-state",
        "missed",
        "--task-changes-reason",
        "private_note",
        "--task-block-changed",
        "true",
    ];
    let written = run(&facts);
    assert_success(&written);
    assert_eq!(json(&written)["changed"], true);
    assert_eq!(json(&written)["events_added"], 0);
    let note = read(vault.path(), NOTE);
    let again = run(&facts);
    assert_success(&again);
    assert_eq!(json(&again)["changed"], false);
    assert_eq!(read(vault.path(), NOTE), note);

    let shown = writer(vault.path(), &["show", "-a", "sase-k3", "-f", "json"]);
    assert_success(&shown);
    let listed = writer(vault.path(), &["list", "-f", "json"]);
    assert_success(&listed);
    for view in [&json(&shown)["agent_note"], &json(&listed)["agents"][0]] {
        assert_eq!(view["task_changes_sent"], 2);
        assert_eq!(view["task_changes_at"], "2026-12-14T19:19:00Z");
        assert_eq!(view["task_changes_read_at"], "2026-12-14T19:21:00Z");
        assert_eq!(view["task_changes_missed"], 1);
        assert_eq!(view["task_changes_state"], "missed");
        assert_eq!(view["task_changes_reason"], "private_note");
        assert_eq!(view["task_block_changed"], true);
    }
    let text = writer(vault.path(), &["show", "-a", "sase-k3"]);
    assert_success(&text);
    assert!(
        stdout(&text).contains(
            "missed (private_note) · 2 sent · 1 missed · \
             last 2026-12-14 19:19 · read 2026-12-14 19:21 · \
             sase block changed"
        ),
        "{}",
        stdout(&text)
    );

    // A word that is not a code is refused before anything is written, so no
    // text of a task can get into the note this way.
    for args in [
        ["--task-changes-reason", "Order seed trays"],
        ["--task-changes-state", "unread"],
        ["--task-changes-at", "yesterday"],
        ["--task-changes-sent", "-1"],
        ["--task-block-changed", "maybe"],
    ] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            format_output(&output)
        );
    }
    let state_without_reason = run(&["-c", "sent", "-W", "other"]);
    assert_eq!(state_without_reason.status.code(), Some(2));
    assert_eq!(
        json(&state_without_reason)["error"]["code"],
        "invalid_value"
    );
    let no_origin =
        writer(vault.path(), &strs(&update(&["--task-changes-sent", "3"])));
    assert_eq!(no_origin.status.code(), Some(2));
    assert!(stderr(&no_origin).contains("--origin"));
    assert_eq!(read(vault.path(), NOTE), note);

    let cleared = run(&[
        "-N", "0", "-u", "", "-D", "", "-m", "0", "-c", "", "-W", "", "-k",
        "false",
    ]);
    assert_success(&cleared);
    let view = &json(&cleared)["agent_note"];
    for key in [
        "task_changes_sent",
        "task_changes_at",
        "task_changes_read_at",
        "task_changes_missed",
        "task_changes_state",
        "task_changes_reason",
        "task_block_changed",
    ] {
        assert_eq!(view[key], Value::Null, "{key}");
    }
}

#[test]
fn dispatch_records_the_other_bead_a_run_works_on() {
    let vault = claimed_vault("for-bead");
    let run = |args: &[&str]| {
        let mut all = vec!["-O", "dispatch", "-q", REQUEST];
        all.extend(args);
        writer(vault.path(), &strs(&update(&all)))
    };
    let facts = ["--for-bead", "sase-7qd", "--for-bead-state", "working"];
    let written = run(&facts);
    assert_success(&written);
    assert_eq!(json(&written)["changed"], true);
    assert_eq!(json(&written)["events_added"], 0);
    let again = run(&facts);
    assert_success(&again);
    assert_eq!(json(&again)["changed"], false);

    for state in ["closed", "closed_elsewhere"] {
        assert_success(&run(&["-B", state]));
        let note = read(vault.path(), NOTE);
        assert!(
            note.contains(&format!(
                "for_bead: sase-7qd\nfor_bead_state: {state}\n"
            )),
            "{note}"
        );
        let shown =
            writer(vault.path(), &["show", "-a", "sase-k3", "-f", "json"]);
        assert_success(&shown);
        let listed = writer(vault.path(), &["list", "-f", "json"]);
        assert_success(&listed);
        for view in [&json(&shown)["agent_note"], &json(&listed)["agents"][0]] {
            assert_eq!(view["bead"], "sase-k3");
            assert_eq!(view["for_bead"], "sase-7qd");
            assert_eq!(view["for_bead_state"], state);
        }
        let text = writer(vault.path(), &["show", "-a", "sase-k3"]);
        assert_success(&text);
        assert!(
            stdout(&text).contains(&format!("sase-7qd · {state}")),
            "{}",
            stdout(&text)
        );
    }
    let note = read(vault.path(), NOTE);

    for args in [["-B", "done"], ["-F", "[[sase-7qd]]"]] {
        let output = run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            format_output(&output)
        );
    }
    let no_origin = writer(vault.path(), &strs(&update(&["-F", "sase-7qe"])));
    assert_eq!(no_origin.status.code(), Some(2));
    assert!(stderr(&no_origin).contains("--origin"));
    assert_eq!(read(vault.path(), NOTE), note);

    let cleared = run(&["-F", ""]);
    assert_success(&cleared);
    let view = &json(&cleared)["agent_note"];
    assert_eq!(view["for_bead"], Value::Null);
    assert_eq!(view["for_bead_state"], Value::Null);
    let state_without_bead = run(&["-B", "open"]);
    assert_eq!(state_without_bead.status.code(), Some(2));
    assert_eq!(json(&state_without_bead)["error"]["code"], "invalid_value");
}

#[test]
fn resume_is_visible_in_help_and_guarded_end_to_end() {
    let vault = claimed_vault("resume");
    let help = writer(vault.path(), &["update", "--help"]);
    assert_success(&help);
    let help_text = stdout(&help);
    assert!(help_text.contains("-U, --resume <AGENT>"), "{help_text}");
    // Callers probe the option help for this phrase to learn that a declined
    // run without an outcome resumes; clap may wrap it.
    let unwrapped = help_text.split_whitespace().collect::<Vec<_>>().join(" ");
    let option_help = unwrapped
        .split("-U, --resume <AGENT>")
        .nth(1)
        .expect("resume option help");
    assert!(
        option_help.contains("declined without an outcome"),
        "{help_text}"
    );

    let run_update = |args: &[&str]| {
        let mut all = vec!["-O", "dispatch", "-q", REQUEST];
        all.extend(args);
        writer(vault.path(), &strs(&update(&all)))
    };

    // Move claimed -> running -> failed with end time, reason, and result.
    assert_success(&run_update(&[
        "-s",
        "running",
        "-H",
        "athena",
        "-M",
        "opus",
        "-l",
        "2026-12-14T19:01:00+00:00",
    ]));
    assert_success(&run_update(&[
        "-s",
        "failed",
        "-R",
        "agent exited 1",
        "-d",
        "2026-12-14T19:04:00+00:00",
        "-x",
        "failed",
        "-C",
        "0",
        "-A",
        "2",
    ]));
    let failed_note = read(vault.path(), NOTE);

    // Without --resume, moving failed -> running still refuses as a regression.
    let regression = run_update(&["-s", "running"]);
    assert_eq!(regression.status.code(), Some(2));
    assert_eq!(json(&regression)["error"]["code"], "state_regression");

    // Without --origin dispatch, Clap refuses --resume.
    let no_origin = writer(
        vault.path(),
        &strs(&update(&["-s", "running", "-U", "coder-2"])),
    );
    assert_eq!(no_origin.status.code(), Some(2));
    assert!(stderr(&no_origin).contains("--origin"));

    // Empty --resume, missing --request, another request, and terminal target.
    let empty = run_update(&["-s", "running", "--resume", ""]);
    assert_eq!(empty.status.code(), Some(2));
    assert_eq!(json(&empty)["error"]["code"], "invalid_value");

    let no_request = writer(
        vault.path(),
        &strs(&update(&[
            "-O", "dispatch", "-s", "running", "--resume", "coder-2",
        ])),
    );
    assert_eq!(no_request.status.code(), Some(2));
    assert_eq!(json(&no_request)["error"]["code"], "invalid_value");

    let other_request = writer(
        vault.path(),
        &strs(&update(&[
            "-O",
            "dispatch",
            "-q",
            OTHER_REQUEST,
            "-s",
            "running",
            "--resume",
            "coder-2",
        ])),
    );
    assert_eq!(other_request.status.code(), Some(2));
    assert_eq!(json(&other_request)["error"]["code"], "request_conflict");

    let terminal_target = run_update(&["-s", "review", "--resume", "coder-2"]);
    assert_eq!(terminal_target.status.code(), Some(2));
    assert_eq!(json(&terminal_target)["error"]["code"], "invalid_value");

    // Non-owning machine and unconfigured machine both refuse without writing.
    let resume_args = update(&[
        "-O", "dispatch", "-q", REQUEST, "-s", "running", "--resume", "coder-2",
    ]);
    let resume_strs = strs(&resume_args);
    let machines = "\
agents:
  writer: athena
  machines:
    - {name: athena, label: Athena, color: blue}
    - {name: apollo, label: Apollo, color: orange}
";
    let wrong_machine =
        agents_on(vault.path(), "apollo", machines, &[], &resume_strs);
    assert_eq!(wrong_machine.status.code(), Some(2));
    assert_eq!(json(&wrong_machine)["error"]["code"], "wrong_machine");
    let outsider = agents_on(vault.path(), "zeus", machines, &[], &resume_strs);
    assert_eq!(outsider.status.code(), Some(2));
    assert_eq!(json(&outsider)["error"]["code"], "not_writer");
    assert_eq!(read(vault.path(), NOTE), failed_note);

    // Logged, replaced, redo-pending, and dropped notes all refuse with a clear
    // error code and leave the note untouched.
    for (patch, expected_code) in [
        (
            "\nlogged_at: \"2026-12-14T19:04:30+00:00\"\nlogged_state: failed\n---\n<!--",
            "run_logged",
        ),
        ("\nnext: sase-k3-2\n---\n<!--", "state_conflict"),
        ("\nchange_request: redo-1\n---\n<!--", "redo_pending"),
    ] {
        let patched = failed_note.replacen("\n---\n<!--", patch, 1);
        write_note(vault.path(), NOTE, &patched);
        let refused = writer(vault.path(), &resume_strs);
        assert_eq!(refused.status.code(), Some(2), "{expected_code}");
        assert_eq!(json(&refused)["error"]["code"], expected_code);
        assert_eq!(read(vault.path(), NOTE), patched);
    }
    let dropped_note =
        failed_note.replacen("state: failed\n", "state: dropped\n", 1);
    write_note(vault.path(), NOTE, &dropped_note);
    let dropped_refused = writer(vault.path(), &resume_strs);
    assert_eq!(dropped_refused.status.code(), Some(2));
    assert_eq!(json(&dropped_refused)["error"]["code"], "state_conflict");
    assert!(json(&dropped_refused)["error"]["message"]
        .as_str()
        .unwrap()
        .contains("dropped"));
    write_note(vault.path(), NOTE, &failed_note);

    // Owning machine resumes failed -> running via --resume.
    let resumed = writer(vault.path(), &resume_strs);
    assert_success(&resumed);
    let payload = json(&resumed);
    assert_eq!(payload["changed"], true);
    assert_eq!(payload["state_before"], "failed");
    assert_eq!(payload["state"], "running");
    assert_eq!(payload["events_added"], 1);
    let note_after = read(vault.path(), NOTE);
    let listed = json(&writer(vault.path(), &["list", "-f", "json"]));
    for view in [&shown(vault.path()), &listed["agents"][0]] {
        assert_eq!(view["state"], "running");
        assert_eq!(view["reason"], Value::Null);
        assert_eq!(view["host_outcome"], Value::Null);
        assert_eq!(view["host_commits"], Value::Null);
        assert_eq!(view["host_artifacts"], Value::Null);
    }
    assert_eq!(shown(vault.path())["ended_at"], Value::Null);
    let timeline = shown(vault.path())["timeline"]
        .as_array()
        .expect("timeline")
        .clone();
    assert_eq!(
        timeline.last().unwrap()["text"],
        "running · resumed by coder-2"
    );

    // Repeating for the same agent at a later time changes nothing.
    let later = [("BOB_NOW", "2026-12-14 21:00")];
    let again = agents_on(vault.path(), "athena", PINNED, &later, &resume_strs);
    assert_success(&again);
    assert_eq!(json(&again)["changed"], false);
    assert_eq!(read(vault.path(), NOTE), note_after);

    // A different agent while running is refused.
    let other_agent = run_update(&["-s", "running", "-U", "coder-3"]);
    assert_eq!(other_agent.status.code(), Some(2));
    assert_eq!(json(&other_agent)["error"]["code"], "state_conflict");
    assert_eq!(read(vault.path(), NOTE), note_after);

    // The resumed run can fail again and resume into needs_you (epic phase
    // retry shape), then reach review with a fresh ended_at.
    assert_success(&run_update(&["-s", "failed", "-R", "phase failed"]));
    let needs_you = run_update(&[
        "-s",
        "needs_you",
        "-R",
        "phase 5 asked",
        "-g",
        "ntf-5",
        "-U",
        "dev-3m.1.5",
    ]);
    assert_success(&needs_you);
    assert_eq!(json(&needs_you)["state"], "needs_you");
    assert_eq!(shown(vault.path())["gate_id"], "ntf-5");
    assert_eq!(shown(vault.path())["ended_at"], Value::Null);
    let review = agents_on(
        vault.path(),
        "athena",
        PINNED,
        &later,
        &strs(&update(&[
            "-O", "dispatch", "-q", REQUEST, "-s", "review", "-o", "done",
            "-S", "Finished",
        ])),
    );
    assert_success(&review);
    assert_eq!(shown(vault.path())["state"], "review");
    assert_eq!(shown(vault.path())["ended_at"], "2026-12-14T21:00:00+00:00");
}
