//! `bob gkeep pull` copies Keep pictures into `img/`.
//!
//! Every test uses the fake adapter (`BOB_GKEEP_ADAPTER`), which stages
//! picture files into the `media` request's `out_dir`; no test touches live
//! Google Keep.

mod exec_stub;
mod gkeep_support;

use std::{
    collections::BTreeMap,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Output,
};

use gkeep_support::{
    archive_ok, error_response, note, snapshot_ok, stderr, stdout, FakeAdapter,
    GkeepEnv, TempDir,
};

const ACCOUNT: &str = "bryanbugyi34@gmail.com";
const ADDED: &str = "2026-12-14T16:30:12Z";
const EMBED: &str = "![[img/20261214_163012_keep.png|400]]";
const SAVED: &str = "img/20261214_163012_keep.png";

fn write_token_script(vault: &Path) -> PathBuf {
    let path = vault.join("token.sh");
    exec_stub::write_executable_stub(
        &path,
        "#!/bin/sh\nprintf 'aas_et/test-master-token\\n'\n",
    );
    path
}

fn setup(prefix: &str) -> (GkeepEnv, FakeAdapter, TempDir) {
    let env = GkeepEnv::new(prefix);
    let state = TempDir::new(prefix);
    let token = write_token_script(env.vault());
    let quoted = token.to_string_lossy().replace('\'', "'\\''");
    env.write_config(&format!(
        "gkeep:\n  email: {ACCOUNT}\n  token_command: \"sh '{quoted}'\"\n",
    ));
    fs::write(env.vault().join("gkeep_inbox.md"), "## Tasks\n")
        .expect("write target");
    gkeep_support::init_git(env.vault());
    let fake = FakeAdapter::new(&env, "adapter");
    (env, fake, state)
}

fn run_pull(
    env: &GkeepEnv,
    fake: &FakeAdapter,
    state: &TempDir,
    args: &[&str],
    extra_env: &[(&str, &str)],
) -> Output {
    let mut cmd = env.command();
    fake.install(&mut cmd);
    cmd.env("TZ", "UTC")
        .env("XDG_STATE_HOME", state.path())
        .env("XDG_CACHE_HOME", state.path().join("cache"))
        .arg("gkeep")
        .arg("pull")
        .args(args);
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    cmd.output().expect("run bob gkeep pull")
}

fn report(out: &Output) -> String {
    format!("stdout:\n{}\nstderr:\n{}", stdout(out), stderr(out))
}

fn target(env: &GkeepEnv) -> String {
    fs::read_to_string(env.vault().join("gkeep_inbox.md")).expect("read target")
}

/// A small PNG whose bytes depend on `shade`.
fn png(shade: u8) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(3, 2, image::Rgb([shade, 7, 9]));
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("encode png");
    bytes.into_inner()
}

fn img_files(vault: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(vault.join("img")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Every receipt entry in the import store.
fn receipt_entries(vault: &Path) -> Vec<serde_json::Value> {
    let Ok(entries) = fs::read_dir(vault.join(".bob/gkeep/imports")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
        .flat_map(|entry| {
            let text = fs::read_to_string(entry.path()).expect("read receipt");
            let file: serde_json::Value =
                serde_json::from_str(&text).expect("receipt JSON");
            file["entries"].as_array().cloned().unwrap_or_default()
        })
        .collect()
}

fn origin_events(vault: &Path) -> Vec<serde_json::Value> {
    let Ok(entries) = fs::read_dir(vault.join(".bob/attachments")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "jsonl"))
        .flat_map(|entry| {
            fs::read_to_string(entry.path())
                .expect("read origin journal")
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect::<Vec<serde_json::Value>>()
        })
        .collect()
}

/// Whether `git <args>` succeeds in the vault.
fn git_ok(vault: &Path, args: &[&str]) -> bool {
    gkeep_support::isolate_git(&mut std::process::Command::new("git"))
        .arg("-C")
        .arg(vault)
        .args(args)
        .output()
        .expect("run git")
        .status
        .success()
}

/// Whether `path` is in the vault's last commit.
fn tracked(vault: &Path, path: &str) -> bool {
    git_ok(vault, &["cat-file", "-e", &format!("HEAD:{path}")])
}

/// Every vault file (outside `.git`) and its bytes.
fn vault_bytes(vault: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("list vault dir") {
            let path = entry.expect("dir entry").path();
            if path.file_name().is_some_and(|name| name == ".git") {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).expect("in vault").to_path_buf(),
                    fs::read(&path).expect("read vault file"),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(vault, vault, &mut out);
    out
}

fn media_error(
    note_id: &str,
    attachment_id: &str,
    kind: &str,
    retryable: bool,
) -> serde_json::Value {
    serde_json::json!({
        "note_id": note_id,
        "attachment_id": attachment_id,
        "error": {
            "kind": kind,
            "message": format!("fake {kind}"),
            "retryable": retryable,
        },
    })
}

/// A note with one picture, served by the fake adapter.
fn one_picture_note(fake: &FakeAdapter, bytes: &[u8]) {
    let receipt = note("Receipt")
        .id("note-1")
        .text("Lunch")
        .url("https://keep.google.com/#NOTE/note-1")
        .picture("image", "att-1", ADDED, Some("TOTAL 12.99"))
        .build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![receipt]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    fake.respond_media(vec![
        fake.media_file("note-1", "att-1", "0.part", bytes)
    ]);
}

#[test]
fn pull_copies_pictures_and_drawings_in_keep_order() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-copy");
    let first = png(1);
    let drawing = png(2);
    let slop = note("Use for \"Slop that alters joke\"!")
        .id("note-1")
        .text("https://www.google.com/search?q=slop")
        .url("https://keep.google.com/#NOTE/note-1")
        .picture("image", "att-1", ADDED, Some("SLOP OCR"))
        .picture("audio", "att-2", ADDED, None)
        .picture("drawing", "att-3", "2026-12-14T16:31:00Z", Some("SKETCH"))
        .build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![slop]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    fake.respond_media(vec![
        fake.media_file("note-1", "att-1", "0.part", &first),
        fake.media_file("note-1", "att-3", "1.part", &drawing),
    ]);

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));

    // Only pictures are fetched, in Keep's order.
    let media = fake.only_request("media");
    assert_eq!(
        media["notes"],
        serde_json::json!([{"note_id": "note-1", "attachment_ids": ["att-1", "att-3"]}])
    );

    // Saved bytes and names.
    assert_eq!(
        img_files(env.vault()),
        ["20261214_163012_keep.png", "20261214_163100_keep.png"]
    );
    assert_eq!(fs::read(env.vault().join(SAVED)).unwrap(), first);
    assert_eq!(
        fs::read(env.vault().join("img/20261214_163100_keep.png")).unwrap(),
        drawing
    );

    // One bullet per picture where the 📎 line sits, in Keep's order, then
    // the 📎 line for what stays; copied pictures carry no OCR.
    let text = target(&env);
    let picture = text.find(EMBED).expect("picture embed");
    let sketch = text
        .find("![[img/20261214_163100_keep.png|400]]")
        .expect("drawing embed");
    let audio = text
        .find("📎 1 audio clip stays in Google Keep")
        .expect("audio line");
    assert!(picture < sketch && sketch < audio, "{text}");
    assert!(!text.contains("SLOP OCR"), "{text}");
    assert!(!text.contains("SKETCH"), "{text}");
    assert!(!text.contains("image stays"), "{text}");

    let body = stdout(&out);
    assert!(
        body.contains("written → gkeep_inbox.md · 2 images · archived"),
        "{body}"
    );
    assert!(
        body.contains("ok 1 written · 2 images · 1 archived"),
        "{body}"
    );

    // The receipt lists every attachment, with copies for the pictures.
    let entries = receipt_entries(env.vault());
    assert_eq!(entries.len(), 1, "{entries:?}");
    let listed = entries[0]["attachments"].as_array().expect("attachments");
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert_eq!(listed[0]["id"], "att-1");
    assert_eq!(listed[0]["path"], SAVED);
    assert_eq!(listed[1]["id"], "att-2");
    assert!(listed[1].get("path").is_none(), "{listed:?}");
    assert_eq!(listed[2]["path"], "img/20261214_163100_keep.png");

    // Pictures are committed with the note and the receipt.
    assert_eq!(gkeep_support::git_rev_list_count(env.vault()), 1);
    assert!(tracked(env.vault(), SAVED));
    assert!(tracked(env.vault(), "img/20261214_163100_keep.png"));

    // Origins point back at the Keep note.
    let events = origin_events(env.vault());
    let saved: Vec<&str> = events
        .iter()
        .filter_map(|event| event["saved"].as_str())
        .collect();
    assert_eq!(saved, [SAVED, "img/20261214_163100_keep.png"], "{events:?}");
    assert!(events.iter().all(|event| event["via"] == "gkeep"
        && event["source"] == "https://keep.google.com/#NOTE/note-1"));

    // The archive guard compares attachment ids too.
    let archive = fake.only_request("archive");
    assert_eq!(
        archive["notes"][0]["expect_attachment_ids"],
        serde_json::json!(["att-1", "att-2", "att-3"])
    );
}

#[test]
fn picture_only_note_titles_the_task_and_json_reports_images() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-json");
    let only = note("")
        .id("note-1")
        .picture("image", "att-1", ADDED, None)
        .build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![only]));
    fake.respond("archive", &archive_ok(vec![("note-1", "archived")]));
    fake.respond_media(vec![fake.media_file(
        "note-1",
        "att-1",
        "0.part",
        &png(3),
    )]);

    let out = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    let doc: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("pull JSON");
    let images = &doc["notes"][0]["images"];
    assert_eq!(images[0]["outcome"], "copied", "{doc}");
    assert_eq!(images[0]["kind"], "image");
    assert_eq!(images[0]["path"], SAVED);
    assert_eq!(doc["summary"]["images"]["copied"], 1, "{doc}");
    assert_eq!(doc["summary"]["images"]["failed_retryable"], 0);
    assert!(target(&env).contains(EMBED));
}

#[test]
fn retryable_failure_holds_only_its_own_note_until_the_next_pull() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-held");
    let receipt = note("Receipt")
        .id("note-1")
        .created("2026-12-14T09:00:00Z")
        .picture("image", "att-1", ADDED, None)
        .build();
    let plain = note("Call dentist")
        .id("note-2")
        .created("2026-12-14T10:00:00Z")
        .build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![receipt, plain]));
    fake.respond("archive", &archive_ok(vec![("note-2", "archived")]));
    fake.respond_media(vec![media_error("note-1", "att-1", "network", true)]);

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", report(&out));
    let body = stdout(&out);
    assert!(
        body.contains(
            "! Receipt  image download failed (network) · left in Keep for the next pull"
        ),
        "{body}"
    );
    assert!(!body.contains("verification failed"), "{body}");
    assert!(
        stderr(&out).contains("bob gkeep pull -I"),
        "{}",
        report(&out)
    );
    let text = target(&env);
    assert!(text.contains("Call dentist"), "{text}");
    assert!(!text.contains("Receipt"), "{text}");
    assert!(img_files(env.vault()).is_empty());
    let archive = fake.only_request("archive");
    let ids: Vec<&str> = archive["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["note-2"], "the held note stays in Keep");

    // The next pull imports it once the download works.
    fake.respond(
        "archive",
        &archive_ok(vec![("note-1", "archived"), ("note-2", "archived")]),
    );
    fake.respond_media(vec![fake.media_file(
        "note-1",
        "att-1",
        "0.part",
        &png(4),
    )]);
    let again = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", report(&again));
    let text = target(&env);
    assert_eq!(text.matches("Receipt").count(), 1, "{text}");
    assert!(text.contains(EMBED), "{text}");
    assert_eq!(text.matches("Call dentist").count(), 1, "{text}");
}

#[test]
fn every_note_held_writes_nothing_and_needs_no_target() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-all-held");
    fs::remove_file(env.vault().join("gkeep_inbox.md")).expect("drop target");
    let receipt = note("Receipt")
        .id("note-1")
        .picture("image", "att-1", ADDED, None)
        .build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![receipt]));
    fake.respond_media(vec![media_error(
        "note-1",
        "att-1",
        "rate_limit",
        true,
    )]);
    let before = vault_bytes(env.vault());

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", report(&out));
    assert!(!stderr(&out).contains("does not exist"), "{}", report(&out));
    assert!(stdout(&out).contains("(rate_limit)"), "{}", report(&out));
    assert_eq!(vault_bytes(env.vault()), before, "nothing written");
    assert_eq!(fake.op_count("archive"), 0);
    assert!(
        !git_ok(env.vault(), &["rev-parse", "-q", "--verify", "HEAD"]),
        "no commit"
    );

    // An adapter crash holds the note the same way.
    fake.set_exit("media", 3);
    let crashed = run_pull(&env, &fake, &state, &["-q"], &[]);
    assert_eq!(crashed.status.code(), Some(1), "{}", report(&crashed));
    assert!(stdout(&crashed).is_empty(), "{}", report(&crashed));
    assert!(
        stderr(&crashed).contains("left in Keep for the next pull"),
        "{}",
        report(&crashed)
    );
    assert_eq!(vault_bytes(env.vault()), before, "nothing written");
}

#[test]
fn permanent_failures_write_the_task_with_a_warning_and_archive() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-permanent");
    let gone = note("Gone")
        .id("note-1")
        .created("2026-12-14T09:00:00Z")
        .picture("image", "att-1", ADDED, Some("FADED"))
        .build();
    let garbage = note("Garbage")
        .id("note-2")
        .created("2026-12-14T10:00:00Z")
        .picture("image", "att-2", ADDED, None)
        .build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![gone, garbage]));
    fake.respond(
        "archive",
        &archive_ok(vec![("note-1", "archived"), ("note-2", "archived")]),
    );
    fake.respond_media(vec![
        media_error("note-1", "att-1", "gone", false),
        fake.media_file("note-2", "att-2", "0.part", b"not a picture at all"),
    ]);

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    let text = target(&env);
    assert!(
        text.contains("⚠️ 1 image stays in Google Keep (gone): fake gone"),
        "{text}"
    );
    // OCR still sits under a picture that was not copied.
    assert!(text.contains("FADED"), "{text}");
    assert!(
        text.contains("⚠️ 1 image stays in Google Keep (not_an_image)"),
        "{text}"
    );
    assert!(img_files(env.vault()).is_empty());
    assert_eq!(
        fake.only_request("archive")["notes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let body = stdout(&out);
    assert!(
        body.contains(
            "written → gkeep_inbox.md · ⚠️ 1 image stays in Google Keep (gone) · archived"
        ),
        "{body}"
    );
    // A refused picture is still settled, so the note is not revised later.
    let entries = receipt_entries(env.vault());
    assert!(entries
        .iter()
        .all(|entry| entry["attachments"][0]["path"].is_null()));
    let again = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", report(&again));
    assert_eq!(target(&env).matches("Gone").count(), 1);
}

#[test]
fn name_clash_gets_a_suffix_and_identical_bytes_are_reused() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-clash");
    let picture = png(5);
    fs::create_dir_all(env.vault().join("img")).unwrap();
    fs::write(env.vault().join(SAVED), png(6)).unwrap();
    one_picture_note(&fake, &picture);

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    let names = img_files(env.vault());
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(fs::read(env.vault().join(SAVED)).unwrap(), png(6));
    let copy = names
        .iter()
        .find(|name| name.as_str() != "20261214_163012_keep.png")
        .unwrap();
    assert!(copy.starts_with("20261214_163012_keep"), "{copy}");
    assert_eq!(
        fs::read(env.vault().join("img").join(copy)).unwrap(),
        picture
    );
    assert!(target(&env).contains(&format!("![[img/{copy}|400]]")));

    // Identical bytes already in the vault are reused, not copied again.
    let (env, fake, state) = setup("bob-cli-gkeep-images-reuse");
    fs::create_dir_all(env.vault().join("img")).unwrap();
    fs::write(env.vault().join(SAVED), &picture).unwrap();
    one_picture_note(&fake, &picture);
    let out = run_pull(&env, &fake, &state, &["-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    assert_eq!(img_files(env.vault()), ["20261214_163012_keep.png"]);
    let doc: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(doc["notes"][0]["images"][0]["outcome"], "reused", "{doc}");
    assert!(target(&env).contains(EMBED));
}

#[test]
fn dry_run_previews_the_embed_and_leaves_the_vault_byte_identical() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-dry");
    one_picture_note(&fake, &png(7));
    let before = vault_bytes(env.vault());

    let out = run_pull(&env, &fake, &state, &["-d"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    let body = stdout(&out);
    assert!(
        body.contains("would write → gkeep_inbox.md · 1 image · would archive"),
        "{body}"
    );
    assert!(body.contains(EMBED), "{body}");
    assert_eq!(fake.op_count("media"), 1);
    assert_eq!(fake.op_count("archive"), 0);
    assert_eq!(vault_bytes(env.vault()), before);

    // The preview matches what the real pull writes.
    let real = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(real.status.code(), Some(0), "{}", report(&real));
    assert!(target(&env).contains(EMBED));

    // A failing download fails the preview, still without writing.
    let (env, fake, state) = setup("bob-cli-gkeep-images-dry-held");
    one_picture_note(&fake, &png(7));
    fake.respond_media(vec![media_error("note-1", "att-1", "timeout", true)]);
    let before = vault_bytes(env.vault());
    let out = run_pull(&env, &fake, &state, &["-d", "-f", "json"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", report(&out));
    let doc: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(doc["ok"], false, "{doc}");
    assert_eq!(doc["notes"][0]["images"][0]["outcome"], "failed_retryable");
    assert_eq!(vault_bytes(env.vault()), before);
}

#[test]
fn no_images_keeps_the_paperclip_line_and_never_calls_media() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-off");
    one_picture_note(&fake, &png(8));

    let out = run_pull(&env, &fake, &state, &["-I"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    assert_eq!(fake.op_count("media"), 0);
    let text = target(&env);
    assert!(text.contains("📎 1 image stays in Google Keep"), "{text}");
    assert!(text.contains("TOTAL 12.99"), "{text}");
    assert!(img_files(env.vault()).is_empty());

    // The note's attachments are settled, so it is not revised later.
    let again = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", report(&again));
    assert_eq!(fake.op_count("media"), 0);
    assert_eq!(target(&env).matches("Receipt").count(), 1);
}

#[test]
fn picture_added_after_import_writes_a_revision() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-revised");
    let bare = note("Receipt").id("note-1").text("Lunch").build();
    fake.respond("snapshot", &snapshot_ok(ACCOUNT, vec![bare]));
    fake.respond("archive", &archive_ok(vec![("note-1", "changed")]));
    let first = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(first.status.code(), Some(1), "{}", report(&first));

    // Same text, one new picture: not pending, so it is not archived unseen.
    one_picture_note(&fake, &png(9));
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    let text = target(&env);
    assert_eq!(text.matches("Receipt").count(), 2, "{text}");
    assert!(text.contains(EMBED), "{text}");
}

#[test]
fn prepare_crash_leaves_no_stray_pictures() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-crash-prepare");
    one_picture_note(&fake, &png(10));
    let crashed = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_GKEEP_TEST_FAIL_AFTER_PREPARE", "1")],
    );
    assert_ne!(crashed.status.code(), Some(0), "{}", report(&crashed));
    assert!(
        img_files(env.vault()).is_empty(),
        "{:?}",
        img_files(env.vault())
    );
    assert!(!target(&env).contains("Receipt"));

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    assert_eq!(target(&env).matches(EMBED).count(), 1);
    assert_eq!(img_files(env.vault()), ["20261214_163012_keep.png"]);
}

/// A note that could not be written leaves no picture behind, but it never
/// takes one that another destination's note links.
#[test]
fn a_failed_destination_keeps_only_the_pictures_others_link() {
    for other_note in [false, true] {
        let (env, fake, state) = setup("bob-cli-gkeep-images-failed-dest");
        fs::write(
            env.vault().join("dev.md"),
            "---\ntype: \"[[area]]\"\n---\n## Tasks\n",
        )
        .expect("write dev");
        let bytes = png(13);
        let with_picture = |id: &str, title: &str| {
            note(title)
                .id(id)
                .picture("image", "att-1", ADDED, None)
                .build()
        };
        let mut notes = vec![with_picture("note-1", "Rack photo #+dev")];
        let mut files =
            vec![fake.media_file("note-1", "att-1", "0.part", &bytes)];
        if other_note {
            notes.push(with_picture("note-2", "Same photo"));
            files.push(fake.media_file("note-2", "att-1", "1.part", &bytes));
        }
        fake.respond("snapshot", &snapshot_ok(ACCOUNT, notes));
        fake.respond("archive", &archive_ok(vec![("note-2", "archived")]));
        fake.respond_media(files);

        let out = run_pull(
            &env,
            &fake,
            &state,
            &[],
            &[("BOB_GKEEP_TEST_FAIL_AFTER_PREPARE", "dev.md")],
        );
        assert_eq!(out.status.code(), Some(1), "{}", report(&out));
        let expected: &[&str] = if other_note {
            &["20261214_163012_keep.png"]
        } else {
            &[]
        };
        assert_eq!(img_files(env.vault()), expected, "{}", report(&out));
        assert_eq!(target(&env).contains(EMBED), other_note);
    }
}

#[test]
fn crashes_after_install_recover_with_pictures_committed_once() {
    for fault in [
        "BOB_GKEEP_TEST_FAIL_AFTER_TARGET",
        "BOB_GKEEP_TEST_FAIL_AFTER_VERIFY",
        "BOB_GKEEP_TEST_FAIL_AFTER_RECEIPT",
    ] {
        let (env, fake, state) = setup("bob-cli-gkeep-images-crash");
        let bytes = png(11);
        one_picture_note(&fake, &bytes);
        let crashed = run_pull(&env, &fake, &state, &[], &[(fault, "1")]);
        assert_ne!(
            crashed.status.code(),
            Some(0),
            "{fault}: {}",
            report(&crashed)
        );
        assert_eq!(
            fs::read(env.vault().join(SAVED)).unwrap(),
            bytes,
            "{fault}"
        );

        let out = run_pull(&env, &fake, &state, &[], &[]);
        assert_eq!(out.status.code(), Some(0), "{fault}: {}", report(&out));
        let text = target(&env);
        assert_eq!(text.matches("Receipt").count(), 1, "{fault}: {text}");
        assert_eq!(text.matches(EMBED).count(), 1, "{fault}: {text}");
        assert!(tracked(env.vault(), SAVED), "{fault}: picture committed");
        let entries = receipt_entries(env.vault());
        assert_eq!(entries.len(), 1, "{fault}: {entries:?}");
        assert_eq!(entries[0]["state"], "verified", "{fault}");
        assert_eq!(entries[0]["attachments"][0]["path"], SAVED, "{fault}");
        let events = origin_events(env.vault());
        assert_eq!(events.len(), 1, "{fault}: {events:?}");
    }
}

#[test]
fn picture_missing_at_recovery_is_imported_again() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-lost");
    one_picture_note(&fake, &png(12));
    let crashed = run_pull(
        &env,
        &fake,
        &state,
        &[],
        &[("BOB_GKEEP_TEST_FAIL_AFTER_TARGET", "1")],
    );
    assert_ne!(crashed.status.code(), Some(0), "{}", report(&crashed));
    fs::remove_file(env.vault().join(SAVED)).expect("lose the picture");

    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", report(&out));
    // The recovered task stays; a revision brings the picture back.
    let text = target(&env);
    assert_eq!(text.matches("Receipt").count(), 2, "{text}");
    assert!(env.vault().join(SAVED).is_file());
    assert!(tracked(env.vault(), SAVED));
    let again = run_pull(&env, &fake, &state, &[], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", report(&again));
    assert_eq!(target(&env).matches("Receipt").count(), 2);
}

#[test]
fn snapshot_errors_still_report_as_before() {
    let (env, fake, state) = setup("bob-cli-gkeep-images-auth");
    fake.respond("snapshot", &error_response("auth", "token revoked"));
    let out = run_pull(&env, &fake, &state, &[], &[]);
    assert_ne!(out.status.code(), Some(0), "{}", report(&out));
    assert_eq!(fake.op_count("media"), 0);
}
