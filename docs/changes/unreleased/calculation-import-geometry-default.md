---
section: Changes
issues: [418]
---

- Opening quantum-chemistry calculation files (Gaussian, ORCA, Molden, fchk and periodic inputs or outputs) now retains only the final geometry by default, preserving atoms, total charge, spin multiplicity and unit cell without attaching trajectories or calculated results. Check **Include calculation results** in the import sheet to open energies, frequencies, orbitals or a separate Molden reference geometry, or pick an earlier step from single-job and multi-job outputs.
