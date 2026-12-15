---
audience: user
category: added
---

- Added **QM/MM & ONIOM layer assignment** (`High` / `Medium` / `Low`) and **per-atom initial spin** ($\mu_B$) controls in the 3D Studio **Input** tab, with color-coded 3D viewport halos (Teal = High, Amber = Medium, Slate = Low), spin labels, Gaussian `ONIOM(...)` route/coordinate export, and ORCA `%qmmm QMAtoms` export.
- Added a bidirectional **XYZ ↔ Z-Matrix converter** in 3D Studio using covalent-graph BFS spanning trees and NeRF Cartesian reconstruction (supporting `Variables:` blocks and `;`-separated single-line edits).
- Added **Project Mode batch queuing** and a **Remote SSH / HPC job runner** supporting Slurm, PBS, SGE, and local bash submission scripts (`submit_batch.sh`), directory bundle export, SSH submission, and live queue polling.

![ONIOM layers and initial spin in 3D Studio](images/studio3d-oniom-zmatrix-hpc/oniom-layers-spin-3d.png)

![Bidirectional XYZ to Z-Matrix converter](images/studio3d-oniom-zmatrix-hpc/zmatrix-converter.png)

![Batch project queue and remote HPC submission](images/studio3d-oniom-zmatrix-hpc/batch-project-hpc.png)
