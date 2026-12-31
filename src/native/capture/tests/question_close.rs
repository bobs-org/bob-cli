//! How often a `!note:block-id` plans a filing, which is the slowest part of
//! its preview. What it does is covered in `tests/cli/question_bare_close.rs`.

use super::*;
use crate::native::{env::TestEnvGuard, questions::FILINGS_PLANNED};

const DEV: &str = "\
---
type: \"[[area]]\"
---
## Tasks

- [ ] #task Plain work ^plain
- [ ] #task Which port? [type:: QUESTION] ^port
- [/] #task How do I pair? [type:: QUESTION] ^pair
\t- 🅰️ **ANSWER:** *2026-12-21 08:00* — Run it. · [[question/pair|❓ record]]
- [ ] #task Set up the phone ^parent
\t- ![[dev#^port]]
";

/// Run `check` with a vault and the dry run of `draft` in it.
fn with_request<T>(
    draft: &str,
    check: impl FnOnce(&Path, CaptureRequest) -> T,
) -> T {
    let temp = tempfile::tempdir().expect("temp vault");
    let vault = temp.path().join("vault");
    std::fs::create_dir_all(vault.join("question")).expect("vault");
    let write = |path: PathBuf, text: &str| {
        std::fs::write(path, text).expect("write note");
    };
    write(vault.join("dev.md"), DEV);
    write(
        vault.join("question/pair.md"),
        "---\ntype:\n  - \"[[record]]\"\n  - \"[[question]]\"\n---\n",
    );
    let config = temp.path().join("config.yml");
    write(
        config.clone(),
        "questions:\n  type: QUESTION\n  album: question\n",
    );
    let day = vault.join("20261222.md");
    let _env = TestEnvGuard::set(&[
        ("BOB_CONFIG_FILE", Some(config.as_os_str())),
        ("BOB_DAY_FILE", Some(day.as_os_str())),
        ("BOB_NOW", Some(std::ffi::OsStr::new("2026-12-22 19:30:00"))),
    ]);
    let request = preview_context::preview_request(&vault, draft);
    check(&vault, request)
}

/// How many filings the whole dry run of `draft` plans.
fn filings_planned(draft: &str) -> usize {
    with_request(draft, |_, request| {
        FILINGS_PLANNED.with(|planned| planned.set(0));
        super::super::capture(request).expect("dry run");
        FILINGS_PLANNED.with(std::cell::Cell::get)
    })
}

/// Obsidian can write the record of a question while a draft declines it.
#[test]
fn a_record_that_appears_before_the_write_stops_a_decline() {
    with_request("!dev:port\n- record:: no", |vault, mut request| {
        request.dry_run = false;
        let record = vault.join("question/which_port.md");
        super::super::test_edit_before_commit(vec![Box::new(move || {
            std::fs::write(record, "Answers [[dev#^port]].\n").expect("record");
        })]);
        let error = super::super::capture(request).expect_err("a new record");
        assert!(error.message.contains("question"), "{}", error.message);
        let note = std::fs::read_to_string(vault.join("dev.md"));
        assert_eq!(note.expect("dev.md"), DEV);
    });
}

#[test]
fn a_bare_close_plans_one_filing_and_only_for_an_unfiled_question() {
    for (draft, wanted) in [
        ("Buy milk @dev", 0),
        ("!dev:plain", 0),
        // Already filed.
        ("!dev:pair", 0),
        // The form of the refusal is the one that was planned first.
        ("!dev:port", 1),
        ("!dev:port\n\n!dev:pair\n\n!dev:plain", 1),
        ("!dev:port\n- root:: dev", 1),
        // Closed without a record.
        ("!dev:port\n- record:: no", 0),
        // Finished with its parent, so only the last gate finds it.
        ("!dev:parent", 1),
    ] {
        assert_eq!(filings_planned(draft), wanted, "{draft}");
    }
}
