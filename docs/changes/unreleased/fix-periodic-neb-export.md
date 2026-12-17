---
section: Fixes
issues: []
---

- **3D Studio → Input → NEB path** keeps periodic hops across cell boundaries. VASP now includes [KPOINTS](images/periodic-neb-export/kpoints.png) and the captured reactant's initial moments. Studio explains which files and images you still need to prepare. Quantum ESPRESSO uses the selected coordinate units for every image.

  | Export             | Before                                                                                             | After                                                                                               |
  | ------------------ | -------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
  | VASP product       | [VASP wraps the oxygen back to 0.25](images/periodic-neb-export/direct-before.png)                 | [VASP keeps the full hop to 1.25](images/periodic-neb-export/direct-after.png)                      |
  | VASP INCAR         | [INCAR omits the captured moments](images/periodic-neb-export/incar-before.png)                    | [INCAR uses the moments in POSCAR order](images/periodic-neb-export/incar-after.png)                |
  | Charged VASP cell  | [VASP preview accepts an unconfigured charged cell](images/periodic-neb-export/charged-before.png) | [Studio explains why the electron count needs POTCAR](images/periodic-neb-export/charged-after.png) |
  | QE initial moments | [Quantum ESPRESSO silently loses the moments](images/periodic-neb-export/qe-moments-before.png)    | [Studio flags unsupported site moments](images/periodic-neb-export/qe-moments-after.png)            |
  | Charged QE cell    | [Charged path without an explanation](images/periodic-neb-export/qe-background-before.png)         | [Charge and background warning](images/periodic-neb-export/qe-background-after.png)                 |
