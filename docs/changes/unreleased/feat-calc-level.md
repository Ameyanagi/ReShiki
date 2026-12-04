---
section: Changes
issues: []
---

- Every reaction review sheet, the reaction card and **Calculate scheme** have a **Level** block above Calculate: GFN2-xTB, g-xTB or GFN-FF, and an ALPB solvent. Reaction energies, barrier searches, schemes and **Orbitals along the path** now run in solvent. The Calculate button names the level, for example **Calculate reaction energy · g-xTB · water**. Methods that cannot do the task are greyed with the reason. The single-molecule card has a **Level** line under **Run**.
- The drawing saves its last level with the file; a new drawing starts from the last level chosen. Choosing a level is no Undo step. Running a reaction again at another level keeps the earlier reaction energy.
- Native files with a calculation level use format 49.
