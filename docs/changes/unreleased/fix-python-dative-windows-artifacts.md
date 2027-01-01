---
section: Fixes
issues: []
---

- In Python, `Molecule.from_smiles()` now reads dative bonds such as `N->[Cu]<-N` without mistaking the arrow for a reaction separator.
