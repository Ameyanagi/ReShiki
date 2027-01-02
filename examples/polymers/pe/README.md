# Heat and cool a polyethylene crystal

This 1.2 ps example checks a temperature schedule and tracks two kinds of
structural order. Run it from the repository root with Python 3.9+ (standard
library only) and ReShiki with the indicated model installed.

```sh
python3 examples/polymers/pe/generate.py > pe.extxyz
reshiki --cli simulate pe.extxyz --task md --model orb-v3-conservative-20-omat \
  --temperature-schedule 0:300,400:300,1000:500,1400:500,2000:300,2400:300 \
  --timestep-fs 0.5 --save-every 10 --seed 42 --out pe-md.extxyz > pe-md.json
python3 examples/polymers/analyze.py pe pe-md.extxyz > pe.csv
```

The 241 frames include step zero. The thermostat holds at 300 K for 200 fs,
ramps to 500 K over 300 fs, holds for 200 fs, then cools over 300 fs and
holds at 300 K for 200 fs. Measured temperature can lag behind the target.
Potential energy per atom includes hydrogen.

## Starting structure

The default 1 × 2 × 4 supercell contains four all-trans chains of eight CH₂
groups each (96 atoms). Use `generate.py --repeat 2 3 6` for 432 atoms.
At least two repeats along **c** give each carbon two distinct carbon neighbors.
The generator checks minimum-image C–H and C–C distances, including the bond
from the last carbon of each chain to the first in the next periodic image.

The orthorhombic Pnam cell uses **a** = 7.417 Å, **b** = 4.939 Å and the
fractional sites from [Takahashi's 300 K neutron study](https://doi.org/10.1021/ma9706790)
as tabulated in [ACS Omega, Table 2](https://pmc.ncbi.nlm.nih.gov/articles/PMC6641976/#tbl2).
We place ordinary hydrogen at the deuterium sites. That row omits **c**, so we
use [Bunn's room-temperature value](https://doi.org/10.1039/TF9393500482)
of 2.534 Å. The two chain axes are shifted together by (¼, ¼) in the **ab** plane.

## Reading the order parameters

The analysis assumes the generated atom order, intact chains and a fixed cell.
It uses minimum-image bond vectors. Both quantities start at 1 and are
invariant under translation of the entire crystal.

- **`backbone_p2`** averages `(3 cos²θ − 1) / 2` over carbons. Each θ is the
  angle between **c** and the vector from the preceding carbon to the following
  carbon. Parallel tangents give 1, isotropically distributed tangents average
  to 0, and perpendicular tangents give −½.
- **`packing_xy`** measures lateral registry. For each sign, average
  `exp[2πi(x/a ± y/b)]` over all C–C bond midpoints and square the magnitude.
  The mean of those two intensities ranges from 0 (phase cancellation) to 1
  (coherent packing). It is insensitive to sliding along **c**.

Neither metric measures crystalline fraction. The small fixed box and infinitely
repeating chains restrict rearrangement and exclude chain ends and thermal
expansion. This short run cannot establish melting, recrystallization or a
transition temperature.
