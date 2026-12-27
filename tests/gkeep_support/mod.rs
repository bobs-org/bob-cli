//! Shared `bob gkeep` integration-test harness: an isolated vault plus
//! config builder and the fake adapter.
//!
//! The fake adapter is an executable shell script speaking adapter
//! protocol v1; pointing `BOB_GKEEP_ADAPTER` at it replaces
//! `uv run --script …`, the same idea as `BOB_CLIPBOARD_CMD`. The
//! `adapter` phase extends this module; other phases put extra helpers
//! in their own test file.

#![allow(dead_code)]

#[path = "../exec_stub/mod.rs"]
mod exec_stub;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

pub(crate) const BOB_BIN: &str = env!("CARGO_BIN_EXE_bob");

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

/// An isolated vault with a `gkeep:` config section.
pub(crate) struct GkeepEnv {
    dir: TempDir,
    vault: PathBuf,
    config: PathBuf,
}

impl GkeepEnv {
    /// Create the vault and a config file with `gkeep.email` set.
    pub(crate) fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        let vault = dir.path().join("vault");
        fs::create_dir_all(&vault).expect("create vault dir");
        fs::create_dir_all(dir.path().join("home")).expect("create home dir");
        let config = dir.path().join("config.yml");
        fs::write(&config, "gkeep:\n  email: bryanbugyi34@gmail.com\n")
            .expect("write gkeep config");
        Self { dir, vault, config }
    }

    /// The vault root.
    pub(crate) fn vault(&self) -> &Path {
        &self.vault
    }

    /// The config file path.
    pub(crate) fn config(&self) -> &Path {
        &self.config
    }

    /// Overwrite the config file.
    pub(crate) fn write_config(&self, text: &str) {
        fs::write(&self.config, text).expect("write gkeep config");
    }

    /// A `bob` command isolated to this vault and config, with the
    /// adapter override removed unless a test sets it.
    ///
    /// Hermetic clip defaults (mirroring `tests/cli/support.rs`):
    /// fake DNS for the fetch resolved-address check, a missing
    /// web-clip adapter, and a failing curl stand-in. Tests that clip
    /// override `BOB_HIGHLIGHTS_CURL`/`BOB_WEB_CLIP_ADAPTER` per case;
    /// offline tests (dry runs, `list`) override them with sentinels
    /// that record any invocation.
    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(BOB_BIN);
        command
            .env("BOB_DIR", self.vault())
            .env("BOB_CONFIG_FILE", self.config())
            // Cap worker pools: libtest already runs tests in parallel.
            .env("BOB_MAX_THREADS", "2")
            .env_remove("BOB_GKEEP_ADAPTER")
            .env(
                "BOB_VAULT_SYNC_LOCK_FILE",
                self.dir.path().join("bob_sync.lock"),
            )
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                self.dir.path().join("vault-sync.json"),
            )
            .env("BOB_REF_INTAKE_LOCK_WAIT_SECONDS", "0")
            .env("XDG_STATE_HOME", self.dir.path().join("state"))
            .env("HOME", self.dir.path().join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("BOB_HIGHLIGHTS_RESOLVE", "*=203.0.113.1")
            .env(
                "BOB_WEB_CLIP_ADAPTER",
                "/definitely/missing/bob-cli-test-web-clip-adapter",
            )
            .env("BOB_HIGHLIGHTS_CURL", "/bin/false");
        command
    }

    /// Initialize this vault as a Git worktree with a bare origin so
    /// create-time intake can pull, commit, and push.
    pub(crate) fn init_synced_origin(&self) {
        let remote = self.dir.path().join("remote.git");
        let output = isolate_git(&mut Command::new("git"))
            .args(["init", "-q", "--bare"])
            .arg(&remote)
            .output()
            .expect("git init --bare");
        assert!(
            output.status.success(),
            "git init --bare failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = isolate_git(&mut Command::new("git"))
            .arg("--git-dir")
            .arg(&remote)
            .args(["symbolic-ref", "HEAD", "refs/heads/master"])
            .output()
            .expect("set bare HEAD");
        assert!(
            output.status.success(),
            "set bare HEAD failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        init_git(&self.vault);
        git(&self.vault, &["symbolic-ref", "HEAD", "refs/heads/master"]);
        git(
            &self.vault,
            &[
                "remote",
                "add",
                "origin",
                remote.to_str().expect("remote path is utf8"),
            ],
        );
        fs::write(self.vault.join(".gitignore"), "/xlib/\n")
            .expect("write xlib gitignore");
        git(&self.vault, &["add", "-A"]);
        git(&self.vault, &["commit", "-q", "-m", "seed vault"]);
        git(&self.vault, &["push", "-q", "-u", "origin", "master"]);
    }

    /// Write the fake adapter and return its path; the caller opts in
    /// with `.env("BOB_GKEEP_ADAPTER", path)`.
    pub(crate) fn write_fake_adapter(&self) -> PathBuf {
        let path = self.dir.path().join("fake-gkeep-adapter.sh");
        // Fork-safe scratch-then-copy writer: an in-place `fs::write`
        // leaves a writable fd a concurrently forked test thread inherits,
        // so exec-ing the stub can fail with ETXTBSY (bead `bob-cli-5l`).
        exec_stub::write_executable_stub(
            &path,
            r#"#!/bin/sh
# Fake gkeep adapter: one JSON request on stdin, one JSON response on
# stdout. Answers ping; every other op is a protocol error.
request=$(cat)
case "$request" in
  *'"op":"ping"'*|*'"op": "ping"'*)
    printf '{"ok":true,"protocol":1,"python":"3.12.3","gkeepapi":"0.17.1","gpsoauth":"2.0.0"}'
    ;;
  *)
    printf '{"ok":false,"error":{"kind":"protocol","message":"fake adapter: unsupported op"}}'
    ;;
esac
"#,
        );
        path
    }
}

pub(crate) fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub(crate) fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Isolate a `git` command from the developer's global/system ignore rules.
pub(crate) fn isolate_git(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
}

/// Production-style vault allowlist: ignore everything, then un-ignore
/// notes, directory traversal, and Obsidian JSON.
pub(crate) fn production_allowlist() -> &'static str {
    "# Ignore everything by default.\n\
     *\n\
     \n\
     !.gitignore\n\
     !*/\n\
     !*.md\n\
     !.obsidian/\n\
     !.obsidian/**/*.json\n"
}

/// Initialize a Git vault isolated from global/system Git config.
pub(crate) fn init_git(vault: &Path) {
    git(vault, &["init"]);
    git(vault, &["config", "user.email", "test@example.com"]);
    git(vault, &["config", "user.name", "Test"]);
    git(vault, &["config", "commit.gpgsign", "false"]);
    git(vault, &["config", "core.excludesFile", "/dev/null"]);
}

/// Run `git -C vault <args>` with isolated config.
pub(crate) fn git(vault: &Path, args: &[&str]) -> std::process::Output {
    let output = isolate_git(&mut Command::new("git"))
        .arg("-C")
        .arg(vault)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("run git {args:?}: {error}"));
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

pub(crate) fn git_rev_list_count(vault: &Path) -> usize {
    let out = isolate_git(&mut Command::new("git"))
        .arg("-C")
        .arg(vault)
        .args(["rev-list", "--count", "HEAD"])
        .output()
        .expect("git rev-list");
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("rev-list count parses")
}

pub(crate) fn git_log_names(vault: &Path) -> Vec<String> {
    let out = isolate_git(&mut Command::new("git"))
        .arg("-C")
        .arg(vault)
        .args(["show", "--name-only", "--format="])
        .output()
        .expect("git show");
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .filter(|line| !line.is_empty())
        .collect()
}

pub(crate) fn git_check_ignore_quiet(vault: &Path, rel: &str) -> i32 {
    isolate_git(&mut Command::new("git"))
        .arg("-C")
        .arg(vault)
        .args(["check-ignore", "-q", "--", rel])
        .status()
        .expect("git check-ignore")
        .code()
        .unwrap_or(255)
}

/// A fake `BOB_GKEEP_ADAPTER` executable speaking adapter protocol v1.
///
/// For call number N the script saves stdin to `calls/N-<op>.json` and
/// `"$@"` to `calls/N-<op>.argv` (extracting `op` with `sed` from the
/// compact JSON), then prints `responses/<op>.N.json` when it exists and
/// `responses/<op>.json` otherwise. A `responses/<op>.exit` file makes
/// the call exit with that code and no output (an adapter crash); a
/// `responses/<op>.sleep` file sleeps that many seconds first. A `media`
/// call also copies every file staged under `media/` into the request's
/// `out_dir`, as the real adapter downloads into it. An op without a
/// response is answered by the account of [`FakeAdapter::keep`], if any.
pub(crate) struct FakeAdapter {
    root: PathBuf,
    path: PathBuf,
}

impl FakeAdapter {
    /// Write the fake adapter under the test's temp dir.
    pub(crate) fn new(env: &GkeepEnv, name: &str) -> Self {
        Self::at(env.dir.path().join(name))
    }

    /// Write the fake adapter in `root`, for a test with its own vaults.
    pub(crate) fn at(root: PathBuf) -> Self {
        fs::create_dir_all(root.join("calls")).expect("create calls dir");
        fs::create_dir_all(root.join("responses"))
            .expect("create responses dir");
        let path = root.join("fake-adapter.sh");
        // Fork-safe scratch-then-copy writer: an in-place `fs::write`
        // leaves a writable fd a concurrently forked test thread inherits,
        // so exec-ing the stub can fail with ETXTBSY (bead `bob-cli-5l`).
        exec_stub::write_executable_stub(&path, &fake_adapter_script(&root));
        Self { root, path }
    }

    /// The executable path to put in `BOB_GKEEP_ADAPTER`.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Point a `bob` command at this fake adapter.
    pub(crate) fn install<'a>(
        &self,
        command: &'a mut Command,
    ) -> &'a mut Command {
        command.env("BOB_GKEEP_ADAPTER", self.path())
    }

    /// Serve `body` for every call of `op`.
    pub(crate) fn respond(&self, op: &str, body: &str) {
        fs::write(self.root.join("responses").join(format!("{op}.json")), body)
            .expect("write fake response");
    }

    /// Serve `body` for the Nth call of `op` (1-based).
    pub(crate) fn respond_nth(&self, op: &str, n: usize, body: &str) {
        fs::write(
            self.root.join("responses").join(format!("{op}.{n}.json")),
            body,
        )
        .expect("write fake nth response");
    }

    /// Take back a response, so `op` asks the account of
    /// [`FakeAdapter::keep`] again.
    pub(crate) fn clear_response(&self, op: &str) {
        let _ = fs::remove_file(
            self.root.join("responses").join(format!("{op}.json")),
        );
    }

    /// Hold `notes` as a small Keep account in one JSON file. `snapshot`
    /// reads the file and later operations change it, so a test can run
    /// several commands against one account. A canned response still wins.
    pub(crate) fn keep(&self, account: &str, notes: Vec<serde_json::Value>) {
        fs::write(self.root.join("keep.py"), KEEP_SCRIPT)
            .expect("write the Keep script");
        self.write_keep(&serde_json::json!({
            "account": account,
            "notes": notes,
        }));
    }

    /// The account's notes, archived ones included.
    pub(crate) fn keep_notes(&self) -> Vec<serde_json::Value> {
        self.read_keep()["notes"]
            .as_array()
            .expect("the account has notes")
            .clone()
    }

    /// Change one note of the account, as Bryan would on a phone.
    pub(crate) fn edit_note(
        &self,
        id: &str,
        edit: impl FnOnce(&mut serde_json::Value),
    ) {
        let mut keep = self.read_keep();
        let note = keep["notes"]
            .as_array_mut()
            .expect("the account has notes")
            .iter_mut()
            .find(|note| note["id"] == id)
            .unwrap_or_else(|| panic!("no note {id} in the account"));
        edit(note);
        self.write_keep(&keep);
    }

    fn read_keep(&self) -> serde_json::Value {
        let text = fs::read_to_string(self.root.join("keep.json"))
            .expect("read the account");
        serde_json::from_str(&text).expect("the account is JSON")
    }

    fn write_keep(&self, keep: &serde_json::Value) {
        fs::write(self.root.join("keep.json"), keep.to_string())
            .expect("write the account");
    }

    /// Make `op` exit with `code` and no output (an adapter crash).
    pub(crate) fn set_exit(&self, op: &str, code: i32) {
        fs::write(
            self.root.join("responses").join(format!("{op}.exit")),
            code.to_string(),
        )
        .expect("write fake exit");
    }

    /// Remove a crash planted with [`FakeAdapter::set_exit`].
    pub(crate) fn clear_exit(&self, op: &str) {
        let _ = fs::remove_file(
            self.root.join("responses").join(format!("{op}.exit")),
        );
    }

    /// Make `op` sleep `secs` (fractional ok) before responding.
    pub(crate) fn set_sleep(&self, op: &str, secs: &str) {
        fs::write(
            self.root.join("responses").join(format!("{op}.sleep")),
            secs,
        )
        .expect("write fake sleep");
    }

    /// Stage `bytes` as the download `file` and return its `media` result
    /// row, with the byte count and SHA-256 the real adapter reports.
    pub(crate) fn media_file(
        &self,
        note_id: &str,
        attachment_id: &str,
        file: &str,
        bytes: &[u8],
    ) -> serde_json::Value {
        use sha2::{Digest, Sha256};
        let dir = self.root.join("media");
        fs::create_dir_all(&dir).expect("create media dir");
        fs::write(dir.join(file), bytes).expect("stage media file");
        let sha256: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        serde_json::json!({
            "note_id": note_id,
            "attachment_id": attachment_id,
            "file": file,
            "bytes": bytes.len(),
            "sha256": sha256,
        })
    }

    /// Serve these `media` result rows for every `media` call.
    pub(crate) fn respond_media(&self, results: Vec<serde_json::Value>) {
        self.respond(
            "media",
            &serde_json::json!({"ok": true, "results": results}).to_string(),
        );
    }

    /// How many calls of `op` have been recorded.
    pub(crate) fn op_count(&self, op: &str) -> usize {
        let suffix = format!("-{op}.json");
        fs::read_dir(self.root.join("calls"))
            .expect("list calls dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_string_lossy().ends_with(&suffix)
            })
            .count()
    }

    /// The stdin of the only call of `op`.
    pub(crate) fn only_request(&self, op: &str) -> serde_json::Value {
        let suffix = format!("-{op}.json");
        let mut calls: Vec<PathBuf> = fs::read_dir(self.root.join("calls"))
            .expect("list calls dir")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name().is_some_and(|name| {
                    name.to_string_lossy().ends_with(&suffix)
                })
            })
            .collect();
        assert_eq!(calls.len(), 1, "one {op} call: {calls:?}");
        let text = fs::read_to_string(calls.remove(0)).expect("read call");
        serde_json::from_str(&text).expect("call is JSON")
    }

    /// The stdin the Nth call of `op` received (1-based).
    pub(crate) fn request(&self, op: &str, n: usize) -> String {
        fs::read_to_string(
            self.root.join("calls").join(format!("{n}-{op}.json")),
        )
        .unwrap_or_else(|error| panic!("read {op} call {n} stdin: {error}"))
    }

    /// The argv lines the Nth call of `op` received (1-based).
    pub(crate) fn argv(&self, op: &str, n: usize) -> String {
        fs::read_to_string(
            self.root.join("calls").join(format!("{n}-{op}.argv")),
        )
        .unwrap_or_else(|error| panic!("read {op} call {n} argv: {error}"))
    }

    /// How many adapter calls have been recorded.
    pub(crate) fn call_count(&self) -> usize {
        fs::read_dir(self.root.join("calls"))
            .expect("list calls dir")
            .filter_map(|entry| {
                entry.ok().and_then(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "json")
                        .then_some(())
                })
            })
            .count()
    }
}

/// The account behind [`FakeAdapter::keep`].
///
/// A note's `shared` comes from its `collaborators` when it has that key.
/// `null` stands for a cache that lost them, which the real adapter reports
/// as shared.
const KEEP_SCRIPT: &str = r#"
import json, os, sys

path = sys.argv[1]
request = json.load(sys.stdin)
with open(path) as file:
    keep = json.load(file)


def reply(body):
    print(json.dumps(body))


def snapshot():
    notes = []
    for note in keep["notes"]:
        if note["archived"] and not request["include_archived"]:
            continue
        seen = dict(note)
        if "collaborators" in seen:
            people = seen.pop("collaborators")
            seen["shared"] = people is None or bool(people)
        notes.append(seen)
    reply({"ok": True, "account": keep["account"], "notes": notes})


def archive():
    results = []
    for target in request["notes"]:
        note = next((n for n in keep["notes"] if n["id"] == target["id"]), None)
        if note is None:
            status = "missing"
        elif note["content"] != target["expect"]:
            status = "changed"
        else:
            note["archived"] = True
            status = "archived"
        results.append({"id": target["id"], "status": status})
    with open(path, "w") as file:
        json.dump(keep, file)
    reply({"ok": True, "results": results})


def retitle():
    results = []
    for target in request["notes"]:
        note = next((n for n in keep["notes"] if n["id"] == target["id"]), None)
        if note is None:
            status = "missing"
        elif note.get("shared") or note.get("collaborators", []) != []:
            status = "shared"
        elif note["content"]["title"] == target["title"]:
            status = "retitled"
        elif note["content"]["title"] != target["expect_title"]:
            status = "changed"
        else:
            note["content"]["title"] = target["title"]
            # Keep counts a new title as an edit, whoever made it.
            note["edited"] = os.environ.get("BOB_NOW", note["edited"])
            note["updated"] = note["edited"]
            status = "retitled"
        results.append({"id": target["id"], "status": status})
    with open(path, "w") as file:
        json.dump(keep, file)
    reply({"ok": True, "results": results})


ops = {"snapshot": snapshot, "archive": archive, "retitle": retitle}
op = ops.get(request["op"])
if op is None:
    message = "fake Keep: no response for op " + request["op"]
    reply({"ok": False, "error": {"kind": "protocol", "message": message}})
else:
    op()
"#;

fn fake_adapter_script(root: &Path) -> String {
    let quoted = root.to_string_lossy().replace('\'', "'\\''");
    format!(
        "#!/bin/sh\n\
         # Fake gkeep adapter: one JSON request on stdin, one JSON response\n\
         # on stdout. See FakeAdapter for the calls/ and responses/ layout.\n\
         ROOT='{quoted}'\n\
         mkdir -p \"$ROOT/calls\"\n\
         next=\"$ROOT/next\"\n\
         n=1\n\
         [ -f \"$next\" ] && n=$(cat \"$next\")\n\
         echo $((n + 1)) > \"$next\"\n\
         request=$(cat)\n\
         op=$(printf '%s' \"$request\" | sed -n 's/.*\"op\":\"\\([a-z_]*\\)\".*/\\1/p')\n\
         [ -z \"$op\" ] && op=unknown\n\
         printf '%s' \"$request\" > \"$ROOT/calls/$n-$op.json\"\n\
         if [ $# -gt 0 ]; then\n\
         printf '%s\\n' \"$@\" > \"$ROOT/calls/$n-$op.argv\"\n\
         else\n\
         : > \"$ROOT/calls/$n-$op.argv\"\n\
         fi\n\
         [ -f \"$ROOT/responses/$op.sleep\" ] && sleep \"$(cat \"$ROOT/responses/$op.sleep\")\"\n\
         [ -f \"$ROOT/responses/$op.exit\" ] && exit \"$(cat \"$ROOT/responses/$op.exit\")\"\n\
         if [ \"$op\" = media ] && [ -d \"$ROOT/media\" ]; then\n\
         out=$(printf '%s' \"$request\" | sed -n 's/.*\"out_dir\":\"\\([^\"]*\\)\".*/\\1/p')\n\
         [ -n \"$out\" ] && cp \"$ROOT/media/\"* \"$out/\"\n\
         fi\n\
         response=\"$ROOT/responses/$op.$n.json\"\n\
         [ -f \"$response\" ] || response=\"$ROOT/responses/$op.json\"\n\
         if [ -f \"$response\" ]; then cat \"$response\"; exit 0; fi\n\
         if [ -f \"$ROOT/keep.json\" ]; then\n\
         printf '%s' \"$request\" | python3 -I \"$ROOT/keep.py\" \"$ROOT/keep.json\"\n\
         exit 0\n\
         fi\n\
         printf '{{\"ok\":false,\"error\":{{\"kind\":\"protocol\",\
         \"message\":\"fake adapter: no response for op %s\"}}}}' \"$op\"\n"
    )
}

/// A typed `KeepNote` fixture builder:
///
/// ```text
/// note("Call dentist").text("…").created("2026-09-27T21:14:03Z")
/// ```
pub(crate) struct NoteBuilder {
    id: String,
    kind: &'static str,
    title: String,
    text: String,
    items: Vec<(String, bool, bool)>,
    pinned: bool,
    archived: bool,
    shared: bool,
    labels: Vec<String>,
    attachments: Vec<serde_json::Value>,
    links: Vec<(String, String)>,
    created: String,
    edited: Option<String>,
    updated: Option<String>,
    url: Option<String>,
}

/// Start a note fixture with `title` and id `note-1`.
pub(crate) fn note(title: &str) -> NoteBuilder {
    NoteBuilder {
        id: "note-1".to_string(),
        kind: "note",
        title: title.to_string(),
        text: String::new(),
        items: Vec::new(),
        pinned: false,
        archived: false,
        shared: false,
        labels: Vec::new(),
        attachments: Vec::new(),
        links: Vec::new(),
        created: "2026-09-27T21:14:03Z".to_string(),
        edited: None,
        updated: None,
        url: None,
    }
}

impl NoteBuilder {
    /// Set the Keep id.
    pub(crate) fn id(mut self, id: &str) -> Self {
        self.id = id.to_string();
        self
    }

    /// Set the free-text body.
    pub(crate) fn text(mut self, text: &str) -> Self {
        self.text = text.to_string();
        self
    }

    /// Set the Keep `created` timestamp.
    pub(crate) fn created(mut self, timestamp: &str) -> Self {
        self.created = timestamp.to_string();
        self
    }

    /// Set the Keep `edited` timestamp (defaults to `created`).
    pub(crate) fn edited(mut self, timestamp: &str) -> Self {
        self.edited = Some(timestamp.to_string());
        self
    }

    /// Set the Keep `updated` timestamp (defaults to `edited`).
    pub(crate) fn updated(mut self, timestamp: &str) -> Self {
        self.updated = Some(timestamp.to_string());
        self
    }

    /// Mark the note pinned.
    pub(crate) fn pinned(mut self) -> Self {
        self.pinned = true;
        self
    }

    /// Mark the note archived.
    pub(crate) fn archived(mut self) -> Self {
        self.archived = true;
        self
    }

    /// Mark the note shared with collaborators.
    pub(crate) fn shared(mut self) -> Self {
        self.shared = true;
        self
    }

    /// Add a Keep label.
    pub(crate) fn label(mut self, label: &str) -> Self {
        self.labels.push(label.to_string());
        self
    }

    /// Turn the note into a list with `(text, checked, indented)` items.
    pub(crate) fn list(mut self, items: Vec<(&str, bool, bool)>) -> Self {
        self.kind = "list";
        self.items = items
            .into_iter()
            .map(|(text, checked, indented)| {
                (text.to_string(), checked, indented)
            })
            .collect();
        self
    }

    /// Add an attachment of `kind` (`image`, `drawing`, or `audio`) with
    /// optional OCR text.
    pub(crate) fn attachment(mut self, kind: &str, ocr: Option<&str>) -> Self {
        self.attachments
            .push(serde_json::json!({"kind": kind, "extracted_text": ocr}));
        self
    }

    /// Add an attachment a pull can fetch: `kind` with Keep id `id`, added
    /// to Keep at `created`, with optional OCR text.
    pub(crate) fn picture(
        mut self,
        kind: &str,
        id: &str,
        created: &str,
        ocr: Option<&str>,
    ) -> Self {
        self.attachments.push(serde_json::json!({
            "kind": kind,
            "extracted_text": ocr,
            "id": id,
            "mimetype": if kind == "audio" { "audio/3gpp" } else { "image/png" },
            "created": created,
        }));
        self
    }

    /// Set the Keep url.
    pub(crate) fn url(mut self, url: &str) -> Self {
        self.url = Some(url.to_string());
        self
    }

    /// Add a shared-link preview (`note.annotations.links` entry).
    pub(crate) fn link(mut self, url: &str, title: &str) -> Self {
        self.links.push((url.to_string(), title.to_string()));
        self
    }

    /// The `KeepContent` object for this note.
    pub(crate) fn content_json(&self) -> serde_json::Value {
        serde_json::json!({
            "title": self.title,
            "text": self.text,
            "items": self.items.iter().map(|(text, checked, indented)| {
                serde_json::json!({
                    "text": text,
                    "checked": checked,
                    "indented": indented,
                })
            }).collect::<Vec<_>>(),
        })
    }

    /// Build the full `KeepNote` JSON object.
    pub(crate) fn build(&self) -> serde_json::Value {
        let edited = self.edited.as_ref().unwrap_or(&self.created);
        serde_json::json!({
            "id": self.id,
            "kind": self.kind,
            "content": self.content_json(),
            "pinned": self.pinned,
            "archived": self.archived,
            "shared": self.shared,
            "labels": self.labels,
            "attachments": self.attachments,
            "links": self.links.iter().map(|(url, title)| {
                serde_json::json!({"url": url, "title": title})
            }).collect::<Vec<_>>(),
            "created": self.created,
            "edited": edited,
            "updated": self.updated.as_ref().unwrap_or(edited),
            "url": self.url,
        })
    }
}

/// A `ping` success response.
pub(crate) fn ping_ok() -> String {
    serde_json::json!({
        "ok": true,
        "protocol": 1,
        "python": "3.12.3",
        "gkeepapi": "0.17.1",
        "gpsoauth": "2.0.0",
    })
    .to_string()
}

/// A `snapshot` success response for `account` with `notes`.
pub(crate) fn snapshot_ok(
    account: &str,
    notes: Vec<serde_json::Value>,
) -> String {
    serde_json::json!({
        "ok": true,
        "account": account,
        "notes": notes,
    })
    .to_string()
}

/// An `archive` success response from `(id, status)` pairs.
pub(crate) fn archive_ok(results: Vec<(&str, &str)>) -> String {
    serde_json::json!({
        "ok": true,
        "results": results.iter().map(|(id, status)| {
            serde_json::json!({"id": id, "status": status})
        }).collect::<Vec<_>>(),
    })
    .to_string()
}

/// An `exchange` success response carrying `token`.
pub(crate) fn exchange_ok(token: &str) -> String {
    serde_json::json!({
        "ok": true,
        "master_token": token,
    })
    .to_string()
}

/// How the status cache names a token that Google refused.
pub(crate) fn token_fingerprint(token: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(token.as_bytes()))[..12].to_string()
}

/// An `ok:false` response with `kind` and `message`.
pub(crate) fn error_response(kind: &str, message: &str) -> String {
    serde_json::json!({
        "ok": false,
        "error": {"kind": kind, "message": message},
    })
    .to_string()
}
