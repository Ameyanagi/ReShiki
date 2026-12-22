# Electrostatic potential at a phenol grid point

Compare `esp.cube` for the [phenol geometry](https://github.com/Ameyanagi/reshiki4education/blob/55e73e942dc1bb17b9a126b9baccdca70e03d9d5/site/public/data/lessons/species/82b0491cd469-water/structure.xyz)
using g-xTB with water ALPB and the GFN2 solvent correction. Both CLI
runs used `--task orbitals --cube grid --esp --orbitals HOMO --threads 2`
and the default 0.25 bohr spacing.

At zero-based index (64, 32, 13), the difference from the PySCF reference
fell from 0.00018429 on `28549c6ebf` to 0.00000001 hartree per unit charge
in the integrated build, at the precision printed. The second run evaluated
13,595 more points directly on the same grid. The screenshots show the
selected cube value, the reference, their difference and the CLI counts.
The accuracy at this one point does not bound the error elsewhere.

![The original grid differs from the phenol reference by 0.00018429 hartree per charge](../images/pr-reviews/stack-numeric/esp-before.png)

![With more direct samples the same point differs by 0.00000001 at the printed precision](../images/pr-reviews/stack-numeric/esp-after.png)
