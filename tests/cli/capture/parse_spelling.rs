//! `spelling.words`: the words of a draft worth a spelling check.

use crate::support::*;
use serde_json::{json, Value};
use std::{fs, path::Path, process::Output};

fn run(args: &[&str], vault: &Path, config: Option<&Path>) -> Output {
    let mut command = bob_command();
    command
        .arg("capture-parse")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", "2026-12-28 12:00:00");
    if let Some(config) = config {
        command.env("BOB_CONFIG_FILE", config);
    }
    let output = command.output().expect("run bob capture-parse");
    assert_success(&output);
    output
}

fn words<'a>(
    draft: &'a str,
    vault: &Path,
    config: Option<&Path>,
) -> Vec<&'a str> {
    let output = run(&["-f", "json", "--", draft], vault, config);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("JSON");
    value["spelling"]["words"]
        .as_array()
        .expect("words")
        .iter()
        .map(|range| {
            let at = |index: usize| range[index].as_u64().expect("byte");
            &draft[at(0) as usize..at(1) as usize]
        })
        .collect()
}

#[test]
fn capture_parse_lists_words_without_a_vault() {
    let missing = Path::new("/nonexistent/bob-vault");
    let draft = "Ask teh dentist @health#Teeth %p1";
    let output = run(&["-f", "json", "--", draft], missing, None);
    let value: Value =
        serde_json::from_str(stdout(&output).trim()).expect("JSON");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["grammar"], 70);
    assert_eq!(value["input"], draft);
    assert_eq!(
        value["spelling"],
        json!({ "words": [[0, 3], [4, 7], [8, 15]] })
    );

    let human = run(&["--", draft], missing, None);
    assert!(!stdout(&human).contains("spelling"), "{}", stdout(&human));
}

#[test]
fn capture_parse_reads_only_the_free_text_fields_of_a_record() {
    let temp = TempDir::new("bob-cli-parse-spelling");
    let vault = temp.path().join("vault");
    fs::create_dir_all(&vault).expect("create vault");
    let config = temp.path().join("config.yml");
    write_file(&config, "{}\n");
    write_file(
        &vault.join("body.md"),
        "---\ntype: [[area]]\n---\n\n# Body\n",
    );
    write_file(
        &vault.join("eat.md"),
        concat!(
            "---\n",
            "type: [[album]]\n",
            "parent: \"[[body]]\"\n",
            "summary: Places to eat.\n",
            "record:\n",
            "  noun: restaurant\n",
            "  label: Restaurant\n",
            "  fields:\n",
            "    status:\n",
            "      values: {liked: Liked}\n",
            "    category: {}\n",
            "    tags: {list: true}\n",
            "    website: {values: url}\n",
            "---\n\n",
            "# Restaurants\n"
        ),
    );
    let words = |draft| words(draft, &vault, Some(&config));

    assert_eq!(
        words(concat!(
            "Ramen Nagi @eat/\n",
            "- status:: liked\n",
            "- category:: Noodel bar\n",
            "- website:: nagi\n",
            "- tags:: soup\n",
            "- tags:: brothy\n",
            "- Tasty broth",
        )),
        [
            "Ramen", "Nagi", "Noodel", "bar", "soup", "brothy", "Tasty",
            "broth"
        ]
    );
    // Two items: each record sits on its own item.
    assert_eq!(
        words(concat!(
            "Buy bowls\n",
            "\n",
            "Udon @eat/\n",
            "- status:: liked\n",
            "- category:: Noodel bar",
        )),
        ["Buy", "bowls", "Udon", "Noodel", "bar"]
    );
    // The template's own value is prose. What its rows fill in is data.
    assert_eq!(
        words(concat!(
            "{0} @eat/ %t\n",
            "- status:: {1}\n",
            "- category:: Noodel bar\n",
            "\n",
            "\"Ramen Nagi\" liked",
        )),
        ["Noodel", "bar"]
    );
}
