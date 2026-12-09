---
section: Developer
issues: [1685]
---

- `reshiki --cli path-orbitals --json` gives each frame `ibo_weights`: every occupied canonical track's makeup from the localized orbitals there, keyed by the localized track's rank. A reaction's frontier orbital can be followed as it changes from, say, two π bonds into a new σ bond. Each row's sum is reported as is, so a level that tracking carries across the Fermi level shows a sum below 1. Paths saved without coefficients report `"status": "unavailable"`.
