---
keyword: Bulk Capture
aliases:
  - "multi-item capture"
  - "batch capture"
---

A bulk capture holds multiple items: blank-line items, bare-URL lists, chained session operators, or one item per row from a `%t` template draft. Template rows are later nonblank physical lines, one capture per line (a template using only `{0}` takes one capture per space-separated or quoted value, so several can share a line), never blank-line-separated items; capturing the draft is exactly capturing its `bob capture -E` expansion. Blank or whitespace-only lines separate items; a blank-line-free block of two or more
bare-URL lines splits into one item per URL, and a line chaining session operators
(`+2 x`, `x =`) into one item per operator. A lone `@file` or `@file#section`
header line followed by bullets is a list instead: each first-level bullet
(with its nested bullets) is its own item routed by the header, and a header
line starts a new list even with no blank line before it. Each item is still
judged alone, with its own markers and whole-item forms, so
bulk linking (several `@route:id` items) and bulk completion (one `!note:id` per item)
work. The draft-wide `@@route` form routes otherwise-unrouted items across a blank-line batch; the `%t` directive marks the draft's first item as a template that declares and expands before parsing. One staged planner
(`CaptureBatchPlanner`) runs the items in order, so each item sees the edits planned
before it (insertion points, block-ID checks, Pomodoro lineup numbers) exactly as
sequential captures would, and any item's failure rolls the whole draft back. JSON
output puts the first result in the legacy top-level fields plus an ordered `captures`
array (`capture-parse` adds `items`), and human output numbers items `1/N`. Bob Mac
Capture submits the whole bulk draft as one `bob capture` call by default — the preview
stacks items under a count, the footer stays **Capture** instead of a single-item verb
such as Link, Start, Close, Complete, or Queue, the notification is titled with the
count, and Shift-Return in the `!` picker appends a blank line plus `!` for the next
completion — while Ctrl-G Return splits out and submits only the item at the caret and
keeps the remaining items open in the panel
([[decisions:one-item-leaves-through-bobs-split]]). Docs and code also say
"batch" for any capture's staged writes, even a single item's.
