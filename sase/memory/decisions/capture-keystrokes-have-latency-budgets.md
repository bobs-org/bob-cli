---
keyword: Capture Keystrokes Have Latency Budgets
aliases:
  - capture latency budgets
  - keystroke lane budgets
summary:
  Every capture-panel keystroke lane has a frozen Mac p95 budget; nothing per
  keystroke scales with the vault or with tasks times lines, caches are patched
  never deleted, the panel holds never blanks, and every capture change states
  its lane cost with bench before and after.
metadata:
  status: accepted
  decided: 2026-12-03
---

*Accepted · project*

**Applies to.** Bob Mac Capture's live loop (scheduling, presentation, lanes)
and every bob-cli `capture-*` read lane it calls per keystroke or settle
(`capture-parse`, `capture-complete`, `capture-rewrite`, `capture --dry-run`,
`capture-related`, `capture-targets`), plus their caches and scanners,
commit-time invalidation, and any future capture feature or transport on
those lanes.

**Claim.**

1. **Budgets.** The frozen Mac p95 table, measured by
   `scripts/dev/bench_capture` and `Scripts/capture-perf-report`
   (`docs/develop/capture-performance.md`):
   hotkey-to-panel ≤ 60 ms; type/name menu keystroke ≤ 50 ms; picker
   first open ≤ 100 ms (goal ≤ 16 ms from a warm snapshot); local picker
   filter ≤ 16 ms; last-edit-to-settled-preview ≤ 150 ms; first parse
   after a commit ≤ 25 ms; `capture-related` ≤ 50 ms; default payload
   < 300 KB only via explicit opt-in open-first payloads; at most one
   process per lane per keystroke, latest-wins.
2. **Nothing per keystroke scales with the vault.** Vault-wide facts come
   from validated warm state (vault_cache namespaces, app snapshot
   stores), and scans never open record, notebook, or `done/` bodies they
   will discard.
3. **Nothing scales with tasks × lines.** Per-file derivations (comment
   spans, target block-ID counts, malformed Depends-On owners) are computed
   once per file; `dependency_graph` fences each note once, not once per
   task.
4. **Caches are patched, never deleted.** No vault mutator removes a
   whole-vault fingerprint cache; TTL sweeps reread only changed files and
   write only on change.
5. **Hold, never blank; never starve.** Latest-wins lanes, at most one
   in-flight request per lane with the newest pending draft queued behind
   it, no spinner replacing a valid card or rows per keystroke, stale
   visuals never authorize a write, and hidden panels mark dirty and
   refresh on show.
6. **Every capture change states its lane cost.** Plans name the lane and
   show bench before and after. A budget miss or a >20% bench regression
   blocks landing unless a new decision records the trade.
7. **The boundary stays thin.** Speed comes from algorithms, warm state,
   and scheduling, never from a second grammar
   ([[decisions:mac-capture-is-a-thin-client]]).

**Why.** Typing in capture was slow four ways, measured on the 8 GB M1 Mac:
quadratic mention scans made link previews cost 1.0–1.7 s per keystroke;
whole-cache deletion made the first parse after a commit cost 2.4–3.7 s and
produced a 7.4 s kill-respawn livelock; per-keystroke world rebuilds cost
134–837 ms with up to 2.75 MB payloads; and the panel blanked to a spinner
before its 50 ms debounce while newer drafts SIGTERMed in-flight lanes.
The epic removed each cause and measured it: first parse after commit
2.44 s → 11 ms athena floor, routed dry-run 1.19 s → 18 ms, link dry-run
276 ms → 59 ms, `*` 345 ms → 100 ms, `~` 367 ms → 136 ms, `[[`
1.34 s → 739 ms (all athena release floors, byte-identical except the
pre-epic backslash Go To alias change). Rejected alternatives:
debounce-only tuning (the scheduling rework proved the debounce was never
the cost); a prose rule without guards (`capture-related` drifted 5–11×
over its 50 ms gate with nobody noticing — the counterexample that forces
claims 6 and the counter-guard catalog); `type: core` placement (planners
read this on demand, it is not paid on every turn); a daemon or FFI first
(judged premature; per-process setup is now the measured remainder, gated
below); a Swift grammar (a second implementation of the same syntax).

**Cost.** The bench, the counter and scaling guards, and a signpost check
per capture change to maintain; budgets that can block or reshape features;
Mac acceptance stays Mac-measured (athena floors never qualify).

**Reopens when.** A vault-scale lane still misses its budget after this
epic (the session gate below); the reference Mac or the vault scale
changes materially; Bryan accepts a slower lane for a feature.

Evidence: `research:202612/capture_panel_latency/capture_panel_latency.md`;
`plan:202612/capture_panel_latency.md`; epic `bob-cli-t1` phases
`bob-cli-t1.1`–`bob-cli-t1.13` (bob-cli `5b575c3d`, `4c25ad6d`,
`cbf6980a`, `4bba3521`, `c8974a5f`, `d6bbf9bd`, `f895e94e` plus the
Mac-side `mac-signposts`–`mac-snapshots` phases); the 2026-12-02 Mac and
athena baselines plus the 2026-12-03 athena post-change A/B in
`docs/develop/capture-performance.md`; child epic `bob-cli-t1.15` repairs
(bob-cli `1157a309` scoping the request caches, bob-mac-capture master
`22e0d5e2` with the snapshot-store and lane-turn fixes); the 2026-12-03
Mac post-change bench against landed master `1b566fd6` (artifact
`file:explicit:6091c23139c9cd56cba49a34` vs baseline
`file:explicit:3e7c8382ada5351168a964ac`, frozen in the runbook's budget
table); guard tests
(`tests/cli/capture/related.rs` same-title smoke replacing the
wall-clock gate, `scan_mentions_counted` / `dependency_graph_counted` /
`scan_mention_sources_counted` N-vs-4N scaling guards,
`capture/tests/preview_context.rs` per-dry-run load counters,
`LINK_TASK_FALLBACK_READS`, `WIKILINK_FACT_PARSE_PATHS`,
`RELATED_BODY_OPENS` / `PAIR_FACT_PARSE_PATHS` / `PAIR_CENSUS_WALKS`,
and the Mac hosted latest-wins / hold / presentation-worker suites named
in the runbook). Open: the in-app signpost report — no Mac app session
ran in phase `bob-cli-t1.15.3`; owed, tracked as a `PROPOSED FOLLOW-UP:`
note on that bead.

[[decisions:mac-capture-is-a-thin-client]]

[[decisions:similar-tasks-are-a-settled-heads-up]]

[[decisions:hidden-walk-marks-refresh-on-show]]
