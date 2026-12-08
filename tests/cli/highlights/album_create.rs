//! Album edition create integration: dry run, -S selection, refusals.

use crate::support::*;
use std::fs;

fn write(path: &std::path::Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, contents).expect("write fixture");
}

fn album_vault(vault: &std::path::Path) {
    write(&vault.join("area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write(
        &vault.join("eat.md"),
        concat!(
            "---\ntype: [[album]]\nparent: \"[[area]]\"\nsummary: eat collection\n",
            "record:\n  noun: place\n  label: Place\n  plural: restaurants\n",
            "  fields:\n",
            "    status:\n      required: true\n",
            "      values:\n",
            "        to_try: \"\u{1F516} To try\"\n",
            "        liked: \"\u{1F49A} Liked\"\n",
            "---\n# eat\n",
            "Track restaurants with `Name @eat/`; browse every record in [[eat.base]].\n",
        ),
    );
    write(
        &vault.join("eat/a.md"),
        concat!(
            "---\ntitle: Alpha\nparent: \"[[eat]]\"\nstatus: to_try\n",
            "claim: Alpha claim is long enough to count as featured prose for the card layout test fixture.\n---\n",
            "Body for alpha.\n",
        ),
    );
    write(
        &vault.join("eat/b.md"),
        concat!(
            "---\ntitle: Beta\nparent: \"[[eat]]\"\nstatus: liked\n",
            "claim: Beta claim is long enough to count as featured prose for the card layout test fixture.\n---\n",
            "Body for beta.\n",
        ),
    );
}

fn track_vault(vault: &std::path::Path) {
    album_vault(vault);
    let album_path = vault.join("eat.md");
    let album = fs::read_to_string(&album_path).expect("read album fixture");
    write(
        &album_path,
        &album.replace("record:\n", "tracks: [status]\nrecord:\n"),
    );
    write(
        &vault.join("eat/tracks/status/liked.md"),
        concat!(
            "---\ntype: [[track]]\nalbum: [[eat]]\n",
            "track_field: status\ntrack_value: liked\n",
            "title: Liked\nsummary: Liked places.\n---\n",
        ),
    );
}

#[test]
fn album_dry_run_prints_album_lines_and_writes_nothing() {
    let temp = TempDir::new("bob-cli-album-dry-run");
    let vault = temp.path().join("vault");
    album_vault(&vault);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album edition");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("(album · sha256")
            && report.contains("records)")
            && report.contains("album: 2 restaurants")
            && report.contains("full")
            && report.contains("writes: none"),
        "unexpected album dry run:\n{report}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "dry run must not write intake files"
    );
}

#[test]
fn album_dry_run_hides_notes_and_show_hidden_prints_shown_line() {
    let temp = TempDir::new("bob-cli-album-hidden-notes");
    let vault = temp.path().join("vault");
    album_vault(&vault);
    write(
        &vault.join("eat/a.md"),
        concat!(
            "---\ntitle: Alpha\nparent: \"[[eat]]\"\nstatus: to_try\n",
            "claim: Alpha claim is long enough to count as featured prose for the card layout test fixture.\n---\n",
            "Body for alpha.\n\n",
            "- keep me\n",
            "- Rec parent #hide\n",
            "  - Why: because\n",
        ),
    );

    let hidden = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album with hidden notes");
    assert_success(&hidden);
    let hidden_report = stdout(&hidden);
    assert!(
        hidden_report.contains("omitted: 1 hidden note (-U restores)")
            && !hidden_report.contains("hidden: 1 notes shown"),
        "default dry run names the omitted hidden note:\n{hidden_report}"
    );

    let shown = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-U")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album -U");
    assert_success(&shown);
    let shown_report = stdout(&shown);
    assert!(
        shown_report.contains("hidden: 1 notes shown")
            && !shown_report.contains("hidden note (-U restores)"),
        "-U prints the shown line and drops the omitted hidden-notes segment:\n{shown_report}"
    );
}

#[test]
fn album_dry_run_section_narrows_the_edition() {
    let temp = TempDir::new("bob-cli-album-section");
    let vault = temp.path().join("vault");
    album_vault(&vault);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-S")
        .arg("Liked")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album -S");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("showing: 1 of 2 restaurants"),
        "unexpected narrowed album dry run:\n{report}"
    );
}

#[test]
fn track_plain_unavailable_falls_back_to_ordinary_name() {
    let temp = TempDir::new("bob-cli-track-plain-unavailable");
    let vault = temp.path().join("vault");
    write(&vault.join("area.md"), "---\ntype: [[area]]\n---\n# Area\n");
    write(
        &vault.join("eat.md"),
        concat!(
            "---\ntype: [[album]]\nparent: \"[[area]]\"\n",
            "tracks: [section]\n",
            "record:\n  noun: place\n  label: Place\n  plural: restaurants\n",
            "  fields:\n",
            "    section:\n      required: true\n",
            "      values:\n",
            "        macros: {label: Macros, parent: what}\n",
            "        what: {label: What, parent: macros}\n",
            "---\n# eat\n",
        ),
    );
    write(
        &vault.join("eat/a.md"),
        concat!(
            "---\ntitle: Alpha\nparent: \"[[eat]]\"\nsection: what\n",
            "claim: Alpha claim is long enough to count as featured prose for the card layout test fixture.\n---\n",
            "Body for alpha.\n",
        ),
    );
    write(
        &vault.join("eat/tracks/section/what.md"),
        concat!(
            "---\ntype: [[track]]\nalbum: [[eat]]\n",
            "track_field: section\ntrack_value: what\n",
            "title: What\n---\n",
        ),
    );

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat/tracks/section/what")
        .arg("-M")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run -M on a held-outline track");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("warning:")
            && report.contains("outline is held")
            && report.contains("what_261016.pdf")
            && !report.contains("eat_section_what_261016.pdf")
            && report.contains("writes: none"),
        "unavailable track -M must warn and use the ordinary stem:\n{report}"
    );
}

#[test]
fn track_plain_valid_keeps_album_qualified_name() {
    let temp = TempDir::new("bob-cli-track-plain-valid");
    let vault = temp.path().join("vault");
    track_vault(&vault);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat/tracks/status/liked")
        .arg("-M")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run -M on a valid track");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("eat_status_liked_261016.pdf")
            && report.contains("writes: none"),
        "valid track -M keeps the album-qualified name:\n{report}"
    );
}

#[test]
fn track_dry_run_prints_track_details_and_uses_track_default_name() {
    let temp = TempDir::new("bob-cli-track-dry-run");
    let vault = temp.path().join("vault");
    track_vault(&vault);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat/tracks/status/liked")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run track edition");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("(track · sha256")
            && report.contains("records)")
            && report.contains("track: ")
            && report.contains("1 place")
            && report.contains("1 full")
            && report.contains("eat_status_liked_261016.pdf")
            && report.contains("writes: none"),
        "unexpected track dry run:\n{report}"
    );
    assert!(
        !vault.join("xlib").exists(),
        "dry run must not write intake files"
    );
}

#[test]
fn track_real_create_renders_a_scratch_pdf() {
    let pandoc =
        std::env::var_os("BOB_TEST_PANDOC").unwrap_or_else(|| "pandoc".into());
    let pandoc_version = std::process::Command::new(&pandoc)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    let version = pandoc_version
        .as_deref()
        .and_then(|text| text.lines().next())
        .and_then(|line| line.strip_prefix("pandoc "))
        .map(|version| {
            version
                .split('.')
                .take(3)
                .filter_map(|part| part.parse::<u64>().ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if version.as_slice() < &[3, 1, 11] {
        eprintln!(
            "skipping track real-create test: pandoc 3.1.11 or newer is required"
        );
        return;
    }
    let xelatex_available = std::process::Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !xelatex_available {
        eprintln!("skipping track real-create test: xelatex is required");
        return;
    }

    let temp = TempDir::new("bob-cli-track-real-create");
    let vault = temp.path().join("vault");
    track_vault(&vault);
    if skip_if_missing_note_profile_packages(&vault, "track real-create test") {
        return;
    }
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat/tracks/status/liked")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", &pandoc)
        .output()
        .expect("real track create");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created note snapshot"),
        "unexpected track create:\n{report}"
    );
    let pdf = vault.join("xlib/notes/eat_status_liked_261016.pdf");
    assert!(pdf.is_file(), "missing track PDF: {}", pdf.display());
}

#[test]
fn album_dry_run_emoji_section_matches() {
    let temp = TempDir::new("bob-cli-album-emoji-section");
    let vault = temp.path().join("vault");
    album_vault(&vault);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-S")
        .arg("\u{1F49A} Liked")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album -S emoji");
    assert_success(&output);
    assert!(
        stdout(&output).contains("showing: 1 of 2 restaurants"),
        "emoji -S must match:\n{}",
        stdout(&output)
    );
}

#[test]
fn album_dry_run_unknown_section_lists_groups() {
    let temp = TempDir::new("bob-cli-album-unknown-section");
    let vault = temp.path().join("vault");
    album_vault(&vault);

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .arg("-S")
        .arg("Nope")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album unknown -S");
    assert!(
        !output.status.success(),
        "unknown -S must refuse:\n{}",
        format_output(&output)
    );
    assert!(
        stderr(&output).contains("available groups:"),
        "unknown -S must list groups:\n{}",
        format_output(&output)
    );
}

#[test]
fn album_real_create_installs_pdf_with_shown_line() {
    let pandoc_available = std::process::Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = std::process::Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!(
            "skipping album real-create test: pandoc and xelatex are required"
        );
        return;
    }
    let temp = TempDir::new("bob-cli-album-real-create");
    let vault = temp.path().join("vault");
    album_vault(&vault);
    if skip_if_missing_note_profile_packages(&vault, "album real-create test") {
        return;
    }
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("real album create");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created note snapshot") && report.contains("shown: "),
        "unexpected album create:\n{report}"
    );
    let pdf = vault.join("xlib/notes/eat_261016.pdf");
    assert!(pdf.is_file(), "missing album PDF: {}", pdf.display());
}

#[test]
fn album_real_create_stamps_hidden_notes_and_show_hidden_omits_it() {
    let pandoc_available = std::process::Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = std::process::Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!(
            "skipping album hidden_notes stamp test: pandoc and xelatex are required"
        );
        return;
    }
    let temp = TempDir::new("bob-cli-album-hidden-notes-stamp");
    let vault = temp.path().join("vault");
    album_vault(&vault);
    write(
        &vault.join("eat/a.md"),
        concat!(
            "---\ntitle: Alpha\nparent: \"[[eat]]\"\nstatus: to_try\n",
            "claim: Alpha claim is long enough to count as featured prose for the card layout test fixture.\n---\n",
            "Body for alpha.\n\n",
            "- keep me\n",
            "- Rec parent #hide\n",
            "  - Why: because\n",
        ),
    );
    if skip_if_missing_note_profile_packages(
        &vault,
        "album hidden_notes stamp test",
    ) {
        return;
    }

    let marker_of = |pdf: &std::path::Path| {
        let marker_output = bob_command()
            .arg("highlights")
            .arg("marker")
            .arg(pdf)
            .arg("-b")
            .arg(&vault)
            .output()
            .expect("inspect created PDF marker");
        assert_success(&marker_output);
        stdout(&marker_output)
    };

    let hidden_pdf = temp.path().join("eat-hidden.pdf");
    let hidden = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-o")
        .arg(&hidden_pdf)
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("album create with hidden notes");
    assert_success(&hidden);
    let hidden_marker = marker_of(&hidden_pdf);
    assert!(
        hidden_marker.contains("- hidden_notes: 1\n"),
        "hiding stamps the edition total on -o:\n{hidden_marker}"
    );

    let shown_pdf = temp.path().join("eat-shown.pdf");
    let shown = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-U")
        .arg("-o")
        .arg(&shown_pdf)
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("album create -U");
    assert_success(&shown);
    let shown_marker = marker_of(&shown_pdf);
    assert!(
        !shown_marker.contains("hidden_notes"),
        "-U omits hidden_notes:\n{shown_marker}"
    );
}

#[test]
fn record_real_create_installs_pdf_with_own_destination() {
    let pandoc_available = std::process::Command::new("pandoc")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    let xelatex_available = std::process::Command::new("xelatex")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !pandoc_available || !xelatex_available {
        eprintln!(
            "skipping record real-create test: pandoc and xelatex are required"
        );
        return;
    }
    let temp = TempDir::new("bob-cli-record-real-create");
    let vault = temp.path().join("vault");
    album_vault(&vault);
    if skip_if_missing_note_profile_packages(&vault, "record real-create test")
    {
        return;
    }
    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat/a")
        .arg("-b")
        .arg(&vault)
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .output()
        .expect("real record create");
    assert_success(&output);
    let report = stdout(&output);
    assert!(
        report.contains("created note snapshot"),
        "unexpected record create:\n{report}"
    );
    let notes = vault.join("xlib/notes");
    let pdfs = fs::read_dir(&notes)
        .expect("record create notes directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|extension| extension == "pdf")
        })
        .collect::<Vec<_>>();
    assert_eq!(pdfs.len(), 1, "record PDF installed: {pdfs:?}");
}

#[test]
fn album_same_day_duplicate_refuses_then_rereads() {
    let temp = TempDir::new("bob-cli-album-reread");
    let vault = temp.path().join("vault");
    album_vault(&vault);
    // Seed a filed reading so the same-day duplicate hits the recapture path.
    write(
        &vault.join("ref/notes/eat_261016.md"),
        concat!(
            "---\ntype: [[ref]]\nsource_note: \"[[eat]]\"\nstatus: ready\n",
            "created: 2026-10-16T09:00:00-0400\n---\n# eat\n",
        ),
    );

    let run = |extra: &[&str]| {
        let mut command = bob_command();
        command
            .arg("highlights")
            .arg("create")
            .arg("eat")
            .arg("-b")
            .arg(&vault)
            .arg("-d")
            .env("BOB_NOW", "2026-10-16 12:00:00")
            .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc");
        for arg in extra {
            command.arg(arg);
        }
        command.output().expect("run album snapshot probe")
    };

    let refused = run(&[]);
    assert_eq!(
        refused.status.code(),
        Some(1),
        "the same-day duplicate must refuse:\n{}",
        format_output(&refused)
    );
    assert!(
        stderr(&refused).contains("read it again as eat_261016__v2"),
        "refusal must name the reread:\n{}",
        format_output(&refused)
    );

    let output = run(&["-f"]);
    assert_success(&output);
    assert!(
        stdout(&output).contains("reread: eat_261016 → eat_261016__v2"),
        "same-day duplicates reread:\n{}",
        stdout(&output)
    );
}

#[test]
fn album_dry_run_unreadable_member_refuses_without_writes() {
    let temp = TempDir::new("bob-cli-album-unreadable");
    let vault = temp.path().join("vault");
    album_vault(&vault);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let member = vault.join("eat/a.md");
        let mut perms = fs::metadata(&member)
            .expect("member metadata")
            .permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&member, perms).expect("chmod member");
    }

    let output = bob_command()
        .arg("highlights")
        .arg("create")
        .arg("eat")
        .arg("-b")
        .arg(&vault)
        .arg("-d")
        .env("BOB_NOW", "2026-10-16 12:00:00")
        .env("BOB_PANDOC_COMMAND", "/definitely/missing/pandoc")
        .output()
        .expect("dry-run album unreadable member");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let member = vault.join("eat/a.md");
        let mut perms = fs::metadata(&member)
            .expect("member metadata")
            .permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&member, perms).expect("restore member");
    }
    assert!(
        !output.status.success(),
        "unreadable member must refuse:\n{}",
        format_output(&output)
    );
    assert!(
        !vault.join("xlib").exists(),
        "refusal must not write intake files"
    );
}
