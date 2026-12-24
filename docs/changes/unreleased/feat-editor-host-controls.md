---
section: Developer
issues: [431, 436]
---

- Embedded editors can show a read-only drawing, follow a page's theme and
  let the host focus the canvas or undo and redo edits. Pass
  `{ protectUnsaved: true }` to `load()` to keep unsaved work when switching
  drawings.
