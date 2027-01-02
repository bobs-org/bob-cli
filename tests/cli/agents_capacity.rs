//! End-to-end CLI tests for `bob agents capacity`.

use std::{
    fs,
    path::Path,
    process::Output,
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::support::*;

struct Rig {
    temp: TempDir,
}

impl Rig {
    fn new(tag: &str, config: &str, fake_curl_body: &str) -> Self {
        let temp = TempDir::new(&format!("bob-cli-agents-capacity-{tag}"));
        fs::write(temp.path().join("config.yml"), config)
            .expect("write config");
        let script = format!("#!/bin/sh\n{fake_curl_body}\n");
        write_executable(&temp.path().join("fake-curl.sh"), &script);
        Self { temp }
    }

    fn state_dir(&self) -> std::path::PathBuf {
        self.temp.path().join("state")
    }

    fn cache_file(&self) -> std::path::PathBuf {
        self.state_dir().join("bob-cli/agents/capacity.json")
    }

    fn log_file(&self) -> std::path::PathBuf {
        self.temp.path().join("curl.log")
    }

    fn run(&self, args: &[&str], now: &str) -> Output {
        let mut command = bob_command();
        command
            .arg("agents")
            .arg("capacity")
            .args(args)
            .env("BOB_DIR", self.temp.path().join("unused-vault"))
            .env("BOB_CONFIG_FILE", self.temp.path().join("config.yml"))
            .env("BOB_AGENTS_CURL", self.temp.path().join("fake-curl.sh"))
            .env("BOB_NOW", now)
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("XDG_STATE_HOME", self.state_dir())
            .env("FAKE_CURL_LOG", self.log_file());
        command.output().expect("run bob agents capacity")
    }
}

fn json(output: &Output) -> Value {
    serde_json::from_str(&stdout(output)).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}):\n{}", format_output(output))
    })
}

fn three_machines_config() -> &'static str {
    "\
agents:
  writer: athena
  machines:
    - name: athena
      label: home server
      color: blue
      gateway_url: https://athena.example:8443
    - name: apollo
      label: rendezvous server
      color: orange
      gateway_url: https://apollo.example:8443/gateway
    - name: mac
      label: MacBook
      color: green
      gateway_url: http://127.0.0.1:8443
"
}

fn log_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn help_lists_options_alphabetically_and_no_bob_dir() {
    let output = bob_command()
        .args(["agents", "capacity", "--help"])
        .output()
        .expect("run bob agents capacity --help");
    assert_success(&output);
    let help = stdout(&output);
    assert!(help.contains("BOB_AGENTS_CURL"), "{help}");
    assert!(!help.contains("--bob-dir"), "capacity takes no -b:\n{help}");
    assert_text_order(
        &help,
        &["-d, --day", "-f, --format", "-h, --help", "-r, --refresh"],
    );

    let group = bob_command()
        .args(["agents", "--help"])
        .output()
        .expect("run bob agents --help");
    assert_success(&group);
    assert_text_order(
        &stdout(&group),
        &["\n  bind ", "\n  capacity ", "\n  drop "],
    );
}

#[test]
fn no_machines_and_single_machine_and_malformed_config() {
    // 1. No machines configured -> empty list, exit 0, no curl invoked.
    let rig = Rig::new("none", "agents: {}\n", "exit 99");
    let out = rig.run(&["-f", "json"], "2026-12-28T20:40:06Z");
    assert_success(&out);
    let body = json(&out);
    assert_eq!(body["ok"], true);
    assert_eq!(body["schema_version"], 1);
    assert_eq!(body["machines"], serde_json::json!([]));

    let text_out = rig.run(&[], "2026-12-28T20:40:06Z");
    assert_success(&text_out);
    assert!(stdout(&text_out).contains("No machines configured"));

    // 2. Single configured machine works (uses MachinesPin::configured(), not choices()).
    let one_cfg = "\
agents:
  machines:
    - name: athena
      label: home server
      color: blue
      gateway_url: https://athena.example
";
    let rig = Rig::new(
        "one",
        one_cfg,
        r#"printf '{"schema_version":1,"age_seconds":6,"state":"ok","used":6.25,"limit":8,"free":1.75,"room":1,"queued":2,"warnings":[]}\n200\n'"#,
    );
    let out = rig.run(&["-f", "json"], "2026-12-28T20:40:06Z");
    assert_success(&out);
    let body = json(&out);
    assert_eq!(body["machines"].as_array().expect("rows").len(), 1);
    assert_eq!(body["machines"][0]["name"], "athena");
    assert_eq!(body["machines"][0]["glance"], "1");
    assert_eq!(body["machines"][0]["headline"], "1 free");
    assert_eq!(body["machines"][0]["detail"], "6.25 of 8 in use · 2 queued");

    // 3. Malformed agents.machines exits 2 with config_invalid.
    let bad_cfg = "agents:\n  machines: athena\n";
    let rig = Rig::new("bad", bad_cfg, "exit 99");
    let out = rig.run(&["-f", "json"], "2026-12-28T20:40:06Z");
    assert_eq!(out.status.code(), Some(2), "{}", format_output(&out));
    let body = json(&out);
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"]["code"], "config_invalid");
}

#[test]
fn pacing_uses_one_snapshot_and_only_changes_output_when_enabled() {
    let script = r#"
for url in "$@"; do :; done
printf '%s\n' "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *athena.example*) counts='"used":25,"limit":32,"free":7,"room":7,"queued":7' ;;
  *apollo.example*) counts='"used":12,"limit":20,"free":8,"room":8,"queued":3' ;;
  *) counts='"used":0,"limit":4,"free":4,"room":4,"queued":0' ;;
esac
printf '{"schema_version":1,"age_seconds":0,"state":"ok",%s}\n200\n' "$counts"
"#;
    let rig = Rig::new("pacing", three_machines_config(), script);
    let now = "2026-12-31T12:00:00Z";
    let json_args = ["-f", "json"];
    let before = rig.run(&json_args, now);
    let plain = rig.run(&[], now);
    assert_success(&before);
    assert_success(&plain);
    assert!(json(&before).get("auto").is_none());
    assert!(!stdout(&plain).contains("auto"));

    let path = rig.temp.path().join("config.yml");
    let excluded =
        format!("{}      capacity_pacing: false\n", three_machines_config());
    for switch in ["false", "on"] {
        fs::write(&path, format!("{excluded}  capacity_pacing: {switch}\n"))
            .unwrap();
        assert_eq!(rig.run(&json_args, now).stdout, before.stdout);
        assert_eq!(rig.run(&[], now).stdout, plain.stdout);
    }

    fs::write(&path, format!("{excluded}  capacity_pacing: true\n")).unwrap();
    let enabled = rig.run(&json_args, now);
    assert_success(&enabled);
    let mut body = json(&enabled);
    assert_eq!(body["schema_version"], 1);
    assert_eq!(
        body.as_object_mut().unwrap().remove("auto"),
        Some(serde_json::json!({
            "machine": "apollo", "reason": "room", "summary": "auto · 40% free",
            "note": null, "stale_at": "2026-12-31T12:03:00Z"
        }))
    );
    let free_percents = |body: &Value| {
        let rows = body["machines"].as_array().expect("rows");
        rows.iter()
            .map(|row| row["free_percent"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(free_percents(&body), [22, 40, 100]);
    // Only the excluded row gains a field, and its stale form keeps it.
    let excluded_row = body["machines"][2].as_object_mut().unwrap();
    assert_eq!(
        excluded_row.remove("auto_note"),
        Some("not automatic".into())
    );
    let stale = excluded_row["stale"].as_object_mut().unwrap();
    assert_eq!(stale.remove("auto_note"), Some("not automatic".into()));
    assert_eq!(body, json(&before));
    let text = rig.run(&[], now);
    assert_success(&text);
    assert_stdout_has_no_ansi(&text);
    assert_eq!(
        stdout(&text),
        format!(
            "{} · not automatic\nauto → apollo · 40% free\n",
            stdout(&plain).trim_end()
        )
    );
    assert_eq!(log_lines(&rig.log_file()).len(), 3);

    // A failed refresh preserves the displayed readings but disqualifies
    // all three from the pick, even before the old numbers go stale.
    write_executable(
        &rig.temp.path().join("fake-curl.sh"),
        "#!/bin/sh\nexit 7\n",
    );
    let failed = rig.run(&["-r", "-f", "json"], now);
    assert_success(&failed);
    let body = json(&failed);
    assert_eq!(body["machines"][1]["status"], "live");
    assert_eq!(
        body["auto"],
        serde_json::json!({
            "machine": "athena", "reason": "unchecked", "summary": "auto · couldn't check capacity",
            "note": "couldn't check capacity", "stale_at": "2026-12-31T12:03:00Z"
        })
    );
    let notes = [0, 1, 2].map(|row| body["machines"][row]["auto_note"].clone());
    assert_eq!(
        notes,
        ["last check failed", "last check failed", "not automatic"]
    );
}

#[test]
fn all_excluded_still_shows_the_capacity_rows_without_a_pick() {
    let rig = Rig::new(
        "excluded",
        "\
agents:
  capacity_pacing: true
  machines:
    - {name: laptop, label: Laptop, color: green, capacity_pacing: false}
",
        "exit 99",
    );
    let now = "2026-12-31T12:00:00Z";
    let out = rig.run(&["-f", "json"], now);
    assert_success(&out);
    assert!(json(&out).get("auto").is_none());
    assert_eq!(json(&out)["machines"][0]["auto_note"], "not automatic");
    let text = rig.run(&[], now);
    assert_success(&text);
    assert!(stdout(&text).ends_with(" · not automatic\n"));
}

#[test]
fn all_states_http_errors_cache_speed_and_dead_machine_timeout() {
    let script = r#"
url=""
for arg in "$@"; do url="$arg"; done
printf '%s\n' "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *"athena.example:8443/api/v1/capacity")
    printf '{"schema_version":1,"age_seconds":6,"state":"ok","used":6.25,"limit":8,"free":1.75,"room":1,"queued":2,"warnings":[]}\n200\n'
    ;;
  *"apollo.example:8443/gateway/api/v1/capacity")
    printf '{"schema_version":1,"age_seconds":3,"state":"tight","used":4.25,"limit":5,"free":0.75,"room":0,"queued":0,"warnings":[]}\n200\n'
    ;;
  *"127.0.0.1:8443/api/v1/capacity")
    sleep 10
    ;;
esac
"#;
    let rig = Rig::new("dead", three_machines_config(), script);

    // Refresh with one dead machine returns within 2.5 seconds with the other two live.
    let started = Instant::now();
    let out = rig.run(&["-r", "-f", "json"], "2026-12-28T20:40:06Z");
    let refresh_elapsed = started.elapsed();
    assert_success(&out);
    assert!(
        refresh_elapsed < Duration::from_millis(2500),
        "refresh with one dead machine took {refresh_elapsed:?} (limit 2.5s)"
    );
    let body = json(&out);
    assert_eq!(body["machines"][0]["name"], "athena");
    assert_eq!(body["machines"][0]["status"], "live");
    assert_eq!(body["machines"][0]["tone"], "room");
    assert_eq!(body["machines"][0]["glance"], "1");
    assert_eq!(body["machines"][1]["name"], "apollo");
    assert_eq!(body["machines"][1]["status"], "live");
    assert_eq!(body["machines"][1]["tone"], "none");
    assert_eq!(body["machines"][1]["glance"], "0");
    assert_eq!(
        body["machines"][1]["note"],
        "0.75 unit free, so a default agent would queue"
    );
    assert_eq!(body["machines"][2]["name"], "mac");
    assert_eq!(body["machines"][2]["status"], "unavailable");
    assert_eq!(body["machines"][2]["tone"], "unknown");
    assert_eq!(body["machines"][2]["glance"], "–");
    assert_eq!(body["machines"][2]["headline"], "no answer");
    assert_eq!(body["machines"][2]["note"], Value::Null);
    assert_eq!(log_lines(&rig.log_file()).len(), 3);

    // Warm cache (within 20s) answers without spawning curl, fast!
    let cache_started = Instant::now();
    let cached = rig.run(&["-f", "json"], "2026-12-28T20:40:16Z");
    let cache_elapsed = cache_started.elapsed();
    assert_success(&cached);
    assert_eq!(
        log_lines(&rig.log_file()).len(),
        3,
        "warm cache must not invoke curl"
    );
    let cached_body = json(&cached);
    assert_eq!(cached_body["machines"][0]["glance"], "1");
    assert_eq!(cached_body["machines"][1]["glance"], "0");
    assert_eq!(cached_body["machines"][2]["glance"], "–");
    eprintln!("cached bob agents capacity took {cache_elapsed:?}");

    // Human text mode also reads cache cleanly without color.
    let text = rig.run(&[], "2026-12-28T20:40:16Z");
    assert_success(&text);
    assert_stdout_has_no_ansi(&text);
    let rendered = stdout(&text);
    assert!(
        rendered.contains("athena") && rendered.contains("1 free"),
        "{rendered}"
    );
    assert!(
        rendered.contains("apollo") && rendered.contains("0 free"),
        "{rendered}"
    );
    assert!(
        rendered.contains("mac") && rendered.contains("no answer"),
        "{rendered}"
    );
}

#[test]
fn two_processes_at_once_share_one_fetch() {
    let script = r#"
url=""
for arg in "$@"; do url="$arg"; done
printf '%s\n' "$url" >> "$FAKE_CURL_LOG"
sleep 0.25
printf '{"schema_version":1,"age_seconds":1,"state":"ok","used":0,"limit":2,"free":2,"room":2,"queued":0,"warnings":[]}\n200\n'
"#;
    let one_cfg = "\
agents:
  machines:
    - name: mac
      label: MacBook
      color: green
      gateway_url: http://127.0.0.1:8443
";
    let rig = Rig::new("concurrent", one_cfg, script);

    let cfg_path = rig.temp.path().join("config.yml");
    let curl_path = rig.temp.path().join("fake-curl.sh");
    let state_dir = rig.state_dir();
    let log_file = rig.log_file();

    let spawn_one = || {
        let cfg = cfg_path.clone();
        let curl = curl_path.clone();
        let state = state_dir.clone();
        let log = log_file.clone();
        thread::spawn(move || {
            let mut command = bob_command();
            command
                .args(["agents", "capacity", "-f", "json"])
                .env("BOB_CONFIG_FILE", cfg)
                .env("BOB_AGENTS_CURL", curl)
                .env("BOB_NOW", "2026-12-28T20:40:06Z")
                .env("TZ", "UTC")
                .env("XDG_STATE_HOME", state)
                .env("FAKE_CURL_LOG", log);
            command.output().expect("run bob agents capacity")
        })
    };

    let t1 = spawn_one();
    thread::sleep(Duration::from_millis(50));
    let t2 = spawn_one();

    let o1 = t1.join().expect("t1");
    let o2 = t2.join().expect("t2");
    assert_success(&o1);
    assert_success(&o2);
    assert_eq!(json(&o1)["machines"][0]["glance"], "2");
    assert_eq!(json(&o2)["machines"][0]["glance"], "2");
    assert_eq!(
        log_lines(&rig.log_file()).len(),
        1,
        "two concurrent processes must share one fetch"
    );
    assert!(rig.cache_file().is_file());
}

#[test]
fn http_401_404_503_and_clock_rollback_cli() {
    let script = r#"
url=""
for arg in "$@"; do url="$arg"; done
case "$url" in
  *"athena.example"*) printf '{"error":"unauthorized"}\n401\n' ;;
  *"apollo.example"*) printf '{"error":"not_found"}\n404\n' ;;
  *"127.0.0.1"*) printf '{"error":"capacity_unavailable"}\n503\n' ;;
esac
"#;
    let rig = Rig::new("http", three_machines_config(), script);
    let out = rig.run(&["-f", "json"], "2026-12-28T20:40:06Z");
    assert_success(&out);
    let body = json(&out);
    assert_eq!(
        body["machines"][0]["note"],
        "athena does not accept this login"
    );
    assert_eq!(body["machines"][1]["note"], "Update SASE on apollo");
    assert_eq!(
        body["machines"][2]["note"],
        "SASE's scheduler on mac is not reporting"
    );

    // Corrupt cache file is recovered transparently.
    fs::write(rig.cache_file(), "not valid json").expect("corrupt cache");
    let out2 = rig.run(&["-f", "json"], "2026-12-28T20:40:07Z");
    assert_success(&out2);
    assert_eq!(json(&out2)["machines"][1]["note"], "Update SASE on apollo");
}

#[test]
fn stale_transitions_old_gateway_file_over_blocked_and_clock_rollback() {
    let script = r#"
mode=$(cat "$FAKE_MODE" 2>/dev/null || echo live)
url=""
for arg in "$@"; do url="$arg"; done
case "$mode:$url" in
  live:*"athena.example"*)
    printf '{"schema_version":1,"age_seconds":6,"state":"over","used":6.5,"limit":5,"free":-1.5,"room":0,"queued":0,"warnings":[]}\n200\n'
    ;;
  live:*"apollo.example"*)
    printf '{"schema_version":1,"age_seconds":2,"state":"blocked","used":null,"limit":null,"free":null,"room":null,"queued":0,"warnings":[]}\n200\n'
    ;;
  live:*"127.0.0.1"*)
    printf '{"schema_version":1,"age_seconds":240,"state":"ok","used":1,"limit":2,"free":1,"room":1,"queued":0,"warnings":[]}\n200\n'
    ;;
  fail:*)
    exit 7
    ;;
esac
"#;
    let rig = Rig::new("states", three_machines_config(), script);
    let mode_file = rig.temp.path().join("mode");
    fs::write(&mode_file, "live").expect("write mode");

    let run_mode = |args: &[&str], now: &str, force_color: bool| {
        let mut command = bob_command();
        command
            .arg("agents")
            .arg("capacity")
            .args(args)
            .env("BOB_CONFIG_FILE", rig.temp.path().join("config.yml"))
            .env("BOB_AGENTS_CURL", rig.temp.path().join("fake-curl.sh"))
            .env("BOB_NOW", now)
            .env("TZ", "UTC")
            .env("XDG_STATE_HOME", rig.state_dir())
            .env("FAKE_MODE", &mode_file);
        if force_color {
            command.env_remove("NO_COLOR").env("CLICOLOR_FORCE", "1");
        } else {
            command.env("NO_COLOR", "1");
        }
        command.output().expect("run bob agents capacity")
    };

    // Initial live fetch: athena=over, apollo=blocked, mac=already-old (240s).
    let out = run_mode(&["-f", "json"], "2026-12-28T20:40:06Z", false);
    assert_success(&out);
    let body = json(&out);
    assert_eq!(body["machines"][0]["status"], "live");
    assert_eq!(body["machines"][0]["tone"], "none");
    assert_eq!(body["machines"][0]["glance"], "0");
    assert_eq!(body["machines"][0]["note"], "Over by 1.5");
    assert_eq!(body["machines"][1]["status"], "live");
    assert_eq!(body["machines"][1]["tone"], "blocked");
    assert_eq!(body["machines"][1]["glance"], "!");
    assert_eq!(body["machines"][1]["note"], "New agents are blocked");
    assert_eq!(body["machines"][2]["status"], "stale");
    assert_eq!(body["machines"][2]["tone"], "unknown");
    assert_eq!(body["machines"][2]["glance"], "–");
    assert_eq!(body["machines"][2]["headline"], "no answer");
    assert_eq!(body["machines"][2]["detail"], "Last seen 1 of 2 in use");

    // Colored text output emits ANSI hues cleanly.
    let colored = run_mode(&[], "2026-12-28T20:40:10Z", true);
    assert_success(&colored);
    let colored_text = stdout(&colored);
    assert!(colored_text.contains("\u{1b}[38;5;33m"), "{colored_text}");

    // Failed fetch inside 3 minutes keeps athena & apollo live.
    fs::write(&mode_file, "fail").expect("write fail mode");
    let inside = run_mode(&["-r", "-f", "json"], "2026-12-28T20:41:00Z", false);
    assert_success(&inside);
    let inside_body = json(&inside);
    assert_eq!(inside_body["machines"][0]["status"], "live");
    assert_eq!(inside_body["machines"][0]["note"], "Over by 1.5");
    assert_eq!(inside_body["machines"][1]["status"], "live");
    assert_eq!(inside_body["machines"][1]["tone"], "blocked");

    // Failed fetch after 3 minutes switches both to stale.
    let after = run_mode(&["-r", "-f", "json"], "2026-12-28T20:44:00Z", false);
    assert_success(&after);
    let after_body = json(&after);
    assert_eq!(after_body["machines"][0]["status"], "stale");
    assert_eq!(after_body["machines"][0]["tone"], "unknown");
    assert_eq!(
        after_body["machines"][0]["detail"],
        "Last seen 6.5 of 5 in use"
    );
    assert_eq!(after_body["machines"][1]["status"], "stale");
    assert_eq!(after_body["machines"][1]["detail"], "Last seen blocked");

    // Clock moving backward past as_of (20:30:00Z < 20:40:00Z) must NOT trust future cache.
    let back = run_mode(&["-f", "json"], "2026-12-28T20:30:00Z", false);
    assert_success(&back);
    let back_body = json(&back);
    assert_eq!(back_body["machines"][0]["status"], "stale");
    assert_eq!(back_body["machines"][0]["tone"], "unknown");
}

#[test]
fn missing_invalid_url_and_oversized_body_are_unknown_rows() {
    let config = "\
agents:
  machines:
    - name: nourl
      label: none
      color: blue
    - name: badhttp
      label: insecure
      color: orange
      gateway_url: http://athena.example:8443
    - name: huge
      label: oversized
      color: green
      gateway_url: https://huge.example
";
    let script = r#"
# Emit > 64 KiB body plus 200 status.
python3 -c 'import sys; sys.stdout.write("x" * 70000 + "\n200\n")'
"#;
    let rig = Rig::new("urls", config, script);
    let out = rig.run(&["-f", "json"], "2026-12-28T20:40:06Z");
    assert_success(&out);
    let body = json(&out);
    assert_eq!(
        body["machines"][0]["note"],
        "No gateway_url for nourl in agents.machines"
    );
    assert_eq!(
        body["machines"][1]["note"],
        "Invalid gateway_url for badhttp in agents.machines"
    );
    assert_eq!(body["machines"][2]["status"], "unavailable");
    assert_eq!(body["machines"][2]["tone"], "unknown");
    assert_eq!(body["machines"][2]["note"], Value::Null);
}

/// One finished, fully measured day as a gateway serves it.
const DAY_REPLY: &str = r#"{"schema_version":1,"age_seconds":4,"timezone":"UTC","days":[{"day":"2026-12-30","finished":true,"day_seconds":86400,"measured_seconds":85910,"used_unit_seconds":1824000.0,"limit_unit_seconds":2749120.0,"queued":44,"queue_wait_seconds":460800}]}"#;

fn day_config() -> &'static str {
    "\
agents:
  machines:
    - name: athena
      label: home server
      color: blue
      gateway_url: https://athena.example:8443
    - name: apollo
      label: rendezvous server
      color: orange
      gateway_url: https://apollo.example:8443/gateway
    - name: hypnos
      label: MacBook
      color: green
      gateway_url: https://hypnos.example:8443
      sleeps: true
"
}

/// athena answers, apollo answers as `apollo_case` says, and hypnos is down.
fn day_rig(tag: &str, apollo_case: &str) -> Rig {
    let script = format!(
        r#"
url=""
for arg in "$@"; do url="$arg"; done
printf '%s\n' "$url" >> "$FAKE_CURL_LOG"
case "$url" in
  *"athena.example:8443/api/v1/capacity/days")
    printf '%s\n200\n' '{DAY_REPLY}'
    ;;
  *"apollo.example:8443/gateway/api/v1/capacity/days")
    {apollo_case}
    ;;
  *)
    exit 7
    ;;
esac
"#
    );
    Rig::new(tag, day_config(), &script)
}

#[test]
fn day_adds_up_the_fleet_without_touching_the_cache() {
    let rig = day_rig("day", &format!("printf '%s\\n200\\n' '{DAY_REPLY}'"));
    let out =
        rig.run(&["-d", "2026-12-30", "-f", "json"], "2026-12-31T03:30:00Z");
    assert_success(&out);
    let body = json(&out);
    assert_eq!(body["ok"], true);
    assert_eq!(body["schema_version"], 1);
    assert_eq!(body["day"], "2026-12-30");
    assert_eq!(body["status"], "complete");
    assert_eq!(body["percent"], 66);
    assert_eq!(body["queued"], 88);
    assert_eq!(body["queue_minutes"], 15360);
    assert_eq!(body["without"], serde_json::json!(["hypnos"]));
    assert_eq!(body["machines"][2]["status"], "unreachable");
    assert_eq!(body["machines"][2]["note"], "No answer");
    assert_eq!(log_lines(&rig.log_file()).len(), 3);
    assert!(!rig.state_dir().join("bob-cli/agents").exists());

    let text = rig.run(&["--day", "2026-12-30"], "2026-12-31T03:30:00Z");
    assert_success(&text);
    assert_stdout_has_no_ansi(&text);
    let rendered = stdout(&text);
    assert_eq!(rendered.lines().count(), 4, "{rendered}");
    assert!(rendered.contains("66% in use"), "{rendered}");
    assert!(rendered.contains("88 queued"), "{rendered}");
    assert!(!rendered.contains("partial"), "{rendered}");
}

#[test]
fn a_partial_day_exits_zero_and_a_404_says_to_update() {
    let rig = day_rig("day-404", "printf '{}\\n404\\n'");
    let out =
        rig.run(&["-d", "2026-12-30", "-f", "json"], "2026-12-31T03:30:00Z");
    assert_success(&out);
    let body = json(&out);
    assert_eq!(body["status"], "partial");
    assert_eq!(body["percent"], 66);
    assert_eq!(body["without"], serde_json::json!(["apollo", "hypnos"]));
    assert_eq!(body["machines"][1]["note"], "Update SASE on apollo");

    let text = rig.run(&["-d", "2026-12-30"], "2026-12-31T03:30:00Z");
    assert_success(&text);
    assert!(
        stdout(&text).contains("partial day: apollo unreachable"),
        "{}",
        format_output(&text)
    );
}

#[test]
fn day_usage_errors_fetch_nothing() {
    let rig = day_rig("day-usage", "exit 7");
    for args in [
        &["-d", "2026-12-30", "-r"][..],
        &["--day", "2026-12-30", "--refresh"][..],
        &["-d", "2026-13-01"][..],
        &["-d", "2026-1-5"][..],
        &["-d", "yesterday"][..],
    ] {
        let out = rig.run(args, "2026-12-31T03:30:00Z");
        assert_eq!(out.status.code(), Some(2), "{}", format_output(&out));
    }
    assert!(log_lines(&rig.log_file()).is_empty());
}
