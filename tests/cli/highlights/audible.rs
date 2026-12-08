//! Audible link identity in `bob ref create` and `bob ref find`:
//! teaching refusals (exit 2) for anything but one book and for `-L`/`-H`,
//! canonical dedupe against tracking-parameter records, and `audible:`
//! find keys. Book links are pure (no fetch), so every refusal and dedupe
//! hit happens before any capture: the network fakes fail when invoked.

use crate::support::*;
use std::path::{Path, PathBuf};
use std::process::Output;

const ASIN: &str = "1250834384";
const CANONICAL: &str = "https://www.audible.com/pd/1250834384";
/// A legacy ref whose `source_url` still carries tracking parameters.
const LEGACY_SOURCE: &str =
    "https://www.audible.com/pd/1250834384?source_code=AUDORAPV9230419&pf_rd_p=ref";
const LEGACY_NOTE: &str = "ref/books/four_thousand_weeks.md";

fn vault_with_area(temp: &TempDir) -> PathBuf {
    let vault = temp.path().join("vault");
    write_file(&vault.join("sase.md"), "---\ntype: [[area]]\n---\n");
    vault
}

fn write_legacy_ref(vault: &Path) {
    write_file(
        &vault.join(LEGACY_NOTE),
        &format!(
            "---\ntitle: Four Thousand Weeks\nstatus: ready\nsource_url: \"{LEGACY_SOURCE}\"\nsource_pdf: lib/books/four_thousand_weeks.pdf\n---\n\n- [ ] ^ref\n"
        ),
    );
}

fn create(vault: &Path, args: &[&str]) -> Output {
    let mut command = bob_command();
    command
        .arg("ref")
        .arg("create")
        .args(args)
        .arg("-b")
        .arg(vault);
    command
        .env("BOB_HIGHLIGHTS_CURL", "/bin/false")
        .env("BOB_WEB_CLIP_ADAPTER", "/bin/false");
    command.output().expect("run bob ref create")
}

fn assert_refusal(output: &Output, code: i32, message: &str, hint: &str) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        format_output(output)
    );
    let err = stderr(output);
    assert!(
        err.contains(&format!("error: {message}")),
        "expected `error: {message}`:\n{}",
        format_output(output)
    );
    assert!(
        err.contains(&format!("hint: {hint}")),
        "expected `hint: {hint}`:\n{}",
        format_output(output)
    );
}

#[test]
fn create_refuses_everything_but_one_book_with_teaching_hints() {
    let temp = TempDir::new("bob-cli-audible-refusals");
    let vault = vault_with_area(&temp);
    let book = CANONICAL.to_string();
    let author = "https://www.audible.com/author/Oliver-Burkeman/B0012345678"
        .to_string();
    let series =
        "https://www.audible.com/series/My-Series/B0012345678".to_string();
    let search =
        "https://www.audible.com/search?keywords=productivity".to_string();
    let library = "https://www.audible.com/library/titles".to_string();
    let wishlist = "https://www.audible.com/wl".to_string();
    let podcast = "https://www.audible.com/podcast/xyz".to_string();
    let other = "https://www.audible.com/foo/bar".to_string();
    let help_host = "https://help.audible.com/pd/1250834384".to_string();
    let amazon = "https://www.amazon.com/dp/B08XZY5ZF7".to_string();
    let amazon_uk =
        "https://www.amazon.co.uk/gp/product/1473564956".to_string();
    const AUTHOR_HINT: &str =
        "share one book's link from the Audible app (⋯ → Share)";
    const SERIES_HINT: &str = "capture each book by its own link";
    const SHARE_BOOK: &str = "share the book's link (audible.com/pd/…), or find it with bob audible search <title>";
    const AMAZON_HINT: &str = "for an audiobook, share its link from the Audible app (audible.com/pd/…); for a print book, file your own Markdown with -t books, or find it with bob audible search <title>";
    // `help.audible.com` is an ordinary article URL, so it is not an
    // Audible refusal: it reaches the missing-parent error instead.
    let rows: Vec<(Vec<&str>, String, &str)> = vec![
        (
            vec![&author, "-P", "sase"],
            format!("Audible author pages are not references: {author}"),
            AUTHOR_HINT,
        ),
        (
            vec![&series, "-P", "sase"],
            format!("Audible series are not references: {series}"),
            SERIES_HINT,
        ),
        (
            vec![&search, "-P", "sase"],
            format!("not an Audible book link: {search}"),
            SHARE_BOOK,
        ),
        (
            vec![&library, "-P", "sase"],
            format!("not an Audible book link: {library}"),
            SHARE_BOOK,
        ),
        (
            vec![&wishlist, "-P", "sase"],
            format!("not an Audible book link: {wishlist}"),
            SHARE_BOOK,
        ),
        (
            vec![&podcast, "-P", "sase"],
            format!("not an Audible book link: {podcast}"),
            SHARE_BOOK,
        ),
        (
            vec![&other, "-P", "sase"],
            format!("not an Audible book link: {other}"),
            SHARE_BOOK,
        ),
        (
            vec![&amazon, "-P", "sase"],
            format!("Amazon product pages are not references: {amazon}"),
            AMAZON_HINT,
        ),
        (
            vec![&amazon_uk, "-P", "sase"],
            format!("Amazon product pages are not references: {amazon_uk}"),
            AMAZON_HINT,
        ),
        (
            vec![&book, "-L", "-P", "sase"],
            "--listen does not apply to Audible books: the book is already audio"
                .to_string(),
            "drop -L; listen in the Audible app",
        ),
        (
            vec![&book, "-H", "saved.html", "-P", "sase"],
            "--html does not apply to Audible links: bob reads books from Audible's public catalog"
                .to_string(),
            "drop -H",
        ),
        (
            vec!["https://example.com/a", &book, "-P", "sase"],
            format!("Audible books are captured one at a time: {book}"),
            "run bob ref create once per book",
        ),
    ];
    for (args, message, hint) in rows {
        let mut with_dry = args.clone();
        with_dry.push("-d");
        let output = create(&vault, &with_dry);
        assert_refusal(&output, 2, &message, hint);
    }
    // A subdomain book-shaped URL is not Audible at all: it is an
    // ordinary article URL and reaches the missing-parent error.
    let output = create(&vault, &[&help_host, "-d"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("--parent is required")
            && !stderr(&output).contains("not an Audible book link"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn create_dedupes_every_spelling_against_a_tracking_parameter_record() {
    let temp = TempDir::new("bob-cli-audible-dedupe");
    let vault = vault_with_area(&temp);
    write_legacy_ref(&vault);
    for target in [
        CANONICAL.to_string(),
        format!("https://www.audible.com/pd/Four-Thousand-Weeks/{ASIN}"),
        format!("https://m.audible.com/pd/{ASIN}"),
        format!("https://audible.com/pd/{ASIN}"),
        format!(
            "https://www.audible.com/pd/{ASIN}?source_code=x&pf_rd_p=y#frag"
        ),
        format!("https://www.audible.com/webplayer?asin={ASIN}"),
        format!("https://www.audible.com/ac/x/{ASIN}"),
    ] {
        let output = create(&vault, &[&target]);
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        assert!(
            stderr(&output).contains("already captured")
                && stderr(&output).contains(LEGACY_NOTE),
            "{target}: expected the already-captured refusal:\n{}",
            format_output(&output)
        );
    }
    // A different ASIN is not the same reference: it reaches the
    // missing-parent error instead of a dedupe refusal.
    let output = create(&vault, &["https://www.audible.com/pd/1473564956"]);
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    assert!(
        stderr(&output).contains("--parent is required")
            && !stderr(&output).contains("already captured"),
        "{}",
        format_output(&output)
    );
}

#[test]
fn find_resolves_every_audible_spelling_and_audible_keys() {
    let temp = TempDir::new("bob-cli-audible-find");
    let vault = temp.path().join("vault");
    write_legacy_ref(&vault);
    for query in [
        CANONICAL.to_string(),
        format!("https://www.audible.com/pd/Four-Thousand-Weeks/{ASIN}?source_code=x"),
        format!("https://m.audible.com/pd/{ASIN}"),
        format!("https://www.audible.com/webplayer?asin={ASIN}"),
    ] {
        let output = bob_command()
            .arg("ref")
            .arg("find")
            .arg(&query)
            .arg("-f")
            .arg("json")
            .env("BOB_DIR", &vault)
            .output()
            .expect("run bob ref find");
        assert_success(&output);
        let document: serde_json::Value =
            serde_json::from_str(&stdout(&output)).unwrap_or_else(|error| {
                panic!("parse find JSON: {error}\n{}", format_output(&output))
            });
        let result = &document["results"][0];
        assert_eq!(result["query_kind"], "url", "{query}: {result}");
        assert_eq!(result["verdict"], "in_library", "{query}: {result}");
        assert_eq!(result["keys"][0], CANONICAL, "{query}: {result}");
        assert!(
            result["keys"]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|key| key
                    == &serde_json::Value::String(
                        "audible:us:1250834384".to_string()
                    ))),
            "{query}: expected the audible: key in {result}"
        );
        assert_eq!(
            result["matches"][0]["matched_key"], CANONICAL,
            "{query}: {result}"
        );
    }
    for (query, expected_key) in [
        ("audible:us:1250834384", "audible:us:1250834384"),
        ("AUDIBLE:US:1250834384", "audible:us:1250834384"),
        ("audible:1250834384", "audible:us:1250834384"),
    ] {
        let output = bob_command()
            .arg("ref")
            .arg("find")
            .arg(query)
            .arg("-f")
            .arg("json")
            .env("BOB_DIR", &vault)
            .output()
            .expect("run bob ref find");
        assert_success(&output);
        let document: serde_json::Value =
            serde_json::from_str(&stdout(&output)).unwrap_or_else(|error| {
                panic!("parse find JSON: {error}\n{}", format_output(&output))
            });
        let result = &document["results"][0];
        assert_eq!(result["query_kind"], "audible", "{query}: {result}");
        assert_eq!(result["verdict"], "in_library", "{query}: {result}");
        assert_eq!(
            result["matches"][0]["matched_key"], expected_key,
            "{query}: {result}"
        );
    }
}
