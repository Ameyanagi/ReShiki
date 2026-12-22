---
section: Changes
issues: [1600]
---

- Reaction review, atom mapping, `inspect` and `ts --rsk` now treat
  A → [TS]‡ → B as one step when the bracket encloses a partial bond and
  the atoms and charge match. Either arrow selects the outer reactants and
  products. If both arrows record the same reactants and products, they
  also count as one step around a marked transition state without partial
  bonds, such as a nitrogen inversion. Confirming the map keeps the saved roles.
- When an inferred reactant is missing from that row, an attached
  electron-flow arrow can identify it, for example Cl⁻ attacking CH₃Br.
- Scheme calculations keep opposite drawn amine pyramids separate and
  check the orientation of each optimized structure.
