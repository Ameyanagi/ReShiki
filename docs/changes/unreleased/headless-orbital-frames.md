---
section: Changes
issues: [430, 1598]
---

- The headless browser package can open XYZ frames with the JSON from
  `reshiki --cli calc --task orbitals`. It follows each orbital across frames
  and draws the same view as SVG or PNG at a chosen size. Drawing imports,
  conversions, SMILES, InChI and NMR predictions now share the rendering
  worker when the browser supports it.
