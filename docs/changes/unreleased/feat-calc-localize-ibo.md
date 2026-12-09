---
section: Developer
issues: [1685]
---

- `reshiki --cli calc --task orbitals --localize ibo` adds an `ibos` object: the IBO-style localized orbitals of the geometry (lone pairs, σ and π bonds, delocalized π systems), as the Path tab's Localized view computes them, and for each occupied MO its weights over them. Each MO's weights sum to 1 over the localized orbitals of its spin, and `mo` is the MO's row in `orbitals`, the same number an exported MO diagram level carries. Rows in a degenerate set, such as benzene's HOMO pair, list each other in `degenerate_with`. Virtual MOs, the LUMO and above, have no weights. `--localize` without `--task orbitals` is a usage error.
