//! Pure recurrence rule engine pinned to Tasks 8.7.0 by golden vectors.
//!
//! This module owns Bob's side of recurring dates: parsing Tasks' English
//! `[repeat::]` grammar, computing the next dates with Tasks' reference and
//! offset rules, and describing rules in plain English. It is pure:
//! [`NaiveDate`] in and out, no IO.
//!
//! The contract lives in `tests/fixtures/task_recur/rule_vectors.json`, whose
//! expected dates were computed by Tasks 8.7.0's own `Recurrence` (see
//! `tests/fixtures/task_recur/generator/` and `README.md` there). The
//! shorthand grammar and the `describe` labels are Bob-owned and pinned by
//! hand-authored unit tests instead.

pub(crate) mod rule;
pub(crate) mod shorthand;
// Rust production closes are Done only (capture `!`, Pomodoro, relation
// complete labels). Skip, Stop, and the reopen reversal ship through the JS
// twin (`api.taskRecur.commitClose`); here they back the shared lifecycle
// vectors until capture-level Skip and Stop (a follow-up) call them.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod spawn;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use rule::normalize_rule_text;
#[allow(unused_imports)]
pub(crate) use spawn::{
    plan_recurring_close, plan_reopen_reversal, CloseKind, GestureClock,
    RecurCloseInput, RecurClosePlan, RecurCloseSummary, RecurRefusal,
    RecurRefusalKind, RecurReopenInput, ReopenReversal,
};
