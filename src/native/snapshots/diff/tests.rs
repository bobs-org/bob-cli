//! `bob snapshots diff` over scratch vaults, one engine per kind.

use std::fs;

use serde_json::Value;

use super::{compare, write_human, Request};
use crate::native::{
    highlights_ref::note_snapshot::album_projection::tests::record,
    kept_versions::{Layout, SnapshotMode},
    snapshots::tests::{Vault, INNER, WHAT},
    style::Styler,
};

const KEPT: &str = "2026-12-01T09:00:00-0500";

fn request<'a>(
    note: &'a str,
    from: Option<&'a str>,
    to: Option<&'a str>,
) -> Request<'a> {
    Request {
        note,
        from,
        to,
        stdin: false,
    }
}

/// The JSON report and the plain human report.
fn diff(vault: &Vault, request: &Request<'_>) -> (Value, String) {
    let report = compare(&vault.root, request, || unreachable!("no stdin"))
        .unwrap_or_else(|failure| panic!("{failure:?}"));
    let mut human = Vec::new();
    write_human(&mut human, &report, &Styler::plain());
    (
        serde_json::to_value(&report).unwrap(),
        String::from_utf8(human).unwrap(),
    )
}

fn failure(vault: &Vault, request: &Request<'_>) -> &'static str {
    compare(&vault.root, request, || Ok(String::new()))
        .map(|report| panic!("compared: {report:?}"))
        .unwrap_err()
        .code
}

fn states(sections: &Value) -> Vec<(String, String)> {
    sections
        .as_array()
        .expect("sections")
        .iter()
        .map(|section| {
            (
                section["state"].as_str().unwrap().to_string(),
                section["title"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn records(value: &Value) -> Vec<(String, String)> {
    value["records"]
        .as_array()
        .expect("records")
        .iter()
        .map(|record| {
            (
                record["state"].as_str().unwrap().to_string(),
                record["path"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn an_ordinary_note_diffs_words_its_properties_and_its_embeds() {
    let vault = Vault::new();
    vault.write(
        "ideas.md",
        "---\nstatus: draft\n---\n# Ideas\n\nOne two three.\n\n![[part]]\n\n# Later\n\nStays put.\n",
    );
    vault.write("part.md", "# Part\n\nEmbedded words.\n");
    vault.keep("ideas.md", KEPT, SnapshotMode::MarkdownOnly);
    vault.write(
        "ideas.md",
        "---\nstatus: ready\n---\n# Ideas\n\nOne two four.\n\n![[part]]\n\n# Later\n\nStays put.\n",
    );
    vault.write("part.md", "# Part\n\nEmbedded words grew.\n");

    let (value, human) = diff(&vault, &request("ideas", None, None));
    assert_eq!(value["command"], "snapshots.diff");
    assert_eq!(
        value["capabilities"],
        serde_json::json!([
            "snapshots_v1",
            "snapshot_write_v1",
            "snapshot_diff_v1"
        ])
    );
    assert_eq!(value["engine"], "words");
    assert_eq!(value["kind"], "note");
    assert_eq!(value["subject"], "ideas.md");
    assert_eq!(value["from"]["ordinal"], 1);
    assert_eq!(value["from"]["captured"], KEPT);
    assert_eq!(value["to"]["kind"], "live");
    assert_eq!(value["changed"], true);
    assert_eq!(
        states(&value["sections"]),
        [
            ("changed".into(), "Properties".into()),
            ("changed".into(), "Ideas".into()),
            ("unchanged".into(), "Later".into()),
        ],
        "headings keep their written titles: {value}"
    );
    assert_eq!(value["unchanged"], serde_json::json!(["Later"]));
    let files = value["files"].as_array().expect("embeds are compared");
    assert_eq!(files.len(), 1, "{value}");
    assert_eq!(files[0]["path"], "part.md");
    assert_eq!(files[0]["role"], "embed");
    assert_eq!(files[0]["state"], "edited");

    assert!(human.starts_with("ideas.md v1 → live\n"), "{human}");
    assert!(human.contains("## Properties"), "{human}");
    assert!(human.contains("~~draft~~**ready**"), "{human}");
    assert!(human.contains("~~three.~~**four.**"), "{human}");
    assert!(human.contains("Unchanged: Later"), "{human}");
    assert!(human.contains("Other kept files"), "{human}");
    assert!(human.contains("part.md  embed · edited"), "{human}");
    assert!(human.contains("grew.**"), "{human}");

    // The same text compares unchanged, and a deleted embed is removed.
    vault.write(
        "ideas.md",
        "---\nstatus: draft\n---\n# Ideas\n\nOne two three.\n\n![[part]]\n\n# Later\n\nStays put.\n",
    );
    fs::remove_file(vault.root.join("part.md")).unwrap();
    let (value, human) = diff(&vault, &request("ideas", None, None));
    assert_eq!(value["files"][0]["state"], "removed");
    assert_eq!(value["changed"], true);
    assert!(human.contains("part.md  embed · removed"), "{human}");
}

#[test]
fn whitespace_alone_is_a_change_without_changed_words() {
    let vault = Vault::new();
    vault.write("plain.md", "# Plain\n\nOne two.\n");
    vault.keep("plain.md", KEPT, SnapshotMode::MarkdownOnly);
    vault.write("plain.md", "# Plain\n\nOne  two.\n");
    let (value, human) = diff(&vault, &request("plain", None, None));
    assert_eq!(value["changed"], true);
    assert!(human.contains("Only whitespace or line breaks changed."));

    vault.write("plain.md", "# Plain\n\nOne two.\n");
    let (value, human) = diff(&vault, &request("plain", None, None));
    assert_eq!(value["changed"], false);
    assert!(!human.contains("whitespace"), "{human}");
}

#[test]
fn a_project_gets_the_labelled_text_diff() {
    let vault = Vault::new();
    let before = "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task one\n- [ ] #task two\n- [ ] #task three\n";
    vault.write("projects/ship.md", before);
    let (v1, _) =
        vault.keep("projects/ship.md", KEPT, SnapshotMode::MarkdownOnly);
    vault.write(
        "projects/ship.md",
        "---\ntype: [[project]]\nstatus: wip\n---\n# Ship\n\n- [ ] #task one\n- [ ] #task three\n- [ ] #task four\n",
    );
    let (value, human) = diff(&vault, &request("projects/ship", None, None));
    assert_eq!(value["engine"], "text");
    assert_eq!(value["kind"], "project");
    assert_eq!(
        value["label"],
        "Text diff · archived tasks appear as removed"
    );
    assert_eq!(value["lines"]["inserted"], 1);
    assert_eq!(value["lines"]["deleted"], 1);
    let hunk = &value["hunks"][0];
    // Three lines of context: the hunk opens on the `# Ship` line.
    assert_eq!(hunk["from_start"], 5, "{value}");
    let tagged = hunk["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            format!(
                "{}:{}",
                line["tag"].as_str().unwrap(),
                line["text"].as_str().unwrap()
            )
        })
        .collect::<Vec<_>>();
    assert!(tagged.contains(&"delete:- [ ] #task two".to_string()));
    assert!(tagged.contains(&"insert:- [ ] #task four".to_string()));
    assert!(
        human.contains(
            "Text diff · archived tasks appear as removed  +1  −1 lines"
        ),
        "{human}"
    );
    assert!(human.contains("@@ -5,5 +5,5 @@"), "{human}");
    assert!(human.contains("\n-- [ ] #task two\n"), "{human}");
    assert!(human.contains("\n+- [ ] #task four\n"), "{human}");

    // Version to version, and an unchanged pair says so.
    vault.write("projects/ship.md", before);
    let (value, human) =
        diff(&vault, &request("projects/ship", Some(&v1), None));
    assert_eq!(value["changed"], false);
    assert_eq!(value["hunks"], serde_json::json!([]));
    assert!(human.ends_with("No changes.\n"), "{human}");
}

#[test]
fn an_album_compares_records_in_edition_order() {
    let vault = Vault::album();
    let (v1, _) = vault.keep("eat", KEPT, SnapshotMode::Reading);
    // r1 (what) is edited, r2 (what) removed, r5 renamed with the same
    // bytes, and a record added.
    vault.write(
        "eat/r1.md",
        &record("What Full", "what", Some("seed"), "", "Edited body.\n"),
    );
    fs::remove_file(vault.root.join("eat/r2.md")).unwrap();
    fs::rename(vault.root.join("eat/r5.md"), vault.root.join("eat/box.md"))
        .unwrap();
    vault.write(
        "eat/r7.md",
        &record("New Card", "art", Some("seed"), "", ""),
    );

    let (value, human) = diff(&vault, &request("eat", None, None));
    assert_eq!(value["engine"], "records");
    assert_eq!(value["kind"], "album");
    assert_eq!(value["scope"], "album");
    assert_eq!(value["changed"], true);
    assert_eq!(value["album"]["state"], "unchanged");
    let summary = &value["summary"];
    assert_eq!(
        (
            summary["from"].as_u64(),
            summary["to"].as_u64(),
            summary["added"].as_u64(),
            summary["edited"].as_u64(),
            summary["moved"].as_u64(),
            summary["removed"].as_u64(),
            summary["unchanged"].as_u64(),
        ),
        (
            Some(6),
            Some(6),
            Some(1),
            Some(1),
            Some(1),
            Some(1),
            Some(3)
        ),
        "{value}"
    );
    let rows = records(&value);
    assert_eq!(rows.len(), 7, "{rows:?}");
    // Removed records come last, after every record TO prints.
    assert_eq!(
        rows.last().unwrap(),
        &("removed".into(), "eat/r2.md".into())
    );
    let find = |path: &str| {
        value["records"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["path"] == path)
            .unwrap_or_else(|| panic!("{path}: {value}"))
            .clone()
    };
    let edited = find("eat/r1.md");
    assert_eq!(edited["state"], "edited");
    assert_eq!(edited["title"], "What Full");
    assert!(
        edited["words"]["inserted"].as_u64().unwrap() >= 2,
        "{edited}"
    );
    assert!(!edited["sections"].as_array().unwrap().is_empty());
    let moved = find("eat/box.md");
    assert_eq!(moved["state"], "moved");
    assert_eq!(moved["from_path"], "eat/r5.md");
    assert_eq!(find("eat/r7.md")["state"], "added");
    assert_eq!(find("eat/r6.md")["state"], "unchanged");
    assert!(value.get("files").is_none(), "{value}");

    assert!(human.starts_with("eat.md v1 → live\n"), "{human}");
    assert!(
        human.contains(
            "6 records · 1 new · 1 edited · 1 moved · 1 removed · 3 unchanged"
        ),
        "{human}"
    );
    assert!(human.contains("✎ What Full  eat/r1"), "{human}");
    assert!(human.contains("**Edited body.**"), "{human}");
    assert!(human.contains("＋ New Card  eat/r7"), "{human}");
    assert!(
        human.contains("⇄ Box Card  eat/box (was eat/r5)"),
        "{human}"
    );
    assert!(human.contains("− What Row  eat/r2"), "{human}");
    assert!(
        !human.contains("What Extra"),
        "unchanged rows fold: {human}"
    );

    // Version to version: v1 against itself is unchanged.
    let (value, human) = diff(&vault, &request("eat", Some(&v1), Some("v1")));
    assert_eq!(value["changed"], false);
    assert_eq!(value["summary"]["unchanged"], 6);
    assert!(human.ends_with("No changes.\n"), "{human}");

    // An edited album note expands into its word diff.
    let album = fs::read_to_string(vault.root.join("eat.md")).unwrap();
    vault.write("eat.md", &format!("{album}\nA new intro line.\n"));
    let (value, human) = diff(&vault, &request("eat", None, None));
    assert_eq!(value["album"]["state"], "edited");
    assert_eq!(value["album"]["path"], "eat.md");
    assert!(human.contains("album note · eat"), "{human}");
    assert!(human.contains("**A new intro line.**"), "{human}");
}

#[test]
fn a_track_or_record_note_compares_only_what_it_prints() {
    let vault = Vault::album();
    vault.keep("eat", KEPT, SnapshotMode::Reading);
    vault.write(
        "eat/r1.md",
        &record("What Full", "what", Some("seed"), "", "Edited body.\n"),
    );

    // The inner track prints r4 alone, which nothing touched.
    let (value, human) = diff(&vault, &request(INNER, None, None));
    assert_eq!(value["subject"], "eat.md");
    assert_eq!(value["target"], INNER);
    assert_eq!(value["scope"], "track");
    assert_eq!(value["changed"], false, "{value}");
    assert_eq!(records(&value), [("unchanged".into(), "eat/r4.md".into())]);
    assert!(human.contains("track · 1 record · 1 unchanged"), "{human}");
    assert!(human.ends_with("No changes.\n"), "{human}");

    // The what track holds the edit.
    let (value, _) = diff(&vault, &request(WHAT, None, None));
    assert_eq!(value["changed"], true);
    let rows = records(&value);
    assert!(
        rows.contains(&("edited".into(), "eat/r1.md".into())),
        "{rows:?}"
    );
    assert!(
        !rows.iter().any(|(_, path)| path == "eat/r5.md"),
        "r5 is outside the track: {rows:?}"
    );

    // A record compares only itself.
    let (value, human) = diff(&vault, &request("eat/r1.md", None, None));
    assert_eq!(value["scope"], "record");
    assert_eq!(value["note"], "eat/r1.md");
    assert_eq!(records(&value), [("edited".into(), "eat/r1.md".into())]);
    assert!(human.contains("record · 1 record · 1 edited"), "{human}");
}

#[test]
fn versions_without_verified_text_and_bad_requests_are_refused() {
    let vault = Vault::new();
    vault.write("ideas.md", "# Ideas\n\nOne.\n");
    assert_eq!(
        failure(&vault, &request("ideas", None, None)),
        "version-not-found",
        "no kept version yet"
    );
    // A print from before versions were kept: its text was never kept.
    vault.reading("old", "ideas", None, "2026-11-01T09:00:00-0500", &[]);
    let (v2, _) = vault.keep("ideas.md", KEPT, SnapshotMode::MarkdownOnly);
    assert_eq!(
        failure(&vault, &request("ideas", Some("v1"), None)),
        "text-unavailable"
    );
    assert_eq!(
        failure(&vault, &request("ideas", Some("v9"), None)),
        "version-not-found"
    );
    let (value, _) = diff(&vault, &request("ideas", Some(&v2), None));
    assert_eq!(value["from"]["ordinal"], 2);

    // A damaged version is never compared or repaired.
    let store = Layout::Notes
        .subject_store(&vault.root, "ideas.md")
        .unwrap();
    fs::write(store.join(&v2).join("files/ideas.md"), "# Tampered\n").unwrap();
    assert_eq!(
        failure(&vault, &request("ideas", Some("v2"), None)),
        "text-unavailable"
    );
    assert_eq!(
        failure(&vault, &request("ideas", None, None)),
        "version-not-found",
        "latest names only verified text"
    );

    vault.write("2026/20261215.md", "# Tuesday\n");
    assert_eq!(
        failure(&vault, &request("2026/20261215.md", None, None)),
        "not-eligible"
    );
    assert_eq!(
        failure(&vault, &request("missing", None, None)),
        "note-not-found"
    );

    let album = Vault::album();
    album.keep("eat", KEPT, SnapshotMode::Reading);
    let stdin = Request {
        stdin: true,
        ..request("eat/r1.md", None, None)
    };
    assert_eq!(failure(&album, &stdin), "stdin-unsupported");
}

#[test]
fn stdin_is_the_to_side_of_a_single_file_subject() {
    let vault = Vault::new();
    vault.write("ideas.md", "# Ideas\n\nOne two.\n");
    vault.keep("ideas.md", KEPT, SnapshotMode::MarkdownOnly);
    let report = compare(
        &vault.root,
        &Request {
            stdin: true,
            ..request("ideas", None, None)
        },
        || Ok("# Ideas\n\nOne two three.\n".to_string()),
    )
    .unwrap();
    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["to"]["kind"], "stdin");
    assert_eq!(value["changed"], true);
    assert_eq!(value["sections"][0]["state"], "changed");
}
