---
section: Developer
issues: []
---

- Add `openScene` to `@ameyanagi/reshiki-headless`: draw a `.rsk` result's orbitals as the desktop does, at any rotation, light or dark, with several orbitals in one picture and a reaction path's localized orbitals at its transition state.
- `renderSvg` takes `{ theme: "dark" }` for dark pages; without it, a saved drawing keeps its own theme.
- `renderSvg` gives each picture its own gradient, clip and mask IDs, so several figures inlined in one page no longer borrow each other's.
