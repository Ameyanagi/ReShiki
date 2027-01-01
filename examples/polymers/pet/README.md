# Heat and cool a poly(ethylene terephthalate) crystal

Run from the repository root with Python 3.9+ (standard library only) and
ReShiki with the indicated model installed.

```sh
python3 examples/polymers/pet/generate.py > pet.extxyz
reshiki --cli simulate pet.extxyz --task md --model orb-v3-conservative-20-omat \
  --temperature-schedule 0:300,400:300,1000:500,1400:500,2000:300,2400:300 \
  --timestep-fs 0.5 --save-every 10 --seed 42 --out pet-md.extxyz > pet-md.json
python3 examples/polymers/analyze.py pet pet-md.extxyz > pet.csv
```

The 241 frames include step zero. The thermostat holds at 300 K for 200 fs,
ramps to 500 K over 300 fs, holds for 200 fs, then cools over 300 fs and
holds at 300 K for 200 fs. Measured temperature can lag behind the target.
Potential energy per atom includes hydrogen.

## Starting structure

The default 2 × 2 × 1 triclinic cell has four periodic chains, each with one
C₁₀H₈O₄ repeat (88 atoms total). Use `generate.py --repeat 2 2 2` for two
repeats per chain (176 atoms). The chain direction **c** is parallel to z.

The room-temperature X-ray cell of [Daubeny, Bunn and Brown](https://doi.org/10.1098/rspa.1954.0273)
has edges 4.56, 5.94 and 10.75 Å and angles 98.5°, 118° and 112°.
[Kurita et al., Tables S2 and S5](https://doi.org/10.1021/acsomega.8b00506.s001)
give this cell (experiment 1) and a separate DFT-optimized structure including
hydrogen. The generator constructs the latter chain by inversion about the
ring center. It preserves transverse Cartesian distances, scales z by
10.75/10.76 and packs the chains into the experimental lattice. This model
has a 1.521 Å C–C bond across the periodic glycol linkage.

## Reading the order parameters

The analyzer follows alternating midpoints of the glycol C–C bond and the
two para-substituted carbons of the benzene ring. It assumes a fixed cell,
the generated atom order and intact chains. Neighboring marker atoms must
stay within half a supercell in each fractional coordinate for unwrapping.

- **`backbone_p2`** averages `(3 cos²θ − 1) / 2` over vectors between
  consecutive midpoints. θ is the angle to **c**. Parallel vectors give 1,
  isotropic orientations average to 0 and perpendicular vectors give −½.
- **`packing_xy`** averages `|mean(exp(2πiu))|²` and `|mean(exp(2πiv))|²`
  over the midpoints, where u and v are fractional coordinates in the
  primitive cell. It ranges from 0 for phase cancellation to 1 for perfect
  lateral registry and is insensitive to sliding along **c**.

Both start at 1. The short, fixed-cell run restricts chain motion and excludes
thermal expansion. These quantities track local changes and cannot establish
a crystalline fraction, melting point or recrystallization.
