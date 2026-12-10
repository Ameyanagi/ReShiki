---
section: Developer
issues: [1685]
---

- `reshiki --cli path-orbitals --json` gives each frame `ibo_weights`: every occupied canonical track's makeup from the localized orbitals there, keyed by the localized track's rank. A reaction's frontier orbital can be followed as it changes from, say, two π bonds into a new σ bond. Each row's sum is reported as is: it falls below 1 only where tracking mixed occupied and virtual parts into one level. Paths saved without coefficients report `"status": "unavailable"`.
