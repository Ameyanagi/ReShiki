---
section: Changes
issues: []
---

- Added an **Analyze** inspector tab to 3D Studio with molecular shape descriptors (van der Waals volume and surface area, ovality, radius of gyration, aspect ratio), Verloop **Sterimol ($L, B_1, B_5$)** parameters with live 3D axis guides, and Cavallo **buried volume (`%Vbur`)** with quadrant breakdown.
- Added **Structure Overlay & RMSD** in 3D Studio to Kabsch-align the current structure against a snapshot, Frame #0, or an imported structure file, showing a translucent reference overlay ghost, displacement ticks, heavy-atom and all-atom RMSD, max atom deviation, and one-click pose alignment.
- Added **Trajectory & MD Analysis** charts (tracked distance/angle/dihedral vs. frame, radial distribution function $g(r)$ with cumulative coordination number $n(r)$, periodic-unwrapped MSD with Einstein diffusion coefficient, and `D–H···A` hydrogen-bond tracking) plus **Animated GIF** and **PNG sequence** export for trajectories, vibrations, and 360° turntables.

  ![3D Studio Analyze tab showing Sterimol L/B1/B5 3D axes and Cavallo buried volume on Ru(PMe3)(CO)2](images/studio3d-analyze/descriptors-sterimol-vbur.png)

  [Kabsch structure overlay ghost and RMSD readout on caffeine](images/studio3d-analyze/structure-overlay-rmsd.png) · [O–O radial distribution function g(r), cumulative coordination number, and animation export](images/studio3d-analyze/trajectory-rdf-analysis.png)
