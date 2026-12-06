---
section: Features
issues: [1585]
---

- Transition-state search handles 2 → 2 reactions such as Cl⁻ + CH₃Br → CH₃Cl + Br⁻. It optimizes each species, then starts from an encounter complex of the two reactants, placed from the atom map, and adds that complex to the drawing as a 3D model in the same Undo step. A later run reuses it. The card and placed profile give the barrier from the separated species, with the barrier from the encounter complex as a note.
