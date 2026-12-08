//! `bob audible search` over the public catalog: ranked rows, filed
//! stems, JSON, empty results, and marketplace hosts. Fake curl only.

use crate::support::*;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Output;

use super::audible_fake::{fixture, FakeAudible, ASIN, CANONICAL, STEM, TITLE};

fn vault(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    vault
}

fn search(vault: &PathBuf, fake: &FakeAudible, args: &[&str]) -> Output {
    let mut command = bob_command();
    command
        .arg("audible")
        .arg("search")
        .args(args)
        .arg("-b")
        .arg(vault);
    command.env("BOB_HIGHLIGHTS_CURL", &fake.curl);
    command.env("FAKE_CURL_ROOT", &fake.root);
    command.output().expect("run bob audible search")
}

fn serve_search(fake: &FakeAudible) {
    fake.serve_file(
        "search",
        200,
        "application/json",
        &fixture("search_four_thousand_weeks.json"),
    );
}

#[test]
fn search_prints_ranked_rows_and_drops_series_and_podcasts() {
    let temp = TempDir::new("bob-cli-audible-search-rows");
    let vault = vault(&temp);
    let fake = FakeAudible::new(&temp);
    serve_search(&fake);
    let output = search(&vault, &fake, &["four", "thousand", "weeks"]);
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains("1. Four Thousand Weeks")
            && out.contains("Time Management for Mortals")
            && out.contains(
                "by Oliver Burkeman · read by Oliver Burkeman · 6 h 13 min · 2021"
            )
            && out.contains(&format!("bob ref create {CANONICAL}"))
            && out.contains("2. Atomic Habits")
            && out.contains("bob ref create https://www.audible.com/pd/B07D23CFG1"),
        "expected ranked create rows:\n{}",
        format_output(&output)
    );
    assert!(
        !out.contains("A Series") && !out.contains("A Podcast"),
        "series and podcasts should be dropped:\n{}",
        format_output(&output)
    );
    let requests = fake.requests();
    assert!(
        requests.iter().any(|url| {
            url.contains("https://api.audible.com/1.0/catalog/products?keywords=four+thousand+weeks")
                && url.contains("num_results=5")
                && url.contains("products_sort_by=Relevance")
        }),
        "expected US catalog search URL, got {requests:?}"
    );
}

#[test]
fn search_marks_a_filed_book_by_stem() {
    let temp = TempDir::new("bob-cli-audible-search-filed");
    let vault = vault(&temp);
    write_file(
        &vault.join(format!("ref/books/{STEM}.md")),
        &format!(
            "---\ntitle: {TITLE}\nstatus: ready\nsource_url: \"{CANONICAL}\"\n---\n\n- [ ] ^ref\n"
        ),
    );
    let fake = FakeAudible::new(&temp);
    serve_search(&fake);
    let output = search(&vault, &fake, &["four", "thousand"]);
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains(&format!("filed: {STEM}"))
            && !out.contains(&format!("bob ref create {CANONICAL}")),
        "expected filed stem for {ASIN}:\n{}",
        format_output(&output)
    );
    assert!(
        out.contains("bob ref create https://www.audible.com/pd/B07D23CFG1"),
        "unfiled hits still print a create line:\n{}",
        format_output(&output)
    );
}

#[test]
fn search_json_prints_rows_with_filed_stem() {
    let temp = TempDir::new("bob-cli-audible-search-json");
    let vault = vault(&temp);
    write_file(
        &vault.join(format!("ref/books/{STEM}.md")),
        &format!(
            "---\ntitle: {TITLE}\nstatus: ready\nsource_url: \"{CANONICAL}\"\n---\n\n- [ ] ^ref\n"
        ),
    );
    let fake = FakeAudible::new(&temp);
    serve_search(&fake);
    let output = search(&vault, &fake, &["-j", "four", "thousand"]);
    assert_success(&output);
    assert_stdout_has_no_ansi(&output);
    let rows: Vec<Value> =
        serde_json::from_str(&stdout(&output)).expect("search json");
    assert_eq!(rows.len(), 2, "{}", format_output(&output));
    assert_eq!(rows[0]["asin"], ASIN);
    assert_eq!(rows[0]["marketplace"], "us");
    assert_eq!(rows[0]["title"], TITLE);
    assert_eq!(rows[0]["subtitle"], "Time Management for Mortals");
    assert_eq!(rows[0]["authors"], serde_json::json!(["Oliver Burkeman"]));
    assert_eq!(rows[0]["narrators"], serde_json::json!(["Oliver Burkeman"]));
    assert_eq!(rows[0]["duration_minutes"], 373);
    assert_eq!(rows[0]["released"], "2021");
    assert_eq!(rows[0]["canonical_url"], CANONICAL);
    assert_eq!(rows[0]["filed_stem"], STEM);
    assert_eq!(rows[1]["asin"], "B07D23CFG1");
    assert_eq!(rows[1]["filed_stem"], Value::Null);
}

#[test]
fn search_no_results_exits_one_with_hint() {
    let temp = TempDir::new("bob-cli-audible-search-empty");
    let vault = vault(&temp);
    let fake = FakeAudible::new(&temp);
    fake.serve("search", 200, "application/json", br#"{"products":[]}"#);
    let output = search(&vault, &fake, &["zzzzzz"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let err = stderr(&output);
    assert!(
        err.contains("error: no Audible books matched")
            && err.contains("hint: try fewer words or another --marketplace"),
        "expected empty-result hint:\n{}",
        format_output(&output)
    );
}

#[test]
fn search_json_no_results_prints_empty_array() {
    let temp = TempDir::new("bob-cli-audible-search-empty-json");
    let vault = vault(&temp);
    let fake = FakeAudible::new(&temp);
    fake.serve("search", 200, "application/json", br#"{"products":[]}"#);
    let output = search(&vault, &fake, &["--json", "zzzzzz"]);
    assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
    let rows: Vec<Value> =
        serde_json::from_str(&stdout(&output)).expect("empty json");
    assert!(rows.is_empty(), "{}", format_output(&output));
    assert!(
        stderr(&output)
            .contains("hint: try fewer words or another --marketplace"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn search_marketplace_hits_the_store_api_host() {
    let temp = TempDir::new("bob-cli-audible-search-uk");
    let vault = vault(&temp);
    let fake = FakeAudible::new(&temp);
    serve_search(&fake);
    let output = search(&vault, &fake, &["-m", "uk", "-l", "3", "atomic"]);
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains("bob ref create https://www.audible.co.uk/pd/1250834384"),
        "UK create line uses the UK host:\n{}",
        format_output(&output)
    );
    let requests = fake.requests();
    assert!(
        requests.iter().any(|url| {
            url.starts_with(
                "https://api.audible.co.uk/1.0/catalog/products?keywords=atomic",
            ) && url.contains("num_results=3")
        }),
        "expected UK catalog search URL, got {requests:?}"
    );
}

#[test]
fn search_missing_ref_dir_is_unfiled_not_an_error() {
    let temp = TempDir::new("bob-cli-audible-search-no-ref");
    let vault = vault(&temp);
    let fake = FakeAudible::new(&temp);
    serve_search(&fake);
    let output = search(&vault, &fake, &["four"]);
    assert_success(&output);
    assert!(
        stdout(&output).contains(&format!("bob ref create {CANONICAL}")),
        "missing ref/ treats hits as unfiled:\n{}",
        format_output(&output)
    );
}
