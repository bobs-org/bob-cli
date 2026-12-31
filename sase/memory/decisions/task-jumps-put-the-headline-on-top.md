---
keyword: Task Jumps Put The Headline On Top
aliases:
  - zt on task jump
  - task headline at the top
  - task landings top-align
summary:
  A jump that lands on a `#task` line puts its headline at the top of the note pane,
  like Vim's `zt`, adding blank space below the last tasks when needed; every other
  line, and `<C-o>` / `<C-i>`, scroll as before.
metadata:
  status: accepted
  decided: 2026-12-30
---

*Requested · project*

**Applies to.** bob-plugins: every jump in bob-navigation-hotkeys or bob-ledger-tools
that can land on a task, and Obsidian's own links in an editor.

**Claim.**

1. **Tasks go to the top.** The headline's first row sits at CodeMirror's 5 px margin
   and is never cut off. Any other line, such as a Pomodoro, bank row, requirement, or
   heading, scrolls as it did. `<C-o>` / `<C-i>` return to a place, not a task.
2. **Two code paths, one helper.** Bob's own jumps end in `landEditorOnLine` or
   `holdTaskHeadlineIfTask` (`170a-task-headline-scroll.js`). Followed links, clicks,
   Tasks query links, and files opened at a line reach
   `MarkdownView.setEphemeralState`, which one hook wraps
   (`676b-plugin-link-landing-scroll.js`). A new jump uses one of these.
3. **Bryan's scrolling wins.** A landing scrolls at once and re-checks for one second,
   because cards above can redraw. A key, click, touch, or wheel ends the re-checks.
4. **Room only on demand.** A landing near the end of a note adds a pane's height of
   blank space. It goes when the tab shows another note.

**Why.** Bryan asked for it: after a jump he reads the task and what is under it, and a
centered headline spends half the pane on what is above.

Rejected alternatives:

- **Changing each link call site.** There are about a dozen in bob-ledger-tools, and it
  would still miss mouse clicks and the Tasks plugin.
- **A continuous loop that pins the headline.** Cards settle within about two seconds
  and CodeMirror holds its own anchor, so a few re-checks are enough.
- **Writing Obsidian's `--editor-bottom-space`.** Obsidian resets it on every resize,
  and the headline jumped.
- **No room below the last tasks.** They would stop partway down the pane.

**Cost.** Less context shows above the task. The hook depends on Obsidian passing `line`
through `setEphemeralState`. Reading view is not covered, so a linked task near the end
of a note can stop short there.

**Reopens when.** Bryan often scrolls up right after a jump, or Obsidian changes how
links land.

Links [[decisions:walk-landings-take-half-a-second]], the speed budget these landings
stay inside.

Evidence: `plan:202612/task_headline_on_top.md` with reviewer decisions
`room_below_last_tasks = yes` and `record_landing_rule = yes`; bead `bob-cli-1bc`;
bob-navigation-hotkeys 2.155.0 and bob-ledger-tools 1.237.1; checked by
`npm run test:e2e:task-headline`.
