---
section: Changes
issues: []
---

- **3D Studio → Compute → NEB / TS** shows both endpoints side by side. [Edit a copy](images/studio-neb-endpoints/copy.png) of the reactant, [choose a product](images/studio-neb-endpoints/sources.png) from another tab or a file, or open a saved 2D path in its own tab. You can close the source tab after capturing the geometry.

  | Setup                                                                                           | Result                                                                                                      |
  | ----------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
  | ![Anti and gauche conformations from two Studio tabs](images/studio-neb-endpoints/two-tabs.png) | ![Nine-image GFN2-xTB path with its highest interior point at image 5](images/studio-neb-endpoints/xtb.png) |

- Studio flags identical endpoints before a run. Geometry previews no longer show zero energies or identify the midpoint as a transition state. The controls scroll into view when the path is ready. The slider, image buttons and chart use the same image numbers. Calculated paths without a peak above both endpoints omit the barrier estimate and automatic transition-state guess.

  | Path inspection            | Before                                                                    | After                                                                            |
  | -------------------------- | ------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
  | Same geometry at both ends | [Both accepted](images/studio-neb-endpoints/identical-before.png)         | [Choose a different endpoint](images/studio-neb-endpoints/identical.png)         |
  | Choose a product           | [Atom counts](images/studio-neb-endpoints/pair-before.png)                | [Compare geometries](images/studio-neb-endpoints/pair.png)                       |
  | Preview the midpoint       | [Zero energy](images/studio-neb-endpoints/idpp-before.png)                | [Geometry only](images/studio-neb-endpoints/idpp.png)                            |
  | Inspect the MMFF94s path   | [Previous results panel](images/studio-neb-endpoints/estimate-before.png) | [Barrier estimates and image controls](images/studio-neb-endpoints/estimate.png) |
  | Return to the reactant     | [Frame 0](images/studio-neb-endpoints/first-before.png)                   | [Image 1](images/studio-neb-endpoints/first.png)                                 |

- Path previews account for neighboring periodic cells. Forces on frozen atoms no longer slow convergence of the moving atoms.

- At compact window sizes, **Next** stays under the pointer as you move from the reference geometry to the second image.

  | At 1024 × 640 | Before                                                                        | After                                                         |
  | ------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------- |
  | First image   | [Without the displacement row](images/studio-neb-endpoints/step-1-before.png) | [Reference geometry](images/studio-neb-endpoints/step-1.png)  |
  | Second image  | [Next moves down](images/studio-neb-endpoints/step-2-before.png)              | [Next stays in place](images/studio-neb-endpoints/step-2.png) |
