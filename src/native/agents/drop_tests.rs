//! `bob agents drop` document tests: allowed states, the running/accepted
//! refusals, and idempotent retry. Drop never rewrites a task line.

use super::{
    model::AgentState,
    note::{apply_drop, Clock},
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
fn drop_from_review_sets_dropped() {
    let outcome = apply_drop(REVIEW, &clock()).expect("drop");
    assert!(outcome.changed);
    assert_eq!(outcome.state_before, AgentState::Review);
    assert_eq!(outcome.note.facts.state, AgentState::Dropped);
    assert!(outcome.text.contains("state: dropped"));
    let replay = apply_drop(&outcome.text, &clock()).expect("retry");
    assert!(!replay.changed);
    assert_eq!(replay.text, outcome.text);
}

#[test]
fn drop_refuses_running_and_accepted() {
    for state in ["running", "accepted"] {
        let text = REVIEW.replace("state: review", &format!("state: {state}"));
        let error = apply_drop(&text, &clock()).expect_err(state);
        match error {
            super::note::SettleError::StateConflict { from, .. } => {
                assert_eq!(from.as_str(), state);
            }
            other => panic!("{state}: {other:?}"),
        }
    }
}

#[test]
fn drop_from_failed_is_allowed() {
    let text = REVIEW.replace("state: review", "state: failed");
    let outcome = apply_drop(&text, &clock()).expect("drop failed");
    assert_eq!(outcome.note.facts.state, AgentState::Dropped);
}
