//! Shared `bob gcal` integration-test harness: an isolated vault plus
//! config builder and a fake gog executable.
//!
//! Pointing `BOB_GCAL_GOG` at the fake replaces `gog` on PATH. Tests
//! never touch Google. `BOB_GCAL_GOG` is removed by default so a missing
//! override is a real `gog_missing` failure.

#![allow(dead_code)]

#[path = "../exec_stub/mod.rs"]
mod exec_stub;

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

pub(crate) const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");
const FAKE_GOG_SRC: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/gcal_support/fake_gog.py"
);
const FAKE_BROWSER_SRC: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/gcal_support/fake_browser.py"
);

/// Directory of guard shims (a failing `open` / `xdg-open`) prepended to
/// every test child's `PATH`, so a test that strays into the browser flow
/// can never launch a real browser on the host.
fn support_bin_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support-bin")
}

pub(crate) const ACCOUNT: &str = "you@example.com";
pub(crate) const FAKE_AUTH_CODE: &str = "fake/code+1";
pub(crate) const HOST: &str = "test-host";
pub(crate) const NOW: &str = "2026-10-30 12:00:00";

pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(prefix: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "{}-{}-{}-{}",
            prefix,
            std::process::id(),
            current_time_nanos(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap_or_else(|error| {
            panic!("create temp dir {}: {error}", path.display())
        });
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn current_time_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time before epoch")
        .as_nanos()
}

/// An isolated vault with a `gcal:` config section.
pub(crate) struct GcalEnv {
    dir: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

impl GcalEnv {
    /// Create the vault and a config file with `gcal.account` set.
    pub(crate) fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let vault = dir.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault dir");
        fs::create_dir_all(dir.path().join("home")).expect("create home dir");
        let config = dir.path().join("config.yml");
        fs::write(
            &config,
            format!(
                "gaps:\n  track_empty: false\ngcal:\n  account: {ACCOUNT}\n  writer: {HOST}\n"
            ),
        )
        .expect("write gcal config");
        Self { dir, vault, config }
    }

    pub(crate) fn vault(&self) -> &Path {
        &self.vault
    }

    pub(crate) fn config(&self) -> &Path {
        &self.config
    }

    pub(crate) fn root(&self) -> &Path {
        self.dir.path()
    }

    /// The explicit child environment [`command`](Self::command) installs,
    /// exposed so PTY tests can `exec` with the identical environment.
    pub(crate) fn env_pairs(
        &self,
    ) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        let path = std::env::var_os("PATH");
        let tmpdir = std::env::var_os("TMPDIR");
        let ld_library_path = std::env::var_os("LD_LIBRARY_PATH");
        let mut pairs = Vec::new();
        // Join PATH manually: the ambient PATH may hold entries that
        // `join_paths` refuses, and `:` separates PATH on every platform
        // these tests run on.
        let shim = support_bin_dir();
        match path {
            Some(path) if !path.is_empty() => {
                let mut joined = shim.into_os_string();
                joined.push(":");
                joined.push(path);
                pairs.push(("PATH".into(), joined));
            }
            _ => {
                pairs.push(("PATH".into(), shim.into_os_string()));
            }
        }
        if let Some(tmpdir) = tmpdir {
            pairs.push(("TMPDIR".into(), tmpdir));
        }
        if let Some(ld_library_path) = ld_library_path {
            pairs.push(("LD_LIBRARY_PATH".into(), ld_library_path));
        }
        pairs.extend(
            [
                ("BOB_DIR", self.vault().as_os_str()),
                ("BOB_CONFIG_FILE", self.config().as_os_str()),
                ("HOSTNAME", std::ffi::OsStr::new(HOST)),
                ("BOB_NOW", std::ffi::OsStr::new(NOW)),
                ("BOB_GCAL_CONSENT_SECS", std::ffi::OsStr::new("20")),
                // Cap worker pools: libtest already runs tests in parallel.
                ("BOB_MAX_THREADS", std::ffi::OsStr::new("2")),
                ("NO_COLOR", std::ffi::OsStr::new("1")),
            ]
            .into_iter()
            .map(|(key, value)| (key.into(), value.to_os_string())),
        );
        pairs.extend(
            [
                (
                    "BOB_VAULT_SYNC_LOCK_FILE",
                    self.dir.path().join("bob_sync.lock").into_os_string(),
                ),
                (
                    "BOB_VAULT_SYNC_STATE_FILE",
                    self.dir.path().join("vault-sync.json").into_os_string(),
                ),
                ("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0".into()),
                (
                    "XDG_STATE_HOME",
                    self.dir.path().join("state").into_os_string(),
                ),
                ("HOME", self.dir.path().join("home").into_os_string()),
                ("GIT_CONFIG_NOSYSTEM", "1".into()),
                ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
                ("GIT_CONFIG_SYSTEM", "/dev/null".into()),
                ("BOB_HIGHLIGHTS_RESOLVE", "*=203.0.113.1".into()),
                (
                    "BOB_WEB_CLIP_ADAPTER",
                    "/definitely/missing/bob-cli-test-web-clip-adapter".into(),
                ),
                ("BOB_HIGHLIGHTS_CURL", "/bin/false".into()),
            ]
            .into_iter()
            .map(|(key, value): (&str, std::ffi::OsString)| {
                (std::ffi::OsString::from(key), value)
            }),
        );
        pairs
    }

    pub(crate) fn write_config(&self, text: &str) {
        // Gcal fixtures are unrelated to empty-gap-bullet hooks; opting
        // out avoids rewriting every daily-note golden. Tests that mean
        // the hook set `gaps.track_empty: true` themselves.
        let text = if text.contains("track_empty:") {
            text.to_string()
        } else {
            format!("gaps:\n  track_empty: false\n{text}")
        };
        fs::write(&self.config, text).expect("write gcal config");
    }

    /// A `bob` command isolated to this vault and config.
    ///
    /// `BOB_GCAL_GOG` is removed unless a test installs [`FakeGog`].
    /// The child env is explicit: host shells export `DATE=date`, and an
    /// inherited `BOB_NOW` would pin the stamp to another test's clock.
    /// Sign-in flow selection is deterministic too: ambient SSH and display
    /// variables are scrubbed (so a paste-scripted test means paste on every
    /// OS, macOS included), the `open` / `xdg-open` guards make a stray
    /// browser flow loud instead of launching a browser, and a short consent
    /// window fails such a stray fast instead of waiting out 600 s.
    /// Tests that mean SSH, display, or browser set them explicitly.
    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(BOB_BIN);
        command.env_clear();
        for key in [
            "SSH_CONNECTION",
            "SSH_TTY",
            "SSH_CLIENT",
            "DISPLAY",
            "WAYLAND_DISPLAY",
        ] {
            command.env_remove(key);
        }
        for (key, value) in self.env_pairs() {
            command.env(key, value);
        }
        command
    }

    /// Write `meet_inbox.md` as an area so doctor can validate the default root.
    pub(crate) fn write_meet_inbox_area(&self) {
        fs::write(
            self.vault.join("meet_inbox.md"),
            "---\ntype: area\ncolor: violet\n---\n# Meet Inbox\n",
        )
        .expect("write meet_inbox.md");
        fs::write(
            self.vault.join("meet.md"),
            "---\ntype: \"[[notebook]]\"\nparent: \"[[meet_inbox]]\"\n---\n# Meetings\n",
        )
        .expect("write meet.md notebook");
    }

    /// Write today's daily note with a Pomodoros heading.
    pub(crate) fn write_today(&self) {
        let day = self.vault.join("2026");
        fs::create_dir_all(&day).expect("create 2026 dir");
        fs::write(
            day.join("20261030.md"),
            "# Friday 2026-10-30\n\n## Pomodoros\n",
        )
        .expect("write daily note");
    }

    /// Write the journal gitignore and gitattributes rules doctor checks.
    pub(crate) fn write_journal_rules(&self) {
        fs::write(
            self.vault.join(".gitignore"),
            ".bob/\n!.bob/\n!.bob/gcal/\n!/.bob/gcal/*.jsonl\n",
        )
        .expect("write gitignore");
        fs::write(
            self.vault.join(".gitattributes"),
            ".bob/gcal/*.jsonl merge=union\n",
        )
        .expect("write gitattributes");
    }

    pub(crate) fn prepare_healthy_vault(&self) {
        self.write_meet_inbox_area();
        self.write_today();
        self.write_journal_rules();
    }
}

/// A fake `gog` executable that records argv and answers from a scenario.
pub(crate) struct FakeGog {
    path: PathBuf,
    log: PathBuf,
    state: PathBuf,
    events: PathBuf,
    events_dir: PathBuf,
    event_dir: PathBuf,
    home: PathBuf,
    stdin_log: PathBuf,
    env_log: PathBuf,
    scenario: String,
}

impl FakeGog {
    pub(crate) fn new(env: &GcalEnv, name: &str) -> Self {
        let root = env.root().join(name);
        fs::create_dir_all(&root).expect("create fake gog dir");
        let path = root.join("gog");
        // Fork-safe child-`cp` writer: an in-process `fs::copy` holds a
        // writable descriptor another test thread's fork can inherit, so
        // exec-ing the stub can fail with ETXTBSY (bead `bob-cli-5l`).
        exec_stub::copy_executable_stub(Path::new(FAKE_GOG_SRC), &path);
        let event_dir = root.join("event-lookup");
        fs::create_dir_all(&event_dir).expect("create event lookup dir");
        let events_dir = root.join("events-by-calendar");
        fs::create_dir_all(&events_dir)
            .expect("create per-calendar events dir");
        let home = root.join("home");
        fs::create_dir_all(&home).expect("create fake home dir");
        Self {
            path,
            log: root.join("calls.jsonl"),
            state: root.join("state.json"),
            events: root.join("events.json"),
            events_dir,
            event_dir,
            stdin_log: root.join("stdin.log"),
            home,
            env_log: root.join("env.jsonl"),
            scenario: "ok".to_string(),
        }
    }

    pub(crate) fn home(&self) -> &Path {
        &self.home
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn received_env(&self) -> Vec<serde_json::Value> {
        let text = fs::read_to_string(&self.env_log).unwrap_or_default();
        text.lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                serde_json::from_str(line).unwrap_or_else(|error| {
                    panic!("parse fake env log {line}: {error}")
                })
            })
            .collect()
    }

    pub(crate) fn stdin_payloads(&self) -> Vec<serde_json::Value> {
        let text = fs::read_to_string(&self.stdin_log).unwrap_or_default();
        text.lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                serde_json::from_str(line).unwrap_or_else(|error| {
                    panic!("stdin payload is not JSON ({error}):\n{line}")
                })
            })
            .collect()
    }

    /// Answer one `calendar event <calendar> <id>` lookup with this raw
    /// response body (a `{"event": {...}}` envelope, or
    /// `{"_fail": {"stderr": ..., "code": ...}}`).
    pub(crate) fn event_lookup(&self, event_id: &str, body: &str) {
        fs::write(self.event_dir.join(format!("{event_id}.json")), body)
            .expect("write fake event lookup");
    }

    /// Answer `calendar event <calendar_id> <event_id>` from a
    /// per-calendar lookup file, preferred over [`event_lookup`].
    pub(crate) fn event_lookup_for(
        &self,
        calendar_id: &str,
        event_id: &str,
        body: &str,
    ) {
        let dir = self.event_dir.join(calendar_id);
        fs::create_dir_all(&dir).expect("create per-calendar event lookup dir");
        fs::write(dir.join(format!("{event_id}.json")), body)
            .expect("write per-calendar fake event lookup");
    }

    /// Serve `calendar events <calendar_id>` from a per-calendar fixture.
    ///
    /// A missing file for another calendar means no events. A
    /// `{"_fail": {...}}` payload fails that calendar only.
    pub(crate) fn events_json_for(&self, calendar_id: &str, text: &str) {
        fs::write(self.events_dir.join(".enabled"), "")
            .expect("enable per-calendar events dir");
        fs::write(self.events_dir.join(format!("{calendar_id}.json")), text)
            .expect("write per-calendar fake events");
    }

    fn load_state(&self) -> serde_json::Value {
        if self.state.exists() {
            serde_json::from_str(
                &fs::read_to_string(&self.state).expect("read fake gog state"),
            )
            .expect("parse fake gog state")
        } else {
            serde_json::json!({})
        }
    }

    fn save_state(&self, state: &serde_json::Value) {
        fs::write(
            &self.state,
            serde_json::to_string(state).expect("serialize fake gog state"),
        )
        .expect("write fake gog state");
    }

    fn default_calendars() -> Vec<serde_json::Value> {
        vec![
            serde_json::json!({
                "id": ACCOUNT,
                "summary": "Personal",
                "primary": true,
                "accessRole": "owner",
                "backgroundColor": "#9fc6e7",
                "colorId": "1",
            }),
            serde_json::json!({
                "id": "work@group.calendar.google.com",
                "summary": "Work",
                "primary": false,
                "accessRole": "reader",
                "backgroundColor": "#fad165",
                "colorId": "5",
            }),
        ]
    }

    /// Replace the fake account's calendar list.
    pub(crate) fn set_calendars(&self, calendars: Vec<serde_json::Value>) {
        let mut state = self.load_state();
        state["calendars"] = serde_json::Value::Array(calendars);
        self.save_state(&state);
    }

    /// Append a calendar to the fake account's list.
    pub(crate) fn add_calendar(&self, id: &str, summary: &str, primary: bool) {
        let mut state = self.load_state();
        let mut calendars = state
            .get("calendars")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_else(Self::default_calendars);
        calendars.push(serde_json::json!({
            "id": id,
            "summary": summary,
            "primary": primary,
            "accessRole": "owner",
            "backgroundColor": "#7bd148",
            "colorId": "2",
        }));
        state["calendars"] = serde_json::Value::Array(calendars);
        self.save_state(&state);
    }

    /// Add the sample Birthdays calendar used by multi-calendar tests.
    pub(crate) fn add_birthdays_calendar(&self) {
        self.add_calendar(
            "bdays@group.calendar.google.com",
            "Birthdays",
            false,
        );
    }

    pub(crate) fn scenario(mut self, name: &str) -> Self {
        self.scenario = name.to_string();
        self
    }

    pub(crate) fn events_json(&self, text: &str) {
        fs::write(&self.events, text).expect("write fake event snapshot");
    }

    /// The fake-gog environment [`install`](Self::install) sets, exposed so
    /// PTY tests can `exec` with the identical environment.
    pub(crate) fn env_pairs(
        &self,
    ) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        let mut pairs: Vec<(std::ffi::OsString, std::ffi::OsString)> = [
            ("BOB_GCAL_GOG", self.path.as_os_str()),
            ("BOB_GCAL_FAKE_LOG", self.log.as_os_str()),
            ("BOB_GCAL_FAKE_STATE", self.state.as_os_str()),
            ("BOB_GCAL_FAKE_EVENTS", self.events.as_os_str()),
            ("BOB_GCAL_FAKE_EVENT_DIR", self.event_dir.as_os_str()),
            ("BOB_GCAL_FAKE_HOME", self.home.as_os_str()),
            ("BOB_GCAL_FAKE_STDIN_LOG", self.stdin_log.as_os_str()),
            ("BOB_GCAL_FAKE_ENV_LOG", self.env_log.as_os_str()),
        ]
        .into_iter()
        .map(|(key, value)| {
            (std::ffi::OsString::from(key), value.to_os_string())
        })
        .collect();
        if self.events_dir.join(".enabled").exists() {
            pairs.push((
                std::ffi::OsString::from("BOB_GCAL_FAKE_EVENTS_DIR"),
                self.events_dir.as_os_str().to_os_string(),
            ));
        }
        pairs.push((
            std::ffi::OsString::from("BOB_GCAL_FAKE_SCENARIO"),
            std::ffi::OsString::from(&self.scenario),
        ));
        pairs
    }

    pub(crate) fn install<'a>(
        &self,
        command: &'a mut Command,
    ) -> &'a mut Command {
        for (key, value) in self.env_pairs() {
            command.env(key, value);
        }
        command
    }

    pub(crate) fn calls(&self) -> Vec<Vec<String>> {
        let text = fs::read_to_string(&self.log).unwrap_or_default();
        text.lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                serde_json::from_str(line).unwrap_or_else(|error| {
                    panic!("parse argv log {line}: {error}")
                })
            })
            .collect()
    }

    pub(crate) fn called_with(&self, needles: &[&str]) -> bool {
        self.calls().iter().any(|call| {
            needles
                .iter()
                .all(|needle| call.iter().any(|arg| arg == needle))
        })
    }
}

pub(crate) fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub(crate) fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub(crate) fn json_stdout(output: &Output) -> serde_json::Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("stdout is not JSON ({error}):\n{}", stdout(output))
    })
}

/// Run `bob gcal <args>` with the fake gog installed.
pub(crate) fn run_gcal(env: &GcalEnv, fake: &FakeGog, args: &[&str]) -> Output {
    let mut command = env.command();
    fake.install(&mut command);
    command.arg("gcal");
    for arg in args {
        command.arg(arg);
    }
    command.output().expect("run bob gcal")
}

/// Run `bob gcal <args>` with piped stdin, treating stdin as a TTY.
pub(crate) fn run_gcal_stdin(
    env: &GcalEnv,
    fake: &FakeGog,
    args: &[&str],
    stdin_text: &str,
) -> Output {
    run_gcal_stdin_inner(env, fake, args, stdin_text, true)
}

/// A fake `$BOB_GCAL_BROWSER` that GETs the loopback callback.
pub(crate) struct FakeBrowser {
    path: PathBuf,
    out: PathBuf,
}

impl FakeBrowser {
    pub(crate) fn new(env: &GcalEnv) -> Self {
        let root = env.root().join("browser");
        fs::create_dir_all(&root).expect("create fake browser dir");
        let path = root.join("browser");
        // Fork-safe child-`cp` writer: an in-process `fs::copy` holds a
        // writable descriptor another test thread's fork can inherit, so
        // exec-ing the stub can fail with ETXTBSY (bead `bob-cli-5l`).
        exec_stub::copy_executable_stub(Path::new(FAKE_BROWSER_SRC), &path);
        Self {
            path,
            out: root.join("page.html"),
        }
    }

    pub(crate) fn install<'a>(
        &self,
        command: &'a mut Command,
    ) -> &'a mut Command {
        command
            .env("BOB_GCAL_BROWSER", &self.path)
            .env("BOB_GCAL_FAKE_BROWSER_OUT", &self.out)
            .env("BOB_GCAL_CONSENT_SECS", "30")
    }

    pub(crate) fn deny<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        self.install(command)
            .env("BOB_GCAL_FAKE_BROWSER_ERROR", "access_denied")
    }

    /// Deny the first browser visit, then succeed on the next.
    pub(crate) fn deny_once<'a>(
        &self,
        command: &'a mut Command,
    ) -> &'a mut Command {
        self.install(command).env(
            "BOB_GCAL_FAKE_BROWSER_DENY_ONCE",
            self.out.with_extension("deny"),
        )
    }

    pub(crate) fn page(&self) -> String {
        fs::read_to_string(&self.out).unwrap_or_default()
    }
}

/// Run `bob gcal login` and paste a callback built from the printed auth URL.
pub(crate) fn run_gcal_paste(
    env: &GcalEnv,
    fake: &FakeGog,
    args: &[&str],
) -> Output {
    run_gcal_paste_script(env, fake, args, "{callback}\n")
}

/// Run `bob gcal login` with a stdin script. `{callback}`, `{callback_encoded}`,
/// and `{denied}` are filled from the latest printed Google auth URL.
pub(crate) fn run_gcal_paste_script(
    env: &GcalEnv,
    fake: &FakeGog,
    args: &[&str],
    script: &str,
) -> Output {
    run_gcal_paste_script_with(env, fake, args, script, |_| {})
}

/// Like [`run_gcal_paste_script`], with extra command configuration.
pub(crate) fn run_gcal_paste_script_with(
    env: &GcalEnv,
    fake: &FakeGog,
    args: &[&str],
    script: &str,
    configure: impl FnOnce(&mut Command),
) -> Output {
    let mut command = env.command();
    fake.install(&mut command);
    command.arg("gcal");
    for arg in args {
        command.arg(arg);
    }
    command.env("BOB_GCAL_ASSUME_TTY", "1");
    configure(&mut command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn bob gcal");
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stderr = child.stderr.take().expect("piped stderr");
    let watch = AuthWatch::spawn(stderr);

    let mut last_auth: Option<String> = None;
    for raw_line in script.split_inclusive('\n') {
        let has_placeholder = raw_line.contains("{callback}")
            || raw_line.contains("{callback_encoded}")
            || raw_line.contains("{denied}");
        let line = if has_placeholder {
            let auth_url = watch.wait_auth_url(last_auth.as_deref());
            last_auth = Some(auth_url.clone());
            fill_callback_placeholders(raw_line, &auth_url)
        } else {
            raw_line.to_string()
        };
        if let Err(error) = stdin.write_all(line.as_bytes()) {
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::BrokenPipe,
                "write stdin"
            );
            break;
        }
        let _ = stdin.flush();
    }
    drop(stdin);

    let mut stdout = Vec::new();
    if let Some(mut handle) = child.stdout.take() {
        handle.read_to_end(&mut stdout).expect("read stdout");
    }
    let status = child.wait().expect("wait for bob gcal");
    let stderr = watch.finish();
    Output {
        status,
        stdout,
        stderr,
    }
}

/// Run `bob gcal <args>` with piped stdin (login reuse / logout confirm).
fn run_gcal_stdin_inner(
    env: &GcalEnv,
    fake: &FakeGog,
    args: &[&str],
    stdin_text: &str,
    assume_tty: bool,
) -> Output {
    let mut command = env.command();
    fake.install(&mut command);
    command.arg("gcal");
    for arg in args {
        command.arg(arg);
    }
    if assume_tty {
        command.env("BOB_GCAL_ASSUME_TTY", "1");
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn bob gcal");
    let write_result = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(stdin_text.as_bytes());
    if let Err(error) = write_result {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "write stdin");
    }
    child.wait_with_output().expect("wait for bob gcal")
}

const AUTH_WAIT: Duration = Duration::from_secs(30);

struct AuthInner {
    url: Option<String>,
    stderr: Vec<u8>,
    done: bool,
}

struct AuthWatch {
    inner: Arc<Mutex<AuthInner>>,
    cv: Arc<Condvar>,
    thread: Option<thread::JoinHandle<()>>,
}

impl AuthWatch {
    fn spawn(stderr: std::process::ChildStderr) -> Self {
        let inner = Arc::new(Mutex::new(AuthInner {
            url: None,
            stderr: Vec::new(),
            done: false,
        }));
        let cv = Arc::new(Condvar::new());
        let thread_inner = Arc::clone(&inner);
        let thread_cv = Arc::clone(&cv);
        let thread = thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                let mut guard = thread_inner.lock().expect("auth watch");
                guard.stderr.extend_from_slice(line.as_bytes());
                guard.stderr.push(b'\n');
                if let Some(url) = google_auth_url_in(&line) {
                    guard.url = Some(url);
                }
                thread_cv.notify_all();
            }
            let mut guard = thread_inner.lock().expect("auth watch");
            guard.done = true;
            thread_cv.notify_all();
        });
        Self {
            inner,
            cv,
            thread: Some(thread),
        }
    }

    fn wait_auth_url(&self, previous: Option<&str>) -> String {
        let deadline = Instant::now() + AUTH_WAIT;
        let mut guard = self.inner.lock().expect("auth watch");
        loop {
            if let Some(url) = guard.url.clone()
                && previous.is_none_or(|prev| prev != url)
            {
                return url;
            }
            if guard.done {
                let stderr =
                    String::from_utf8_lossy(&guard.stderr).into_owned();
                panic!("process exited before a Google auth URL appeared; stderr:\n{stderr}");
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let stderr =
                    String::from_utf8_lossy(&guard.stderr).into_owned();
                panic!("timed out waiting for a Google auth URL; stderr:\n{stderr}");
            }
            let (next, timeout) = self
                .cv
                .wait_timeout(guard, remaining)
                .expect("auth watch wait");
            guard = next;
            if timeout.timed_out() && Instant::now() >= deadline {
                let stderr =
                    String::from_utf8_lossy(&guard.stderr).into_owned();
                panic!("timed out waiting for a Google auth URL; stderr:\n{stderr}");
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.inner.lock().expect("auth watch").stderr.clone()
    }
}

fn google_auth_url_in(line: &str) -> Option<String> {
    let trimmed = line.trim();
    trimmed
        .starts_with("https://accounts.google.com/o/oauth2/auth")
        .then(|| trimmed.to_string())
}

fn fill_callback_placeholders(line: &str, auth_url: &str) -> String {
    let redirect = query_param(auth_url, "redirect_uri")
        .unwrap_or_else(|| panic!("auth URL missing redirect_uri: {auth_url}"));
    let state = query_param(auth_url, "state")
        .unwrap_or_else(|| panic!("auth URL missing state: {auth_url}"));
    let callback = format!(
        "{redirect}?state={}&code={}",
        percent_encode(&state),
        percent_encode(FAKE_AUTH_CODE)
    );
    let denied = format!(
        "{redirect}?state={}&error=access_denied",
        percent_encode(&state)
    );
    line.replace("{callback}", &callback)
        .replace("{callback_encoded}", &callback)
        .replace("{denied}", &denied)
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=')?;
        if name == key {
            return Some(percent_decode(value));
        }
    }
    None
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let raw = input.as_bytes();
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && i + 2 < raw.len()
            && let Ok(value) = u8::from_str_radix(
                std::str::from_utf8(&raw[i + 1..i + 3]).unwrap_or(""),
                16,
            )
        {
            bytes.push(value);
            i += 3;
            continue;
        }
        bytes.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// GET the loopback callback printed in `auth_url` with an encoded code.
pub(crate) fn hit_oauth_callback(auth_url: &str) {
    let redirect = query_param(auth_url, "redirect_uri")
        .unwrap_or_else(|| panic!("auth URL missing redirect_uri: {auth_url}"));
    let state = query_param(auth_url, "state")
        .unwrap_or_else(|| panic!("auth URL missing state: {auth_url}"));
    let rest = redirect
        .strip_prefix("http://")
        .unwrap_or_else(|| panic!("redirect is not http: {redirect}"));
    let (host_port, path) = rest
        .split_once('/')
        .map(|(host, path)| (host, format!("/{path}")))
        .unwrap_or((rest, "/".to_string()));
    let (host, port) = host_port
        .rsplit_once(':')
        .and_then(|(host, port)| {
            port.parse::<u16>().ok().map(|port| (host, port))
        })
        .unwrap_or_else(|| panic!("redirect missing port: {redirect}"));
    let query = format!(
        "state={}&code={}",
        percent_encode(&state),
        percent_encode(FAKE_AUTH_CODE)
    );
    let request = format!(
        "GET {path}?{query} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last_error = None;
    while Instant::now() < deadline {
        match TcpStream::connect((host, port)) {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                stream
                    .write_all(request.as_bytes())
                    .expect("write callback");
                let mut buf = Vec::new();
                let _ = stream.read_to_end(&mut buf);
                return;
            }
            Err(error) => {
                last_error = Some(error);
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    panic!(
        "could not reach loopback callback {redirect}: {}",
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "no connection".to_string())
    );
}

/// Live stderr watcher that extracts the printed Google auth URL.
pub(crate) struct PrintedAuth {
    pub url: String,
    watch: AuthWatch,
}

impl PrintedAuth {
    /// Remaining stderr after the child exits.
    pub(crate) fn finish(self) -> Vec<u8> {
        self.watch.finish()
    }
}

/// Wait until stderr contains a Google auth URL.
pub(crate) fn wait_printed_auth_url(
    stderr: std::process::ChildStderr,
) -> PrintedAuth {
    let watch = AuthWatch::spawn(stderr);
    let url = watch.wait_auth_url(None);
    PrintedAuth { url, watch }
}
