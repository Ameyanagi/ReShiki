---
section: Changes
issues: []
---

- xTB reaction paths calculate valence orbital energies and occupations after the barrier becomes available. Levels can be followed by energy or orbital overlap. The analysis identifies possible avoided crossings and ranks orbitals by their energy change and participation at atoms whose bonds change. Full saves include orbital coefficients, and light saves keep the sampled geometries for recomputation.
- Orbital tracks now carry bond or atom character at both endpoints and at the saddle. Near-degenerate orbitals use a continuous subspace basis, and encounters identify both tracks even when a level jumps several ranks between samples.
