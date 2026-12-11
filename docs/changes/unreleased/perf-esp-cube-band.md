---
section: Changes
issues: []
---

- `calc --esp` is about 19 times faster at the defaults (benzene in 6 s
  instead of 114 s on an 8-core Mac). The potential now runs on every CPU
  unless `--threads` caps it. It is exact around and inside the 0.0005
  bohr^-3 density surface and interpolated further out, and the JSON's
  `esp_cube.exact_density_min` records that. See [xTB worker](xtb-worker.md).
