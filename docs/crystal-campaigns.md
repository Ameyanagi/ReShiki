# Search crystals with multiple ML potentials

Different machine-learned interatomic potentials (MLIPs) can relax the same
starting structure into different local minima. ReShiki can run independent
searches, group the resulting structures by geometry, and evaluate them all
with one model. This guide uses gold, palladium and oxygen. No database
structure enters the search.

## Choose how to generate candidates

| Model                       | Available search methods          | Execution                                    |
| --------------------------- | --------------------------------- | -------------------------------------------- |
| MACE-MP-0b3 Medium          | `evolution`, `explore`, `random`  | Native ReShiki on Apple Silicon Metal        |
| Orb-v3 Conservative 20 OMat | `evolution`, `explore`, `random`  | Native ReShiki on CPU                        |
| PET-OAM-L v0.1.1            | `evolution`, `explore`, `random`  | Native ReShiki on CPU or Apple Silicon Metal |
| PET-OAM-L v0.1.1            | `basin-hop`, `symmetry`, `random` | Optional Python campaign scripts             |

- **Evolution** breeds new starts from relaxed structures. Each run has
  independent parents, mutations and a random seed.
- **Explore** adds more lattice shapes, symmetry-related sites and selection
  for structural diversity. Larger populations can also use decorated
  lattices. See [staged cell growth](cli-calculations.md#grow-the-cell-in-stages-and-replay-the-search)
  for an additional native workflow.
- **Symmetry** tries up to 20 distinct space groups drawn from numbers 2–230.
  It builds a primitive lattice and places orbits with multiplicities compatible
  with the requested atom counts. If none fits, the attempt uses random
  packing. Check `operator`, `symmetry_attempts`, `requested_space_group` and
  `orbit_multiplicities` in the journal. The relaxation is unconstrained.
  `actual_space_group` in the result is estimated afterward at 0.1 Å and 3°.
  The starting group can change. Sampling special positions on finite grids
  leaves many possible arrangements unexplored.
- **Random** relaxes fresh packings without breeding from prior minima.
- **Basin hopping** starts independent chains. Each proposes a displacement,
  species exchange or cell strain and relaxes it. Downhill moves are accepted.
  For uphill moves the acceptance probability is exp(−ΔE / 0.05), using
  eV per atom. This is a search parameter, unrelated to a physical temperature.
  A rejected but converged minimum still enters the candidate list.

Use more attempts per cell than the population to allow breeding or hopping.
Keep random starts in the experiment. Methods that reuse good structures
can repeatedly visit the same minimum.

## Set up the models

Use a desktop executable with `mlip` or `xtb` enabled for the native commands.
For multi-model searches you can also install [MACE on Apple Silicon](mace-metal.md)
or download Orb **OMat** in **Settings → Calculations**. The separate
campaign scripts below run from a [source checkout](https://github.com/Ameyanagi/ReShiki)
with [uv](https://docs.astral.sh/uv/).

### Install PET-OAM-L for Studio and the CLI

Full ReShiki includes the PET engine in the same `reshiki` executable that
opens 3D Studio and runs `--cli`. Only the model weights are separate.
Launching the app or opening a crystal never downloads them. Choose **one**
of these ways to opt in.

- Open a periodic structure in **3D Studio → Compute → ML Potential** and click
  **Get · 772 MB** next to **PET-OAM-L**. You can also use **Settings →
  Calculations → ML potentials · Models → PET-OAM-L → Download**.
- In a terminal, run the following command once.

```sh
reshiki --cli download-model pet-oam-l
```

ReShiki downloads [the publisher's PET-OAM-L v0.1.1 file](https://huggingface.co/lab-cosmo/upet/tree/main/models)
and verifies the complete SHA-256 digest before installing it. The JSON
receipt gives the local `path`, `weights_sha256`, `bytes` and `license`.
Expect 771,693,215 bytes. Running the command again verifies an existing
file offline. If a different file is already there, move it aside before
retrying. Downloading PET keeps your default molecular model unchanged.
See [model terms](#model-terms) before redistribution.

To turn PET off without deleting the checkpoint, select **Disable in Studio**
in **Settings → Calculations → ML potentials · Models → PET-OAM-L**. This
blocks new PET calculations in all Studio tabs, including **Clean** on a
cell with PET selected. Running jobs finish normally and previous results
remain available. Select **Enable** in the periodic model picker or
**Enable in Studio** in Settings to use the same file again. **Remove**
deletes the app-managed copy after confirmation.

The Studio preference survives a restart. CLI jobs opt in independently
through `--model pet-oam-l` or `--also-model pet-oam-l`. Removing the
checkpoint affects both interfaces.

Already have the official checkpoint? Set `RESHIKI_PET_MODEL` to its full
path before starting the CLI or app. This overrides the application copy,
even if the path is invalid. Unset the variable and restart to use the
download. No Python, model conversion or external worker is needed for
native PET calculations. They use only local files.

Open a neutral, fully periodic structure and select **PET-OAM-L**. Choose
**Single** for a single point, **Opt** to move atoms, **Cell** to relax both
atoms and lattice, or **MD** for dynamics. PET takes no spin input.
For ordinary **Clean**, a selected PET model relaxes the atoms at fixed
lattice. Relaxation with a constrained internal coordinate uses other engines.

![The periodic model picker identifies PET-OAM-L as Native Rust.](images/crystal-search/pet-models.png)

**Auto** uses Metal on Apple Silicon and CPU elsewhere. Select **CPU** to
run on Accelerate on macOS or faer on other systems. The CLI equivalents are
`--device auto`, `--device cpu` and `--device gpu`. Explicit GPU requests
require Apple Silicon. For Auto, `RESHIKI_PET_DEVICE=cpu` or `metal`
overrides the default. Native ReShiki also accepts `mps` as a legacy alias
for Metal. Explicit device choices take precedence.

The screenshot shows the final preview after 30 steps on four-atom AuPdO₂
at 300 K and 0.5 fs. Frame 1 is the initial geometry. Use the arrows to
inspect earlier frames. **Apply this frame** changes the working geometry
for the next calculation.

![PET-OAM-L on Rust Metal FP32 after 30 MD steps. Frame 31 is selected in 3D Studio.](images/crystal-search/pet-md.png)

Try the [CLI energy, forces, relaxation and MD tutorial](cli-calculations.md#run-pet-oam-l-on-a-crystal)
or start a short blind search.

```sh
reshiki --cli crystal-search --model pet-oam-l --device auto \
  --formula AuPdO2 --space-groups --explore --population 8 \
  --max-relaxations-per-size 8 --steps 120 --workers 8 --seed 811 \
  --live --out pet-trial
```

This is a single generation for testing. Raise `--max-relaxations-per-size`
above the population for successive generations. PET workers share one
resident model. The engine can evaluate multiple independent cells together
while each optimizer keeps its own state. In the earlier three-model build on an Apple M4, median wall time
over three runs per setting was 5.60, 3.65, 3.08 and 2.61 seconds for
1, 2, 4 and 8 workers. All 12 trials made 230 evaluations and returned the
same seven converged candidates. The seventh start reached the volume limit.
Compare the [three-model blind search](../website/src/content/docs/guide/calculation-benchmarks.mdx#search-from-the-formula-alone). For one trajectory each step needs the
previous forces, so `--workers` applies to search only.

To run a second population, add `--also-model mace-mp-0b3` on Apple Silicon
or `--also-model orb-v3-conservative-20-omat` with Orb installed. ReShiki
relaxes the retained candidates again using the primary model before ranking
them together. The optional scripts below add PET basin hopping and a separate
symmetry sampler. Native `--space-groups` adds symmetry starts to the Rust search.

### Set PET paths manually or run the Python scripts

Skip this section for native `simulate`, `crystal-search` or Studio.
The optional research scripts for PET reference calculations, campaigns and
re-ranking use the publisher's Python model. From a macOS or Linux source
checkout, use the following commands with `uv`. They reuse the verified
checkpoint and create a separate Python 3.12 environment. You can append
a local checkpoint path to the installer command for an offline file copy.

```sh
scripts/install-pet-oam-l.sh --with-upet
models="$HOME/Library/Application Support/org.reshiki.ReShiki/mlip-models"
# On Linux use this directory instead
# models="${XDG_DATA_HOME:-$HOME/.local/share}/reshiki/mlip-models"
export RESHIKI_PET_MODEL="$models/pet-oam-l-v0.1.1.ckpt"
export RESHIKI_PET_PYTHON="$models/pet-oam-l/bin/python"
export RESHIKI_PET_DEVICE=cpu
uv run scripts/crystal_search/check_pet.py --device cpu --repeat 3 > pet-check.json
```

The Python worker accepts `cpu` or, on Apple Silicon, `mps`. Use
`--device mps` in the Python check for PyTorch MPS. The check compares
against the publisher's CPU calculator, tests Cartesian forces and shear
by finite differences and records first-pass and warm timings. The pinned
packages are listed at the top of [pet_worker.py](https://github.com/Ameyanagi/ReShiki/blob/main/scripts/crystal_search/pet_worker.py).
Without `RESHIKI_PET_PYTHON` the scripts can ask `uv` to resolve them.
The native app ignores that variable.

## Run a blind campaign

```sh
uv run scripts/crystal_search/campaign.py \
  --plan scripts/crystal_search/au-pd-o.json \
  --score-model pet-oam-l --out trial
python3 scripts/crystal_search/explore.py trial/ranked.json --out trial/families.html
```

The supplied plan schedules 34 exact atom-count lists including the pure
elements and binary subsystems. Each of three runs gets eight attempts per
list, for 816 attempts total. The runs use MACE exploration, Orb exploration
and PET basin hopping. The scoring model evaluates every retained geometry
afterward. These extra evaluations are separate from the search budget.
For just the geometry comparison, omit `--score-model` and inspect
`trial/coverage.json`.

To assign different budgets, each run can override `per_size`, `population`
and `steps`. For example, keep the same 816 attempts by replacing the
three entries in `runs` with these. Each count list gets 18 MACE proposals,
two Orb proposals and four PET symmetry starts. Matching the attempt count
does not guarantee equal computation time.

```json
[
  { "model": "mace-mp-0b3", "method": "explore", "seed": 811, "per_size": 18, "population": 8 },
  {
    "model": "orb-v3-conservative-20-omat",
    "method": "explore",
    "seed": 812,
    "per_size": 2,
    "population": 2
  },
  { "model": "pet-oam-l", "method": "symmetry", "seed": 813, "per_size": 4, "population": 2 }
]
```

We tested that allocation in five paired Au–Pd–O campaigns, changing
only the PET generator between symmetry and basin hopping in each pair.
The first seeds were 811, 821, 831, 841 and 851. Orb and PET used offsets
of one and two respectively. Each campaign used 816 attempts at up to
four atoms per cell. PET then relaxed every family representative for up
to 100 steps. We grouped the relaxed geometries again and compared their
lowest-energy representatives with a frozen Materials Project snapshot.

| Mean per campaign                                | PET basin hopping | PET symmetry |
| ------------------------------------------------ | ----------------: | -----------: |
| Distinct geometry families after relaxation      |             284.6 |        310.2 |
| Families within 50 meV/atom of the combined hull |              43.0 |         44.2 |
| MP structures closely matched                    |              13.4 |         13.2 |

Symmetry found 18–31 more families in every pair. The number of close MP
matches changed by at most one in either direction. Use symmetry for
broader sampling here. A larger candidate count alone does not demonstrate
better recovery of known low-energy structures. These observations are
specific to the tested versions, very small cells and chosen tolerances.

To search only AuPdO₂, save this as `fixed.json` and pass `--plan fixed.json`
with a fresh output directory. The cell sizes are 4, 8 and 16 atoms.
On a CPU-only computer, omit the MACE run.

```json
{
  "formula": "AuPdO2",
  "formula_units": [1, 2, 4],
  "population": 4,
  "per_size": 12,
  "steps": 150,
  "runs": [
    { "model": "mace-mp-0b3", "method": "explore", "seed": 21 },
    { "model": "orb-v3-conservative-20-omat", "method": "evolution", "seed": 22 },
    { "model": "pet-oam-l", "method": "basin-hop", "seed": 23 },
    { "model": "pet-oam-l", "method": "random", "seed": 24 }
  ]
}
```

For a composition sweep replace the formula and unit counts with
`"elements": ["Au", "Pd", "O"], "max_atoms": 4`. The maximum is 12 atoms
for enumeration. A fixed formula can use up to 256 atoms per cell. Memory
and runtime increase with atom count and coordination. The four-atom
example cannot recover Au₂O₃ or an eight-atom primitive cell of AuPdO₂.

## Read the results

Open `trial/families.html`. Look at the number of families each generator
reached and how many were exclusive to one run. Filter by generator and
select a family to see every contributing run and local candidate ID.
Two runs can find the same structure. A family found by only one run is
not evidence of a new material.

- Each run has its own `result.json` and `attempts.jsonl`. The native runs
  also have a live viewer and a replay. PET reports progress on stderr.
- `coverage.json` groups structures without using model energies. It records
  the structure matching tolerances, pairwise overlap and the hashes of the
  source files. Matching is approximate. Inspect borderline cases.
- `ranked.json` keeps the lowest common-model single point in each family.
  Its member list preserves the remaining energies and source IDs. There is
  no common-model relaxation yet. Models can disagree about the same cell.

To reuse completed searches, provide their original result files. This is
also how to combine searches from different machines or cell-size schedules.

```sh
uv run scripts/crystal_search/campaign.py --combine trial/*/result.json \
  --score-model pet-oam-l --out combined
```

## Relax the finalists

```sh
uv run scripts/crystal_search/refine.py trial/ranked.json \
  --top 3 --steps 100 --regroup --out trial/refined.json
```

This selects up to three families **per reduced formula** and lets PET relax
the atomic positions and lattice at zero pressure. To refine every family,
replace `--top 3` with `--all`. To choose particular IDs use repeated
`--candidate ID`. On a native result, selection uses that run’s original
energies unless a complete PET cross-check is supplied with `--ranking`.

The refinement uses independent L-BFGS histories and backtracking for each
cell. A converged row requires a maximum force norm of 0.05 eV/Å or less
and absolute stress components of 0.1 GPa or less. Unsuccessful cells go
to `failed` with their stop reason. They are excluded from the rebuilt hull.
A missing pure endpoint leaves sampled hull values empty. Different families
can relax to the same minimum. With `--regroup` the report matches the
converged geometries again, preserving all candidate IDs. Each entry in
`families` lists the member IDs, the geometric matching anchor and the ID
of the member with lowest PET energy. Filter to representatives in the
explorer to count the distinct final families.

## Build larger cells from the discovered layers

Some crystals differ in the order or orientation of stacked layers. Start
from the **search results**. No Materials Project file is needed. This
example uses the four-atom AuPdO₂ candidates and builds eight-atom cells.

```sh
uv run scripts/crystal_search/restack.py trial/ranked.json \
  --formula AuPdO2 --top 6 --max-atoms 8 --mode both \
  --limit 64 --steps 150 --out trial/layers.json
python3 scripts/crystal_search/explore.py trial/layers.json \
  --out trial/layers.html
```

The parent list is sorted by energy within the requested formula. Use
`trial/refined.json` as the input to start from relaxed PET structures
instead. With regrouped inputs, only family representatives can be parents.
The generator chooses the widest repeat direction in each reduced lattice.

- `--mode turn` doubles a cell, turns the second repeat by 180° about the
  layer normal and tries different translations.
- `--mode join` pairs different parents at the same chemical ratio. It
  averages their in-plane metrics, preserves the two repeat heights and
  tries both signs of the layer normal and the in-plane directions.
- `--mode both` distributes proposals across both kinds of parent pairs.

The script rejects short contacts including periodic images, discards
near-identical starts, then relaxes up to `--limit` structures with PET.
`--top` sets the parent count and `--max-atoms` limits the **child** cell.
IDs in the output are local to this run. Each `stack` record preserves the
parent IDs, atomic anchors and orientation. The input hash identifies
the parent file. The procedure favors layered materials. Include unrelated
random or symmetry starts to explore other arrangements.

To add these minima to the original candidate set and rebuild the PET
ranking, keep the full set of compositions as well as the layer results.

```sh
uv run scripts/crystal_search/campaign.py \
  --combine trial/refined.json trial/layers.json \
  --score-model pet-oam-l --out expanded
```

## Compare with Materials Project

After freezing the searches, download an MP snapshot and evaluate the fixed
reference cells on the same PET energy scale. The archived Au–Pd–O snapshot
includes a 90-atom cell, above the reference script’s default limit of 64.

```sh
uv run scripts/crystal_search/snapshot.py Au-Pd-O --out mp-au-pd-o.json
uv run scripts/crystal_search/reference.py mp-au-pd-o.json \
  --model pet-oam-l --max-atoms 90 --out pet-mp.json
uv run scripts/crystal_search/stability.py mp-au-pd-o.json trial/refined.json \
  --reference pet-mp.json --out trial/stability.json
python3 scripts/crystal_search/explore.py trial/refined.json \
  --stability trial/stability.json --out trial/comparison.html
```

Read a candidate in three steps.

1. **Rank at this ratio** compares structures with the same reduced formula.
   A first-place polymorph may still decompose into other phases.
2. **Against fixed MP phases** compares the candidate to the lowest mixture
   of fixed reference structures at that ratio, all evaluated by the indicated
   model. A negative signed gap means the candidate is lower.
3. **Combined hull** adds the searched competitors. A zero gap means that
   none of the included mixtures has lower model energy. Check the actual
   competitors, particularly unusual oxygen structures. A faulty endpoint
   can shift the ranking of many compositions.

### Check the same cells under two models

The first generator in the example campaign is MACE. Score both the fixed
reference cells and all of its retained geometries with PET. Then refine the
two lowest PET single points per formula. The order used for selection is
independent of MP energies and matching results.

```sh
run=trial/01-mace-mp-0b3-explore
uv run scripts/crystal_search/reference.py mp-au-pd-o.json \
  --model mace-mp-0b3 --max-atoms 90 --out mace-mp.json
uv run scripts/crystal_search/stability.py mp-au-pd-o.json "$run/result.json" \
  --reference mace-mp.json --cross-reference pet-mp.json --cross-all \
  --out trial/both.json
python3 scripts/crystal_search/explore.py "$run/result.json" \
  --stability trial/both.json --out trial/both.html
uv run scripts/crystal_search/refine.py "$run/result.json" \
  --ranking trial/both.json --top 2 --steps 120 --regroup --out trial/top-pet.json
```

In `both.html`, compare the two values under **vs. fixed MP phases** first.
The models can agree on that signed gap yet disagree about the combined
hull. Inspect the competing phases under each row. Click a linked candidate
ID to open its cell. A disagreement about a pure element can shift the
entire combined hull. Partial checks leave the second combined gap blank.

For the native viewer, open the exact search result and load
`trial/both.json` with **Compare…**.

```sh
reshiki --open "$run/result.json"
```

Both the [Studio diagram](cli-calculations.md#read-a-ternary-diagram-in-3d-studio)
and the offline plot start on the primary combined hull when comparison
scores are available. Switch to the sampled hull to see the search alone.
A full cross-check adds a second combined hull for the same coordinates.
The marker shows the lowest energy for the active model at that composition.
The selected structure may have a different rank. Mixture shares count
atoms. Combined views omit tie lines because the reference geometries are
absent from the comparison file.

![Au–Pd–O diagram in ReShiki. PET ranks structure 220 first while structure 3315 remains selected.](images/crystal-search/ternary-pet.png)

In this 12-atom example the highlighted AuPdO₂ **marker** represents
structure #220 at 22.2 meV/atom above the PET combined hull. The **selected
structure** #3315 is 105.2 meV/atom above that hull. The difference of
82.93 meV/atom in the list compares them directly, before display rounding.
The signed values next to the model names compare #3315 with each model’s
own fixed reference hull. Those values can have opposite signs.

To inspect independently relaxed PET cells, open `trial/top-pet.json` in a
separate tab. Its coverage is measured against the selected starting set.
A failed refinement can remove the only representative of a composition.
Check `failed` and `stops` before comparing the number of points.

#### Follow one point into 3D Studio

Download the [Au–Pd–O refinement report](../scripts/crystal_search/examples/au-pd-o-refined.json)
and open it in ReShiki. The example includes the structures, so viewing it
requires no model installation, Materials Project account or Python.

```sh
reshiki --open au-pd-o-refined.json
```

This example comes from a larger Au–Pd–O campaign with up to 12 atoms
per cell. MACE-MP-0b3 generated candidates. Of 649 structures selected for
PET-OAM-L relaxation, 640 converged and covered 325 of 329 compositions.
Seven relaxations reached the volume limit and two reached the step limit.
The refinement used the optional Python PET implementation. Opening the
report only reads the saved results.

![ReShiki ternary view with Au₂PdO₄ highlighted on the sampled hull.](images/crystal-search/ternary-refined.png)

1. Open the refinement JSON, type `Au2PdO4` in **Find formula** and select
   it. Read the percentages toward the corresponding corners. The composition
   has two Au atoms, one Pd and four O in the seven-atom cell.
2. The 16 green diamonds include the elements and binary phases. Only one
   of the on-hull compositions contains all three elements. The selected
   Au₂PdO₄ structure **#817** has a computed formation energy of
   −0.2003 eV/atom. The other converged structure at this composition,
   **#818**, is 300.58 meV/atom higher.
3. Choose **Open in 3D**, then **Cell** for the lattice and supercell preview.
   **Reported Cmmm** is the symmetry supplied by this report (space group
   65). Studio preserves the relaxed coordinates. A primitive cell can have
   non-right angles even when the conventional lattice is orthorhombic.
4. Open **Compute** to check the candidate. For native PET, Orb OMat
   and MACE reports, the new tab selects the potential used by the active
   diagram. Switching the comparison model before opening the structure
   changes this selection. Running a calculation needs local weights and
   a supported device. Opening the structure starts no calculation.

![Candidate 817 in 3D Studio with a 2 × 2 × 2 preview, its original lattice and the reported symmetry.](images/crystal-search/ternary-structure.png)

The sampled hull uses only the converged candidates in the opened report.
A phase can move above it after additional structures are included.
A combined hull with fixed reference structures is a different comparison.

MP structural matches and MP’s corrected DFT energies are separate checks.
Training data can overlap MP. Compare new low-energy phases using consistent
DFT calculations of the structures and their competing phases before
drawing conclusions about thermodynamic stability.

### Check a suspicious minimum

A small residual force means one model found a stationary point. A second
model can predict large forces on exactly the same coordinates. Run
`gradient` first to see this before either the atoms or the lattice move.

Download the [compact Au₂PdO₄ cell](../scripts/crystal_search/examples/au2pdo4-compact.extxyz)
and the [more open Au₂PdO₄ cell](../scripts/crystal_search/examples/au2pdo4-open.extxyz).
Both came from blind searches with MACE-MP-0b3 and contain seven atoms.
They are examples of model disagreement. Their experimental stability is unknown.

On Apple Silicon, put both files in the current directory. Install the three
models first. Python below only reads the JSON produced by the native CLI.

```sh
for model in mace-mp-0b3 pet-oam-l orb-v3-conservative-20-omat; do
  for cell in compact open; do
    reshiki --cli simulate "au2pdo4-$cell.extxyz" --model "$model" \
      --device gpu --task gradient > "$model-$cell.json" || exit 1
  done
done
python3 - <<'PY'
import json
from pathlib import Path

for model in ("mace-mp-0b3", "pet-oam-l", "orb-v3-conservative-20-omat"):
    a, b = (json.loads(Path(f"{model}-{cell}.json").read_text())
            for cell in ("compact", "open"))
    assert a["atoms"] == b["atoms"] == 7
    assert a["weights_sha256"] == b["weights_sha256"]
    gap = (a["energy_ev"] - b["energy_ev"]) / a["atoms"]
    stress = max(abs(v) for row in a["stress_gpa"] for v in row)
    print(model, f"{gap:+.3f} eV/atom", f"{a['fmax_ev_per_ang']:.3f} eV/Å",
          f"{stress:.2f} GPa")
PY
```

Compare the energy of the compact cell minus the open cell **within each
model**. A negative value favors the compact geometry. Force and stress
values in this table refer to the compact cell.

| Model       | Energy difference (eV/atom) | Maximum force (eV/Å) | Maximum absolute stress component (GPa) |
| ----------- | --------------------------: | -------------------: | --------------------------------------: |
| MACE-MP-0b3 |                      −1.166 |                0.004 |                                    0.08 |
| PET-OAM-L   |                      +5.099 |               18.943 |                                  300.86 |
| Orb-v3 OMat |                      +4.945 |               17.222 |                                  262.20 |

MACE favors the compact cell. PET and Orb strongly favor the other one.
For comparison, their maximum forces on the open cell are about 0.36 and
0.55 eV/Å respectively. Even those forces exceed the search default
of 0.05 eV/Å. Keep both structures for independent re-relaxation and
verify any proposed phase using a consistent electronic-structure method
and competing phases. Averaging these model energies would obscure the
disagreement.

## Benchmark PET on your cells

For timings across models, see [Crystal MLIP benchmarks](../website/src/content/docs/guide/calculation-benchmarks.mdx).

### Compare fixed-cell PET optimizers

Use [the single-executable example](cli-calculations.md#choose-a-pet-fixed-cell-optimizer)
for a quick comparison. To measure just the relaxation, build the
[benchmark example](../crates/xtb-jobs/examples/pet_optimizer.rs) from
a source checkout. It uses the same native PET model and optimizer
settings as the CLI. Set `RESHIKI_PET_MODEL` to the downloaded checkpoint.
The example accepts the device (`cpu` or `metal`), convergence level,
repeat count, step limit and one or more periodic XYZ inputs with fewer
than 64 atoms.

```sh
cargo run --release --locked -p reshiki-xtb-jobs --features pet-native \
  --example pet_optimizer -- metal normal 4 300 \
  scripts/crystal_search/examples/au-pd-o-4.extxyz \
  scripts/crystal_search/examples/au-pd-o-32.extxyz > pet-ions.jsonl
uv run --with ase python scripts/crystal_search/summarize_pet_optimizer.py \
  pet-ions.jsonl --reference adaptive > pet-ions.json
jq '.totals, .cases[]' pet-ions.json
```

Use `cpu` in place of `metal` outside Apple Silicon. The model stays
loaded. One warm-up per input is excluded. All four methods pay for their
own initial evaluation and trial calls. The order rotates so each method
runs first once in four repeats. The timer includes Rust optimizer work
and inference, with JSON output and checkpoint loading excluded. The
optional Python [summary script](../scripts/crystal_search/summarize_pet_optimizer.py)
uses ASE only to calculate the nearest periodic image.

- Totals sum per-input medians across repeats, including the work of
  failed runs. An input counts as converged only if every repeat converged.
  `extra` counts calls beyond the initial geometry and accepted steps.
- Choose `--reference anc`, `fixed30`, `adaptive` or `lbfgs`. Positive
  `delta_mev_atom` means the tested method finished higher in energy than
  that reference. `common` in the totals counts inputs where both methods
  converged in every repeat. `method_only` and `reference_only` count
  one-sided successes. The 1 meV/atom band is a reporting choice.
- `rms_ang` and `max_ang` measure the nearest-image displacement of
  atoms **with the same index** between endpoints. A large motion can
  reflect a permutation, symmetry operation or fragment drift. Inspect
  the structures before counting different phases.

#### How adaptive switching works

At each accepted ANC geometry, ReShiki divides the maximum and RMS
projected gradients by their respective thresholds and takes the larger
ratio. The target for a switch is one quarter of the initial ratio,
with a floor of two. It also normalizes the maximum and RMS displacement.
Only free coordinates enter these tests.

After five accepted displacements, a switch can occur by either route.

1. The current gradient ratio is at or below the target. It must set a
   new low or meet the target on at least three of the last five steps.
   In addition, the last two steps together must be smaller than the first
   two in the window, a trial must have been rejected, or at least two
   predictions must be poor.
2. Steps are shrinking, the gradient ratio has not improved since the
   first step in the window, and there are at least two signs of trouble
   from poor predictions or steps with rejected trials.

A poor prediction has an actual-to-predicted energy reduction ratio
outside 0.25 to 1.75. The solver checks convergence and cancellation
before deciding on the next trial. It keeps the normal 30-step basis
rebuild if it stays in ANC. L-BFGS starts with fresh curvature history.
These thresholds are ReShiki heuristics. The
[materials optimization benchmark by Greten and colleagues](https://doi.org/10.1063/5.0326585)
motivated checking how different optimizers affect the final minimum as
well as the evaluation count.

### Compare two optimizers on the same searches

From a source checkout, use Python 3.12 or newer and two MLIP-enabled
executables. The [benchmark driver](../scripts/crystal_search/benchmark_optimizer.py)
uses the standard library. Each executable performs its own inference and
relaxations. Start with a short PET run in a new output directory.

```sh
python3 scripts/crystal_search/benchmark_optimizer.py \
  --before /path/to/older/reshiki --after /path/to/current/reshiki \
  --model pet-oam-l --starts 8 --out pet-comparison
```

Use `--device cpu` for a PET or Orb CPU run. For a larger Metal comparison
on Apple Silicon, install all three models and omit `--model`.

```sh
python3 scripts/crystal_search/benchmark_optimizer.py \
  --before /path/to/older/reshiki --after /path/to/current/reshiki \
  --starts 24 --steps 120 --seeds 107011 107021 107033 \
  --out paired-search
```

This runs a single generation per seed in eight independent cells. It
covers AuPdO₂ with 4 and 8 atoms, Au₂PdO₄ with 7, Cu and NaCl with 4 each,
Si with 8 and 16, and TiO₂ with 6. Each build gets 576 starts per model.
Keeping the generation count at one prevents the new optimizer's winners
from changing subsequent proposals. The driver alternates the launch order.

Read `summary.json` and inspect any surprising pair in its `before` and
`after` folders. Each contains a full search report and attempt journal.

- `evaluations` includes rejected steps and work spent on unsuccessful
  starts. `wall_seconds` includes process startup, loading and file output.
- `converged` counts geometrically valid relaxations, including duplicates.
  `distinct` counts the retained families in that run. A family can appear
  in more than one seed.
- `lower`, `tied` and `higher` compare the two final energies for each start
  that passed both times. Differences within 1 meV/atom count as ties.
  Compare `best_ev_per_atom` separately to see whether either run missed
  a low-energy candidate.

Use builds with the same proposal generator. The driver checks the model
digest, options, ordered atom lists, proposal operators and requested space
groups. The journal does not include starting coordinates, so these checks
alone cannot prove identical inputs across a change to the generator.

### Check the optional Python campaign worker

The following check covers the optional research scripts. For the built-in
Rust engine, see [time one geometry or a trajectory](#time-one-geometry-or-a-trajectory).

Use the [four-atom MACE example](cli-calculations.md#cross-check-au-pd-o-with-two-models)
to create `au-pd-o/result.json`. Freeze the search, then download the MP
snapshot as above. Supply both files so the reference calculator and the
batched worker receive identical positions, cells and species.

```sh
uv run scripts/crystal_search/check_pet.py --device cpu --repeat 3 \
  mp-au-pd-o.json au-pd-o/result.json > pet-cpu.json
uv run scripts/crystal_search/check_pet.py --device mps --repeat 3 \
  mp-au-pd-o.json au-pd-o/result.json > pet-mps.json
```

An Apple M4 run with PET-OAM-L v0.1.1 used 49 reference cells and 159
search candidates, 861 atoms in all. The table shows median milliseconds
per structure over three warm passes. Each pass processes all 208 cells.
The UPET column uses the ASE CPU baseline timed alongside MPS.

| Calculation               | UPET CPU | Batched CPU | Batched MPS |
| ------------------------- | -------: | ----------: | ----------: |
| Energy                    |    70.86 |        9.02 |        5.98 |
| Energy, forces and stress |    70.67 |       21.57 |       15.14 |

The maximum MPS differences from the reference calculator were
0.0028 meV/atom, 0.000026 eV/Å and 0.00064 GPa, rounded upward.
This checks implementation agreement. Larger cells, denser neighborhoods,
smaller batches and model loading change throughput. Relaxation repeatedly
evaluates forces and stress. Use the run’s `evaluations` and `elapsed_seconds`
to measure the full cost.

### Time one geometry or a trajectory

Choose a **single geometry** to compare inference engines. Use **MD** to
measure how quickly atoms can move through a trajectory. Use **time to
convergence** to compare optimizers. An optimizer can reject a trial step,
so check the number of force evaluations as well as the step count.

The tables below use the original PET-OAM-L v0.1.1 checkpoint with FP32
arithmetic on a 32 GB Apple M4. The native engine keeps the loaded model
and its workspace for the job. It rebuilds the periodic neighbor list for
each geometry. The CPU uses Accelerate on this Mac. Metal operates directly
on the shared weight buffer. The older Python worker uses PyTorch with
two CPU threads and either the CPU or MPS backend. The CPU thread settings
differ, so these are comparisons of the actual configurations.

#### Warm inference

Each cell was evaluated alone. These are median milliseconds per call
after one warm-up, with exact-site reuse disabled for this comparison.
File parsing and model loading are excluded. Both
engines used the same coordinates, checkpoint and repeat counts. The
derivative calls compute **energy, all forces and full stress** together.

| Input                    | Repeats | PyTorch CPU | Rust CPU | PyTorch MPS | Rust Metal |
| ------------------------ | ------: | ----------: | -------: | ----------: | ---------: |
| AuPdO₂, 4 atoms          |      13 |        75.4 |     49.4 |        71.4 |       21.0 |
| AuPdO₂, 32 atoms         |       7 |       175.2 |     94.7 |       114.5 |       41.9 |
| AuPdO₂, 64 atoms         |       5 |       302.9 |    176.5 |       189.7 |       84.3 |
| Si, 512 atoms, initial   |       3 |     1,459.5 |    841.4 |       855.8 |      588.3 |
| Si, 512 atoms, displaced |       3 |     2,031.5 |  1,096.9 |     1,381.9 |      755.0 |

For **energy only**, Rust Metal took 11.3, 21.3, 41.2, 243.0 and
415.2 ms in the same order. Ranking unchanged candidates can skip the
reverse pass. Relaxation and MD need the derivatives. The displaced
silicon input was frame 40 from an earlier PET trajectory. Many distances
move across the 4.5 Å cutoff as silicon warms, changing how many pairs
and attention scores the model evaluates. Performance on the starting
diamond lattice can overestimate throughput along the trajectory.

To reproduce the warm measurements from a checkout, use the Rust timing
example. Get the checkpoint path from the download receipt.
The example prints JSON with the model load time and all the timed samples.
It reads the **first** frame of each input, just like `simulate`.

```sh
export RESHIKI_PET_MODEL="$(reshiki --cli download-model pet-oam-l | jq -er '.path')"
export RESHIKI_PET_SITE_REUSE=0
inputs=scripts/crystal_search/examples
for device in cpu metal; do
  for pair in 4:13 32:7 64:5; do
    cargo run --release --locked -p reshiki-xtb-jobs --features pet-native \
      --example pet_benchmark -- "$device" "${pair#*:}" "$inputs/au-pd-o-${pair%:*}.extxyz"
  done
  cargo run --release --locked -p reshiki-xtb-jobs --features pet-native \
    --example pet_benchmark -- "$device" 3 "$inputs/si-512-displaced.extxyz"
done
unset RESHIKI_PET_SITE_REUSE
```

Use `cpu` alone outside Apple Silicon. The timer starts after parsing the
structure. Each input gets one warm-up for energy and one for energy,
forces and stress. The displaced silicon file contains the positions and
lattice from step 40 of a 300 K target, 1 fs, seed 42 PyTorch MPS run.
The instantaneous temperature was 201 K. Use the
[silicon supercell recipe](cli-calculations.md#choose-a-cell-size-for-bulk-silicon)
for the original ordered lattice.

#### Time a complete job

Use the [Au–Pd–O timing cells](https://github.com/Ameyanagi/ReShiki/tree/main/scripts/crystal_search/examples)
from the repository root. These MACE-generated candidates include two
larger cells with long lattice axes. They are timing inputs, with no claim
of equilibrium. Pick an empty output directory for each run.

```sh
reshiki --cli download-model pet-oam-l
mkdir -p timings
for n in 4 32 64; do
  input="scripts/crystal_search/examples/au-pd-o-$n.extxyz"
  for device in cpu gpu; do
    name="timings/pet-$n-$device"
    reshiki --cli simulate "$input" --model pet-oam-l --device "$device" \
      --task md --steps 100 --temperature 300 --timestep-fs 0.5 \
      --seed 42 --save-every 10 --out "$name.extxyz" > "$name.json" || exit 1
    jq '{atoms, backend, frames, evaluations, initial_seconds, elapsed_seconds,
         ms_per_step: (1000 * .integration_seconds / .steps)}' "$name.json"
  done
done
```

Use `for device in cpu` on machines without Apple Silicon. Each run
evaluates the forces **101 times** and saves 11 frames. `initial_seconds`
includes the first force evaluation. `integration_seconds` covers the next
100 steps. The 300 K thermostat sets a target. A single frame can differ
substantially from 300 K, especially in the four-atom cell.

The [three-model comparison](../website/src/content/docs/guide/calculation-benchmarks.mdx)
uses the same 100-step protocol. With the native Metal PET engine, median
times were 23.38, 52.83 and 109.72 ms per integration step for 4, 32 and
64 atoms on this M4. Exact-site reuse was available in these trajectories.

#### Compare converged relaxations

```sh
for n in 4 32 64; do
  task=optimize
  if [ "$n" = 4 ]; then task=cell-optimize; fi
  input="scripts/crystal_search/examples/au-pd-o-$n.extxyz"
  reshiki --cli simulate "$input" --model pet-oam-l --device gpu \
    --task "$task" --steps 300 > "timings/$task-$n.json" || exit 1
  jq -e '{atoms, backend, converged, steps, evaluations, fmax_ev_per_ang,
          stress_max_gpa, energy_ev, elapsed_seconds} | select(.converged)' "timings/$task-$n.json" || exit 1
done
```

For a fixed lattice, check `pet_component_sizes` in the JSON. A separated
fragment may move in the vacuum with little or no change in energy. A
converged result in that case can be a poor model of a bulk solid. See
[how to compare relaxation paths](#compare-fixed-cell-pet-optimizers).

Each job starts with a fresh model and uses normal convergence. Small
FP32 rounding differences can change the optimization path, the number
of accepted steps and the minimum reached. Compare final forces, stress
for a variable cell and final energies at the same composition.

### Check energy conservation

The thermostat exchanges energy with the system. Test integration drift
separately with the constant-energy (NVE) test. From a checkout, use the
checkpoint path in the download receipt or your existing local copy.

```sh
export RESHIKI_PET_MODEL="$(reshiki --cli download-model pet-oam-l | jq -er '.path')"
RESHIKI_PET_DEVICE=cpu cargo test --release --locked -p reshiki-xtb-jobs \
  --features pet-native --lib pet_nve_conserves_total_energy -- --ignored --nocapture
```

On Apple Silicon, repeat with `RESHIKI_PET_DEVICE=metal`. In the four-atom
AuPdO₂ cell starting at 300 K with no friction, the maximum absolute
change in kinetic plus potential energy was 0.00428 meV/atom on CPU and
0.00431 meV/atom on Metal over 1,000 steps of 0.5 fs. This checks 0.5 ps
in one small cell. Test the time step and convergence again for your system.

### How well did PET rank known structures?

On the same 49 fixed geometries from the 2025.09.25 MP snapshot, the mean
absolute error in energy above hull relative to corrected MP was
12.3 meV/atom for PET-OAM-L, 15.5 for Orb-v3 Conservative 20 OMat and
28.0 for MACE-MP-0b3. Each model reproduced seven of the eight MP hull
entries. PET missed PdO₂ (`mp-1018886`). The largest individual PET error
was 156 meV/atom for an oxygen structure. Inspect the `errors` and
`references` sections of the three fixed-geometry reports. These 49
structures represent only 13 ratios. The [PET-OAM training data](https://lab-cosmo.github.io/upet/latest/models.html)
include OMat pretraining and fine-tuning on sAlex and Materials Project
trajectories (MPtrj). These MP comparisons can overlap training data.
Use them to check consistency. They cannot establish out-of-sample accuracy.

The [published PET study](https://arxiv.org/pdf/2601.16195#page=16) reports
a Matbench Discovery F1 of 0.924 with rotational averaging and 0.921 without
it for the conservative model. These are the 730-million-parameter results
([model sizes](https://arxiv.org/pdf/2601.16195#page=15)).
The [UPET model guide](https://lab-cosmo.github.io/upet/latest/models.html)
distinguishes XL from the smaller L checkpoint used here. A benchmark of
known candidate structures does not measure blind search recovery.

### Compare workloads before comparing coverage

One larger Au–Pd–O example used the same MACE options with
`--max-atoms 12 --seed 813`. The 454 atom-count lists covered 334 distinct
ratios. MACE retained 2,790 structures at 329 ratios after 3,632 attempts.
PET scored all 2,790 without moving the atoms. The first-ranked structure
changed at 111 ratios. Selecting the top two PET scores where available
produced 649 starting structures for independent relaxation. With 120
steps, 640 converged, seven reached the volume guard and two reached the
step limit. Four compositions lost all selected candidates, leaving 325.

Compare MACE and PET on the original file to isolate energy ranking. Open
the refined file separately to see how geometry and convergence changed
coverage. A four-atom pilot covers only 22 ratios by construction. These
examples describe individual runs. Exact candidate counts can change with
the search version and seed.

## Model terms

The [PET weight repository](https://huggingface.co/lab-cosmo/upet) and
[UPET software](https://github.com/lab-cosmo/upet/blob/main/LICENSE)
specify BSD-3-Clause. MACE-MP-0b3 and MACE-MPA-0 are listed under MIT in
the [MACE weights table](https://github.com/ACEsuit/mace-mp#readme).
That table lists different terms for MACE-OMAT-0. The [Orb publisher](https://www.orbitalindustries.com/news/blog/orb-v3-atomistic-simulation-at-scale)
specifies Apache-2.0 for Orb-v3 code and weights. Preserve required licenses,
notices, attribution and modification information when redistributing.
The [native PET implementation](https://github.com/Ameyanagi/ReShiki/tree/main/crates/pet)
includes the upstream notices in `NOTICE` and `LICENSE-BSD-3-Clause`. The app,
Rust crate and search scripts ship no PET checkpoint.
