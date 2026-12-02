---
summary: A unique-prefix type expansion applies Bob's lead immediately and keeps submit keys consumed while that lead remains untouched.
---

# Capture Type Expansion Types the Lead

**Applies to.** Bob Mac Capture and bob-cli documentation.

**Claim.** When a unique-prefix `task_type` expansion selects a candidate with
a `lead`, Bob Mac Capture applies the marker and lead as separate native undo
edits. The one-key expansion therefore types both the configured type and its
title lead. Backspace removes the lead first and then peels the marker;
Command-Z undoes those edits in reverse. Tab stays consumed while the lead is
untouched. Return, Control-Return, and Command-Return stay consumed at any
pace while the lead remains untouched. One immediate Space is absorbed because
the lead ends in a space; letters type normally. Rows without a lead retain
their existing expansion behavior.

**Why.** The reviewed screencast shows the marker expansion leaving a leadless
draft, and the type-lead research rejected making an opted-in lead a Tab-only
step. Bob already returns the eligible lead text and byte offsets on the
completion row, so Bob Mac Capture can apply those bytes while preserving its
[[decisions:mac-capture-is-a-thin-client]] boundary.

Rejected alternatives:

- **Tab hint.** The user must type an extra key to get the configured title
  lead after the one-key expansion.
- **Marker-only expansion.** The lead remains hidden with the dismissed menu
  until Tab, leaving the incomplete one-word task draft shown in the review.

**Cost.** Backspace takes one edit to remove the lead before peeling the type
marker. Return and its modified submit forms stay inert while the untouched
lead is present.

**Reopens when.** Bryan wants per-type control.

Evidence: `plan:202612/type_expansion_types_the_lead.md`; vault task
`^fix-task-type-leads` in `~/bob/bob.md`; `research:202611/capture_type_lead_words`.
