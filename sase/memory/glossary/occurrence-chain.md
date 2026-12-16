---
keyword: Occurrence Chain
aliases:
  - recurring chain
---

An occurrence chain defined by
[[decisions:bob-owns-recurring-occurrence-spawn]] is the sequence of recurring task
occurrences connected by the inert relation label `recurred from`
and its inverse `recurred to`. Each selected new occurrence points to the previous
occurrence's [[record]]; the inverse mirror lets the earlier occurrence show that
successor. Under `recur.auto_link=smart`, plain checklist occurrences stay unlinked
unless their record or authored block ID makes the history useful. A chain is not a
[[task-dependency-link]], [[task-link]], or [[successor-offer]].
