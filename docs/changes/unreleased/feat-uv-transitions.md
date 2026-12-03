---
section: Changes
issues: []
---

- The UV-Vis tab shows the chosen state's orbital pairs as from → to orbital pictures with weight bars, beside a small level diagram with an arrow per pair. Click a picture to see that orbital large on the 3D model without leaving the tab. Every state is in one list under the plot with its wavelength, energy, f and main pair; weak states are greyed, and the list and the plot choose the same state.
- ORCA outputs with natural transition orbitals show each state's hole → electron pairs with their share of the state, first when no orbital pair reaches 70%. A state's `.sN.molden` file (from `orca_2mkl name.sN.nto name.sN.molden -molden -anyorbs`) next to the output adds their pictures, for open shells too; a file whose NTO weights or spin channels do not match that state's is refused with a note. Light saves keep the pairs and drop their pictures. **Export input file** has an **NTOs for every state** switch for ORCA excited-state jobs.
