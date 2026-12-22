---
section: Fixes
issues: [1138]
---

- RXN import keeps editable reactions when a 2D drawing loses an atropisomer
  axis or a stereo mark would add a false one. A warning identifies the
  participant and affected atoms. Reaction SMILES import also warns when
  it drops a wedge or hash from a double, triple or dative bond.
