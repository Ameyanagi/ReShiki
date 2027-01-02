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
| Discover crystals or compare binary and ternary compositions                      | [`crystal-search`](#search-for-crystal-structures) | Ranked structures and sampled hull             |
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
   For PET-OAM-L, [download the verified checkpoint](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli).
3. **Use a fresh directory.** The examples use a POSIX shell. You can also
   save the text between each pair of `EOF` markers in a file of the given name.
   The extraction commands use `jq`. Shell redirection with `>` can replace an
   existing file, even when the calculation fails. Give `simulate --out` a
   new path for each run. It refuses to replace a file.

### Run on a machine without a display

The CLI runs without opening Studio. xTB methods need no separate weights.
For a source checkout, build full ReShiki from the project root and add
its directory to the current shell's search path. This single executable
contains the desktop UI, CLI, native xTB, Orb and PET engines, and the
MACE Metal engine on Apple Silicon.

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

By default `simulate` reads the first frame. To check the optimized structure, take the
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
jq '{converged, steps, cell_ang, energy_ev, fmax_ev_per_ang, stress_max_gpa}' cell.json
jq -e '.converged' cell.json
```

Check `converged` and compare the final `cell_ang` with the starting lattice.
`cell-optimize` allows the cell and the atoms to move. Use `optimize` to keep
the cell fixed and relax just the atomic positions.

For a CLI cell relaxation, the largest force on a free atom must be at
most 0.05 eV/Å and the largest absolute stress component must be at most
0.1 GPa. Read `fmax_ev_per_ang` and `stress_max_gpa` together. The scalar
`pressure_gpa` can be small even when a shear component is large.
Fixed-cell `optimize` instead checks energy, gradient and displacement,
and accepts `--convergence tight`.

### Check how the relaxation finished

Use `optimize` when the lattice is known, for example when the crystal is
clamped at an experimental lattice constant. Use `cell-optimize` to find a
local zero-pressure structure. Both commands can finish at the step limit.
The output then contains a useful starting geometry for a restart, but it
does not establish a local minimum.

```sh
reshiki --cli download-model pet-oam-l
reshiki --cli simulate silicon.extxyz --task cell-optimize --model pet-oam-l \
  --steps 300 --out pet-cell.extxyz > pet-cell.json
jq '{model, backend, converged, steps, evaluations, elapsed_seconds,
     fmax_ev_per_ang, stress_max_gpa, energy_ev}' pet-cell.json
jq -e '.converged == true' pet-cell.json
```

The final `jq` command returns a nonzero status on an unfinished
relaxation. A step counts an accepted geometry change. A model evaluation
also counts the initial point and unsuccessful trial moves. A high number
of evaluations per step can indicate a difficult line search.

In the native crystal optimizer, a sparse network of neighboring atoms
helps L-BFGS choose a direction. Stretching a bond costs more in this
model of the local curvature than moving perpendicular to it. The chosen
ML potential still supplies the energy, forces and stress. If the graph
cannot be built, L-BFGS uses a scalar estimate. See the
[optimizer references](references/xtb.md#what-to-cite) for background.

- At fixed cell, MACE and Orb OMat start with L-BFGS. PET starts with
  L-BFGS for 64 or more atoms. On smaller PET cells, the default starts
  with ANC-RFO and GDIIS, then decides whether to switch using the last
  five accepted steps. All stages share one step limit. The line search
  allows for FP32 energy rounding. For Orb OMat it also checks the forces
  across small jumps when a neighbor changes. These trial decisions leave
  the final convergence thresholds unchanged.
- In bulk cell relaxation, the directions for moving atoms and straining
  bonds are coupled. Frozen atoms follow the lattice at constant fractional
  coordinates. In a slab, in-plane strain uses a separate block so the
  vacuum direction stays fixed. The smallest Orb slabs (up to four atoms)
  start with FIRE. On the L-BFGS path, 20 steps without a meaningful energy
  improvement trigger a switch to FIRE.

Changes to the optimizer can lead to different local minima. For a
meaningful comparison, hold the input geometry, weights and tolerances
fixed. Compare converged energies per atom within the same composition.
Use [crystal search](#search-for-crystal-structures) to try
independent starts.

### Choose a PET fixed-cell optimizer

For a quick comparison, save the [32-atom AuPdO₂ input](../scripts/crystal_search/examples/au-pd-o-32.extxyz)
as `au-pd-o-32.extxyz`. The regular ReShiki executable can run every
method below. It reads the first geometry in the file. Each command in
this loop starts from the **same** coordinates and writes its own
trajectory. Run in a new folder to keep previous results.

```sh
reshiki --cli download-model pet-oam-l
for method in anc fixed30 adaptive lbfgs; do
  reshiki --cli simulate au-pd-o-32.extxyz --model pet-oam-l \
    --task optimize --optimizer "$method" --steps 300 --convergence normal \
    --out "$method.extxyz" > "$method.json" || break
done
jq -s 'map({optimizer, converged, steps, evaluations, lbfgs_start,
            elapsed_seconds, ev_per_atom: (.energy_ev / .atoms),
            pet_component_sizes})' anc.json fixed30.json adaptive.json lbfgs.json
```

| `--optimizer` | How the fixed-cell solver proceeds                                                         |
| ------------- | ------------------------------------------------------------------------------------------ |
| `auto`        | Selects `adaptive` below 64 atoms and `lbfgs` otherwise. JSON reports the resolved method. |
| `anc`         | Uses ANC-RFO and GDIIS throughout. Reports failure if the ANC search is exhausted.         |
| `fixed30`     | Starts with ANC-RFO and switches to L-BFGS after 30 accepted steps if more work is needed. |
| `adaptive`    | Uses recent gradients, step sizes, predictions and rejections to decide when to switch.    |
| `lbfgs`       | Starts with preconditioned Cartesian L-BFGS.                                               |

Use `--optimizer` only with `--model pet-oam-l --task optimize`. The
`cell-optimize` and `crystal-search` tasks also relax the lattice and
use a separate optimizer. On large cells, use `auto` or `lbfgs` to avoid
the dense ANC matrices.

`steps` counts accepted displacements. `evaluations` counts energy and
force calls, including the input and rejected trials. A switch reuses the
accepted coordinates, energy and gradient. `lbfgs_start` gives the number
of accepted steps **before** the first L-BFGS trial. Zero means the input
geometry. A missing field means there was no L-BFGS trial. Both switching
policies can enter L-BFGS early if ANC cannot produce a usable step.

With the FP32 line search, backtracking alone cannot satisfy the
displacement test. ReShiki also checks the size of the proposed step
before shortening it. A maximum projected gradient below 1% of its
threshold waives the energy and displacement tests at either level.

**Check the geometry as well as the energy.** `pet_component_sizes` lists
the number of atoms in each connected group of the final PET interaction
graph. ReShiki includes periodic images when building edges within 4.5 Å.
A list such as `[24, 6, 2]` means there is no PET interaction between
the three groups. A fragment can translate without an energy penalty
until it enters range. Inspect such a cell in 3D Studio before assigning
a phase. This diagnostic measures the model's range and says nothing
definitive about chemical bonds. It does not exclude candidates or alter
the ranking.

Repeat with `--convergence tight` for finalists. Compare energies only
after checking `converged`, composition, lattice and the checkpoint
digest. See [the paired timing protocol](crystal-campaigns.md#compare-fixed-cell-pet-optimizers)
for a comparison that excludes startup and model loading.

### Run PET-OAM-L on a crystal

Use the silicon file above. PET-OAM-L is a materials potential. For
the polyester named PET, see [polymer MD](#heat-and-cool-pe-pp-and-pet).

The full `reshiki` executable includes PET inference. It needs only a
separate 772 MB checkpoint. The CLI and 3D Studio use the same file. No
PET helper, Python environment or conversion step is required. Download
the weights once with the following command or use the
[Studio model picker](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli).

```sh
reshiki --cli download-model pet-oam-l
```

The command verifies the complete SHA-256 digest and prints the installed
path. A matching local copy is reused offline. For a custom location, set
`RESHIKI_PET_MODEL` to the original `pet-oam-l-v0.1.1.ckpt` file.
The commands below run offline on a neutral cell that is periodic in
all three directions. **Disable in Studio** keeps the file and leaves
explicit CLI requests working. **Remove** in Settings deletes the managed
file. If it is missing, a calculation prints setup instructions and exits
without starting a download.

```sh
reshiki --cli simulate silicon.extxyz --model pet-oam-l --task energy
reshiki --cli simulate silicon.extxyz --model pet-oam-l --task gradient > forces.json
jq '{backend, weights_sha256, atoms, network_sites, energy_ev, forces_ev_per_ang, stress_gpa}' forces.json
reshiki --cli simulate silicon.extxyz --model pet-oam-l --task optimize \
  --steps 100 --out pet-ions.extxyz > ions.json
reshiki --cli simulate silicon.extxyz --model pet-oam-l --task cell-optimize \
  --steps 100 --out pet-cell.extxyz > relaxed.json
jq -e '{converged, evaluations, fmax_ev_per_ang, stress_max_gpa} | select(.converged)' relaxed.json || exit 1
tail -n 4 pet-cell.extxyz > pet-start.extxyz
reshiki --cli simulate pet-start.extxyz --model pet-oam-l --task md \
  --steps 200 --temperature 300 --timestep-fs 0.5 --save-every 10 \
  --seed 42 --out pet-md.extxyz > md.json
jq '{backend, steps, frames, evaluations, time_fs, temperature_k, elapsed_seconds,
     initial_seconds, ms_per_step: (.integration_seconds * 1000 / .steps)}' md.json
```

Use the final frame of a **converged** relaxation. The four-line extraction
works only for this two-atom example. By default, `simulate` reads the first
frame. A 200-step run at 0.5 fs covers only 100 fs. Use it to check the
setup before choosing a supercell, equilibration period and sampling length.

Each command starts a new evaluator. Energy-only requests skip the backward
pass. Gradient, relaxation and MD requests obtain forces and stress together.
One evaluator processes the whole trajectory, including unsaved steps.

#### Check how many sites PET evaluated

For a single energy or gradient, `atoms` counts the physical atoms and
`network_sites` counts the centers passed to the neural network. A perfect
512-atom diamond supercell can have just two distinct environments. PET
can evaluate both once and return all 512 force vectors. The periodic
neighbor list, endpoints and cell volume still come from the entire cell.

ReShiki compares species and Cartesian displacement vectors at the model's
FP32 precision. It also checks that every neighbor maps back to the same
site and neighbor slot. It does this on each geometry, with no distance
tolerance or assumed space group. A defect, dopant or ordinary thermal
motion can bring `network_sites` back to `atoms`. Use a displaced frame or
disable reuse to measure the full cost of a force evaluation.

The following commands use the [512-atom silicon
cell](#choose-a-cell-size-for-bulk-silicon). Use `--device cpu` outside
Apple Silicon. Run large jobs one at a time so their workspaces do not
compete for memory.

```sh
for reuse in 1 0; do
  RESHIKI_PET_SITE_REUSE="$reuse" reshiki --cli simulate si-512.extxyz \
    --task gradient --model pet-oam-l --device gpu > "sites-$reuse.json" || exit 1
  jq '{atoms, network_sites, force_vectors: (.forces_ev_per_ang | length),
       energy_ev, stress_gpa, elapsed_seconds}' "sites-$reuse.json"
done
```

The default is `1`. Use `0` for a controlled comparison including every
site. Different summation orders can change the last few digits. See the
[warm timings](crystal-campaigns.md#time-one-geometry-or-a-trajectory) for
measurements without startup.

#### Choose a memory budget

PET can save intermediate arrays to avoid repeating
matrix products in the force calculation. If the arrays would exceed the
workspace budget, it recalculates selected projections as needed. This
preserves the full neighborhood and FP32 arithmetic. CPU and Metal use the
same planner for search, relaxation and MD.

For a PET simulation or search the CLI automatically allows up to half
the available memory, with a 2 GiB minimum and an 8 GiB maximum. It uses
2 GiB if memory information is unavailable. Only needed storage is
allocated. An explicit [CLI heap limit](agent-cli.md#memory-ceiling) takes
precedence. For example, to compare both paths on the
[512-atom silicon cell](#choose-a-cell-size-for-bulk-silicon), run

```sh
for mib in 2048 4096; do
  RESHIKI_PET_SITE_REUSE=0 RESHIKI_AGENT_HEAP_MB="$mib" reshiki --cli simulate si-512.extxyz \
    --model pet-oam-l --device cpu --task gradient > "si-$mib.json" || exit 1
  jq '{backend, energy_ev, fmax_ev_per_ang, elapsed_seconds}' "si-$mib.json"
done
```

The heap limit counts Rust allocations. Metal manages its buffers separately.
On high-memory Macs PET can use half of Metal's recommended working set
for activations. It retains a 6 GiB allowance on smaller devices when it
fits. Weights and graph inputs count against the device recommendation.
The application also limits Metal activations to 80% of observed memory
headroom when available. The activation index limit is just under 16 GiB.
The number of neighbors matters as much as the number of atoms. If the
smallest schedule still does not fit, reduce the cell or split independent
inputs into smaller batches.

On a 32 GB Apple M4 the default memory policy reduced the median time
for [40 steps of silicon MD](#compare-models-on-the-same-silicon-cell)
on CPU from 1,341 to 1,210 ms/step compared with `RESHIKI_AGENT_HEAP_MB=2048`.
Each setting ran three times. The six saved trajectories matched byte
for byte. Median peak process footprint rose from 3.31 to 4.36 GiB as
measured by `/usr/bin/time -l`. A larger heap ceiling lets the engine
retain more intermediate values. The improvement depends on the graph.

For MD, `initial_seconds` includes model setup and the first force evaluation.
`integration_seconds` runs from the initial frame callback to the final one,
including intermediate writes. `elapsed_seconds` includes setup and cleanup.
Changing `--save-every` alters storage. A run of _N_ steps still needs _N + 1_
evaluations. For ML potential relaxation, `evaluations` includes rejected trials.
See [how to check convergence](#check-how-the-relaxation-finished).

For measured timings and the Rust command to exclude the model load,
see [warm inference, MD and optimization](crystal-campaigns.md#time-one-geometry-or-a-trajectory).

By default `--device auto` selects Metal on Apple Silicon and CPU elsewhere.
Use `--device cpu` for Accelerate on macOS or faer elsewhere. Explicit
`--device gpu` requires Apple Silicon. The `backend` field reports the
actual FP32 implementation. Omit `--threads`.

### Score several periodic cells at once

With Orb OMat, PET-OAM-L or [MACE on Apple Silicon](mace-metal.md), concatenate
extended XYZ frames and use `--batch` to load the model once. Every frame needs its own
periodic lattice. Atom counts, species, cell shapes and positions may vary.

```sh
cat silicon.extxyz relaxed.extxyz > cells.extxyz
reshiki --cli simulate cells.extxyz --task energy --batch \
  --model mace-mp-0b3 --device gpu > energies.json
jq '.results[] | {atoms, energy_ev, cell_ang}' energies.json
reshiki --cli simulate cells.extxyz --task energy --batch \
  --model orb-v3-conservative-20-omat --device cpu > orb-energies.json
```

Use neutral cells and omit `--uhf`. Orb computes electron parity separately
for each frame. MACE and PET-OAM-L have no spin input. Batch mode supports energy only.
The result is one JSON object with an ordered `results` array. Each energy
is in eV for the entire frame. Compare energies per atom only within one
composition. Use a phase diagram to compare compositions. The CLI validates
all frames before calculation and reports a one-based frame number on error.
Split large inputs into batches below the 16 MiB input limit, with at most
1,000 frames, 10,000 atoms per frame and 1,000,000 atoms in total.

## Search for crystal structures

For independent searches with MACE, Orb OMat and PET-OAM-L, see
[Search crystals with multiple ML potentials](crystal-campaigns.md).
That tutorial covers random starts, evolution, basin hopping, common-model
ranking and a blind comparison against Materials Project.

Use `crystal-search` with a build that includes MLIP or xTB and the
**Orb-v3 Conservative · OMat** weights, [PET-OAM-L](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli)
or [MACE Metal](mace-metal.md) on Apple Silicon.
It proposes neutral, fully periodic
cells, relaxes the lattice and atoms at zero applied pressure and keeps
distinct converged candidates. Supply a formula or two or three element symbols.
The search uses L-BFGS to update atomic positions and cell strain together.
As in `cell-optimize`, it estimates how each trial strains nearby bonds.
The estimate includes bonds across cell faces, even in a one-atom cell.
If energy stalls for 20 steps, it switches to FIRE for the remaining steps.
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
cells. Use flat formulas with integer counts. The largest fixed cell can have
256 atoms. Cost and the difficulty of finding the ground state increase with size.

Each atom count gets its own budget. The first generation mixes random
triclinic cells with cubic lattice families and special positions. Later
generations can recombine slices of relaxed parents, strain a cell, move
atoms or swap species. Use `--random-only` for independent proposals.
Keep the attempt budget larger than the population to exercise evolution.
Repeat with different seeds and compare `evaluations` and `elapsed_seconds`.
The same number of attempts can require very different amounts of work.

### Grow the cell in stages and replay the search

Try several periods of the same crystal. This example uses MACE-MP-0b3
Medium on Apple Silicon. For an Orb CPU run, replace the model with
`orb-v3-conservative-20-omat` and the device with `cpu`.

```sh
reshiki --cli crystal-search --formula LiAlO2 --grow-to 64 \
  --model mace-mp-0b3 --device gpu --workers 2 --population 8 \
  --max-relaxations-per-size 16 --seed 611 --live --out staged > staged.json
```

Open `staged/live.html` while the job runs. Keep `live.js` beside it.
Drag the cell to rotate, select a formula to follow its best structure or
pin an attempt to see its energy gap change as competitors appear. Scrub
the timeline to replay earlier proposals. The view advances at completed
attempts in proposal order. It does not show individual optimizer steps.
The finished `result.json` removes equivalent repeated supercells and can
therefore contain fewer structures than the timeline. A lower energy per
atom wins. Exact ties between equivalent cells favor the smaller cell.
Mirror-related structures can be distinct.

This example spends 16 trials at each of 4, 8, 16, 32 and 64 atoms.
`--grow-to` doubles the smallest planned cell at each composition while the
result fits the limit. It implies `--explore`. Where a compatible smaller
cell has converged, the search can tile a low-energy parent and displace one
site or shift layers of a structurally different parent. Other starts are
independent. Compare with `--explore --formula-units 1,2,4,8,16` in place
of `--grow-to 64` to disable inheritance between sizes. Include other periods
explicitly when relevant. For example, doubling from one formula unit
alone never reaches three formula units.

To try different stacking arrangements, add `--restack` to a growth search.
This example tries 4, 8 and 16 atoms, with 16 attempts per size.

```sh
reshiki --cli crystal-search --formula AuPdO2 --grow-to 16 --explore --restack \
  --population 8 --max-relaxations-per-size 16 --out au-pd-o2 > au-pd-o2.json
```

In the first generation at each larger size, the search can rotate a repeat
by 180 degrees, translate it or join two compatible parents from a smaller
size. These proposals share the existing budget with independent starts.
All three models run natively without Python or a reference structure.
PET on Metal automatically groups up to eight independent relaxations on
one copy of the model. The largest cell sets the worker count. For example,
a 16-atom maximum allows eight workers, a 32-atom maximum allows four,
and a 64-atom maximum allows two. Larger cells run one at a time. The
population and remaining budget can reduce concurrency further.
Other backends default to one worker. In a two-model search, each model
selects its own default. Set `--workers N` to override both or
`--workers 1` to run serially. [Compare worker counts](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli)
on your own input before increasing the budget.

`--explore` varies the lattice families and keeps a mix of low-energy and
geometrically diverse parents. A generation with no new minima triggers
fresh starts in half of the following generation. Try multiple seeds. One
successful relaxation gives no estimate of how often a phase will recur.

Use `--space-groups` to try sites related by sampled space-group operations
for some fresh proposals. The search falls back to generic packing when
needed. A restart can also draw a fresh space group. The two options
`--space-groups` and `--restack` share proposal slots when used together.
A small population may leave room for only a few operators. Check the
`operator` field to see which ones actually ran. Space-group sampling
enables `--explore` and conflicts with `--random-only`.
The `requested_space_group` field in `attempts.jsonl` describes the start
only. The atoms and cell relax without symmetry constraints.

### Search with two models and rank on one energy scale

On Apple Silicon with both sets of weights installed, use `--also-model` to
run a second search with another model. This example gives MACE and Orb
eight attempts each, then uses MACE for the final relaxations and ranking.

```sh
reshiki --cli crystal-search --formula AuPdO2 --model mace-mp-0b3 \
  --also-model orb-v3-conservative-20-omat --device gpu --space-groups \
  --population 4 --max-relaxations-per-size 8 --seed 42 --live --out paired
```

`--device` applies to the primary model. As a secondary model, Orb runs on
CPU, MACE runs on Metal and PET uses Auto (Metal on Apple Silicon,
CPU elsewhere, unless overridden by `RESHIKI_PET_DEVICE`).
Both searches get the full attempt budget,
doubling the number of attempts. The secondary seed is the primary seed
plus one, wrapping from the largest unsigned 64-bit value to zero.

Open `paired/primary/live.html` and `paired/secondary/live.html` to follow
the independent runs. Each directory contains its own report and attempt log.
After both searches, the primary model relaxes every retained secondary
candidate independently. These additional relaxations cost extra time.
The search removes geometric duplicates and uses only primary-model energies
for the combined ranking and, for composition sweeps, the sampled hull.
Read `paired/result.json` for this ranking. Use `paired/refinements.jsonl`
to trace secondary IDs to retained IDs, duplicates and failures. The outer
`attempts` counts both searches. Its `evaluations` includes the extra
primary-model evaluations spent re-relaxing secondary candidates.

To check model agreement, read the primary model's response to each
**unchanged secondary structure**. The first evaluation of each refinement
supplies these fields without an extra model call.

| In `refinements.jsonl`                   | Before any moves           | Last accepted geometry       |
| ---------------------------------------- | -------------------------- | ---------------------------- |
| Energy in eV/atom                        | `input_energy_ev_per_atom` | `primary_energy_ev_per_atom` |
| Largest force norm in eV/Å               | `input_fmax_ev_per_ang`    | `fmax_ev_per_ang`            |
| Largest absolute stress component in GPa | `input_stress_max_gpa`     | `stress_max_gpa`             |

A large initial force or stress means the primary model would move a
structure the secondary model considered relaxed. Check `status` and `stop`
before interpreting a final energy. A duplicate can point to a different,
lower-energy member of the same family. To test a specific candidate by
hand, try the [Au₂PdO₄ example](crystal-campaigns.md#check-a-suspicious-minimum).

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

### Vary a ternary composition

Start with a short Li–Al–O sweep. It includes pure Li, Al and O, the three
binary pairs and all ternary atom counts that fit in four atoms. The 34
atom lists get three attempts each, for 102 attempts in total.

```sh
reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 \
  --population 2 --max-relaxations-per-size 3 --steps 300 --seed 42 \
  --device cpu --out li-al-o > li-al-o.json
jq '.elements, .elemental_references, .warnings,
    (.candidates[] | select(.above_hull_ev_per_atom != null and
    .above_hull_ev_per_atom < 0.025) | {id, species, above_hull_ev_per_atom})' li-al-o.json
```

The filter displays structures within 25 meV/atom of this sampled hull.
For atomic fractions x, y and z, the formation energy per atom is
E − xA − yB − zC using the lowest pure energies in the same run.
The energy above hull compares E with the lowest energy of a mixture of
up to three phases at those fractions. `elemental_references` lists the
candidate IDs in input element order. If a pure element has no converged
candidate, the hull and formation energies are unavailable. Check the
warnings before interpreting an empty selection.

The ternary atom limit ranges from 3 to 12. At 12 atoms there are 454
lists, or 21,792 attempts with the default budget. To explore a larger
unit cell at one composition, use `--formula LiAlO2 --formula-units 4`
for a 16-atom cell. For cells of pure H, N, O, F, Cl, Br or I with even atom
counts, the search tries up to two diatomic packings unless you set
`--random-only`. Bonds may change during relaxation. Inspect the endpoint
warnings before trusting a hull.

### Read a ternary diagram in 3D Studio

Open the completed search file from the previous example. To try the
diagram without a calculation, download the [Au–Pd–O example](../scripts/crystal_search/examples/au-pd-o-refined.json)
and open it with `reshiki --open au-pd-o-refined.json`. See the [walkthrough
of candidate 817](crystal-campaigns.md#follow-one-point-into-3d-studio).

```sh
reshiki --open li-al-o/result.json
```

You can also drop the JSON file into ReShiki or choose **3D Studio → Analyze
→ Open ternary search results…**. This view runs locally without Python or
model weights. Use a three-element, variable-composition result. A fixed
formula containing three elements still describes just one point.

1. **Check coverage.** The header counts compositions with retained
   structures out of the distinct ratios in the file’s plan. LiAlO₂ and
   Li₂Al₂O₄ count once. A missing ratio may reflect failed relaxations.
   An empty region does not establish instability.
2. **Read a point.** Each corner is a pure element. An edge contains two
   elements. Hover over a marker or use **Find formula** in the order shown
   in the title. **Composition guides** and the side panel give atomic
   percentages. For LiAlO2 these are 25% Li, 25% Al and 50% O.
3. **Inspect the competitors.** A green diamond sits on the sampled hull.
   Orange marks a positive gap up to 50 meV/atom and blue a larger gap.
   The 50 meV/atom cutoff is a visual aid. Tie lines connect coexisting
   phases on the computed hull. Select a point to inspect one lowest-energy
   mixture and its shares by atom count. Click a candidate in the mixture
   to inspect it.
4. **Compare structures.** The marker always represents the lowest energy
   at that ratio. Select another candidate in the side panel to read its
   distance above the hull. The smaller list values compare structures
   only at the selected composition. **Open in 3D** creates a separate
   editable tab with the selected cell and coordinates. The diagram stays
   open.

Use **Compare…** for a matching stability report, as in the
[Au–Pd–O example](#cross-check-au-pd-o-with-two-models). The sampled hull
contains only the search. A combined hull also includes the reference
structures evaluated with the selected model. A model switch preserves the
selected structure ID even if another structure becomes the lowest.

### Allocate a total budget

At 12 atoms, Li–Al–O has 454 atom-count lists and 334 different reduced
ratios, including the pure elements and binary edges. Of those ratios, 196
contain all three elements. All lists get trials, though they need not all
produce an accepted structure. Larger cells from `--grow-to` add repetitions
of those ratios. They do not enumerate new ratios beyond `--max-atoms`.

```sh
reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 \
  --population 4 --max-relaxations-per-size 24 --budget 272 \
  --explore --workers 2 --seed 501 --live --out adaptive > adaptive.json
```

By default, each list gets the same number of attempts. With `--budget`,
each list first gets one population or its per-size cap, whichever is
smaller. Here the first pass uses 34 × 4 = 136 attempts. The scheduler
distributes the remaining 136 in batches. It favors new minima, proximity
to the current lower envelope and close competition for the lowest energy.
Every fourth additional batch goes to a least-sampled eligible list.
The 50 meV/atom decay scale in these priorities is a sampling heuristic.
It has no effect on the energy or the classification of a phase. Growth
proposals use the smaller parents available when a cell first receives
trials. Finding a better parent later does not restart the larger cell.

### Check convergence and compare with Materials Project

`result.json` contains the same report as stdout, including the model hash,
search settings and actual backend per candidate. Follow progress in
`attempts.jsonl`. Failed proposals, duplicates and relaxations exceeding
`--steps` count against the budget. A candidate must reach a maximum force
of 0.05 eV/Å and a maximum stress component of 0.1 GPa. Inspect the stop reasons.

```sh
jq -s 'group_by(.stop) | map({stop: .[0].stop, count: length})' adaptive/attempts.jsonl
jq 'select(.status=="unconverged") | {id,stop,steps,fmax_ev_per_ang,stress_max_gpa,volume_ratio}' adaptive/attempts.jsonl
```

Increase `--steps` for a `step_limit` run that is still improving.
A `volume_limit` means the trial cell kept exceeding the allowed range of
half to twice the initial volume. A `stalled` run can have very small atomic
forces and unresolved stress. Try another starting density, a larger cell
or a separate run with another model. `rejected_steps` indicates repeated
unsuccessful trial moves. The last geometries of unconverged relaxations
are in `unconverged.extxyz` when present. Their frame steps identify the
attempts. They never enter the ranking or become parents. A generated
structure that fails the contact check is also excluded. A MACE trial
that brings atoms within 0.01 Å is recorded as `atom_overlap` and the
remaining search continues.

Symmetry-related structures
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
uv run scripts/crystal_search/snapshot.py Li-Al-O --out mp-li-al-o.json
uv run scripts/crystal_search/validate.py mp-li-al-o.json li-al-o/result.json
```

First check whether the target fits the allowed cells and whether the
search recovered its structure. Then compare polymorph rankings, volume
errors and formation energies for matched phases. Build the MLIP and
[Materials Project phase diagrams](https://docs.materialsproject.org/methodology/materials-methodology/thermodynamic-stability/phase-diagrams-pds)
separately. Combining raw model energies with corrected DFT energies can
produce spurious stability. Confirm promising new phases with consistent
DFT calculations of the candidates and competing phases.

### Explore the candidates offline

```sh
python3 scripts/crystal_search/explore.py staged/result.json --out staged/report.html
```

Select a row, rotate the cell and inspect periodic images and distances.
The bond cutoff is a display heuristic. Change it to see which contacts
are sensitive to that choice. The [comparison workflow](https://github.com/Ameyanagi/ReShiki/tree/main/scripts/crystal_search)
also covers combining seeds, ranking against known competitors, diagnosing
missed phases and annotating the explorer with Materials Project matches.

### Cross-check Au-Pd-O with two models

Start with a small blind search. On Apple Silicon with the MACE weights
installed, this example schedules 34 atom-count lists and eight attempts per
list. Open `au-pd-o/live.html` alongside its `live.js` file to watch or replay
the search. The CLI writes the full report to disk even if stdout is redirected.

```sh
reshiki --cli crystal-search --elements Au,Pd,O --max-atoms 4 \
  --model mace-mp-0b3 --device gpu --workers 2 --seed 811 \
  --population 4 --max-relaxations-per-size 8 --steps 300 \
  --explore --live --out au-pd-o > au-pd-o.json
```

For broader chemistry, change `--max-atoms` to 12 and choose a new directory
and stdout file. This covers 454 lists, including elemental and binary
competitors, at 334 distinct ratios. Of these, 196 contain all three elements.
For longer periods of the original ratios, keep the four-atom limit and add
`--grow-to 16`. The latter cannot introduce Au₂O₃ because even its smallest
ratio requires five atoms. For a targeted search try `--formula AuPdO2
--grow-to 64` instead of `--elements Au,Pd,O --max-atoms 4`.

Freeze the results before fetching references. The following commands use
the archived MP release and require both models locally. The largest
reference has 90 atoms, so increase the 64-atom default. These commands calculate
single points on the same fixed geometries, then check recovery and stability.

```sh
uv run scripts/crystal_search/snapshot.py Au-Pd-O --out mp-au-pd-o.json
uv run scripts/crystal_search/reference.py mp-au-pd-o.json \
  --model mace-mp-0b3 --max-atoms 90 --out gold-mace.json
uv run scripts/crystal_search/reference.py mp-au-pd-o.json \
  --model orb-v3-conservative-20-omat --max-atoms 90 --out gold-orb.json
uv run scripts/crystal_search/stability.py mp-au-pd-o.json au-pd-o/result.json \
  --reference gold-mace.json --cross-reference gold-orb.json --cross-all \
  --out gold-scores.json
uv run scripts/crystal_search/misses.py mp-au-pd-o.json au-pd-o/result.json \
  --reference gold-mace.json --stability gold-scores.json --out gold-misses.json
python3 scripts/crystal_search/explore.py au-pd-o/result.json \
  --stability gold-scores.json --out gold.html
```

Open `au-pd-o/result.json` in 3D Studio. Select **Compare…** and choose
`gold-scores.json`. Use the model buttons to compare the same structures.
ReShiki checks the exact file digest, primary weights, IDs and energies.
Keep the original file unchanged, including whitespace. A second combined
hull requires a complete `--cross-all` report with the second model’s
decomposition for every candidate. Its single points use the original
coordinates. Tie lines are hidden for combined hulls because the comparison
file lacks the reference geometries.

For the offline version, open `gold.html` and search for `PdAuO2` or `mp-997051`. Formula order can
differ from the input. Use **Close MP match** to require normalized RMS
at most 0.10 and a volume error within ±10%. Check the competing phases
and switch to **Checked by both models**. Each signed difference uses that
model’s own hull of fixed MP geometries. A negative difference means the
candidate is lower than the corresponding fixed-geometry mixture.

In a four-atom pilot, one PdAuO₂ candidate matched `mp-997051` closely.
At the same coordinates, MACE and Orb placed it 12.5 and 21.0 meV/atom above
their respective fixed reference hulls. Adding the relaxed candidates moved
the MACE gap to 552.1 meV/atom. Its competing oxygen structure had three
neighbors per atom near 1.40 Å. MACE put this structure 1.505 eV/atom below
its fixed oxygen minimum, while Orb put it 4.078 eV/atom above its own.
This is a warning about model extrapolation. Neither the energy ranking nor
a close geometry match establishes experimental stability.

The CLI warns if the lowest elemental oxygen structure lacks exactly one
neighbor within 1.7 Å at every site. The check includes periodic images and
keeps the raw ranking. Review the endpoint and confirm promising phases
with consistent independent calculations before interpreting the hull.
Candidate IDs depend on the build and the seed.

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
jq '{atoms, backend, steps, frames, time_fs, evaluations, initial_seconds, elapsed_seconds,
     wall_ms_per_step: (1000 * .elapsed_seconds / .steps),
     integration_ms_per_step: (1000 * .integration_seconds / .steps)}' si-512-10ps.json
```

Expect 501 frames from 0 to 10,000 fs. The save interval controls file size
and playback resolution. The model still evaluates forces at every step.
Omit `--save-every` for automatic sampling. The CLI defaults to 100 MD
steps when you omit both `--steps` and a schedule. Studio starts native MD
at 1,000 steps. Set the count explicitly for reproducible comparisons.

#### Compare models on the same silicon cell

See [Crystal MLIP benchmarks](../website/src/content/docs/guide/calculation-benchmarks.mdx)
for interactive charts and the [512-atom input](../scripts/crystal_search/examples/si-512.extxyz).
On Apple Silicon, install the three models listed below and run this short
timing check before committing to a longer trajectory. Each calculation
starts from the same 512 atoms, seed, thermostat and time step. Confirm
the backend in the output. A 40-step timing run cannot establish equilibrium.

```sh
for model in mace-mp-0b3 orb-v3-conservative-20-omat pet-oam-l; do
  reshiki --cli simulate si-512.extxyz --task md --model "$model" --device gpu \
    --temperature 300 --timestep-fs 1 --steps 40 --save-every 20 --seed 42 \
    --out "si-512-$model.extxyz" > "si-512-$model.json" || break
  jq '{model, backend, evaluations, initial_seconds, elapsed_seconds,
       integration_ms_per_step: (1000 * .integration_seconds / .steps)}' "si-512-$model.json"
done
```

These are medians of three runs with the same release executable on an
Apple M4 with 32 GB of memory and 10 GPU cores. We rotated the model order.
Each process loaded the local weights, made 41 force evaluations and wrote
three frames. Startup includes step zero. The columns are separate medians.

| Model and backend                  | Startup |   Integration | Total time |
| ---------------------------------- | ------: | ------------: | ---------: |
| MACE-MP-0b3 Medium, Metal          |  0.23 s |  16.0 ms/step |     0.90 s |
| Orb-v3 Conservative 20 OMat, Metal |  0.52 s | 219.9 ms/step |     9.35 s |
| PET-OAM-L, Rust Metal              |  0.34 s | 786.0 ms/step |    31.79 s |

See the [individual measurements](../website/src/data/crystal-mlip-m4.json)
for the spread between runs. Each potential predicts its own forces and
follows a different trajectory. These times measure speed alone.

For a longer MACE run, set `--model mace-mp-0b3 --device gpu` in the 10 ps
example above and give the outputs new names. On the same machine,
10,000 steps took 191.4 s overall with MACE Metal, including 10,001 force
evaluations and 501 saved frames. Integration averaged 19.1 ms per step.
Compare [PET batch, MD and relaxation timings](crystal-campaigns.md#benchmark-pet-on-your-cells)
separately. A batch of independent inputs can run faster per structure than
a trajectory where each step needs the preceding forces.

### Choose a fixed-cell MD engine

Use `--task gradient` first to inspect the starting forces and stress in
GPa. Keep the same model for every stage of a temperature cycle and its
constant-temperature control. Energy zeros differ across models.

| Model                         | What to use it for                                                  | Setup                                                                                                                    |
| ----------------------------- | ------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `polymer-ff`                  | Quick all-atom trials with the PE, iPP and PET cells below          | One CPU thread. [Parameter choices and limits](polymer-force-field.md)                                                   |
| `pet-oam-l`                   | Neutral periodic crystals, fixed or variable-cell relaxation and MD | [Download PET weights](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli), native CPU or Apple Silicon Metal |
| `mace-mp-0b3`                 | Periodic, neutral structures on Apple Silicon                       | [Install the converted MACE-MP-0b3 Medium weights](mace-metal.md)                                                        |
| `orb-v3-conservative-20-omat` | Periodic MD and fixed or variable-cell relaxation                   | Download Orb-v3 OMat in Settings. [Orb Metal options](orb-metal-md.md)                                                   |

Both `polymer-ff` and `mace-mp-0b3` support `energy`, `gradient` and `md`.
MACE and PET-OAM-L also support `optimize` and `cell-optimize` for periodic structures.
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
