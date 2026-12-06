---
section: Features
issues: [1585]
---

- Transition-state search handles 2 → 2 reactions such as Cl⁻ + CH₃Br → CH₃Cl + Br⁻. It optimizes each species, then starts from an encounter complex of the two reactants, placed from the atom map, and adds that complex to the drawing as a 3D model in the same Undo step. A later run for the same bonds and level reuses it; a re-run at another level keeps it in the drawing until its own search replaces it. The card and placed profile give the barrier from the separated species at the saddle's level, with the barrier from the encounter complex as a note in the profile's unit. The separated reference is saved with the search, so it survives save and reopen.
