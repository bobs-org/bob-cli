//! The rules on text alone. Filing and tidying with them is covered in
//! `file/tests.rs`, `records/tidy.rs`, and `tests/cli/`.

use super::*;

const HEAD: &str = "\
---
title: \"Which port?\"
created: 2026-12-22T19:30:41-0500
---

[[question|↑ Questions]]

## Notes

";
const AGENT: &str = "*2026-12-21 08:00 · 🤖 athena.k3* — ";
const FILED: &str = "*2026-12-22 19:30* — ";

fn is_port(link: &str) -> bool {
    link.split('|').next() == Some("dev#^port")
}

/// The physical line of the Answers bullet for `dev#^port`.
fn answers_line(contents: &str) -> Option<usize> {
    let bullet = RecordText::parse(contents).answers(is_port)?;
    Some(bullet.line + 1)
}

fn details(texts: &[&str], lead: &str) -> Vec<RecordDetail> {
    texts
        .iter()
        .map(|text| RecordDetail::new(text, lead))
        .collect()
}

fn insert(contents: &str, texts: &[&str]) -> String {
    let text = RecordText::parse(contents);
    let bullet = text.answers(is_port).expect("an Answers bullet");
    text.with_details(&bullet, &details(texts, FILED))
}

#[test]
fn the_answers_bullet_is_a_live_first_level_bullet_under_notes() {
    let bullet = format!("- {FILED}Answers [[dev#^port]].\n");
    for (record, line) in [
        (format!("{HEAD}{bullet}"), Some(10)),
        (format!("\u{feff}{HEAD}{bullet}"), Some(10)),
        (format!("{HEAD}{bullet}").replace('\n', "\r\n"), Some(10)),
        // An alias, no lead, and other links on the line all keep it one.
        (
            format!("{HEAD}- Answers [[dev#^port|Port]], see [[x]].\n"),
            Some(10),
        ),
        (format!("{HEAD}- A note.\n\n{bullet}"), Some(12)),
        (format!("{HEAD}### Part\n\n{bullet}"), Some(12)),
        // Another question's bullet does not get in the way.
        (
            format!("{HEAD}- {FILED}Answers [[dev#^pair]].\n{bullet}"),
            Some(11),
        ),
        // Two of them are no answer to which one counts.
        (format!("{HEAD}{bullet}{bullet}"), None),
        (format!("{HEAD}- A note.\n  {bullet}"), None),
        (format!("{HEAD}```md\n{bullet}```\n"), None),
        (format!("{HEAD}> {bullet}"), None),
        (format!("{HEAD}- This answers [[dev#^port]].\n"), None),
        (format!("{HEAD}- {FILED}See [[dev#^port]].\n"), None),
        (format!("{HEAD}Answers [[dev#^port]].\n"), None),
        (format!("{HEAD}## Source\n\n{bullet}"), None),
        (format!("---\nask: x\n---\n{bullet}"), None),
        (format!("---\n## Notes\n{bullet}---\n"), None),
    ] {
        assert_eq!(answers_line(&record), line, "{record}");
    }
}

#[test]
fn only_live_links_count() {
    let record = "---\nanswer: \"[[yaml]]\"\n---\n[[walk|↑]]\n> [[quote]]\n\
                  ```\n[[fence]]\n```\n- [[a#^b|c]] and [[d]]\n  - [[e]]\n";
    let text = RecordText::parse(record);
    let links: Vec<&str> = text.links().map(|(_, link)| link).collect();
    assert_eq!(links, ["walk|↑", "a#^b|c", "d", "e"]);
}

#[test]
fn new_rows_go_after_the_last_one_beneath_the_bullet() {
    let bullet = format!("- {FILED}Answers [[dev#^port]].\n");
    let fence = "  - Run:\n    ```sh\n\n    bob\n    ```\n";
    let mine = "- *2026-12-23 09:00* — Mine.\n";
    for (before, after, added) in [
        ("", "", "  - New.\n"),
        ("", mine, "  - New.\n"),
        ("  - Old.\n", mine, "  - New.\n"),
        (
            "  - Old.\n    - Deep.\n",
            "\n## Source\n\nx\n",
            "  - New.\n",
        ),
        (fence, "\n## Source\n", "  - New.\n"),
        // The first row there says how far a row is indented.
        ("\t- Old.\n", mine, "\t- New.\n"),
        ("    - Old.\n", "", "    - New.\n"),
        ("  Prose.\n    - Old.\n", "", "    - New.\n"),
    ] {
        let record = format!("{HEAD}{bullet}{before}{after}");
        let expected = format!("{HEAD}{bullet}{before}{added}{after}");
        assert_eq!(insert(&record, &["New."]), expected);
        assert_eq!(insert(&record, &[]), record);
        let crlf = |text: &str| text.replace('\n', "\r\n");
        assert_eq!(insert(&crlf(&record), &["New."]), crlf(&expected));
    }
}

#[test]
fn a_missing_final_line_end_stays_missing_only_below_a_later_note() {
    let bullet = format!("{HEAD}- {FILED}Answers [[dev#^port]].");
    assert_eq!(
        insert(&bullet, &["New.", "Two."]),
        format!("{bullet}\n  - New.\n  - Two.\n")
    );
    assert_eq!(
        insert(&bullet.replace('\n', "\r\n"), &["New."]),
        format!("{bullet}\n  - New.\n").replace('\n', "\r\n")
    );
    assert_eq!(
        insert(&format!("{bullet}\n- Mine."), &["New."]),
        format!("{bullet}\n  - New.\n- Mine.")
    );
}

#[test]
fn a_row_repeats_no_lead_that_its_parent_shows() {
    let stamped = format!("{AGENT}Signed.\n  - Deep.");
    let texts = ["Bare.\n  ```\n\n  x\n  ```", stamped.as_str()];
    let rows = |parent: &str| {
        let rows: Vec<String> = details(&texts, FILED)
            .iter()
            .flat_map(|detail| detail.rows(parent, "\t"))
            .collect();
        rows.join("\n")
    };
    let fence = "\t  ```\n\n\t  x\n\t  ```";
    for (parent, bare, signed) in
        [(FILED, "", AGENT), (AGENT, FILED, ""), ("", FILED, AGENT)]
    {
        assert_eq!(
            rows(parent),
            format!(
                "\t- {bare}Bare.\n{fence}\n\t- {signed}Signed.\n\t  - Deep."
            )
        );
    }
    // A stored Answers bullet that lost its lead leaves every row its own.
    let record = format!("{HEAD}- Answers [[dev#^port]].\n");
    assert_eq!(
        insert(&record, &["2026-01-05: not a date."]),
        format!("{record}  - {FILED}2026-01-05: not a date.\n")
    );
}

/// The answer of `^port`: signed by an agent unless `stamp` is `None`.
fn answer(stamp: Option<&str>, bullets: &[&str]) -> TaskDetails {
    TaskDetails {
        lead: Lead {
            stamp: stamp.map(str::to_owned),
            signer: stamp.map(|_| "athena.k3".to_owned()),
        },
        bullets: bullets.iter().map(|text| (*text).to_owned()).collect(),
    }
}

const SIGNED: Option<&str> = Some("2026-12-21 08:00");

/// Nest, and check that a second pass finds nothing left to do.
fn nest(contents: &str, answer: &TaskDetails) -> Option<(String, usize)> {
    let nested = RecordText::parse(contents).nest_details(answer)?;
    assert_eq!(RecordText::parse(&nested.0).nest_details(answer), None);
    Some(nested)
}

#[test]
fn flat_details_move_beneath_the_answer_with_its_lead() {
    let answer = answer(
        SIGNED,
        &[
            "Heat.\n  - Deep.",
            "2026-01-05: no date.",
            "Code:\n  ```\n\n  x\n  ```",
        ],
    );
    let flat = format!(
        "{HEAD}- {FILED}Answers [[dev#^port]].\n\
         - {AGENT}Heat.\n  - Deep.\n\
         - {AGENT}2026-01-05: no date.\n\
         - {AGENT}Code:\n  ```\n\n  x\n  ```\n\
         - *2026-12-23 09:00* — Mine.\n"
    );
    let nested = format!(
        "{HEAD}- {AGENT}Answers [[dev#^port]].\n  - Heat.\n    - Deep.\n  \
         - 2026-01-05: no date.\n  - Code:\n    ```\n\n    x\n    ```\n\
         - *2026-12-23 09:00* — Mine.\n"
    );
    assert_eq!(
        RecordText::parse(&flat).flat_answer_link(),
        Some("dev#^port")
    );
    assert_eq!(nest(&flat, &answer), Some((nested.clone(), 3)));
    // Line ends, a byte order mark, and a missing final line end stay.
    for style in [
        |text: &str| text.replace('\n', "\r\n"),
        |text: &str| format!("\u{feff}{text}"),
        |text: &str| text.trim_end().to_owned(),
    ] {
        assert_eq!(nest(&style(&flat), &answer), Some((style(&nested), 3)));
    }
}

#[test]
fn an_answer_typed_without_a_lead_has_the_filing_time() {
    let flat =
        format!("{HEAD}- {FILED}Answers [[dev#^port]].\n- {FILED}Heat.\n");
    let nested = format!("{HEAD}- {FILED}Answers [[dev#^port]].\n  - Heat.\n");
    assert_eq!(nest(&flat, &answer(None, &["Heat."])), Some((nested, 1)));
    // Nobody knows the time of a detail once that lead is gone.
    let flat = flat.replacen(FILED, "", 1);
    assert_eq!(nest(&flat, &answer(None, &["Heat."])), None);
}

#[test]
fn leads_stay_when_moving_one_up_would_lose_a_time_or_an_author() {
    let bryan = "*2026-12-22 20:00* — Mine.";
    let answer = answer(SIGNED, &["Heat.", bryan]);
    let heat = format!("- {AGENT}Heat.\n");
    let filed = format!("- {FILED}Answers [[dev#^port]].\n");
    let later = HEAD.replace("T19:30:41", "T19:31:00");
    let undated = HEAD.replace("created: 2026-12-22T19:30:41-0500\n", "");
    for (head, before, flat) in [
        // Two authors.
        (HEAD, filed.clone(), format!("{heat}- {bryan}\n")),
        // The record was created at another minute, or nobody knows when.
        (&later, filed.clone(), heat.clone()),
        (&undated, filed.clone(), heat.clone()),
        // The bullet holds a row or text already.
        (HEAD, format!("{filed}  - Older.\n"), heat.clone()),
        (HEAD, format!("{filed}  More.\n"), heat.clone()),
        // Its lead is not one that an older Bob wrote.
        (HEAD, "- Answers [[dev#^port]].\n".to_owned(), heat.clone()),
        (
            HEAD,
            format!("- {AGENT}Answers [[dev#^port]].\n"),
            heat.clone(),
        ),
    ] {
        let record = format!("{head}{before}{flat}");
        let count = flat.lines().count();
        let nested: String =
            flat.lines().map(|line| format!("  {line}\n")).collect();
        assert_eq!(
            nest(&record, &answer),
            Some((format!("{head}{before}{nested}"), count)),
            "{record}"
        );
    }
}

#[test]
fn only_what_an_older_bob_wrote_moves() {
    let bullets = ["Heat.\n  - Deep.", "Fans.", "Code:\n  ```\n  x\n  ```"];
    let answer = answer(SIGNED, &bullets);
    let filed = format!("- {FILED}Answers [[dev#^port]].\n");
    let heat = format!("- {AGENT}Heat.\n  - Deep.\n");
    let fans = format!("- {AGENT}Fans.\n");
    // Nothing here moves, though much of it starts like a detail.
    for notes in [
        format!("{filed}- {AGENT}Heat.\n"),
        format!("{filed}- {AGENT}Heat.\n  - Deeper.\n"),
        format!("{filed}{heat}  - Mine.\n"),
        format!("{filed}{heat}Mine.\n"),
        format!("{filed}- {AGENT}Fans.\n  More.\n"),
        format!("{filed}- {AGENT}Code:\n  ```\n  y\n  ```\n"),
        format!("{filed}- {FILED}Fans.\n"),
        format!("{filed}- *2026-01-05 00:00* — Fans.\n"),
        format!("{filed}- Fans.\n"),
        format!("{filed}* {AGENT}Fans.\n"),
        // Something else comes first.
        format!("{filed}- *2026-12-23 09:00* — Mine.\n{fans}"),
        format!("{filed}\nProse.\n\n{fans}"),
        format!("{filed}\n### Part\n\n{fans}"),
        format!("{filed}\n## Source\n\n{fans}"),
        format!("{fans}{filed}"),
        // The bullet holds the detail already, as it was or edited.
        format!("{filed}  - Fans.\n{fans}"),
        format!("{filed}  - {AGENT}Fans.\n{fans}"),
        format!("{filed}\t- Heat.\n\t  - Edited.\n{heat}"),
        // Nobody can say which Answers bullet they belong to.
        format!("{filed}{filed}{fans}"),
    ] {
        let record = format!("{HEAD}{notes}");
        assert_eq!(nest(&record, &answer), None, "{record}");
    }
    // The run stops at the first bullet that is not a detail, and one
    // detail moves only once.
    for rest in [
        format!("- *2026-12-23 09:00* — Mine.\n{heat}"),
        format!("- {AGENT}Fans.\n"),
        format!("- {AGENT}Heat.\n  - Edited.\n"),
    ] {
        assert_eq!(
            nest(&format!("{HEAD}{filed}{fans}\n{rest}"), &answer),
            Some((
                format!(
                    "{HEAD}- {AGENT}Answers [[dev#^port]].\n  - Fans.\n\n{rest}"
                ),
                1
            )),
            "{rest}"
        );
    }
}
