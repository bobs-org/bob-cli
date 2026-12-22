use std::{ffi::OsStr, sync::Barrier};

use chrono::TimeZone;
use tempfile::TempDir;

use super::*;
use crate::native::{
    capture_clip::{
        history::HistoryEntry, plan_history_with_reservations,
        plan_with_reservations, ClipOutput,
    },
    env::TestEnvGuard,
};

/// Private temporary state, a vault, and somewhere for source files.
struct Fixture {
    root: TempDir,
    store: ClipPinStore,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temporary state");
        fs::create_dir(root.path().join("vault")).expect("vault");
        let store = ClipPinStore::at(&root.path().join("state/clips"));
        Self { root, store }
    }

    fn vault(&self) -> PathBuf {
        self.root.path().join("vault")
    }

    /// Write one source file and return the text a copied path gives.
    fn source(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.root.path().join(name);
        fs::write(&path, bytes).expect("source file");
        path.display().to_string()
    }

    fn save(&self, contents: PinContents, now: DateTime<Utc>) -> ClipPin {
        self.store.save(contents, now, "").expect("save clip")
    }

    fn save_text(&self, text: &str, now: DateTime<Utc>) -> ClipPin {
        self.save(current(text), now)
    }

    /// Every file in the store but its lock, sorted.
    fn files(&self) -> Vec<String> {
        let mut names = fs::read_dir(&self.store.directory)
            .expect("store")
            .map(|entry| entry.expect("entry").file_name())
            .map(|name| name.into_string().expect("UTF-8 name"))
            .filter(|name| name != LOCK_FILE)
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    fn plan(
        &self,
        pin: &ClipPin,
        as_file: bool,
    ) -> Result<ClipPlan, ClipPinError> {
        plan_pin_with_reservations(
            &self.vault(),
            pin,
            as_file,
            capture_time(),
            "\t",
            ClipRowStyle::NewAnchor,
            &mut ClipReservations::default(),
        )
    }
}

fn start() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 22, 19, 2, 0)
        .single()
        .expect("fixed clock")
}

fn days(count: i64) -> TimeDelta {
    TimeDelta::days(count)
}

fn capture_time() -> NaiveDateTime {
    start().naive_utc()
}

fn current(text: &str) -> PinContents {
    PinContents::of_current(text, false).expect("pin contents")
}

fn agreed(values: &[&str]) -> AgreedClipboardHistory {
    AgreedClipboardHistory {
        values: values.iter().map(|value| value.to_string()).collect(),
        provider: "alfred",
        entries: values
            .iter()
            .map(|value| {
                HistoryEntry::text(
                    value.to_string(),
                    Some(SystemTime::UNIX_EPOCH + Duration::from_millis(1_500)),
                    Some("Safari".to_string()),
                )
            })
            .collect(),
    }
}

fn pin_json(pin: &ClipPin, store: &ClipPinStore) -> serde_json::Value {
    let bytes = fs::read(store.path(&pin.name)).expect("pin file");
    serde_json::from_slice(&bytes).expect("pin JSON")
}

#[test]
fn names_parse_only_in_their_exact_shape() {
    for name in ["text-0123456789abcdef", "clips-7f3a9c124028b51e"] {
        assert_eq!(
            ClipPinName::parse(name).expect(name).to_string(),
            name.to_string()
        );
    }
    for name in [
        "",
        "text",
        "text-",
        "text-0123456789abcde",
        "text-0123456789abcdef0",
        "text-0123456789ABCDEF",
        "text-0123456789abcdeg",
        "Text-0123456789abcdef",
        "audio-0123456789abcdef",
        "../text-0123456789abcdef",
        "text-../../../../etc/x",
        "text-0123456789abcdef!",
    ] {
        assert_eq!(ClipPinName::parse(name), None, "{name}");
    }
}

#[test]
fn the_store_opens_in_bob_state_without_touching_it() {
    let root = tempfile::tempdir().expect("temporary state");
    let _env =
        TestEnvGuard::set(&[("XDG_STATE_HOME", Some(root.path().as_os_str()))]);
    let store = ClipPinStore::open();
    assert_eq!(store.directory, root.path().join("bob-cli/capture/clips"));
    let name = ClipPinName::parse("text-0123456789abcdef").expect("name");
    assert_eq!(store.load(&name), Err(ClipPinError::Missing));
    assert_eq!(fs::read_dir(root.path()).expect("state").count(), 0);
}

#[cfg(unix)]
#[test]
fn a_saved_clip_is_private_and_reads_back_whole() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let directory = &fixture.store.directory;
    let mode = |path: &Path| {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    };
    // A folder someone loosened is tightened again.
    fs::create_dir_all(directory).expect("store folder");
    fs::set_permissions(directory, fs::Permissions::from_mode(0o755))
        .expect("loosen");

    let pin = fixture.save_text("my secret note", start());
    assert!(pin.name.as_str().starts_with("text-"), "{}", pin.name);
    assert_eq!(fixture.files(), [format!("{}.json", pin.name)]);
    assert_eq!(mode(directory), 0o700);
    assert_eq!(mode(&fixture.store.path(&pin.name)), 0o600);
    assert_eq!(mode(&directory.join(LOCK_FILE)), 0o600);
    assert_eq!(fixture.store.load(&pin.name), Ok(pin.clone()));
    assert_eq!((pin.created_at, pin.pinned_at), (start(), start()));
    // Errors name the pin's state, never its text.
    for error in [ClipPinError::Damaged, ClipPinError::NameTaken(pin.name)] {
        assert!(!error.to_string().contains("secret"));
    }
}

#[test]
fn kinds_say_what_a_clip_holds() {
    let fixture = Fixture::new();
    let png = fixture.source("a.png", b"png");
    let jpg = fixture.source("b.jpg", b"jpg");
    let mp4 = fixture.source("c.mp4", b"mp4");
    let pdf = fixture.source("d.pdf", b"pdf");
    for (text, as_file, kind) in [
        ("plain".to_string(), false, "text"),
        (png.clone(), false, "image"),
        (format!("{png}\n{jpg}"), false, "image"),
        (mp4.clone(), false, "video"),
        (pdf, false, "file"),
        (format!("{png}\n{mp4}"), false, "file"),
        (png.clone(), true, "text"),
    ] {
        let contents =
            PinContents::of_current(&text, as_file).expect("contents");
        assert_eq!(contents.kind().as_str(), kind, "{text} {as_file}");
    }
    let counted = PinContents::of_history(&agreed(&[&png, "text"]), false)
        .expect("counted");
    assert_eq!(counted.kind(), PinKind::Clips);
}

#[test]
fn the_file_records_values_shapes_sources_and_provenance() {
    let fixture = Fixture::new();
    let png = fixture.source("shot.png", b"pixels");
    let contents = PinContents::of_history(
        &agreed(&["- a\n- b", &png, "one\ntwo"]),
        false,
    )
    .expect("contents");
    let pin = fixture.save(contents, start());
    let json = pin_json(&pin, &fixture.store);
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["created_at"], "2026-12-22T19:02:00Z");
    assert!(json["sha256"]
        .as_str()
        .expect("digest")
        .starts_with(&pin.name.as_str()["clips-".len()..]));
    assert_eq!(
        json["clip"],
        serde_json::json!({
            "as_file": false,
            "values": [
                {"text": "- a\n- b", "shape": "list"},
                {
                    "text": png,
                    "shape": "attachments",
                    "attachments": [{
                        "path": png,
                        "size_bytes": 6,
                        "sha256": sha256_hex(b"pixels"),
                    }],
                },
                {"text": "one\ntwo", "shape": "lines"},
            ],
            "history": {
                "provider": "alfred",
                "entries": vec![
                    serde_json::json!({
                        "at": "1970-01-01T00:00:01.500Z",
                        "app": "Safari",
                    });
                    3
                ],
            },
        })
    );
}

#[test]
fn one_bad_value_refuses_the_whole_clip() {
    let fixture = Fixture::new();
    let gone = fixture.root.path().join("gone.png").display().to_string();
    let error = PinContents::of_current(&gone, false).expect_err("missing");
    assert!(error.to_string().contains("write `%c!*`"), "{error}");
    let error = PinContents::of_history(&agreed(&["fine", &gone]), false)
        .expect_err("missing entry");
    assert!(
        error.to_string().starts_with("clipboard history entry 2: "),
        "{error}"
    );
    assert!(error.to_string().contains("write `%c2!*`"), "{error}");
    // `!` keeps the path as text and never looks for it.
    PinContents::of_current(&gone, true).expect("path as text");
}

#[test]
fn every_size_is_checked_before_any_file_is_hashed() {
    let fixture = Fixture::new();
    let limits = AttachmentLimits {
        warning_bytes: 50,
        limit_bytes: 95,
    };
    // Hashing the first file would fail, so reaching the second one's size
    // shows that no hashing had started.
    let first = fixture.source("first.png", b"small");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&first, fs::Permissions::from_mode(0o000))
            .expect("unreadable source");
    }
    let large = fixture.source("large.mp4", &[0; 95]);
    let error = PinContents::take(&[&first, &large], false, None, limits)
        .expect_err("limit-sized file");
    assert_eq!(error.capture_code(), Some("attachment_too_large"));
    assert!(error.to_string().contains("large.mp4"), "{error}");

    let near = fixture.source("near.mp4", &[0; 94]);
    PinContents::take(&[&near], false, None, limits).expect("under the limit");
}

#[test]
fn an_identical_clip_renews_its_one_pin() {
    let fixture = Fixture::new();
    let first = fixture.save_text("same", start());
    let bytes = fs::read(fixture.store.path(&first.name)).expect("pin");
    let again = fixture.save_text("same", start() + days(20));
    assert_eq!(again.name, first.name);
    assert_eq!(again.created_at, start());
    assert_eq!(again.pinned_at, start() + days(20));
    assert_eq!(fixture.store.load(&first.name), Ok(again.clone()));
    assert_eq!(
        fs::read(fixture.store.path(&first.name)).expect("pin"),
        bytes
    );
    // A clock that went back never shortens the time left.
    assert_eq!(fixture.save_text("same", start()), again);

    // Retention counts from the renewal.
    fixture.save_text("later", start() + days(50));
    assert_eq!(fixture.files().len(), 2);
    fixture.save_text("later", start() + days(51));
    assert_eq!(fixture.store.load(&first.name), Err(ClipPinError::Missing));
}

#[test]
fn a_clip_filed_differently_gets_its_own_name() {
    let fixture = Fixture::new();
    let as_file = PinContents::of_current("same", true).expect("as file");
    assert_ne!(
        fixture.save_text("same", start()).name,
        fixture.save(as_file, start()).name
    );
    let shot = fixture.source("shot.png", b"before");
    let before = fixture.save_text(&shot, start());
    fixture.source("shot.png", b"after!");
    let after = fixture.save_text(&shot, start());
    assert_ne!(before.name, after.name);
}

#[test]
fn a_name_held_by_another_clip_is_refused() {
    let fixture = Fixture::new();
    let pin = fixture.save_text("first", start());
    // Two clips sharing 16 digits cannot be made to order, so compare one
    // against a digest that differs only past the name.
    let mut other = pin.sha256.clone();
    let last = if other.ends_with('0') { "1" } else { "0" };
    other.replace_range(63.., last);
    assert_eq!(
        reusable(Ok(pin.clone()), &other),
        Err(ClipPinError::NameTaken(pin.name.clone()))
    );
    assert_eq!(
        reusable(Ok(pin.clone()), &pin.sha256),
        Ok(Some(pin.clone()))
    );
}

#[test]
fn damaged_files_are_refused_until_the_clip_is_saved_again() {
    let fixture = Fixture::new();
    let pin = fixture.save_text("the clip", start());
    let path = fixture.store.path(&pin.name);
    let good = fs::read_to_string(&path).expect("pin");
    let mut other_digest = pin_json(&pin, &fixture.store);
    other_digest["sha256"] = serde_json::json!("0".repeat(64));
    for damaged in [
        String::new(),
        good[..good.len() / 2].to_string(),
        "[]".to_string(),
        good.replace("the clip", "the clap"),
        good.replace("inline", "lines"),
        good.replace("\"schema_version\": 1", "\"schema_version\": 0"),
        good.replace("schema_version", "version"),
        good.replace("2026-12-22T19:02:00Z", "yesterday"),
        other_digest.to_string(),
    ] {
        assert_ne!(damaged, good);
        fs::write(&path, &damaged).expect("damage");
        assert_eq!(
            fixture.store.load(&pin.name),
            Err(ClipPinError::Damaged),
            "{damaged}"
        );
        fixture.save_text("the clip", start());
        assert_eq!(fs::read_to_string(&path).expect("pin"), good);
    }

    // A sound file under another pin's name is not that pin.
    let copy = ClipPinName::parse("text-0123456789abcdef").expect("name");
    fs::copy(&path, fixture.store.path(&copy)).expect("copy");
    assert_eq!(fixture.store.load(&copy), Err(ClipPinError::Damaged));
}

#[test]
fn a_newer_schema_is_refused_and_never_replaced_or_removed() {
    let fixture = Fixture::new();
    let pin = fixture.save_text("the clip", start());
    let path = fixture.store.path(&pin.name);
    let newer = r#"{"schema_version": 2, "body": "reshaped"}"#;
    fs::write(&path, newer).expect("newer pin");
    let refused = ClipPinError::NewerSchema(2);
    assert_eq!(fixture.store.load(&pin.name), Err(refused.clone()));
    assert_eq!(
        fixture.store.save(current("the clip"), start(), ""),
        Err(refused)
    );
    age(&path, start());
    fixture.save_text("another", start() + days(90));
    assert_eq!(fs::read_to_string(&path).expect("newer pin"), newer);
}

#[test]
fn an_interrupted_write_leaves_no_pin_behind() {
    let fixture = Fixture::new();
    let kept = fixture.save_text("kept", start());
    let failed = fixture.store.save_with(
        current("lost"),
        start() + days(90),
        "",
        LOCK_TIMEOUT,
        || Err(io::Error::from(io::ErrorKind::StorageFull)),
    );
    assert!(matches!(failed, Err(ClipPinError::Io(_))), "{failed:?}");
    // A failed save does not even expire old pins.
    assert_eq!(fixture.files(), [format!("{}.json", kept.name)]);

    // A process killed mid-write leaves its temporary file; the next save
    // clears it.
    let orphan = fixture.store.directory.join(".pin-Ab12Cd");
    fs::write(orphan, "{\"schema_ver").expect("orphan");
    fixture.save_text("kept", start());
    assert_eq!(fixture.files(), [format!("{}.json", kept.name)]);
}

#[test]
fn a_held_lock_reports_busy_and_writes_nothing() {
    let fixture = Fixture::new();
    let held = fixture.store.lock(LOCK_TIMEOUT).expect("lock");
    let busy = fixture.store.save_with(
        current("waiting"),
        start(),
        "",
        Duration::ZERO,
        || Ok(()),
    );
    assert!(matches!(busy, Err(ClipPinError::Busy(_))), "{busy:?}");
    assert!(fixture.files().is_empty());
    drop(held);
    fixture.save_text("waiting", start());
}

#[test]
fn concurrent_saves_all_land_whole() {
    let fixture = Fixture::new();
    let threads = 12;
    let barrier = Barrier::new(threads);
    std::thread::scope(|scope| {
        for index in 0..threads {
            let (store, barrier) = (&fixture.store, &barrier);
            scope.spawn(move || {
                barrier.wait();
                for text in ["shared".to_string(), format!("own {index}")] {
                    let pin = store
                        .save(current(&text), start(), "")
                        .expect("concurrent save");
                    assert_eq!(store.load(&pin.name), Ok(pin));
                }
            });
        }
    });
    assert_eq!(fixture.files().len(), threads + 1);
}

/// Set a pin's file time, as if it was last saved at `at`.
fn age(path: &Path, at: DateTime<Utc>) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(at.into()))
        .expect("set file time");
}

#[test]
fn recent_pins_are_never_removed_by_count() {
    let fixture = Fixture::new();
    for index in 0..201 {
        fixture.save_text(&format!("clip {index}"), start());
    }
    assert_eq!(fixture.files().len(), 201);
    // Exactly 30 days is still kept; a second more is not.
    fixture.save_text("day 30", start() + days(30));
    assert_eq!(fixture.files().len(), 202);
    fixture.save_text("day 30", start() + days(30) + TimeDelta::seconds(1));
    assert_eq!(fixture.files().len(), 1);
}

#[test]
fn aging_spares_the_draft_and_files_bob_does_not_know() {
    let fixture = Fixture::new();
    let named = fixture.save_text("named", start());
    let forced = fixture.save(
        PinContents::of_current("forced", true).expect("as file"),
        start(),
    );
    let unnamed = fixture.save_text("unnamed", start());
    let stranger = fixture.store.directory.join("notes.json");
    fs::write(&stranger, "mine").expect("unrelated file");
    age(&stranger, start());

    let draft = format!(
        "Fix footer @dev %c:{}\n- see %c:{}!",
        named.name, forced.name
    );
    let added = fixture
        .store
        .save(current("added"), start() + days(400), &draft)
        .expect("save");
    let mut expected = [&named, &forced, &added]
        .map(|pin| format!("{}.json", pin.name))
        .to_vec();
    expected.push("notes.json".to_string());
    expected.sort();
    assert_eq!(fixture.files(), expected);
    assert_eq!(
        fixture.store.load(&unnamed.name),
        Err(ClipPinError::Missing)
    );
}

/// What a plan would write, for comparing two plans.
fn written(plan: &ClipPlan) -> Vec<(PathBuf, u64, String, bool)> {
    plan.files
        .iter()
        .map(|file| {
            (
                file.destination.clone(),
                file.size,
                file.sha256.clone(),
                file.reused,
            )
        })
        .collect()
}

/// A pinned plan's output without the one field its live clip lacks.
fn unpinned(plan: &ClipPlan, pin: &ClipPin) -> ClipOutput {
    let mut output = plan.output.clone();
    let source = output.pinned.take().expect("pinned output");
    assert_eq!(source.name, pin.name.as_str());
    assert_eq!(
        source.at,
        pin.pinned_at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
    );
    output
}

#[test]
fn a_pin_plans_exactly_what_its_live_clip_would() {
    let fixture = Fixture::new();
    let vault = fixture.vault();
    let png = fixture.source("shot.png", b"pixels");
    let pdf = fixture.source("paper.pdf", b"pages");
    let both = format!("{png}\n{pdf}");
    let long = "x".repeat(1_001);
    let texts = [
        "[ ] one line",
        "**Title**",
        "one\ntwo",
        "- a\n* [ ] b",
        "# Heading\n\nbody",
        "  PID TTY\n 1234 pts/0",
        &long,
        &png,
        &both,
        "/usr",
    ];
    for style in [ClipRowStyle::NewAnchor, ClipRowStyle::ParentLine] {
        for as_file in [false, true] {
            for text in texts {
                let live = plan_with_reservations(
                    &vault,
                    text,
                    capture_time(),
                    "\t",
                    style,
                    as_file,
                    &mut ClipReservations::default(),
                )
                .expect("live plan");
                let contents =
                    PinContents::of_current(text, as_file).expect("contents");
                let pin = fixture.save(contents, start() - days(3));
                let pinned = plan_pin_with_reservations(
                    &vault,
                    &fixture.store.load(&pin.name).expect("load"),
                    as_file,
                    capture_time(),
                    "\t",
                    style,
                    &mut ClipReservations::default(),
                )
                .expect("pinned plan");
                assert_eq!(
                    unpinned(&pinned, &pin),
                    live.output,
                    "{text} {as_file}"
                );
                assert_eq!(written(&pinned), written(&live));
            }

            let mut history = agreed(&texts[..9]);
            // Ages count from the moment of planning; clamp them to zero.
            for entry in &mut history.entries {
                entry.at = Some(SystemTime::now() + Duration::from_secs(3_600));
            }
            history.entries[1].at = None;
            let live = plan_history_with_reservations(
                &vault,
                &history,
                capture_time(),
                "\t",
                style,
                as_file,
                &mut ClipReservations::default(),
            )
            .expect("live history");
            let contents =
                PinContents::of_history(&history, as_file).expect("contents");
            let pin = fixture.save(contents, start());
            let pinned = plan_pin_with_reservations(
                &vault,
                &fixture.store.load(&pin.name).expect("load"),
                as_file,
                capture_time(),
                "\t",
                style,
                &mut ClipReservations::default(),
            )
            .expect("pinned history");
            assert_eq!(unpinned(&pinned, &pin), live.output);
            assert_eq!(written(&pinned), written(&live));
        }
    }
    assert_eq!(fs::read_dir(vault).expect("vault").count(), 0);
}

#[test]
fn an_attachment_must_still_be_the_saved_one() {
    let fixture = Fixture::new();
    let text = fixture.source("shot.png", b"before");
    let path = Path::new(&text);
    let pin = fixture.save_text(&text, start());
    let refusal = || {
        let error = fixture.plan(&pin, false).expect_err("changed source");
        assert!(matches!(error, ClipPinError::Changed(_)), "{error:?}");
        assert!(error.to_string().contains("shot.png"), "{error}");
        error.to_string()
    };
    fixture.plan(&pin, false).expect("untouched");

    // A new screenshot over the old one, byte for byte as long.
    fs::write(path, b"after!").expect("replace");
    assert!(refusal().contains("changed"));
    fs::write(path, b"longer than before").expect("replace");
    assert!(refusal().contains("changed"));
    fs::remove_file(path).expect("remove");
    assert!(refusal().contains("moved"));
    // The same bytes back at the same path are the same clip.
    fs::write(path, b"before").expect("restore");
    let plan = fixture.plan(&pin, false).expect("restored");
    // A change after planning is still caught when the capture saves.
    fs::write(path, b"after!").expect("replace");
    assert!(plan.save().expect_err("late change").contains("changed"));
}

#[test]
fn a_clip_now_filed_differently_is_refused() {
    let fixture = Fixture::new();
    // A copied folder is text; a file at that path would be attached.
    let folder = fixture.root.path().join("report");
    fs::create_dir(&folder).expect("folder");
    let text = folder.display().to_string();
    let pin = fixture.save_text(&text, start());
    let forced = fixture.save(
        PinContents::of_current(&text, true).expect("as file"),
        start(),
    );
    fixture.plan(&pin, false).expect("still a folder");
    fs::remove_dir(&folder).expect("remove folder");
    fs::write(&folder, "now a file").expect("file");
    let error = fixture.plan(&pin, false).expect_err("reclassified");
    assert!(matches!(error, ClipPinError::Changed(_)), "{error:?}");
    // `!` never looked at the path, so nothing about it can change.
    fixture.plan(&forced, true).expect("text stays text");
}

#[test]
fn the_file_mark_must_match_the_saved_clip() {
    let fixture = Fixture::new();
    let plain = fixture.save_text("text", start());
    let forced = fixture.save(
        PinContents::of_current("text", true).expect("as file"),
        start(),
    );
    for (pin, saved_as_file) in [(&plain, false), (&forced, true)] {
        fixture.plan(pin, saved_as_file).expect("matching mark");
        assert_eq!(
            fixture.plan(pin, !saved_as_file).expect_err("wrong mark"),
            ClipPinError::FileMark { saved_as_file }
        );
    }
}

#[test]
fn a_vault_refusal_keeps_its_own_code() {
    let fixture = Fixture::new();
    let vault = fixture.vault();
    let home = fixture.root.path().join("home");
    fs::create_dir(&home).expect("home");
    let _env = TestEnvGuard::set(&[
        ("HOME", Some(home.as_os_str())),
        ("GIT_CONFIG_NOSYSTEM", Some(OsStr::new("1"))),
    ]);
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(&vault)
        .args(["init", "--quiet"])
        .env("HOME", &home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git init");
    assert!(status.success());
    fs::write(vault.join(".gitignore"), "*.heic\n").expect("gitignore");
    let photo = fixture.source("photo.heic", b"heic");
    let pin = fixture.save_text(&photo, start());
    let error = fixture.plan(&pin, false).expect_err("ignored destination");
    let ClipPinError::Plan(error) = error else {
        panic!("{error:?}");
    };
    assert_eq!(error.capture_code(), Some("attachment_not_synced"));
}
