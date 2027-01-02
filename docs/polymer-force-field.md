# Polymer FF for fixed-cell molecular dynamics

`polymer-ff` is an experimental, all-atom classical potential for exploring the PE, isotactic PP and PET examples. It runs on one CPU thread without a model download, Python runtime or external simulation engine. It supports periodic energy, gradient and fixed-cell MD calculations. The optional analysis script uses Python 3.9 or newer.

## Run a heating and cooling cycle

From the repository root, run the following with the ReShiki CLI on your path. Choose a fresh output directory for each experiment.

```sh
mkdir polymer-run
for material in pe ipp pet
do
  input="assets/examples/polymers/$material.extxyz"
  reshiki --cli simulate "$input" --model polymer-ff --task gradient \
    > "polymer-run/$material-start.json" || break
  reshiki --cli simulate "$input" --model polymer-ff --task md \
    --temperature-schedule 0:300,400:300,1000:500,1400:500,2000:300,2400:300 \
    --timestep-fs 0.5 --save-every 10 --seed 42 \
    --out "polymer-run/$material.extxyz" > "polymer-run/$material.json" || break
  python3 examples/polymers/analyze.py "$material" "polymer-run/$material.extxyz" \
    > "polymer-run/$material.csv" || break
done
```

The last schedule entry sets the step count. Each run spans 1.2 ps and saves 241 frames including the initial structure. View the trajectory in 3D Studio. In the CSV, compare measured and target temperatures, potential energy per atom, backbone alignment and lateral packing. The analyzer assumes the original example atom order. The force field infers connectivity from the coordinates and periodic cell.

For longer runs, increase the step numbers in the schedule and adjust `--save-every` to limit trajectory size. Keep the time step small because C–H vibrations are explicit. Start at 0.5 fs and compare against 0.25 fs. If bond lengths leave the stable range, check for overlapping images, incorrect units or a bad starting geometry before retrying.

## Run 10,000 steps on larger cells

Generate the supercells in chain order so the analyzer can find adjacent backbone sites across periodic boundaries. The repeat counts refer to each generator’s unit cell. These choices double the three lattice vectors of the bundled examples, giving 768 PE atoms, 864 iPP atoms and 704 PET atoms.

```sh
mkdir polymer-large
python3 examples/polymers/pe/generate.py --repeat 2 4 8 > polymer-large/pe.extxyz
python3 examples/polymers/ipp/generate.py --repeat 2 2 2 > polymer-large/ipp.extxyz
python3 examples/polymers/pet/generate.py --repeat 4 4 2 > polymer-large/pet.extxyz

for material in pe ipp pet
do
  base="polymer-large/$material"
  reshiki --cli simulate "$base.extxyz" --model polymer-ff --task md \
    --temperature-schedule 0:300,5000:500,10000:300 --timestep-fs 0.5 \
    --save-every 50 --seed 42 --out "$base-md.extxyz" > "$base.json" || break
  python3 examples/polymers/analyze.py "$material" "$base-md.extxyz" \
    > "$base.csv" || break
done
```

Each trajectory covers 5 ps in 201 frames. Open the `-md.extxyz` file in 3D Studio to inspect the coordinates at the 2.5 ps turning point and after cooling. To check how much packing changes from relaxation alone, repeat the run with `--temperature-schedule 0:300,10000:300` and new output names. Compare the two CSV files over the same time intervals. Keep the input, time step and seed fixed for that comparison.

## Supported inputs

- Use a neutral, closed-shell cell with three periodic axes, explicit hydrogens and Cartesian coordinates in Å. Every pair of opposite cell faces must be at least 4 Å apart. Replicate a smaller cell before use.
- The initial graph includes C–C distances below 1.82 Å, C–H below 1.30 Å and C–O below 1.63 Å, including bonds across cell faces. The graph stays fixed. Check connectivity independently when starting from a hot or distorted sample.
- The implemented sites cover saturated aliphatic CH, CH₂ and CH₃ groups, para-disubstituted terephthalate rings and ester-linked ethylene glycol. Unsupported coordination, missing hydrogens and overlapping sites can prevent assignment. Local parameter checks cannot certify a sample's chemistry, tacticity or packing.
- A bond shorter than half or longer than 1.6 times its equilibrium length stops the run. This model cannot describe reactions, chain scission or bond formation.

## Equations and parameter choices

The implementation uses a subset of OPLS-AA parameters. The [parameter assignments](../crates/xtb-jobs/src/periodic/polymer/parameters.rs) give every constant in Å, kJ/mol and elementary charges. Reference values were checked against GROMACS revision `4961ceb5`, specifically the [site labels](https://github.com/gromacs/gromacs/blob/4961ceb5c5894a85ac7543503f9db1453b863975/share/top/oplsaa.ff/atomtypes.atp), [nonbonded parameters](https://github.com/gromacs/gromacs/blob/4961ceb5c5894a85ac7543503f9db1453b863975/share/top/oplsaa.ff/ffnonbonded.itp) and [bonded parameters](https://github.com/gromacs/gromacs/blob/4961ceb5c5894a85ac7543503f9db1453b863975/share/top/oplsaa.ff/ffbonded.itp). The numerical implementation is native Rust.

- Bond stretching and angle bending use ½ k Δ² with angle differences in radians. Proper dihedrals use a cubic Ryckaert–Bellemans polynomial in cos(φ − π). Aromatic and ester torsions penalize twisting. There is no separate improper term.
- The alkane charges and Lennard-Jones parameters follow sites 135–137 and 140. Aromatic CH groups use 145–146 and the substituted ring carbon uses 147. PET uses the generic ester sites 465–467, glycol carbon 490 and hydrogen 469. This choice leaves each ester plus its adjacent CH₂ neutral. These assignments are an approximation for PET.
- Nonbonded terms use Lennard-Jones 12–6 with geometric mixing of σ and ε plus fixed-charge Coulomb interactions. Atoms separated by one or two bonds are excluded. Pairs three bonds apart receive half strength for both terms. The shortest path to the specific periodic image determines the scale.
- At distances below the 9 Å cutoff, each pair contributes `U(r) − U(rc) − (r − rc) U′(rc)`. Energy and force vanish continuously at the cutoff. This short-range treatment omits reciprocal-space electrostatics and dispersion tail corrections. It can affect cohesion, pressure and phase behavior, especially for polar PET.
- A [fractional cell list](../crates/xtb-jobs/src/periodic/polymer/neighbors.rs) enumerates all periodic images in range, including self-images, even in a skew cell with several images inside the cutoff. A 1 Å buffer permits reuse until an atom moves 0.5 Å. Forces and virial stress come from analytic derivatives. The integrator receives eV, eV/Å and GPa with positive tensile stress.

## Interpretation and checks

Use these examples to test heating, cooling and structural analysis. Small periodic cells, fixed volume and the short run constrain rearrangement. A drop in packing alone cannot establish melting or a crystallized fraction. Quantitative phase studies need independently validated parameters, larger samples, equilibration, multiple rates and seeds, and checks of density, pressure and structural observables. Compare energy differences within one model because the classical energy zero differs from ML potentials.

Run `cargo test -p reshiki-xtb-jobs --lib polymer` for the numerical checks. The tests differentiate the energy with respect to positions and cell strain for all three examples. They also compare a doubled iPP cell with its original simulation cell, check wrapping and neighbor-list rebuilds, reject unsupported chemistry and verify total energy conservation in a short unthermostatted PET run. These checks test implementation consistency and leave physical validation to a separate study.
