---
type: "[[album]]"
parent: "[[blog]]"
title: Zettel
summary: Pieces of one post.
prose:
  note: "[[post]]"
  sections:
    intro: preamble
record:
  noun: zettel
  label: Zettel
  dated_notes: true
  fields:
    status:
      required: true
      values:
        seed: 🌱 Seed
        to_write: ✍️ To write
        placed: 📌 Placed
        later: ⏭️ Later
        cut: ✂️ Cut
    claim: {required: true}
    section:
      numbered: true
      values:
        intro: 🪝 Intro
        what: 🧱 What is it?
        parts: {label: 🧩 The Parts, description: "The tour, part by part."}
        memory: {label: 🧠 Memory, parent: parts}
        webs: {label: 🕸️ Webs, parent: memory}
        recall: {label: 🔎 Recall, parent: webs}
        cache: {label: 🗃️ Cache, parent: recall}
        close: 🏁 Conclusion
    role:
      values: {anchor: ⚓ Anchor, fold: 📎 Fold}
    host: {values: link}
    placement: {}
    order: {values: number}
index_group_by: section
index_facets: [status, role]
walk_by: section
---

# Zettel

Beats for one post.
