//! `bob agents redo` document tests: the change-request block, UUID
//! reuse, `--replace`, and empty/too-long refusals.

use super::{
    model::AgentState,
    note::{apply_redo, parse_note, Clock, SettleError, FEEDBACK_MAX_CHARS},
};

const REVIEW: &str = "---
parent: \"[[work]]\"
agent: bob-cli-k3
run: run-7f3a
task: \"[[work#^gkeep-images]]\"
project: bob-cli
mode: manual
origin: bind
state: review
state_since: \"2026-12-14T19:05:00+00:00\"
model: opus
host: athena
launched_at: \"2026-12-14T18:33:00+00:00\"
ended_at: \"2026-12-14T19:05:00+00:00\"
outcome: done
summary: done
verify:
evidence: 0
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-14 19:05
> **Outcome:** done
> **Summary:** done

**Timeline**

- *2026-12-14 19:05* — review
<!-- bob:agent:end -->

## Notes
";

fn clock() -> Clock {
    Clock {
        instant: "2026-12-14T19:10:00+00:00".to_owned(),
        minute: "2026-12-14 19:10".to_owned(),
    }
}

#[test]
fn redo_writes_a_change_request_and_reuses_the_uuid() {
    let first =
        apply_redo(REVIEW, "bob-cli-k3", "please add tests", false, &clock())
            .expect("redo");
    assert!(first.changed);
    let change = first.note.change_request.as_ref().expect("block");
    assert_eq!(change.feedback, "please add tests");
    assert_eq!(
        first.note.facts.change_request.as_deref(),
        Some(change.id.as_str())
    );
    assert!(first.text.contains("change_request:"));
    assert!(first.text.contains("**Requested changes**"));
    let parsed = parse_note(&first.text).expect("parse");
    assert_eq!(parsed.note.change_request, first.note.change_request);

    let retry = apply_redo(
        &first.text,
        "bob-cli-k3",
        "please add tests",
        false,
        &clock(),
    )
    .expect("retry");
    assert!(!retry.changed);
    assert_eq!(retry.note.change_request, first.note.change_request);
}

#[test]
fn redo_different_feedback_needs_replace() {
    let first = apply_redo(REVIEW, "bob-cli-k3", "first", false, &clock())
        .expect("redo");
    let error =
        apply_redo(&first.text, "bob-cli-k3", "second", false, &clock())
            .expect_err("pending");
    match error {
        SettleError::RedoPending { id } => {
            assert_eq!(id, first.note.change_request.expect("id").id);
        }
        other => panic!("{other:?}"),
    }
    let replaced =
        apply_redo(&first.text, "bob-cli-k3", "second", true, &clock())
            .expect("replace");
    assert!(replaced.changed);
    assert_eq!(
        replaced.note.change_request.expect("block").feedback,
        "second"
    );
}

#[test]
fn redo_refuses_empty_and_too_long_feedback() {
    assert_eq!(
        apply_redo(REVIEW, "bob-cli-k3", "  \n", false, &clock())
            .expect_err("empty"),
        SettleError::EmptyFeedback
    );
    let long = "x".repeat(FEEDBACK_MAX_CHARS + 1);
    match apply_redo(REVIEW, "bob-cli-k3", &long, false, &clock())
        .expect_err("long")
    {
        SettleError::FeedbackTooLong(chars) => {
            assert_eq!(chars, FEEDBACK_MAX_CHARS + 1);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn redo_refuses_running() {
    let text = REVIEW.replace("state: review", "state: running");
    match apply_redo(&text, "bob-cli-k3", "n", false, &clock())
        .expect_err("running")
    {
        SettleError::StateConflict { from, .. } => {
            assert_eq!(from, AgentState::Running);
        }
        other => panic!("{other:?}"),
    }
}
