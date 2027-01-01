---
section: Changes
issues: []
---

- [3D Studio molecular dynamics](crystal-structures.md#run-molecular-dynamics-in-3d-studio) shows the moving structure, temperature and estimated time remaining. Native runs can cover up to one million steps. Exported trajectories retain time and temperature.
- The [command-line calculation guide](cli-calculations.md) covers molecular and periodic simulations with `simulate`, including cell relaxation and dynamics. Use `ts --method orbmol-v2` to search for and verify a molecular transition state with OrbMol-v2.
- Run fixed-cell molecular dynamics with [MACE on Apple Silicon](mace-metal.md) or try a heating and cooling cycle with the experimental [Polymer FF](polymer-force-field.md) on the CPU. [Examples and checks](changes/periodic-md-engines.md)
