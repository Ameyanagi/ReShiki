---
section: Changes
issues: [1682]
---

- `reshiki --cli conformers` runs the app's conformer search (ETKDG starts,
  MMFF94s minimization, clustering and xTB re-ranking) on a SMILES string or
  a drawn molecule and writes the ranked conformers as multi-frame XYZ, with
  an optional JSON report. See [conformers](agent-cli.md#conformers).
