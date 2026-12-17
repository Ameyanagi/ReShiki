---
section: Changes
issues: []
---

- **3D Studio → Compute → NEB / TS** shows both endpoints side by side. Edit a copy of the reactant, take a product from another Studio tab or a file, or open a saved 2D path in its own tab. Preview the motion before calculating energies. The slider, image buttons and chart now use the same image numbers.

  ![Reactant and product with nine images selected for a path in Studio](images/studio-neb-endpoints/pair.png)

- Geometry previews no longer show zero energies or identify the midpoint as a transition state. Calculated paths without a peak above both endpoints omit the barrier estimate and automatic transition-state guess.
- Path previews account for neighboring periodic cells. Forces on frozen atoms no longer slow convergence of the moving atoms.
