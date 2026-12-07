//! Archive-to-archive transplant through `bob ref reparent`.

use crate::support::*;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

const FIXED_NOW: &str = "2026-10-06 12:00:00";

fn fixture_vault(prefix: &str) -> (TempDir, PathBuf) {
    let temp = TempDir::new(prefix);
    let vault = temp.path().join("vault");
    copy_dir(&fixture("ref_tasks/vault"), &vault);
    (temp, vault)
}

fn copy_dir(source: &Path, target: &Path) {
    fs::create_dir_all(target)
        .unwrap_or_else(|error| panic!("create {}: {error}", target.display()));
    for entry in fs::read_dir(source).expect("read fixture directory") {
        let entry = entry.expect("fixture entry");
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to);
        } else {
            fs::copy(&from, &to).unwrap_or_else(|error| {
                panic!("copy {}: {error}", from.display())
            });
        }
    }
}

fn git_commit_all(vault: &Path) {
    git_in(vault, ["init", "-q"]);
    configure_test_git_identity(vault);
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", "fixture"]);
}

fn run(vault: &Path, args: &[&str]) -> Output {
    bob_command()
        .arg("ref")
        .arg("reparent")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", FIXED_NOW)
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob ref reparent")
}

fn json(vault: &Path, args: &[&str]) -> serde_json::Value {
    let mut args = args.to_vec();
    args.extend(["-f", "json"]);
    let output = run(vault, &args);
    assert_success(&output);
    assert_stdout_has_no_ansi(&output);
    serde_json::from_str(&stdout(&output)).unwrap_or_else(|error| {
        panic!("parse reparent JSON: {error}\n{}", format_output(&output))
    })
}

fn error(vault: &Path, args: &[&str]) -> serde_json::Value {
    let mut args = args.to_vec();
    args.extend(["-f", "json"]);
    let output = run(vault, &args);
    assert_ne!(
        output.status.code(),
        Some(0),
        "expected refusal:\n{}",
        format_output(&output)
    );
    assert_stdout_has_no_ansi(&output);
    serde_json::from_str(&stdout(&output)).unwrap_or_else(|parse| {
        panic!("parse refusal JSON: {parse}\n{}", format_output(&output))
    })
}

fn git_head(vault: &Path) -> String {
    stdout(&git_in(vault, ["rev-parse", "HEAD"]))
}

fn read(vault: &Path, relative: &str) -> String {
    fs::read_to_string(vault.join(relative))
        .unwrap_or_else(|error| panic!("read {relative}: {error}"))
}

fn closed_line(contents: &str, block_id: &str) -> String {
    contents
        .lines()
        .find(|line| line.contains(&format!("^{block_id}")))
        .unwrap_or_else(|| panic!("missing ^{block_id} in {contents}"))
        .to_string()
}

#[test]
fn closed_archived_task_transplants_then_is_noop_and_moves_back() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-move");
    write_file(
        &vault.join("inbound.md"),
        "See [[done/sase_done#^ref-archived]]\n",
    );
    git_commit_all(&vault);
    write_file(&vault.join("unrelated.md"), "leave me uncommitted\n");

    let preview = json(&vault, &["archived", "bob", "--dry-run"]);
    assert_eq!(preview["references"][0]["outcome"], "moved");
    assert_eq!(preview["references"][0]["ownership"], "archived_task");
    assert_eq!(
        preview["references"][0]["task"]["from"],
        "done/sase_done.md"
    );
    assert_eq!(preview["references"][0]["task"]["to"], "done/bob_done.md");
    assert_eq!(preview["references"][0]["task"]["block_id"], "ref-archived");
    assert_eq!(preview["references"][0]["note"]["parent_after"], "bob");
    assert_eq!(
        preview["references"][0]["note"]["embed_after"],
        "done/bob_done#^ref-archived"
    );
    assert_eq!(preview["references"][0]["from"]["route"], "sase");
    assert_eq!(preview["references"][0]["to"]["route"], "bob");
    assert!(preview["references"][0]["undo"]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .any(|arg| arg == "sase"));

    let applied = json(&vault, &["archived", "bob", "--offline"]);
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["committed"], true);
    assert_eq!(applied["references"][0]["relocated"], false);

    let dest = read(&vault, "done/bob_done.md");
    assert!(dest.contains("parent: \"[[bob]]\""), "{dest}");
    assert!(dest.contains("type: \"[[done]]\""), "{dest}");
    assert!(dest.contains("## 2026-10"), "{dest}");
    let line = closed_line(&dest, "ref-archived");
    assert!(line.starts_with("- [x]"), "{line}");
    assert!(line.contains("[completion:: 2026-10-12]"), "{line}");
    assert!(
        !line.contains("[fresh::"),
        "closed archive roots stay unstamped: {line}"
    );

    let source = read(&vault, "done/sase_done.md");
    assert!(!source.contains("^ref-archived"), "{source}");
    assert!(source.contains("parent: \"[[sase]]\""), "{source}");
    assert!(source.contains("type: \"[[done]]\""), "{source}");

    let parent = read(&vault, "bob.md");
    assert!(
        parent.contains("done_tasks: \"[[done/bob_done]]\""),
        "{parent}"
    );

    let reference = read(&vault, "ref/papers/archived.md");
    assert!(reference.contains("parent: \"[[bob]]\""), "{reference}");
    assert!(
        reference.contains("![[done/bob_done#^ref-archived]]"),
        "{reference}"
    );
    assert!(
        read(&vault, "inbound.md").contains("[[done/bob_done#^ref-archived]]")
    );

    let changed = stdout(&git_in(
        &vault,
        ["show", "--format=", "--name-only", "HEAD"],
    ));
    assert!(changed.contains("done/bob_done.md"), "{changed}");
    assert!(changed.contains("done/sase_done.md"), "{changed}");
    assert!(changed.contains("ref/papers/archived.md"), "{changed}");
    assert!(
        !changed.contains("unrelated.md"),
        "unrelated file entered scoped commit: {changed}"
    );

    let head = git_head(&vault);
    let again = json(&vault, &["archived", "bob", "--offline"]);
    assert_eq!(again["changed"], false);
    assert_eq!(again["applied"], false);
    assert_eq!(again["committed"], false);
    assert_eq!(again["references"][0]["outcome"], "unchanged");
    assert_eq!(git_head(&vault), head);

    let undo = applied["references"][0]["undo"]["argv"]
        .as_array()
        .expect("undo argv");
    let mut argv: Vec<&str> = undo
        .iter()
        .skip(3)
        .map(|value| value.as_str().expect("argv string"))
        .collect();
    argv.push("--offline");
    let restored = json(&vault, &argv);
    assert_eq!(restored["applied"], true);
    assert_eq!(restored["references"][0]["outcome"], "moved");
    let back = read(&vault, "done/sase_done.md");
    assert!(back.contains("## 2026-10"), "{back}");
    let restored_line = closed_line(&back, "ref-archived");
    assert!(restored_line.starts_with("- [x]"), "{restored_line}");
    assert!(
        restored_line.contains("[completion:: 2026-10-12]"),
        "{restored_line}"
    );
    let restored_ref = read(&vault, "ref/papers/archived.md");
    assert!(
        restored_ref.contains("parent: \"[[sase]]\""),
        "{restored_ref}"
    );
    assert!(
        restored_ref.contains("![[done/sase_done#^ref-archived]]"),
        "{restored_ref}"
    );
}

#[test]
fn same_archive_repairs_projection_then_is_noop() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-same");
    git_commit_all(&vault);

    let repaired = json(&vault, &["archived", "sase", "--offline"]);
    assert_eq!(repaired["references"][0]["ownership"], "archived_task");
    assert_eq!(repaired["references"][0]["outcome"], "repaired");
    assert_eq!(repaired["applied"], true);
    let reference = read(&vault, "ref/papers/archived.md");
    assert!(reference.contains("parent: \"[[sase]]\""), "{reference}");
    assert!(
        reference.contains("![[done/sase_done#^ref-archived]]"),
        "{reference}"
    );
    assert!(read(&vault, "done/sase_done.md").contains("^ref-archived"));

    let again = json(&vault, &["archived", "sase", "--offline"]);
    assert_eq!(again["changed"], false);
    assert_eq!(again["references"][0]["outcome"], "unchanged");
}

#[test]
fn mixed_live_and_archive_batch_commits_once() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-batch");
    git_commit_all(&vault);
    let before = git_head(&vault);
    let output =
        json(&vault, &["-P", "bob", "live_sase", "archived", "--offline"]);
    assert_eq!(output["committed"], true);
    assert_eq!(output["references"].as_array().unwrap().len(), 2);
    assert!(output["references"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |row| row["ownership"] == "live_task" && row["outcome"] == "moved"
        ));
    assert!(output["references"].as_array().unwrap().iter().any(|row| {
        row["ownership"] == "archived_task" && row["outcome"] == "moved"
    }));
    assert_ne!(git_head(&vault), before);
    assert!(read(&vault, "bob.md").contains("^ref-live-sase"));
    assert!(read(&vault, "done/bob_done.md").contains("^ref-archived"));
}

#[test]
fn follow_ups_of_archived_owners_stay_even_with_dash_f() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-follow");
    write_file(
        &vault.join("sase.md"),
        &format!(
            "{}\n- [ ] Do thing [[ref/papers/archived#^h-abc|🔖]] ^t-arch-follow\n",
            read(&vault, "sase.md").trim_end()
        ),
    );
    git_commit_all(&vault);

    let output = json(&vault, &["archived", "bob", "-F", "--offline"]);
    let follow = &output["references"][0]["follow_ups"];
    assert!(follow["moved"].as_array().unwrap().is_empty(), "{follow}");
    assert!(
        follow["stayed"].as_array().unwrap().iter().any(|item| item
            .as_str()
            .is_some_and(|value| value.contains("t-arch-follow"))),
        "{follow}"
    );
    assert!(read(&vault, "sase.md").contains("^t-arch-follow"));
    assert!(!read(&vault, "done/bob_done.md").contains("^t-arch-follow"));
}

#[test]
fn cancelled_archived_root_stays_cancelled() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-cancel");
    write_file(
        &vault.join("done/sase_done.md"),
        "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n# Done\n\n- [-] #task #ref [[ref/papers/archived]] [cancelled:: 2026-09-01] ^ref-archived\n",
    );
    git_commit_all(&vault);

    let output = json(&vault, &["archived", "bob", "--offline"]);
    assert_eq!(output["references"][0]["outcome"], "moved");
    let dest = read(&vault, "done/bob_done.md");
    assert!(dest.contains("## 2026-09"), "{dest}");
    let line = closed_line(&dest, "ref-archived");
    assert!(line.starts_with("- [-]"), "{line}");
    assert!(line.contains("[cancelled:: 2026-09-01]"), "{line}");
}

#[test]
fn open_archived_task_is_refused() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-open");
    write_file(
        &vault.join("done/sase_done.md"),
        "---\nparent: \"[[sase]]\"\ntype: \"[[done]]\"\n---\n# Done\n\n- [ ] #task #ref [[ref/papers/archived]] ^ref-archived\n",
    );
    let refused = error(&vault, &["archived", "bob", "--dry-run"]);
    assert_eq!(refused["error"]["code"], "open_archived_task");
    assert!(!vault.join("done/bob_done.md").exists());
}

#[test]
fn dest_id_collision_is_refused() {
    let (_temp, vault) =
        fixture_vault("bob-cli-ref-reparent-archive-collision");
    write_file(
        &vault.join("done/bob_done.md"),
        "---\nparent: \"[[bob]]\"\ntype: \"[[done]]\"\n---\n# Done\n\n- [x] #task already here ^ref-archived\n",
    );
    let refused = error(&vault, &["archived", "bob", "--dry-run"]);
    assert_eq!(refused["error"]["code"], "block_id_collision");
}

#[test]
fn dest_binding_conflict_is_refused() {
    let (_temp, vault) = fixture_vault("bob-cli-ref-reparent-archive-bind");
    let bob = read(&vault, "bob.md").replace(
        "title: Bob\n",
        "title: Bob\ndone_tasks: \"[[done/sase_done]]\"\n",
    );
    write_file(&vault.join("bob.md"), &bob);
    let refused = error(&vault, &["archived", "bob", "--dry-run"]);
    assert_eq!(refused["error"]["code"], "archive_binding_conflict");
    assert!(!vault.join("done/bob_done.md").exists());
}

#[test]
fn help_names_closed_archive_transplant() {
    let temp = TempDir::new("bob-cli-ref-reparent-archive-help");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let help = stdout(&run(&vault, &["--help"]));
    assert!(help.contains("closed archived reading task"), "{help}");
    assert!(help.contains("open archived task is refused"), "{help}");
}
