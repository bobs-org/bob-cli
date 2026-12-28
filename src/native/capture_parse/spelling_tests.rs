use super::*;
use crate::native::capture_language::spelling::SpanProse;
use proptest::prelude::*;

fn parse(draft: &str) -> CaptureParseResult {
    CaptureParseResult::new(
        draft.to_string(),
        &EditorParseOptions::routing_off(),
    )
}

fn words(draft: &str) -> Vec<&str> {
    parse(draft)
        .spelling
        .words
        .iter()
        .map(|[start, end]| &draft[*start..*end])
        .collect()
}

/// The sample drafts of the design research. The digits say, for each
/// `reciept` in order, whether Bob lists it as a word.
#[test]
fn sample_drafts_list_their_prose() {
    for (listed, draft) in [
        ("10", "Send reciept @reciept"),
        ("10", "🍏 Cafe\u{301} reciept #reciept"),
        // An alias is text the reader sees.
        ("1001", "Check reciept [[reciept#reciept|reciept]]"),
        ("10", "Link reciept ((reciept))"),
        ("110", "Check reciept\n- [ ] reciept ^reciept"),
        ("100", "reciept &reciept:reciept"),
        ("10", "Check reciept %sase: reciept"),
        ("10", "Check reciept\n```sase\nreciept\n```"),
        ("1", "x fixed reciept"),
        ("10", "x fixed reciept [[reciept]]"),
        ("0", "!reciept"),
        ("0", "https://reciept.test"),
        ("10", "Email reciept to reciept@exmple.test"),
        ("10", "Read reciept at https://exmple.test/reciept"),
        ("01", "Review `word reciept here` for reciept"),
        ("10", "Fix reciept at src/reciept.swift"),
        // A TODO header is not a span, so its owner is ordinary text.
        ("111", "Send reciept to TODO(reciept): reciept"),
        ("1000", "Try reciept @reciept+reciept %o:reciept"),
        ("101", "Fix reciept\n\n@reciept Repair reciept"),
        ("1", "Please log reciept %z1415"),
        ("10", "Check reciept against recieptCode"),
        // A drawer title is prose.
        ("111", "Do reciept\n- **reciept**\n  - reciept"),
        (
            "10",
            "Bring reciept for [link](https://example.org/reciept)",
        ),
        ("10", "%t Send reciept {0}\n\nreciept"),
        ("0", "See [details](reciept) today"),
        ("11", "Mention (reciept) or 'reciept'"),
        ("0", "Open reciept.md"),
        // A slash makes the whole run technical.
        ("0", "reciept/voucher overdue"),
        // One backtick opens no code.
        ("1", "Check `reciept"),
        ("1", "Return to reciept ASAP"),
        ("1", "Cover reciept in **bold**"),
        (
            "1110",
            "Fix the reciept\n- [ ] Verify reciept\r\n- [ ] reciept ^reciept",
        ),
        ("1", "Discuss Brien's reciept with Zoë"),
        ("1", "Re-read reciept’s details"),
        ("1", "Discuss reciept with @yourname"),
        ("0", "See `word` then `reciept code`"),
        ("1", "Review [reciept now](wiki)"),
        // One letter outside the Latin script rules out the word.
        ("0", "reciept周"),
    ] {
        let ranges = parse(draft).spelling.words;
        let got: String = draft
            .match_indices("reciept")
            .map(|(at, word)| {
                if ranges.contains(&[at, at + word.len()]) {
                    '1'
                } else {
                    '0'
                }
            })
            .collect();
        assert_eq!(got, listed, "{draft:?}: {:?}", words(draft));
    }
}

#[test]
fn spelling_is_always_there_and_comes_last() {
    let json = success_json(&parse("Ask teh dentist"));
    assert!(
        json.ends_with(r#","spelling":{"words":[[0,3],[4,7],[8,15]]}}"#),
        "{json}"
    );
    for empty in ["", "@work", "+5", "=3", "@work^ship", "Fix #"] {
        let json = success_json(&parse(empty));
        let words = if empty == "Fix #" { "[0,3]" } else { "" };
        assert!(
            json.ends_with(&format!(r#","spelling":{{"words":[{words}]}}}}"#)),
            "{empty:?}: {json}"
        );
    }
}

#[test]
fn only_prose_spans_are_read() {
    for (draft, expected) in [
        (
            "Fix trip ~~work:foo|see ~~work:bar",
            vec!["Fix", "trip", "see"],
        ),
        ("Fix ~work:foo teh ~~work:bar", vec!["Fix", "teh"]),
        ("Buy it @home#Teeth %p1 %s2 %o:agent", vec!["Buy", "it"]),
        (
            "Do it @work\n- #plan\n  - teh plan",
            vec!["Do", "it", "teh", "plan"],
        ),
        (
            "@@errand\nBuy teh\n\nCall bnak",
            vec!["Buy", "teh", "Call", "bnak"],
        ),
        ("x\n- 1 wired teh lexer", vec!["wired", "teh", "lexer"]),
        ("Fix it\n```rust\nteh code\n```", vec!["Fix", "it"]),
        ("One %% teh\n\nTwo", vec!["One", "Two"]),
        ("One\r\n- teh\r\rTwo", vec!["One", "teh", "Two"]),
    ] {
        assert_eq!(words(draft), expected, "{draft:?}");
    }
}

#[test]
fn unfinished_markers_hold_no_words() {
    for (draft, expected) in [
        ("Fix @recie", vec!["Fix"]),
        ("Fix #recie", vec!["Fix"]),
        ("Fix ((recie", vec!["Fix"]),
        ("Fix [[recie", vec!["Fix"]),
        ("Fix [[note|recie", vec!["Fix", "recie"]),
        ("Fix &recie", vec!["Fix"]),
        ("Fix ~recie", vec!["Fix"]),
        ("Fix %recie", vec!["Fix"]),
        ("Fix teh ~~", vec!["Fix", "teh"]),
    ] {
        assert_eq!(words(draft), expected, "{draft:?}");
    }
}

#[test]
fn templates_list_their_own_text_only() {
    for (draft, expected) in [
        (
            "%t Meet {0} teh day\n\nAnn, bnak\n\"Bo\", c",
            vec!["Meet", "teh", "day"],
        ),
        ("%t Un{0}ed {0}ing {0}, teh", vec!["teh"]),
        (
            "Say {{x}} teh {0} %t\n- and bnak\n\nrow",
            vec!["Say", "teh", "and", "bnak"],
        ),
        ("%t Meet {0} teh\n\n\"an open quote", vec!["Meet", "teh"]),
    ] {
        assert_eq!(words(draft), expected, "{draft:?}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn words_are_whole_ordered_and_clear_of_syntax(
        parts in proptest::collection::vec(
            prop_oneof![
                proptest::sample::select(vec![
                    "teh", "reciept’s", "Cafe\u{301}", "🍏", "周", "re-do",
                    "@work", "@work+ship", "@work^", "@@home", "#bug", "#",
                    "%p1", "%c", "%t", "%", "%sase:", "%sase: #plan x",
                    "&a:b", "~a:b|see", "~~a:b", "~~", "*a:b", "!a:b",
                    "[[a#b|c]]", "[[a", "((q", "((q))", "`code`", "`",
                    "[t](u)", "[k:: v]", "**D**", "%%", "{0}", "{{", "^id",
                    "x", "x1", "=3", "+5", "> @b", "TODO:", "https://a.b/c",
                ]).prop_map(str::to_string),
                "\\PC{0,4}",
            ],
            0..12,
        ),
        joins in proptest::collection::vec(
            proptest::sample::select(vec![
                " ", " ", "", "\n- ", "\n  - ", "\r\n", "\r", "\n\n",
                "\n```sase\n", "\n```\n", "\n- [ ] ",
            ]),
            12,
        ),
    ) {
        let draft: String = parts
            .iter()
            .zip(&joins)
            .flat_map(|(part, join)| [part.as_str(), join])
            .collect();
        let result = parse(&draft);
        let mut end = 0;
        for [from, to] in result.spelling.words {
            prop_assert!(end <= from && from < to, "{draft:?}");
            end = to;
            let word = draft.get(from..to);
            prop_assert!(
                word.is_some_and(|word| !word.contains(char::is_whitespace)),
                "{draft:?}: {word:?}"
            );
            for span in &result.spans {
                prop_assert!(
                    span.kind.prose() == SpanProse::Prose
                        || span.end <= from
                        || to <= span.start,
                    "{draft:?}: {word:?} in {:?}", span.kind
                );
            }
        }
    }
}
