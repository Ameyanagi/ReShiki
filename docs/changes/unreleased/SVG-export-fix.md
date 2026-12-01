---
section: Fixes
issues: []
---

- Fix subscript baseline rendering in SVG live-text exports. Previously, subscript text could appear at the same level as normal text when the exported SVG was viewed in browsers that mishandle the legacy `dominant-baseline="text-before-edge"` attribute. The baseline is now positioned explicitly using alphabetic-baseline metrics, which every major browser supports.
