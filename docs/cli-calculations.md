# Calculations from the command line

Use ReShiki to optimize a molecule, check its frequencies, follow a reaction
or simulate a crystal. The examples run locally and include the starting
coordinates. Start with [water](#optimize-water-with-xtb),
[silicon](#relax-a-periodic-cell), [polymers](#heat-and-cool-pe-pp-and-pet) or [HCN](#find-a-transition-state).

| Goal                                                                              | Command                                            | What to inspect                                |
| --------------------------------------------------------------------------------- | -------------------------------------------------- | ---------------------------------------------- |
| Get an xTB energy, optimized geometry or spectrum                                 | [`calculate`](#optimize-water-with-xtb)            | `value` and `warnings` in JSON                 |
| Inspect an xTB gradient, Hessian, bond orders or orbitals                         | [`calc`](#inspect-gradients-and-orbitals)          | Arrays in JSON and optional cube files         |
| Optimize with an ML potential or xTB, relax a cell or run molecular dynamics (MD) | [`simulate`](#optimize-with-orbmol)                | A JSON summary and optional extended XYZ file  |
| Discover crystal structures or compare binary compositions                        | [`crystal-search`](#search-for-crystal-structures) | Ranked structures and sampled hull             |
| Find a transition state (TS) and check both ends of the path                      | [`ts`](#find-a-transition-state)                   | Exit status, `report.json` and path geometries |

## Use it

1. **Find the executable.** Use the [desktop executable](https://reshiki.com/guide/agents/#1-find-the-reshiki-executable)
   in place of `reshiki` if it is outside your search path. Put `--cli` first.
   Check `reshiki --version` and `reshiki --cli help`. For one command's
   options, run `reshiki --cli help simulate` or substitute its name.
2. **Choose the calculations.** xTB examples need a build with xTB. For machine
   learning interatomic potentials (MLIPs), open **Settings → Calculations** and
   [download the model weights](https://reshiki.com/guide/calculation-mlip/#choose-a-model)
   for Orb calculations. For periodic MD, [Polymer FF](polymer-force-field.md)
   needs no weights. For MACE Metal, [install the converted weights](mace-metal.md).
3. **Use a fresh directory.** The examples use a POSIX shell. You can also
   save the text between each pair of `EOF` markers in a file of the given name.
   The extraction commands use `jq`. Shell redirection with `>` can replace an
   existing file, even when the calculation fails. Give `simulate --out` a
   new path for each run. It refuses to replace a file.

### Run on a machine without a display

The CLI runs without opening Studio. xTB methods need no separate weights.
For a source checkout, build both engines from the project root and put
the resulting binary on the current shell's search path.

```sh
cargo build --release --locked --features xtb --bin reshiki
export PATH="$PWD/target/release:$PATH"
reshiki --cli help simulate
```

For offline Orb calculations, copy the required `.safetensors` files from
a ReShiki installation into the corresponding directory for the account
running the calculation. Create the directory if needed.

| Platform | Model directory                                                                           |
| -------- | ----------------------------------------------------------------------------------------- |
| macOS    | `~/Library/Application Support/org.reshiki.ReShiki/mlip-models/`                          |
| Linux    | `$XDG_DATA_HOME/reshiki/mlip-models/` or `~/.local/share/reshiki/mlip-models/` by default |
| Windows  | `%LOCALAPPDATA%\reshiki\ReShiki\data\mlip-models\`                                        |

Keep the catalog filenames. The water example uses `orbmol-v2-fp16.safetensors`,
the molecular TS uses `orbmol-v2.safetensors` and the silicon examples use
`orb-v3-conservative-20-omat.safetensors`. The worker checks each file against
the SHA-256 digest in the build's model catalog. If the digest differs, check
the source installation and model version before retrying.

## Optimize water with xTB

An XYZ file starts with an atom count and a comment. Give each atom's element
and Cartesian coordinates in ångströms (Å). Save this as `water.xyz`.

```sh
cat > water.xyz <<'EOF'
3
Water
O  0.000000  0.000000  0.119262
H  0.000000  0.763239 -0.477047
H  0.000000 -0.763239 -0.477047
EOF

reshiki --cli calculate water.xyz > energy.json
reshiki --cli calculate --task optimize --method gfn2 water.xyz > opt.json
jq '.value.energy_hartree' energy.json opt.json
```

The first calculation evaluates the input geometry with GFN2-xTB. The second
moves the atoms to lower the energy. For this example the energy goes from
about −5.07022 to −5.07054 hartree (Eh).

### Check the minimum and save the geometry

Use `opt+freq` to optimize and calculate the vibrational modes in one run.
Use `frequencies` alone to check a geometry you already optimized.

```sh
reshiki --cli calculate --task opt+freq --convergence tight water.xyz > check.json
jq '{warnings, energy: .value.energy_hartree, optimization: .value.optimization,
     frequencies: .value.frequencies}' check.json
jq -er '.value | select(.optimization.converged and .frequencies.imaginary == 0)
        | .optimization.xyz' check.json > water-min.xyz
```

Check that `converged` is true and `imaginary` is zero. For water, expect three
vibrational frequencies near 1540, 3643 and 3651 cm⁻¹. The last command extracts
the XYZ text only when both checks pass. If it fails, inspect the warnings
before continuing. The frequency summary also gives IR intensities when
available, the zero-point correction and thermal quantities.

For a solvated optimization, try
`reshiki --cli calculate --method gxtb --task optimize --solvent water water.xyz`.
g-xTB uses a GFN2-xTB correction for solvation. To hold the oxygen fixed
during optimization, add `--fix 1`. For an ion or radical, specify the net
charge with `--charge` and the number of unpaired electrons with `--uhf`.
A doublet takes `--uhf 1`.

## Inspect gradients and orbitals

Use the optimized `water-min.xyz` from the previous section. The lower-level
`calc` command writes the calculation fields directly at the top of its JSON.

```sh
reshiki --cli calc --task gradient --wbo water-min.xyz > gradient.json
reshiki --cli calc --task hessian --thermo-temperature 298.15 water-min.xyz > hessian.json
jq '.energy, .gradient, .bond_orders' gradient.json
jq '.hessian.shape, .vibrations.frequencies_cm1' hessian.json
```

Each gradient row has three components in Eh/bohr. Force is the negative
gradient. Water's Hessian is a 9 × 9 matrix in Eh/bohr². Bond-order entries
use zero-based indices, so the oxygen has index 0.

To inspect the highest occupied and lowest unoccupied molecular orbitals
(HOMO and LUMO), write two cube files and draw the HOMO as an SVG.

```sh
reshiki --cli calc --task orbitals --cube cubes --orbitals HOMO,LUMO \
  --localize ibo water-min.xyz > orbitals.json
reshiki --cli render-orbital water-min.xyz --orbital HOMO -o homo.svg
```

Look for `cubes/homo.cube` and `cubes/lumo.cube`. The `ibos` object in
`orbitals.json` describes localized orbitals and their contributions to
each occupied molecular orbital. Add `--esp` to the cube command for electron
density and electrostatic potential on the same grid.

## Optimize with OrbMol

Download **OrbMol-v2 · Compact FP16 weights**. Start from the same
`water.xyz` as the xTB example. Use `--model` to select the potential.

```sh
reshiki --cli simulate water.xyz --task gradient --model orbmol-v2-fp16 \
  --device cpu --threads 4 > water-forces.json
reshiki --cli simulate water.xyz --task optimize --model orbmol-v2-fp16 \
  --convergence tight --out water-opt.extxyz > water-opt.json
jq '{backend, converged, energy_ev, fmax_ev_per_ang, steps}' water-opt.json
```

Inspect `forces_ev_per_ang` in the first result. In the second, check
`converged`, the final energy in eV and the actual `backend`. An optimization
can exit 0 after reaching its step limit without converging. Use
`jq -e '.converged'` to stop a script at that point. Compare the
optimized bond lengths or angles across methods. Each method has its own
energy reference, so calculate energy differences with the same method and
settings throughout.

### Check the optimized OrbMol geometry

`simulate` reads the first frame. To check the optimized structure, take the
**last** frame from the trajectory. Water has three atoms, so each frame
occupies five lines including the atom count and comment.

```sh
jq -e '.converged' water-opt.json &&
  tail -n 5 water-opt.extxyz > water-final.extxyz &&
  reshiki --cli simulate water-final.extxyz --model orbmol-v2-fp16 --task frequencies
```

An example run on Apple M4 with the Metal backend gave three positive
frequencies near 1622, 3823 and 3923 cm⁻¹. The frequency command warns
when the largest force exceeds 0.05 eV/Å.
If you see that warning, check the final frame and optimization convergence
before interpreting negative values in `frequencies_cm1`. The example uses
`--convergence tight` to reduce residual forces.

For a molecular xTB job with the same output format, replace the model
with `gfn2`, `gxtb` or `gfnff`.
Use `calculate` when you need an ALPB solvent or the combined optimization
and frequency summary.

## Relax a periodic cell

Download **Orb-v3 Conservative · OMat**. Save this two-atom primitive silicon
cell as `silicon.extxyz`. The nine `Lattice` numbers give the three cell
vectors in Å. All three directions are periodic.

```sh
cat > silicon.extxyz <<'EOF'
2
Lattice="0 2.7155 2.7155 2.7155 0 2.7155 2.7155 2.7155 0" Properties=species:S:1:pos:R:3 pbc="T T T"
Si 0 0 0
Si 1.35775 1.35775 1.35775
EOF

reshiki --cli simulate silicon.extxyz --task cell-optimize \
  --model orb-v3-conservative-20-omat --steps 100 --out relaxed.extxyz > cell.json
jq '{converged, steps, cell_ang, energy_ev}' cell.json
jq -e '.converged' cell.json
```

Check `converged` and compare the final `cell_ang` with the starting lattice.
`cell-optimize` allows the cell and the atoms to move. Use `optimize` to keep
the cell fixed and relax just the atomic positions.

## Search for crystal structures

Use `crystal-search` with a build that includes MLIP or xTB and the
**Orb-v3 Conservative · OMat** weights. It proposes neutral, fully periodic
cells, relaxes the lattice and atoms at zero applied pressure and keeps
distinct converged candidates. You supply a formula or two element symbols.
No starting coordinates or reference database are needed.

### Search one formula

Try two silicon atoms per cell. Use a new output directory for each run.

```sh
reshiki --cli crystal-search --formula Si --formula-units 2 \
  --population 4 --max-relaxations-per-size 8 --seed 42 --device cpu \
  --out si > si.json
jq '.candidates[:5][] | {id, energy_ev_per_atom, fmax_ev_per_ang, stress_max_gpa}' si.json
```

Open the corresponding `si/candidate-ID.extxyz` in 3D Studio. The ID is
the attempt number. The first candidate has the lowest predicted energy per
atom. Try `--formula TiO2 --formula-units 2,4` to include 6- and 12-atom
cells. Use flat formulas with integer counts. The largest cell can have
64 atoms.

Each atom count gets its own budget. The first generation mixes random
triclinic cells with cubic lattice families and special positions. Later
generations can recombine slices of relaxed parents, strain a cell, move
atoms or swap species. Use `--random-only` for independent proposals.
Keep the attempt budget larger than the population to exercise evolution.
Repeat with different seeds and compare `evaluations` and `elapsed_seconds`.
The same number of attempts can require very different amounts of work.

### Vary a binary composition

```sh
reshiki --cli crystal-search --elements Na,Cl --max-atoms 3 \
  --population 3 --max-relaxations-per-size 6 --seed 42 --device cpu \
  --out na-cl > na-cl.json
jq '.warnings, (.candidates[] | {id, species, formation_ev_per_atom,
    above_hull_ev_per_atom})' na-cl.json
```

Here the nine atom lists include pure Na and Cl with one, two or three
atoms, plus NaCl, Na₂Cl and NaCl₂. Each list gets six attempts, for 54
in total. The search can also substitute species in a previous composition's
relaxed cell. Raising the atom limit to N gives N(N + 3)/2 lists. The
maximum is 12. With the default limit of four and 48 attempts per list,
a run allows 672 attempts.

For each candidate, let x be the fraction of the second element. Let
E be the candidate energy per atom and A and B be the lowest energies
per atom found for the pure elements with the same model.

- **Formation energy per atom** is E − (1 − x)A − xB. It measures the
  predicted energy change from the elemental references.
- **Energy above the sampled hull** is the energy excess over the best
  single phase or mixture of two phases at x. A compound can have a negative
  formation energy and still be above the hull. Multiply eV/atom by 1000
  to get meV/atom.

The two candidate IDs in `elemental_references` follow the order of `elements`.
If either pure element is missing, both energy differences are null. A value of zero
above the hull means only that this search found no lower-energy combination.
Small cells can miss elemental phases, especially molecular crystals such
as solid chlorine. Increase the allowed sizes and budget before interpreting
a phase diagram. These static calculations omit temperature and entropy.

### Check convergence and compare with Materials Project

`result.json` contains the same report as stdout, including the model hash,
search settings and actual backend per candidate. Follow progress in
`attempts.jsonl`. Failed proposals, duplicates and relaxations exceeding
`--steps` count against the budget. A candidate must reach a maximum force
of 0.05 eV/Å and a maximum stress component of 0.1 GPa. Check warnings and
try more steps if many attempts are unconverged. Symmetry-related structures
can still appear separately, particularly for different supercells.

From a source checkout with [uv](https://docs.astral.sh/uv/), use the
[reference scripts](https://github.com/Ameyanagi/ReShiki/tree/main/scripts/crystal_search)
after completing a blind run. The snapshot step downloads public data.
The comparison can then run offline with cached dependencies.

```sh
uv run scripts/crystal_search/snapshot.py Si --out mp-si.json
uv run scripts/crystal_search/validate.py mp-si.json si/result.json --formula Si
uv run scripts/crystal_search/snapshot.py Na-Cl --out mp-nacl.json
uv run scripts/crystal_search/validate.py mp-nacl.json na-cl/result.json
```

First check whether the target fits the allowed cells and whether the
search recovered its structure. Then compare polymorph rankings, volume
errors and formation energies for matched phases. Build the MLIP and
[Materials Project phase diagrams](https://docs.materialsproject.org/methodology/materials-methodology/thermodynamic-stability/phase-diagrams-pds)
separately. Combining raw model energies with corrected DFT energies can
produce spurious stability. Confirm promising new phases with consistent
DFT calculations of the candidates and competing phases.

### Isolate the model error from the search

Run Orb single points at every frozen Na–Cl reference geometry. This separate
experiment checks the energy model even when the search misses a structure.

```sh
uv run scripts/crystal_search/reference.py mp-nacl.json --reshiki reshiki \
  --out na-cl-reference.json
jq '.errors, (.references[] | select(.material_id == "mp-22862"))' na-cl-reference.json
```

The script rebuilds the corrected MP hull and checks it against the stored
values before evaluating the MLIP. When all calculations use one functional,
it also reconstructs the uncorrected DFT hull. Each hull uses its own lowest
elemental references. Report the reference convention alongside every error.

For example, in the public 2025.09.25 snapshot, all 30 Na–Cl system entries
used GGA. The NaCl structure `mp-22862` had a formation energy of −1.8073
eV/atom with Orb, −1.8026 with raw GGA and −2.1096 with corrected MP.
The [MP energy corrections](https://docs.materialsproject.org/methodology/materials-methodology/thermodynamic-stability/thermodynamic-stability)
change this comparison by 0.307 eV/atom. Orb and raw GGA both put only NaCl
on the binary hull between the elements. The corrected hull also includes
NaCl₃ and NaCl₇. Agreement with raw GGA alone does not establish that a
predicted phase is physically stable.

## Run molecular dynamics

This short run starts from the original silicon cell. It checks the trajectory
format and sampling interval. ReShiki uses a Langevin thermostat at fixed
volume with friction 0.01 fs⁻¹. Ten steps are too short for equilibrium averages.

```sh
reshiki --cli simulate silicon.extxyz --task md --model orb-v3-conservative-20-omat \
  --temperature 300 --timestep-fs 1 --steps 10 --save-every 3 --seed 42 \
  --out trajectory.extxyz > md.json
jq '{steps, frames, time_fs, temperature_k, energy_ev, pressure_gpa}' md.json
grep 'step=' trajectory.extxyz
```

The simulation advances 10 fs. It saves **five frames** at steps 0, 3, 6, 9
and 10. `--save-every` changes which frames you keep. It leaves the integration
time step and force evaluations unchanged. The final `temperature_k` is an
instantaneous measurement and can differ substantially from the 300 K target
in such a small cell.

ReShiki writes snapshots to a temporary file as it runs. The final file
appears only after success. An interrupted run leaves no usable trajectory
at `--out`. Open `trajectory.extxyz` with **Import** in
[3D Studio](crystal-structures.md#run-molecular-dynamics-in-3d-studio).
Move the frame slider to inspect positions, time and temperature.

For longer runs, omit `--save-every` to let ReShiki fit the file within
Studio's limits of 1,000 frames and 1,000,000 atom rows. A smaller explicit
interval can produce a file too large for Studio to open. The snapshots omit
velocities and the random generator state, so they cannot restart the exact
trajectory.

For a molecule, try a shorter time step with GFN2-xTB or substitute
`orbmol-v2-fp16` to use OrbMol.

```sh
reshiki --cli simulate water.xyz --task md --model gfn2 --temperature 300 \
  --timestep-fs 0.5 --steps 20 --save-every 5 --seed 42 --out water-md.extxyz
```

For GFN2-xTB MD, the CLI and 3D Studio use a self-consistent field (SCF)
accuracy multiplier of **0.01**. Check `scf_accuracy` in the CLI JSON summary.
The tighter setting reduces energy drift from small force errors but can
increase the time per step. The Langevin thermostat still exchanges energy
with the molecule, so total energy can change during this run.

For closed-shell molecules, GFN2-xTB uses recent MD steps to
[predict the starting electronic state](xtb-worker.md#compute). This can
reduce the number of SCF iterations from step two onward. Each step still
computes new forces. Changing `--save-every` only changes which frames you save.
Small numerical differences can lead to different trajectories over time,
even with the same seed.

### Choose a cell size for bulk silicon

The two-atom test above checks file handling. Every periodic image repeats
the motion in that tiny cell. A larger cell allows longer-wavelength
vibrations and less correlated local motion. The required size depends on
what you measure. For example, a converged average energy per atom does
not establish convergence of a transport coefficient.

To try a larger system, use Python 3 to repeat the conventional eight-atom
diamond cell three and four times along each axis. This writes 216-atom and
512-atom inputs. Both have the same lattice parameter and number density.

```sh
python3 - <<'PYTHON'
from itertools import product
from pathlib import Path

a = 5.431  # conventional diamond cubic cell, angstroms
fcc = [(0, 0, 0), (0, .5, .5), (.5, 0, .5), (.5, .5, 0)]
for n in (3, 4):
    count = 8 * n**3
    length = n * a
    with Path(f"si-{count}.extxyz").open("x") as f:
        print(count, file=f)
        print(f'Lattice="{length} 0 0 0 {length} 0 0 0 {length}" '
              'Properties=species:S:1:pos:R:3 pbc="T T T"', file=f)
        for cell in product(range(n), repeat=3):
            for site in fcc:
                for shift in (0, .25):
                    xyz = [a * (i + x + shift) for i, x in zip(cell, site)]
                    print("Si", *xyz, file=f)
PYTHON

for n in 216 512; do
  reshiki --cli simulate "si-$n.extxyz" --task md \
    --model orb-v3-conservative-20-omat --device auto \
    --temperature 300 --timestep-fs 1 --steps 1000 --save-every 10 --seed 42 \
    --out "si-$n-md.extxyz" > "si-$n-md.json" || break
  jq '{atoms, backend, frames, time_fs, elapsed_seconds,
       ms_per_step: (1000 * .elapsed_seconds / .steps)}' "si-$n-md.json"
done
```

Each 1 ps run produces 101 frames. Compare the actual backends and the
wall time per step, including startup and file output. To inspect the
instantaneous temperatures, open the trajectories in Studio. For bulk
measurements, first equilibrate the system, then average the property of
interest over a separate sampling interval. Repeat with independent seeds
and a larger cell. Increase the size and duration until changes are smaller
than the uncertainty you can tolerate. These short examples measure cost
and check the trajectory. They do not establish bulk convergence.

#### Run 10 ps with 512 atoms

Check the 1 ps timing first. With the same backend and machine load, budget
roughly ten times that wall time. Run one job at a time when timing a GPU.

```sh
reshiki --cli simulate si-512.extxyz --task md \
  --model orb-v3-conservative-20-omat --device auto \
  --temperature 300 --timestep-fs 1 --steps 10000 --save-every 20 --seed 42 \
  --out si-512-10ps.extxyz > si-512-10ps.json
jq '{atoms, backend, steps, frames, time_fs, elapsed_seconds,
     ms_per_step: (1000 * .elapsed_seconds / .steps)}' si-512-10ps.json
```

Expect 501 frames from 0 to 10,000 fs. The save interval controls file size
and playback resolution. The model still evaluates forces at every step.
Omit `--save-every` for automatic sampling. The CLI defaults to 100 MD
steps when you omit both `--steps` and a schedule. Studio starts native MD
at 1,000 steps. Set the count explicitly for reproducible comparisons.

### Choose a fixed-cell MD engine

Use `--task gradient` first to inspect the starting forces and stress in
GPa. Keep the same model for every stage of a temperature cycle and its
constant-temperature control. Energy zeros differ across models.

| Model                         | What to use it for                                         | Setup                                                                  |
| ----------------------------- | ---------------------------------------------------------- | ---------------------------------------------------------------------- |
| `polymer-ff`                  | Quick all-atom trials with the PE, iPP and PET cells below | One CPU thread. [Parameter choices and limits](polymer-force-field.md) |
| `mace-mp-0b3`                 | Periodic, neutral structures on Apple Silicon              | [Install the converted MACE-MP-0b3 Medium weights](mace-metal.md)      |
| `orb-v3-conservative-20-omat` | Periodic MD and fixed or variable-cell relaxation          | Download Orb-v3 OMat in Settings. [Orb Metal options](orb-metal-md.md) |

Both `polymer-ff` and `mace-mp-0b3` support `energy`, `gradient` and `md`.
Supply a fully periodic lattice and zero charge and unpaired electrons.
Leave `--threads` unset. The CLI returns the backend actually used. A failed
Metal initialization stops a MACE run. To try the same input on the two
engines, start in the checkout after installing the MACE weights and run

```sh
for model in polymer-ff mace-mp-0b3; do
  reshiki --cli simulate assets/examples/polymers/pe.extxyz \
    --model "$model" --task gradient > "$model-start.json" || break
  jq '{model, backend, energy_ev, fmax_ev_per_ang, stress_gpa}' "$model-start.json"
  reshiki --cli simulate assets/examples/polymers/pe.extxyz \
    --model "$model" --task md --timestep-fs 0.5 --seed 42 \
    --temperature-schedule 0:300,100:500,200:300 --save-every 10 \
    --out "$model-test.extxyz" > "$model-test.json" || break
  jq '{backend, steps, frames, time_fs, elapsed_seconds}' "$model-test.json"
done
```

Expect 200 steps, 21 frames and 100 fs. This short check exercises both
heating and cooling. To run without downloading a model, use the
[Polymer FF tutorial](polymer-force-field.md#run-a-heating-and-cooling-cycle).

### Heat and cool PE, PP and PET

Run one continuous temperature cycle on a small polymer crystal. You can use
**3D Studio → Starter structure** or download the same starting cells below.
Each file contains all hydrogen atoms. Chains cross the periodic boundaries
along **c**. The starting cells model infinite chains without free ends.

| Starting file                                        | Atoms | Arrangement                                                    |
| ---------------------------------------------------- | ----: | -------------------------------------------------------------- |
| [pe.extxyz](../assets/examples/polymers/pe.extxyz)   |    96 | Four extended polyethylene chains                              |
| [ipp.extxyz](../assets/examples/polymers/ipp.extxyz) |   108 | Four idealized isotactic polypropylene helices                 |
| [pet.extxyz](../assets/examples/polymers/pet.extxyz) |    88 | Four poly(ethylene terephthalate) chains, one repeat per chain |

Save the three files in a fresh directory. From a checkout, copy them from
`assets/examples/polymers/`. Install **Orb-v3 Conservative · OMat**.
The native ReShiki integrator needs no external MD package.

```sh
for material in pe ipp pet; do
  reshiki --cli simulate "$material.extxyz" --task md \
    --model orb-v3-conservative-20-omat --device auto \
    --temperature-schedule 0:300,400:300,1000:500,1400:500,2000:300,2400:300 \
    --timestep-fs 0.5 --save-every 10 --seed 42 \
    --out "$material-md.extxyz" > "$material-md.json" || break
  jq '{backend, atoms, steps, frames, time_fs, temperature_schedule,
       temperature_k, target_temperature_k, elapsed_seconds}' "$material-md.json"
done
```

Each pair gives the integration step and target in kelvin. The last pair
sets the step count. Omit `--temperature`. An explicit `--steps` must agree
with that last pair. All stages share the same velocities, random number
stream and fixed cell. The bath changes every step, including unsaved ones.

| Time (ps) | Steps       | Bath target   |
| --------- | ----------- | ------------- |
| 0–0.2     | 0–400       | Hold at 300 K |
| 0.2–0.5   | 400–1,000   | Heat to 500 K |
| 0.5–0.7   | 1,000–1,400 | Hold at 500 K |
| 0.7–1.0   | 1,400–2,000 | Cool to 300 K |
| 1.0–1.2   | 2,000–2,400 | Hold at 300 K |

Expect **2,400 steps, 1,200 fs and 241 frames** per file. Import a
`*-md.extxyz` file into Studio. At 200, 700 and 1,200 fs compare the measured
temperature, energy change and RMS shift from the starting sites. The
instantaneous temperature fluctuates and can lag behind the target.
The [Studio instructions](crystal-structures.md#run-molecular-dynamics-in-3d-studio)
use the same schedule with automatic sampling.

#### Track chain orientation and packing

For a CSV, run the [analysis script](../examples/polymers/analyze.py)
from a source checkout with Python 3.9 or newer. Replace `/path/to/results`
with the directory containing the trajectories.

```sh
for material in pe ipp pet; do
  python3 examples/polymers/analyze.py "$material" \
    "/path/to/results/$material-md.extxyz" > "$material.csv" || break
done
```

Keep the original atom order. For larger inputs, follow the
[10,000-step supercell example](polymer-force-field.md#run-10000-steps-on-larger-cells).
The script assumes intact chains.
`backbone_p2` describes how closely the selected chain segments align with
**c**. `packing_xy` measures lateral order. Examine changes **within each
material**. The definitions use different markers for [PE](../examples/polymers/pe/README.md),
[isotactic PP](../examples/polymers/ipp/README.md) and [PET](../examples/polymers/pet/README.md).
For instance, a perfect PP helix starts near 0.57 on the orientation measure,
while extended PE starts at 1. Neither number is a crystalline fraction.

#### Check how much the starting structure relaxes

Repeat the iPP run with a constant 300 K bath. Use the same input, backend,
time step and seed. Run the first command in the directory with the starting
cells and the second from the source checkout as above.

```sh
reshiki --cli simulate ipp.extxyz --task md \
  --model orb-v3-conservative-20-omat --device auto \
  --temperature-schedule 0:300,2400:300 \
  --timestep-fs 0.5 --save-every 10 --seed 42 \
  --out ipp-control.extxyz > ipp-control.json

python3 examples/polymers/analyze.py ipp \
  /path/to/results/ipp-control.extxyz > ipp-control.csv
```

Compare `packing_xy` in both CSV files over the first 200 fs and the final
200 fs. The two protocols share their first 400 steps. If packing also
decreases in the constant-temperature run, the starting crystal can lose
order without heating. Repeat the comparison from equilibrated structures
with several seeds before attributing the change to the temperature cycle.

This 1.2 ps cycle tests the workflow. The fixed box prevents thermal expansion
and the periodic chains restrict rearrangement. The [Orb model notes](https://github.com/orbital-materials/orb-models/blob/main/MODELS.md)
describe the training domain. The example does not validate OMat for polymer
phase equilibria. A melting or crystallization study needs a validated model,
appropriate pressure control, larger cells with realistic chain lengths,
equilibration, several ramp rates and independent runs. A change in temperature
or a rise in alignment alone cannot identify a phase transition.

## Find a transition state

Follow hydrogen transfer from carbon to nitrogen in HCN → HNC. Keep the
atoms in **H, C, N** order in both files. The row numbers define the atom
map. The small displacement of H gives a starting direction for the bend.

```sh
cat > hcn.xyz <<'EOF'
3
HCN
H -1.06 0.05 0
C  0    0    0
N  1.15 0    0
EOF
cat > hnc.xyz <<'EOF'
3
HNC
H 2.15 0.05 0
C 0    0    0
N 1.17 0    0
EOF

reshiki --cli ts --reactant hcn.xyz --product hnc.xyz --out-dir hcn-ts
```

The default search uses GFN2-xTB. It relaxes the endpoints, finds a path
between them, refines a saddle point and follows the intrinsic reaction
coordinate (IRC) in both directions. To start with only HCN, specify which
bonds change. Here atom 1 loses its bond to atom 2 and bonds to atom 3.

```sh
reshiki --cli ts --reactant hcn.xyz --form 1-3 --break 1-2 --json transfer.json
```

### Verify the saddle

The XYZ search exits successfully only after verification. Inspect the report
before using a barrier.

```sh
jq '{status, verified, saddle, imaginary_count, worker_imaginary_count,
     connects, barriers, failure_reason}' hcn-ts/report.json
jq -e '.verified and .barriers.verified' hcn-ts/report.json
```

1. **Convergence.** Check `saddle.converged`.
2. **One imaginary mode.** Both frequency checks must find exactly one mode
   below −50 cm⁻¹. Inspect the motion to confirm it involves the expected bonds.
3. **Connectivity.** Check `connects` and inspect `irc.xyz`. The relaxed branches
   must reach the reactant and product. The file `path.xyz` holds the search
   band, which can differ from the IRC.

For this GFN2-xTB example, expect a mode near −1426 cm⁻¹ and forward and
reverse barriers near 73.23 and 53.20 kcal/mol. These are calculated energy
barriers. No thermal free-energy correction is included. A failed search can
leave a `candidate.xyz`. Read `stage` and `failure_reason` and use a fresh
output directory for another attempt.

### Refine or follow the path

Use a verified GFN2-xTB directory to refine the saddle and recheck both
endpoints with g-xTB. To inspect the original xTB orbitals along the IRC,
use `path-orbitals`. It reads `irc-path.json` from the search directory.

```sh
reshiki --cli ts --refine gxtb --from hcn-ts --out-dir refined
reshiki --cli path-orbitals --from hcn-ts --svg path.svg --json path.json
```

### Search with OrbMol

Download **OrbMol-v2 · Full FP32 weights**. Use the same atom map and review
the new report independently. This search runs in the gas phase and uses
one worker by default. It produces no orbital data for `path-orbitals`.

```sh
reshiki --cli ts --method orbmol-v2 --device auto \
  --reactant hcn.xyz --product hnc.xyz --out-dir hcn-orbmol
jq '{verified, settings: .settings.mlip, barriers}' hcn-orbmol/report.json
```

On Apple M4 with the Metal backend, OrbMol found one imaginary mode near
−1280 cm⁻¹ and verified a forward barrier of 45.41 kcal/mol and a reverse
barrier of 33.01 kcal/mol. Verification checks the saddle and its endpoints
on the chosen model's energy surface. The difference from the xTB barriers
shows why the choice of model matters.

## Search conformers and prepare other calculations

A conformer search needs bonds. Try butane from SMILES. To run a later
calculation in ORCA, export either the optimized water geometry or the verified
HCN saddle with its Hessian.

```sh
reshiki --cli conformers --smiles CCCC --starts 10 --seed 42 -o butane.xyz --json butane.json
reshiki --cli export-input water-min.xyz --program orca --job opt-freq --out water.inp
reshiki --cli export-input --program orca --job ts --hessian hcn-ts/ts.hess \
  --out hcn.inp hcn-ts/ts.xyz
```

Run ORCA separately. If you save its log as `water.out`, inspect it with
`reshiki --cli read-output water.out`. See [file formats and calculation
inputs](agent-cli.md#export-input) for Gaussian and GAMESS options.

## Limits

- `calc`, `calculate` and XYZ `ts` treat the input as an isolated molecule.
  For periodic work, supply a lattice to `simulate` and [choose a compatible model](#choose-a-fixed-cell-md-engine).
- OMat requires a neutral cell with an even electron count and no unpaired
  electrons. For a nonmagnetic bulk crystal with an odd count per primitive
  cell, you can use a 2 × 1 × 1 supercell if it represents the intended
  system. Double one lattice vector and include a copy of every atom shifted
  by the original vector. Doubling the cell cannot model an open-shell state.
- GFN-FF requires a closed shell and has no orbital, bond-order, solvent or
  transition-state calculation. OrbMol runs on isolated structures.
- For XYZ transition-state searches and frequency calculations, the limit is
  682 atoms. Periodic frequencies are unavailable.
- Keep the model, charge, spin, device, software version and input coordinates
  with your results. For dynamics, also record the time step, temperature,
  seed and sampling interval. [Cite the methods and models you used](https://reshiki.com/guide/calculation-citing/).

## Implementation notes

A source build with `cargo build --release --locked --features xtb` includes
both xTB and ML potentials. The `mlip` feature alone builds the ML engines.
Check the [command reference](agent-cli.md) for flags and exit codes and the
[worker reference](xtb-worker.md#computed) for array units and layout.
