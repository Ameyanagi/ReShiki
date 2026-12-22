---
section: Changes
issues: [1183]
---

- Pictures from Python and the CLI's `convert`, `compose` and `render` commands now
  carry the editable drawing by default. Reopen a PNG, SVG or single-figure
  PDF in ReShiki to keep editing. For journal submissions, leave the drawing
  out with `editable=False` in Python or `--no-editable-drawing` on the CLI.
  Pictures still export if the compressed drawing exceeds 2 MB.
