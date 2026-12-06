---
section: Developer
issues: []
---

- Add `openScene` to `@ameyanagi/reshiki-headless`: draw a `.rsk` result's orbitals as the desktop does, at any rotation, light or dark, with several orbitals in one picture and a reaction path's localized orbitals at its transition state.
- `renderSvg` takes `{ theme: "dark" }` for dark pages; without it, a saved drawing keeps its own theme.
- `renderSvg` gives each call's picture its own prefix on gradient, clip and mask IDs, so several figures inlined in one page, identical copies included, no longer borrow each other's. Pass `{ idPrefix }` for byte-identical output.
- Migration: page CSS or scripts that select `renderSvg` output by the old ID names, such as `#reshiki-3d-1`, now match the end of the ID (`[id$="-reshiki-3d-1"]`) or pass a fixed `idPrefix` and select `#<prefix>-reshiki-3d-1`.
- `@ameyanagi/reshiki-headless` now declares Node 20 or later (`engines`); Node 18 is end-of-life.
