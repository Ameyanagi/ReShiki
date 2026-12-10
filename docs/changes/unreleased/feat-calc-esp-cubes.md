---
section: Changes
issues: []
---

- `calc --task orbitals --cube DIR --esp` writes `density.cube` (bohr^-3) and
  `esp.cube` (hartree/e) on one grid, with the potential calculated directly at
  every node. The JSON line gains `density_cube` and `esp_cube`. See
  [xTB worker](xtb-worker.md).
