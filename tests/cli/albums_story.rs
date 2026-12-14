//! Story order in the pages bob generates for a prose album.
//!
//! One pilot-shaped vault runs twice: as a plain album, whose golden was
//! written before story order existed, and bound to its post. Run with
//! `UPDATE_STORY_GOLDENS=1` to rewrite `bound.golden.md` after a deliberate
//! change; `unbound.golden.md` must never need it.

use crate::support::*;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

const PROSE_BLOCK: &str =
    "prose:\n  note: \"[[post]]\"\n  sections:\n    intro: preamble\n";

struct Vault {
    temp: TempDir,
    path: PathBuf,
}

impl Vault {
    fn new(name: &str, bound: bool) -> Self {
        let temp = TempDir::new(name);
        let (path, _remote, _peer) = init_vault_sync_pair(&temp);
        let vault = Self { temp, path };
        copy_tree(&story_dir().join("vault"), &vault.path);
        if !bound {
            let album = vault.read("z.md");
            assert!(album.contains(PROSE_BLOCK));
            vault.write("z.md", &album.replace(PROSE_BLOCK, ""));
        }
        vault.commit("story fixture");
        vault
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path.join(name)).expect(name)
    }

    fn write(&self, name: &str, text: &str) {
        write_file(&self.path.join(name), text);
    }

    fn commit(&self, message: &str) {
        git_in(&self.path, ["add", "-A"]);
        git_in(&self.path, ["commit", "-q", "-m", message]);
        git_in(&self.path, ["push", "-q"]);
    }

    fn bob(&self, args: &[&str]) -> Output {
        let home = self.temp.path().join("home-dir");
        fs::create_dir_all(&home).expect("home");
        let output = bob_command()
            .args(args)
            .env("BOB_DIR", &self.path)
            .env("BOB_NOW", "2026-11-10 12:00:00")
            .env("TZ", "UTC")
            .env("NO_COLOR", "1")
            .env("BOB_VAULT_SYNC_LOCK_FILE", vault_sync_lock_file(&self.temp))
            .env(
                "BOB_VAULT_SYNC_STATE_FILE",
                vault_sync_state_file(&self.temp),
            )
            .env("HOME", home)
            .env("HOSTNAME", "Athena Test")
            .env("XDG_CACHE_HOME", self.temp.path().join("cache"))
            .output()
            .expect("run bob");
        assert!(output.status.success(), "{}", format_output(&output));
        output
    }

    fn sync(&self) -> Output {
        self.bob(&["albums", "sync"])
    }

    /// Every byte `bob albums sync` owns: the index, the track pages, and
    /// each record's walk line.
    fn generated(&self) -> String {
        let album = self.read("z.md");
        let index = album.split_once("## Records").expect("the index").1;
        let mut out = format!("==> z.md <==\n## Records{index}");
        let mut tracks = markdown_files(&self.path.join("z/tracks"));
        tracks.sort();
        for path in tracks {
            let name = path.strip_prefix(&self.path).unwrap();
            let text = fs::read_to_string(&path).expect("a track page");
            out.push_str(&format!("\n==> {} <==\n{text}", name.display()));
        }
        out.push_str("\n==> walk lines <==\n");
        for (stem, line) in self.walk_lines() {
            out.push_str(&format!("{stem}: {line}\n"));
        }
        out
    }

    fn walk_lines(&self) -> Vec<(String, String)> {
        let mut lines = fs::read_dir(self.path.join("z"))
            .expect("records")
            .map(|entry| entry.expect("a record").path())
            .filter(|path| path.is_file())
            .map(|path| {
                let text = fs::read_to_string(&path).expect("a record");
                let line = text
                    .lines()
                    .find(|line| line.contains("[[z|↑ Zettel]]"))
                    .expect("a walk line");
                let stem = path.file_stem().unwrap().to_str().unwrap();
                (stem.to_owned(), line.to_owned())
            })
            .collect::<Vec<_>>();
        lines.sort();
        lines
    }
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).expect("json")
}

fn story_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/albums/story")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("folder");
    for entry in fs::read_dir(from).expect("fixture folder") {
        let path = entry.expect("fixture entry").path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy fixture");
        }
    }
}

fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .expect("track folder")
        .flat_map(|entry| {
            let path = entry.expect("track entry").path();
            if path.is_dir() {
                markdown_files(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

/// `unbound` is what shipped before story order, so only `bound` is ever
/// rewritten.
fn assert_golden(name: &str, actual: &str) {
    let path = story_dir().join(format!("{name}.golden.md"));
    if name == "bound" && std::env::var_os("UPDATE_STORY_GOLDENS").is_some() {
        fs::write(&path, actual).expect("write golden");
    }
    let expected = fs::read_to_string(&path).expect("golden");
    assert_eq!(actual, expected, "{name}");
}

#[test]
fn an_unbound_album_keeps_its_bytes() {
    let vault = Vault::new("story-unbound", false);
    vault.sync();
    assert_golden("unbound", &vault.generated());
}

#[test]
fn a_bound_album_reads_in_story_order() {
    let vault = Vault::new("story-bound", true);
    vault.sync();
    let generated = vault.generated();
    assert_golden("bound", &generated);

    vault.sync();
    assert_eq!(
        vault.generated(),
        generated,
        "a second sync changes nothing"
    );
    let dry = json(&vault.bob(&["albums", "sync", "-d", "-f", "json"]));
    assert_eq!(dry["changes"], serde_json::json!([]), "{dry}");

    // The walk keeps title order, so its lines don't know about the post.
    let (_, plain) = fs::read_to_string(story_dir().join("unbound.golden.md"))
        .map(|text| {
            let (pages, walk) = text.split_once("==> walk lines <==").unwrap();
            (pages.to_owned(), walk.to_owned())
        })
        .expect("golden");
    assert!(generated.ends_with(&plain), "walk lines moved");
}

/// A binding that can't work costs the album nothing it had before.
#[test]
fn a_held_binding_keeps_the_plain_order() {
    let vault = Vault::new("story-held", true);
    let post = vault.read("post.md");
    vault.write("post.md", &post.replace("[[prose]]", "[[reference]]"));
    vault.commit("the post is not prose");
    vault.sync();
    assert_golden("unbound", &vault.generated());

    // Fixing the note is all it takes, and breaking it again undoes it.
    vault.write("post.md", &post);
    vault.commit("the post is prose");
    vault.sync();
    assert_golden("bound", &vault.generated());

    fs::remove_file(vault.path.join("post.md")).expect("remove post");
    vault.commit("the post is gone");
    vault.sync();
    assert_golden("unbound", &vault.generated());
}

/// Every command that rewrites the index leaves the rows where sync would,
/// so the next sync has nothing to undo.
#[test]
fn every_index_writer_keeps_story_order() {
    let vault = Vault::new("story-writers", true);
    vault.sync();

    let what_rows = |vault: &Vault| {
        let album = vault.read("z.md");
        let section = album.split("**🧱 What is it?**").nth(1).unwrap();
        let section = section.split("**🧩").next().unwrap();
        section
            .lines()
            .filter_map(|line| line.split("[[z/").nth(1))
            .map(|rest| rest.split('|').next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        what_rows(&vault)[..4],
        ["meta", "retry", "pools", "updates"]
    );
    let settled = |step: &str, rows: &[&str]| {
        assert_eq!(what_rows(&vault)[..rows.len()], *rows, "{step}");
        let written = vault.read("z.md");
        vault.sync();
        assert_eq!(vault.read("z.md"), written, "{step}");
    };

    vault.bob(&["records", "update", "z", "retry", "-s", "order=30"]);
    settled("records update", &["meta", "pools", "retry", "updates"]);

    let fingerprint = |stem: &str| {
        let shown =
            json(&vault.bob(&["records", "show", "z", stem, "-f", "json"]));
        shown["record"]["fingerprint"].clone()
    };
    let envelope = serde_json::json!({
        "schema_version": 1,
        "expect_records": {"pools": fingerprint("pools"), "updates": fingerprint("updates")},
        "ops": [
            {"op": "field.set", "stem": "updates", "field": "order", "value": "5"},
            {"op": "field.set", "stem": "pools", "field": "order", "value": "40"},
        ],
    });
    vault.write("envelope.json", &envelope.to_string());
    let input = vault.path.join("envelope.json");
    vault.bob(&["records", "update", "z", "-i", input.to_str().unwrap()]);
    settled("records update -i", &["meta", "updates", "retry", "pools"]);

    vault.bob(&[
        "records",
        "new",
        "z",
        "Aardvark",
        "-s",
        "status=to_write",
        "-s",
        "claim=Last by order.",
        "-s",
        "section=what",
        "-s",
        "role=fold",
        "-s",
        "host=[[z/meta]]",
        "-s",
        "order=90",
    ]);
    settled(
        "records new",
        &["meta", "updates", "retry", "pools", "aardvark"],
    );

    vault.bob(&[
        "capture",
        "@z/ Abacus\n- status:: to_write\n- claim:: Between two folds.\n- section:: what\n- role:: fold\n- host:: [[z/meta]]\n- order:: 35",
    ]);
    settled(
        "capture",
        &["meta", "updates", "retry", "abacus", "pools", "aardvark"],
    );
}
