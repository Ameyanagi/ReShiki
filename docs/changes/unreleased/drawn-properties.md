---
section: Changes
issues: [371]
---

- Molecular properties now show the drawn-atoms formula, molecular weight and
  exact mass with a **Drawn atoms only** notice when strict valence validation
  or descriptor limits refuse full chemical analysis, instead of leaving the
  composition blank or reporting zeroed descriptors. Descriptors and
  identifiers (cLogP, TPSA, H-bond counts, rings, unpaired electrons, SMILES
  and InChI) stay unavailable until the structure validates, while ordinary
  valid drawings, generic choices, crystals and attachments keep their existing
  behavior.
- In the [3D optimization preview](3d-keyboard-drawing.md#preview-an-optimized-molecule),
  **Relaxed** mode with **UFF** now offers per-centre **Metal geometry (UFF)**
  choices (**Auto**, **Tetrahedral**, **Octahedral**) for Fe, Ti, Mo and Re
  centres before applying (for Re, **Tetrahedral** uses Re +7 and
  **Octahedral** uses Re +5), restarting the preview and clearing pins without
  adding ligands, saving a preference, or editing the drawing on Cancel.
