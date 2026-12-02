---
section: Changes
issues: []
---

- The xTB **Which bonds change?** sheet shows both reaction sides large, with a
  numbered chip on each mapped atom. To fix a wrong automatic map, click a
  reactant atom, then the product atom it becomes. The rest is mapped again
  around that pin, and the bonds formed and broken update at once. Nothing is
  written until **Run**, which applies the map as one Undo step. Correcting a
  map takes 3 clicks instead of 8.
- The sheet opens before the first barrier run of a single reaction. A rerun
  with a map already run from the sheet starts at once, until the file is
  reopened. A map you pinned in full skips it. Scheme steps still
  open it only when the map is uncertain or hydrogens move.
- A single reaction whose map has no bond changes now opens the sheet. Pin a
  pair to set the reaction, as for a degenerate Cope rearrangement, or choose
  **Run energy only** for the reaction energy alone, as for an E/Z isomerization or two
  conformers. A rerun of that map runs the energy again without the sheet.
