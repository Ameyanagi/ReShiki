---
section: Changes
issues: []
---

- Added **Cell Transforms & Cleanup** to 3D Studio's **Cell** tab: Bravais **Primitive ↔ Conventional** cell conversion (`F`/`I`/`C`/`A`/`B`), **Hexagonal → Orthorhombic** ($\sqrt{3}\times 1$) lattice transform, homogeneous **strain & shear deformation** ($\varepsilon_a, \varepsilon_b, \varepsilon_c, \gamma_{ab}$), PBC wrapping and **duplicate-atom removal**, and **spherical solvent/cluster shell extraction** (preserving whole bonded molecules for QM/DFT cluster models).
- Added a **Polymer Builder** to 3D Studio's **Build** tab supporting **homopolymers**, **block**, **alternating**, and **random copolymers** across 8 monomers (`PE`, `PP`, `PS`, `PEG`, `PVC`, `PTFE`, `PMMA`, `PDMS`) with **isotactic / syndiotactic / atactic** stereochemistry, configurable degree of polymerization, and terminal hydrogen capping.

  ![3D Studio Cell Transforms and Cleanup card on NaCl with primitive/conventional, strain/shear, deduplication, and spherical shell controls](images/studio3d-cell-polymer/cell-transforms-cleanup.png)

  [Syndiotactic PP-b-PS block copolymer built in 3D Studio's Polymer Builder](images/studio3d-cell-polymer/polymer-block-copolymer.png)
