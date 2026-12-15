//! Golden bytes for every close-field writer and remover. Each case pins
//! the shape one legacy writer produced before it moved here.

use chrono::NaiveDate;

use super::*;

const DAY: &str = "2026-12-14";

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

#[test]
fn from_mark_maps_only_closing_marks() {
    assert_eq!(CloseStatus::from_mark('x'), Some(CloseStatus::Done));
    assert_eq!(CloseStatus::from_mark('X'), Some(CloseStatus::Done));
    assert_eq!(CloseStatus::from_mark('-'), Some(CloseStatus::Cancelled));
    for mark in [' ', '/', '*', '?', '>'] {
        assert_eq!(CloseStatus::from_mark(mark), None, "{mark:?}");
    }
    assert_eq!(CloseStatus::Done.field_key(), "completion");
    assert_eq!(CloseStatus::Cancelled.field_key(), "cancelled");
}

#[test]
fn set_done_appends_two_spaces_before_the_block_id() {
    let cases = [
        (
            "- [x] #task Done ^done",
            "- [x] #task Done  [completion:: 2026-12-14] ^done",
        ),
        (
            "- [x] #task Done",
            "- [x] #task Done  [completion:: 2026-12-14]",
        ),
        // Trailing spaces and tabs go; the gap before `^id` collapses.
        (
            "- [x] #task Done \t ^done \t",
            "- [x] #task Done  [completion:: 2026-12-14] ^done",
        ),
        // Every earlier completion is replaced, wherever it sat.
        (
            "- [x] #task Done [completion:: 2026-12-01] [created::2026-11-30] [completion::2026-12-02] ^done",
            "- [x] #task Done [created::2026-11-30]  [completion:: 2026-12-14] ^done",
        ),
        // An invalid trailing ID is just text.
        (
            "- [x] #task Done ^bad_id",
            "- [x] #task Done ^bad_id  [completion:: 2026-12-14]",
        ),
        // Cancelled fields are never touched by a Done write.
        (
            "- [x] #task Done [cancelled:: 2026-12-01] ^done",
            "- [x] #task Done [cancelled:: 2026-12-01]  [completion:: 2026-12-14] ^done",
        ),
        // An unclosed bracket is left alone.
        (
            "- [x] #task Done [completion:: 2026-12-01",
            "- [x] #task Done [completion:: 2026-12-01  [completion:: 2026-12-14]",
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(
            set_close(line, CloseStatus::Done, DAY, None),
            expected,
            "{line:?}"
        );
    }
}

#[test]
fn set_cancelled_rewrites_in_place_or_inserts_one_space_before_the_id() {
    let cases = [
        (
            "- [-] #task Drop ^drop",
            "- [-] #task Drop [cancelled:: 2026-12-14] ^drop",
        ),
        ("- [-] #task Drop", "- [-] #task Drop [cancelled:: 2026-12-14]"),
        // Trailing whitespace after the ID survives.
        (
            "- [-] #task Drop  ^drop \t",
            "- [-] #task Drop [cancelled:: 2026-12-14]  ^drop \t",
        ),
        (
            "- [-] #task Drop   ",
            "- [-] #task Drop [cancelled:: 2026-12-14]   ",
        ),
        // Only the first existing field is rewritten, in place.
        (
            "- [-] #task Drop [cancelled::2026-12-01] [created::2026-11-30] [cancelled:: 2026-12-02] ^drop",
            "- [-] #task Drop [cancelled:: 2026-12-14] [created::2026-11-30] [cancelled:: 2026-12-02] ^drop",
        ),
        // Completion fields are never touched by a Cancelled write.
        (
            "- [-] #task Drop [completion:: 2026-12-01] ^drop",
            "- [-] #task Drop [completion:: 2026-12-01] [cancelled:: 2026-12-14] ^drop",
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(
            set_close(line, CloseStatus::Cancelled, DAY, None),
            expected,
            "{line:?}"
        );
    }
}

#[test]
fn stamp_if_missing_inserts_at_the_anchor_unless_already_closed() {
    let line = "- [x] #task #ref [[ref/papers/a|A]] ^ref-a";
    let at = line.find("^ref-a").unwrap();
    assert_eq!(
        stamp_close_if_missing(line, CloseStatus::Done, DAY, None, at),
        "- [x] #task #ref [[ref/papers/a|A]] [completion:: 2026-12-14] ^ref-a"
    );
    let line = "- [-] #task #ref [[ref/papers/a|A]] ^ref-a";
    assert_eq!(
        stamp_close_if_missing(line, CloseStatus::Cancelled, DAY, None, at),
        "- [-] #task #ref [[ref/papers/a|A]] [cancelled:: 2026-12-14] ^ref-a"
    );
    // Either spelling of the same close keeps the line as is; the other
    // close's field does not.
    for kept in [
        "- [x] #task A [completion:: 2026-12-01] ^ref-a",
        "- [x] #task A ✅ 2026-12-01 ^ref-a",
    ] {
        let at = kept.find("^ref-a").unwrap();
        assert_eq!(
            stamp_close_if_missing(kept, CloseStatus::Done, DAY, None, at),
            kept
        );
    }
    let other = "- [x] #task A ❌ 2026-12-01 ^ref-a";
    let at = other.find("^ref-a").unwrap();
    assert_eq!(
        stamp_close_if_missing(other, CloseStatus::Done, DAY, None, at),
        "- [x] #task A ❌ 2026-12-01 [completion:: 2026-12-14] ^ref-a"
    );
}

#[test]
fn insert_at_never_checks_for_an_existing_close() {
    let line = "- [x] #task #ref [[ref/papers/a|Done ✅]] [created::2026-10-01] ^ref-a";
    let at = line.find("^ref-a").unwrap();
    assert_eq!(
        insert_close_at(line, CloseStatus::Done, "2026-10-01", None, at),
        "- [x] #task #ref [[ref/papers/a|Done ✅]] [created::2026-10-01] [completion:: 2026-10-01] ^ref-a"
    );
}

#[test]
fn clear_close_strips_both_keys_with_the_spaces_before_them() {
    let cases = [
        (
            "- [ ] #task Back [completion:: 2026-12-01] ^back",
            "- [ ] #task Back ^back",
        ),
        (
            "- [ ] #task Back [cancelled:: 2026-12-01] [fresh:: 2026-11-01] ^back",
            "- [ ] #task Back [fresh:: 2026-11-01] ^back",
        ),
        (
            "- [ ] #task Back\t[completion::2026-12-01] [cancelled:: 2026-12-02] [completion:: 2026-12-03]  ^back  ",
            "- [ ] #task Back ^back",
        ),
        // Unrelated lines only lose trailing spaces and tabs.
        ("- [ ] #task Back ^back \t", "- [ ] #task Back ^back"),
        // Parenthesized fields are not this remover's spelling.
        (
            "- [ ] #task Back (completion:: 2026-12-01) ^back",
            "- [ ] #task Back (completion:: 2026-12-01) ^back",
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(clear_close(line), expected, "{line:?}");
    }
}

#[test]
fn clear_close_status_normalizes_only_for_done() {
    let line = "- [*] #task Event [cancelled:: 2026-12-01] [completion:: 2026-12-02]   ^ev \t";
    assert_eq!(
        clear_close_status(line, CloseStatus::Done),
        "- [*] #task Event [cancelled:: 2026-12-01] ^ev"
    );
    assert_eq!(
        clear_close_status(line, CloseStatus::Cancelled),
        "- [*] #task Event [completion:: 2026-12-02]   ^ev \t"
    );
    let untouched = "- [*] #task Event   ";
    assert_eq!(
        clear_close_status(untouched, CloseStatus::Done),
        "- [*] #task Event"
    );
    assert_eq!(
        clear_close_status(untouched, CloseStatus::Cancelled),
        untouched
    );
}

#[test]
fn clear_close_fields_strips_every_inline_spelling() {
    let cases = [
        (
            "- [ ] Outcome #task [cancelled:: 2026-10-14] ^prj",
            "- [ ] Outcome #task ^prj",
        ),
        (
            "- [ ] Outcome #task (completion:: 2026-10-14) [ cancelled :: 2026-10-15] ^prj",
            "- [ ] Outcome #task ^prj",
        ),
        // Without a following space the field takes the spaces before it.
        (
            "- [ ] Outcome #task [completion:: 2026-10-14]",
            "- [ ] Outcome #task",
        ),
        (
            "- [ ] Outcome #task [created::2026-10-01] ^prj",
            "- [ ] Outcome #task [created::2026-10-01] ^prj",
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(clear_close_fields(line), expected, "{line:?}");
    }
}

#[test]
fn clear_if_dated_removes_only_the_matching_first_field() {
    let line = "- [*] #task Work [cancelled:: 2026-12-14] ^w";
    assert_eq!(
        clear_close_if_dated(line, CloseStatus::Cancelled, day(DAY)),
        "- [*] #task Work ^w"
    );
    assert_eq!(
        clear_close_if_dated(line, CloseStatus::Cancelled, day("2026-12-13")),
        line
    );
    // Only one whitespace byte before the field goes with it.
    assert_eq!(
        clear_close_if_dated(
            "- [*] #task Work  [cancelled::2026-12-14]",
            CloseStatus::Cancelled,
            day(DAY)
        ),
        "- [*] #task Work "
    );
    // The first field decides; a later matching one is kept.
    let two = "- [*] #task W [cancelled:: 2026-12-01] [cancelled:: 2026-12-14]";
    assert_eq!(
        clear_close_if_dated(two, CloseStatus::Cancelled, day(DAY)),
        two
    );
    for unchanged in [
        "- [*] #task W [cancelled:: bogus]",
        "- [*] #task W [cancelled:: 2026-12-14",
        "- [*] #task W",
    ] {
        assert_eq!(
            clear_close_if_dated(unchanged, CloseStatus::Cancelled, day(DAY)),
            unchanged
        );
    }
    assert_eq!(
        clear_close_if_dated(
            "- [*] #task W [completion:: 2026-12-14] ^w",
            CloseStatus::Done,
            day(DAY)
        ),
        "- [*] #task W ^w"
    );
}
