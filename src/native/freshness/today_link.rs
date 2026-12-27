//! The Today-link confirmation (`docs/freshness.md` §2a).
//!
//! Pulling a task into today's Pomodoros by hand, or working one there,
//! confirms it for the day. A link that also changes the task's lane or
//! retires its schedule keeps the generic stamp; this is the other case,
//! where the line would otherwise stay as it was.

use std::path::Path;

use chrono::NaiveDate;

use super::placement::stamp_fresh_preserve_keeps;
use crate::native::task_status_hooks::canonical_daily_date;

/// `line` confirmed for `today`, with its keep count and review interval
/// kept and any `[unblocked::]` cleared.
///
/// `relative` is the vault-relative note that holds the task. A task that
/// lives in a canonical daily note is left alone: Event Tasks there close
/// by the clock. So is a line that takes no stamp (recurring, closed, not
/// a task). A line already confirmed for `today` comes back byte-identical.
pub(crate) fn confirm_today_link(
    line: &str,
    relative: &Path,
    today: NaiveDate,
) -> String {
    if canonical_daily_date(relative).is_some() {
        return line.to_string();
    }
    stamp_fresh_preserve_keeps(line, today).line
}
