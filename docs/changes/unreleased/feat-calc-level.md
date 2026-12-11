---
section: Changes
issues: []
---

- The reaction card and **Calculate scheme** have **Level** and **Solvent** menus above Calculate: GFN2-xTB, g-xTB, GFN-FF or ML potential, and an ALPB solvent; the single-molecule Setup has the same menus above **Run**. The reaction review sheet names the chosen level and shows the menus only when that level cannot run the task. Reaction energies, barrier searches, schemes and **Orbitals along the path** now run in solvent. The Calculate button names the level, for example **Calculate reaction energy · g-xTB · water**. A method that cannot do the task is named with the reason, and Calculate stays off while it is chosen.
- The level belongs to the drawing and is saved with the file; choosing it changes no other drawing, and new drawings start at GFN2-xTB in the gas phase. Choosing a level is no Undo step. Running a reaction again at another level keeps the earlier reaction energy: the card shows the energy at the chosen level, and **Also** links the others.
- Native files with a calculation level use format 49.
