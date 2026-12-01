---
section: Changes
issues: [1499]
---

- Agents can change atoms, bonds and text in place with `edit: "set"` (one item or up to 200 at once). Object IDs stay the same, and the whole change is one Undo step.
