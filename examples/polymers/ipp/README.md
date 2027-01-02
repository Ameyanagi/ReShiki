# Heat and cool isotactic polypropylene

Run from the repository root with Python 3.9+ (standard library only) and the
indicated ReShiki model installed.

```sh
python3 examples/polymers/ipp/generate.py > ipp.extxyz
reshiki --cli simulate ipp.extxyz --task md --model orb-v3-conservative-20-omat \
  --temperature-schedule 0:300,400:300,1000:500,1400:500,2000:300,2400:300 \
  --timestep-fs 0.5 --save-every 10 --seed 42 --out ipp-md.extxyz > ipp-md.json
python3 examples/polymers/analyze.py ipp ipp-md.extxyz > ipp.csv
```

To use a larger cell, run
`python3 examples/polymers/ipp/generate.py --repeat 2 2 2 > ipp.extxyz`
before starting MD. This gives 864 atoms with two turns per helix. Keep the
generated atom order for analysis.

The 241 frames include step zero. The thermostat holds at 300 K for 200 fs,
ramps to 500 K over 300 fs, holds for 200 fs, then cools over 300 fs and
holds at 300 K for 200 fs. Measured temperature can lag behind the target.
Potential energy per atom includes hydrogen.

## Starting structure

The idealized α₂ cell contains four periodic 3/1 helices of three C₃H₆ units
each (108 atoms). The monoclinic dimensions **a** = 6.65 Å, **b** = 20.96 Å,
**c** = 6.50 Å and β = 99.3° follow
[Table 1.11, p. 58](https://catalogimages.wiley.com/images/db/pdf/9780470175767.excerpt.pdf#page=58).
We assume the ordered P2₁/c arrangement described by
[Mencik](https://doi.org/10.1080/00222347208224792), with both helix hands and
both methyl orientations as illustrated by
[Chávez Thielemann et al., Fig. 1](https://pure.tue.nl/ws/portalfiles/portal/345805095/000_reprint91.pdf).

The atomic coordinates are a geometric approximation. We built one monomer
with 1.535 Å C–C and 1.096 Å C–H bonds, repeated it by rotating 120° and
advancing **c**/3, and chose the helix position and angle to limit close
interchain contacts. The initial structure has no thermal disorder or
energy relaxation.

## Reading the order parameters

The analysis assumes intact chains, the generated atom order and a fixed cell.
Both metrics use only backbone carbons, 24 per unit cell.

- **`backbone_p2`** averages `(3 cos²θ − 1) / 2`. The angle θ is between **c**
  and the vector joining the previous and next backbone carbons across periodic
  boundaries. The starting value is about 0.570 because the backbone winds
  around **c**. A higher value means more parallel local tangents.
- **`packing_xy`** tracks lateral shifts and rotations relative to the starting
  helix sites. For each sign, average `exp[2πi(Δx/(a sin β) ± 4Δy/b)]`
  over backbone displacements from the generated coordinates and square its
  magnitude. The mean of the two results starts at 1 and approaches 0 as
  phases cancel. The factor four reflects the four layers along **b**.
  Uniform translation and sliding along **c** leave the value unchanged.

The default single turn per chain restricts conformational changes. This short
fixed-cell run cannot establish melting, recrystallization or a transition
temperature. Neither metric measures crystalline fraction.
