---
section: Changes
issues: []
---

- Added native **Conformer Search & Boltzmann Ensemble** to 3D Studio's **Compute** tab: detects rotatable acyclic bonds, generates clash-free staggered torsion starts, optimizes candidates on the active native potential (`OrbMol-v2`, `GFN2-xTB`, `GFN-FF`, `MMFF94s`, `UFF`, or Local Preview), deduplicates by heavy-atom Kabsch RMSD, and displays a clickable conformer table with relative energies ($\Delta E$), Boltzmann populations at $T$, RMSD to the global minimum, **Compare vs #1** overlay integration, and **multi-XYZ** export.
- Added **NEB / Transition-State Reaction Paths** to 3D Studio. Pair a reactant with a product, preview the geometry with IDPP and run climbing-image NEB to estimate a barrier. Export inputs for Gaussian QST2 or QST3, ORCA NEB-TS, VASP or Quantum ESPRESSO.

  ![3D Studio Conformer Ensemble on 1-butanol ranked by MMFF94s relative energy and Boltzmann population](images/studio3d-conformers-neb/conformer-ensemble.png)

  [Climbing-Image NEB reaction barrier curve and TS navigation](images/studio3d-conformers-neb/neb-barrier-path.png) · [Gaussian QST3 transition-state input generated from paired NEB endpoints and climbing-image guess](images/studio3d-conformers-neb/qst3-neb-input.png)
