---
section: Changes
issues: [1684]
---

- SVG exports of a placed MO diagram, with live or outlined text, group each
  level (its bar, electron arrows, label and leader) in
  `<g class="mo-level">` over a click box that paints nothing. The group
  carries `data-column`, `data-index` (the orbital's zero-based index in its
  spin column, as `<reshiki-viewer orbital="n">` and the scene API take it),
  `data-label` ("HOMO", "α LUMO"), `data-energy-ev`, `data-occupation`,
  `data-degenerate` for a member of a degenerate set and, for open shells,
  `data-spin`. Each group is focusable and named for screen readers
  ("HOMO, −10.95 eV"). A web page can show the clicked level's orbital in the
  viewer. Click boxes of close levels meet halfway between the bars. The rest
  of the SVG is unchanged, and PDF, PNG and EMF exports look the same.
