//! Golden bytes for every close-field writer and remover. Each case pins
//! the shape one legacy writer produced before it moved here.

use chrono::{NaiveDate, NaiveDateTime};

use super::*;

const DAY: &str = "2026-12-14";

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn minute(text: &str) -> Option<NaiveDateTime> {
    Some(NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").unwrap())
}

/// The witnessed minute every `minute_cases` vector closes with.
fn at_1942() -> Option<NaiveDateTime> {
    minute("2026-12-14T19:42")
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
        // A Done write strips a properly closed cancelled field.
        (
            "- [x] #task Done [cancelled:: 2026-12-01] ^done",
            "- [x] #task Done  [completion:: 2026-12-14] ^done",
        ),
        // An unclosed bracket is left alone.
        (
            "- [x] #task Done [completion:: 2026-12-01",
            "- [x] #task Done [completion:: 2026-12-01  [completion:: 2026-12-14]",
        ),
        // Unclosed cancelled text stays, including a following field
        // (bob-cli-yk).
        (
            "- [x] #task Done [cancelled:: oops",
            "- [x] #task Done [cancelled:: oops  [completion:: 2026-12-14]",
        ),
        (
            "- [x] #task Done [cancelled:: oops [priority:: 2] ^done",
            "- [x] #task Done [cancelled:: oops [priority:: 2]  [completion:: 2026-12-14] ^done",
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
        // A Cancelled write strips a properly closed completion field
        // (bob-cli-yl).
        (
            "- [-] #task Drop [completion:: 2026-12-01] ^drop",
            "- [-] #task Drop [cancelled:: 2026-12-14] ^drop",
        ),
        // Unclosed completion text stays, including a following field.
        (
            "- [-] #task Drop [completion:: oops [priority:: 2] ^drop",
            "- [-] #task Drop [completion:: oops [priority:: 2] [cancelled:: 2026-12-14] ^drop",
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

// Close-minute goldens. Cases marked "JS" copy the expected bytes of
// `tests/fixtures/task_close_fields/vectors.json` (`minute_cases` /
// `minute_clears`) verbatim where the Rust family writes the same bytes:
// status `x` with reappend placement is `set_close(Done)`, status `-` with
// placement `upsert` is `set_close(Cancelled)`, clear `x-` is
// `clear_close`, and clear `-` is `clear_close_status(Cancelled)`. The
// rest pin Rust's own bytes.

/// `(line, status, minute, with minute, without minute)`.
type MinuteCase = (
    &'static str,
    CloseStatus,
    Option<NaiveDateTime>,
    &'static str,
    &'static str,
);

fn assert_minute_cases(cases: &[MinuteCase]) {
    for &(line, status, minute, set, date_only) in cases {
        assert_eq!(set_close(line, status, DAY, minute), set, "{line:?}");
        assert_eq!(
            set_close(line, status, DAY, None),
            date_only,
            "{line:?} date-only"
        );
    }
}

#[test]
fn set_close_places_a_witnessed_minute_js_parity() {
    use CloseStatus::{Cancelled, Done};
    assert_minute_cases(&[
        (
            "- [x] #task Plain",
            Done,
            at_1942(),
            "- [x] #task Plain [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14]",
            "- [x] #task Plain  [completion:: 2026-12-14]",
        ),
        (
            "- [x] #task With block ^abc-1",
            Done,
            at_1942(),
            "- [x] #task With block [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^abc-1",
            "- [x] #task With block  [completion:: 2026-12-14] ^abc-1",
        ),
        (
            "- [-] #task Plain",
            Cancelled,
            at_1942(),
            "- [-] #task Plain [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14]",
            "- [-] #task Plain [cancelled:: 2026-12-14]",
        ),
        // `created_at` keeps its bytes; `closed_at` goes first.
        (
            "- [x] #task Born [created_at:: 2026-12-10T09:00] [created::2026-12-10] ^b",
            Done,
            at_1942(),
            "- [x] #task Born [closed_at:: 2026-12-14T19:42] [created_at:: 2026-12-10T09:00] [created::2026-12-10]  [completion:: 2026-12-14] ^b",
            "- [x] #task Born [created_at:: 2026-12-10T09:00] [created::2026-12-10]  [completion:: 2026-12-14] ^b",
        ),
        (
            "- [x] #task Fresh [fresh:: 2026-12-12] [created::2026-12-01] ^f",
            Done,
            at_1942(),
            "- [x] #task Fresh [fresh:: 2026-12-12] [closed_at:: 2026-12-14T19:42] [created::2026-12-01]  [completion:: 2026-12-14] ^f",
            "- [x] #task Fresh [fresh:: 2026-12-12] [created::2026-12-01]  [completion:: 2026-12-14] ^f",
        ),
        // A re-close strips the stale minute first, so it keeps the
        // family's spacing with or without a new one.
        (
            "- [x] #task Reclosed [closed_at:: 2026-12-01T08:00] [completion:: 2026-12-01] ^abc",
            Done,
            at_1942(),
            "- [x] #task Reclosed [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^abc",
            "- [x] #task Reclosed  [completion:: 2026-12-14] ^abc",
        ),
        (
            "- [-] #task Done then cancelled [closed_at:: 2026-12-01T08:00] [completion:: 2026-12-01] ^abc",
            Cancelled,
            at_1942(),
            "- [-] #task Done then cancelled [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^abc",
            "- [-] #task Done then cancelled [cancelled:: 2026-12-14] ^abc",
        ),
        // Another day's minute is no witness of this close.
        (
            "- [x] #task Other day",
            Done,
            minute("2026-12-13T23:59"),
            "- [x] #task Other day  [completion:: 2026-12-14]",
            "- [x] #task Other day  [completion:: 2026-12-14]",
        ),
        // Every repeat spelling stays date-only.
        (
            "- [x] #task Water [repeat:: every day] ^w",
            Done,
            at_1942(),
            "- [x] #task Water [repeat:: every day]  [completion:: 2026-12-14] ^w",
            "- [x] #task Water [repeat:: every day]  [completion:: 2026-12-14] ^w",
        ),
        (
            "- [x] #task Water (repeat:: every day) ^w",
            Done,
            at_1942(),
            "- [x] #task Water (repeat:: every day)  [completion:: 2026-12-14] ^w",
            "- [x] #task Water (repeat:: every day)  [completion:: 2026-12-14] ^w",
        ),
        (
            "- [-] #task Water 🔁 every day ^w",
            Cancelled,
            at_1942(),
            "- [-] #task Water 🔁 every day [cancelled:: 2026-12-14] ^w",
            "- [-] #task Water 🔁 every day [cancelled:: 2026-12-14] ^w",
        ),
        // The resolver refuses an open checkbox and an untagged line.
        (
            "- [ ] #task Still open",
            Done,
            at_1942(),
            "- [ ] #task Still open  [completion:: 2026-12-14]",
            "- [ ] #task Still open  [completion:: 2026-12-14]",
        ),
        (
            "- [x] Untagged ^u",
            Done,
            at_1942(),
            "- [x] Untagged  [completion:: 2026-12-14] ^u",
            "- [x] Untagged  [completion:: 2026-12-14] ^u",
        ),
        (
            "\t- [x] #task Indented child ^kid",
            Done,
            at_1942(),
            "\t- [x] #task Indented child [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^kid",
            "\t- [x] #task Indented child  [completion:: 2026-12-14] ^kid",
        ),
        (
            "> - [-] #task Quoted ^q",
            Cancelled,
            at_1942(),
            "> - [-] #task Quoted [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^q",
            "> - [-] #task Quoted [cancelled:: 2026-12-14] ^q",
        ),
    ]);
}

#[test]
fn set_close_places_a_witnessed_minute_rust_families() {
    use CloseStatus::{Cancelled, Done};
    assert_minute_cases(&[
        // Rust Cancel upserts with one space where the JS re-append
        // leaves two; with a minute both re-emit the same run.
        (
            "- [-] #task With block ^abc-1",
            Cancelled,
            at_1942(),
            "- [-] #task With block [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^abc-1",
            "- [-] #task With block [cancelled:: 2026-12-14] ^abc-1",
        ),
        // A Done write strips `[cancelled::]`, matching the JS twin.
        (
            "- [x] #task Cancelled then done [closed_at:: 2026-12-02T08:00] [cancelled:: 2026-12-02] ^abc",
            Done,
            at_1942(),
            "- [x] #task Cancelled then done [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^abc",
            "- [x] #task Cancelled then done  [completion:: 2026-12-14] ^abc",
        ),
        // A Cancelled rewrite in place over a stale minute.
        (
            "- [-] #task Drop [closed_at:: 2026-12-01T08:00] [cancelled:: 2026-12-01] ^drop",
            Cancelled,
            at_1942(),
            "- [-] #task Drop [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^drop",
            "- [-] #task Drop [cancelled:: 2026-12-14] ^drop",
        ),
        // Every stale minute goes, wherever it sat.
        (
            "- [x] #task Two [closed_at:: 2026-12-01T08:00] middle [closed_at:: 2026-12-02T08:00] ^two",
            Done,
            at_1942(),
            "- [x] #task Two middle [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^two",
            "- [x] #task Two middle  [completion:: 2026-12-14] ^two",
        ),
    ]);
}

#[test]
fn set_close_keeps_a_trailing_newline() {
    assert_eq!(
        set_close(
            "- [-] #task Line [closed_at:: 2026-12-01T08:00] ^l\r\n",
            CloseStatus::Cancelled,
            DAY,
            at_1942()
        ),
        "- [-] #task Line [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^l\r\n"
    );
}

#[test]
fn insert_and_stamp_place_a_witnessed_minute_over_a_stale_one() {
    let line = "- [x] #task #ref [[ref/papers/a|A]] ^ref-a";
    let at = line.find("^ref-a").unwrap();
    assert_eq!(
        insert_close_at(line, CloseStatus::Done, DAY, at_1942(), at),
        "- [x] #task #ref [[ref/papers/a|A]] [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^ref-a"
    );
    assert_eq!(
        stamp_close_if_missing(line, CloseStatus::Done, DAY, at_1942(), at),
        "- [x] #task #ref [[ref/papers/a|A]] [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^ref-a"
    );
    // `at` indexes the input; the stale minute goes after the insert.
    let stale = "- [-] #task #ref [[ref/papers/a|A]] [closed_at:: 2026-12-01T08:00] ^ref-a";
    let at = stale.find("^ref-a").unwrap();
    assert_eq!(
        insert_close_at(stale, CloseStatus::Cancelled, DAY, at_1942(), at),
        "- [-] #task #ref [[ref/papers/a|A]] [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^ref-a"
    );
    assert_eq!(
        stamp_close_if_missing(stale, CloseStatus::Cancelled, DAY, None, at),
        "- [-] #task #ref [[ref/papers/a|A]] [cancelled:: 2026-12-14] ^ref-a"
    );
    // Another day's minute stays date-only.
    assert_eq!(
        insert_close_at(
            stale,
            CloseStatus::Cancelled,
            "2026-12-13",
            at_1942(),
            at
        ),
        "- [-] #task #ref [[ref/papers/a|A]] [cancelled:: 2026-12-13] ^ref-a"
    );
    // A line that already records the close is not a write: its minute
    // stays.
    let kept = "- [x] #task A [closed_at:: 2026-12-01T08:00] [completion:: 2026-12-01] ^ref-a";
    let at = kept.find("^ref-a").unwrap();
    assert_eq!(
        stamp_close_if_missing(kept, CloseStatus::Done, DAY, at_1942(), at),
        kept
    );
}

#[test]
fn clears_strip_every_close_minute_js_parity() {
    // `(line, clear_close, clear_close_status(Cancelled))`.
    let cases = [
        (
            "- [ ] #task Reopened [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^abc",
            "- [ ] #task Reopened ^abc",
            "- [ ] #task Reopened [completion:: 2026-12-14] ^abc",
        ),
        (
            "- [ ] #task Reopened cancel [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14]",
            "- [ ] #task Reopened cancel",
            "- [ ] #task Reopened cancel",
        ),
        (
            "- [!] #task Blocked [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] [cancelled:: 2026-12-14] ^abc",
            "- [!] #task Blocked ^abc",
            "- [!] #task Blocked [completion:: 2026-12-14] ^abc",
        ),
        (
            "- [ ] #task Two minutes [closed_at:: 2026-12-14T19:42] middle [closed_at:: 2026-12-13T08:00] ^abc",
            "- [ ] #task Two minutes middle ^abc",
            "- [ ] #task Two minutes middle ^abc",
        ),
    ];
    for (line, both, cancelled) in cases {
        assert_eq!(clear_close(line), both, "{line:?}");
        assert_eq!(
            clear_close_status(line, CloseStatus::Cancelled),
            cancelled,
            "{line:?}"
        );
    }
    assert_eq!(
        clear_close_status(
            "- [*] #task Event [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^ev",
            CloseStatus::Done
        ),
        "- [*] #task Event ^ev"
    );
}

#[test]
fn clear_close_fields_and_if_dated_strip_the_close_minute() {
    assert_eq!(
        clear_close_fields(
            "- [ ] Outcome #task [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^prj"
        ),
        "- [ ] Outcome #task ^prj"
    );
    let line = "- [*] #task Work [closed_at:: 2026-12-14T19:42] [cancelled:: 2026-12-14] ^w";
    assert_eq!(
        clear_close_if_dated(line, CloseStatus::Cancelled, day(DAY)),
        "- [*] #task Work ^w"
    );
    // A later close on another day keeps its date and its minute.
    assert_eq!(
        clear_close_if_dated(line, CloseStatus::Cancelled, day("2026-12-13")),
        line
    );
    assert_eq!(
        clear_close_if_dated(
            "- [*] #task W [closed_at:: 2026-12-14T19:42] [completion:: 2026-12-14] ^w\n",
            CloseStatus::Done,
            day(DAY)
        ),
        "- [*] #task W ^w\n"
    );
}

#[test]
fn rust_families_match_shared_vectors() {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/task_close_fields/vectors.json"
    ))
    .expect("task_close_fields vectors parse");
    let date = vectors["date"].as_str().expect("fixture date");
    for case in vectors["cases"].as_array().expect("cases") {
        let line = case["line"].as_str().expect("case line");
        assert_eq!(
            set_close(line, CloseStatus::Done, date, None),
            case["set_reappend"]["x"].as_str().expect("reappend x"),
            "done reappend {line:?}"
        );
        // Cancelled upsert spacing is family-specific (trailing
        // whitespace, wide gaps before `^id`). Opposite-field cases
        // still have to match, because that is the yl contract.
        if line.contains("[completion::") {
            assert_eq!(
                set_close(line, CloseStatus::Cancelled, date, None),
                case["set_upsert"]["-"].as_str().expect("upsert -"),
                "cancelled upsert {line:?}"
            );
        }
        assert_eq!(
            clear_close(line),
            case["clear"]["x-"].as_str().expect("clear x-"),
            "clear both {line:?}"
        );
    }
    for case in vectors["minute_cases"].as_array().expect("minute_cases") {
        let line = case["line"].as_str().expect("minute line");
        let status = case["status"].as_str().expect("minute status");
        let placement = case["placement"].as_str().expect("minute placement");
        let rust_status = match (status, placement) {
            ("x", "reappend") => CloseStatus::Done,
            ("-", "upsert") => CloseStatus::Cancelled,
            _ => continue,
        };
        let minute = case["minute"].as_str().and_then(|text| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").ok()
        });
        assert_eq!(
            set_close(line, rust_status, date, minute),
            case["set"].as_str().expect("minute set"),
            "minute set {line:?}"
        );
        assert_eq!(
            set_close(line, rust_status, date, None),
            case["date_only"].as_str().expect("minute date_only"),
            "minute date-only {line:?}"
        );
    }
    for case in vectors["minute_clears"].as_array().expect("minute_clears") {
        let line = case["line"].as_str().expect("clear line");
        assert_eq!(
            clear_close(line),
            case["clear"]["x-"].as_str().expect("minute clear x-"),
            "minute clear both {line:?}"
        );
        assert_eq!(
            clear_close_status(line, CloseStatus::Cancelled),
            case["clear"]["-"].as_str().expect("minute clear -"),
            "minute clear cancelled {line:?}"
        );
    }
}
