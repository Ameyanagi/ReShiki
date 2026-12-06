---
section: Developer
issues: []
---

- `openScene` in `@ameyanagi/reshiki-headless` reads Molden files too: `openScene(data, "molden")` draws `xtb --molden`, PySCF or ORCA `orca_2mkl` orbitals as the desktop does when it opens the file. Orbital shapes the reader cannot verify are left out with a message in `scene.warnings`.
- `openScene` now takes the format second, as `renderSvg` does: `openScene(data, format, { result })`. This changes the unreleased `openScene(data, { result })`; `openScene(data)` still opens a `.rsk`.
