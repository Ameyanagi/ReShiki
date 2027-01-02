# Crystal search validation

Score a completed ReShiki run against a frozen Materials Project (MP) release. Keep MP data out of the search. Set the seed, cell sizes, model and budget before examining the structures. This measures rediscovery. Training data may overlap with MP.

For native PET in 3D Studio, `simulate` and `crystal-search`, install the
checkpoint once with `reshiki --cli download-model pet-oam-l`. The Rust
CPU and Apple Silicon Metal backends use that file directly. For the
optional PET scripts in this directory, see [the separate UPET environment](../../docs/crystal-campaigns.md#set-pet-paths-manually-or-run-the-python-scripts).
Neither path bundles the weights.

## Choose a workflow

- [Choose a PET optimizer in the CLI](../../docs/cli-calculations.md#choose-a-pet-fixed-cell-optimizer) or [compare warm fixed-cell runs](../../docs/crystal-campaigns.md#compare-fixed-cell-pet-optimizers) with [summarize_pet_optimizer.py](summarize_pet_optimizer.py). For joint cell and atom relaxation, [compare two search builds](../../docs/crystal-campaigns.md#compare-two-optimizers-on-the-same-searches).
- [Generate candidates with multiple MLIPs and methods](../../docs/crystal-campaigns.md). Run [the Au–Pd–O plan](au-pd-o.json), measure structure overlap, rescore on a common model and refine with PET-OAM-L.

- [Run blind Au–Pd–O searches and compare MACE with Orb](../../docs/cli-calculations.md#cross-check-au-pd-o-with-two-models). Evaluate known structures only after generating the candidates.
- [Compare independent and staged cell sizes](growth.md) at matched attempt budgets.
- [Pool multiple seeds and identify structure families](pool.md) before validation.
- [Rank candidates against known competitors](stability.md) and [diagnose missed phases](misses.md).
- [Enumerate dopant substitutions](dopants.md) as a separate experiment starting from a chosen host.

## Freeze references

From the repository root, use the [Materials Project AWS Open Data archive](https://docs.materialsproject.org/downloading-data/aws-opendata) without credentials. These commands download the relevant partitions of [release 2025.09.25](https://docs.materialsproject.org/changes/database-versions).

```sh
uv run scripts/crystal_search/snapshot.py Si --out artifacts/crystal-search/mp-si.json
uv run scripts/crystal_search/snapshot.py Na-Cl --out artifacts/crystal-search/mp-nacl.json
uv run scripts/crystal_search/snapshot.py Li-Al-O --out artifacts/crystal-search/mp-lialo.json
```

For the current release, export `MP_API_KEY` in your environment and use the [MP API](https://docs.materialsproject.org/downloading-data/using-the-api/querying-data). Use a new output path for each snapshot.

```sh
uv run --with mp-api==0.47.4 scripts/crystal_search/snapshot.py Na-Cl --live --out artifacts/crystal-search/mp-nacl-live.json
```

Both routes select the `GGA_GGA+U` thermo dataset for every nonempty subset of the requested elements. For Li–Al–O the script requests Li, Al, O, Al–Li, Al–O, Li–O and Al–Li–O. It uses the entry associated with the reported energy and checks its total correction. The snapshot records the database version, retrieval time, MP and task IDs, origins, calculation type, energy adjustments, structures and excluded records. The archive path also verifies IDs against the release manifest and saves SHA-256 hashes of the compressed inputs. Preserve the snapshot and the printed file hash. Retrieval timestamps change on subsequent downloads.

Data attribution belongs to the [Materials Project](https://registry.opendata.aws/materials-project/), Jain et al. (2013), [doi:10.1063/1.4812323](https://doi.org/10.1063/1.4812323). Cite the release and access date recorded in your snapshot. These scripts convert the ordered sites to element symbols and Cartesian coordinates in ångströms. The repository includes synthetic test data only.

## Run and score

Use an MLIP-enabled ReShiki installation with Orb installed for the CPU examples or [MACE on Apple Silicon](../../docs/mace-metal.md) for Metal. Example searches with small budgets follow. The output directories must be new.

```sh
reshiki --cli crystal-search --formula Si --formula-units 2,4,8 --seed 42 --population 4 --max-relaxations-per-size 8 --out si
reshiki --cli crystal-search --elements Na,Cl --max-atoms 4 --seed 42 --population 4 --max-relaxations-per-size 8 --out na-cl
reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 --seed 42 --population 4 --max-relaxations-per-size 8 --out li-al-o
```

The atom limit accepts 2–12 for binary searches and 3–12 for ternary searches. The Li–Al–O example covers 34 distinct atom-count combinations across cells of one to four atoms, for up to 272 relaxation attempts. The sampled hull includes the elemental and binary competitors. Without a converged candidate for every pure element, formation energies and distances above the hull are null.

The validator only reads local files. Once uv has cached its script dependencies, add `--offline` immediately after `uv run` to prevent dependency downloads.

```sh
uv run scripts/crystal_search/validate.py artifacts/crystal-search/mp-si.json si/result.json --formula Si --out si-matches.json
uv run scripts/crystal_search/validate.py artifacts/crystal-search/mp-nacl.json na-cl/result.json --out na-cl-matches.json
uv run scripts/crystal_search/validate.py artifacts/crystal-search/mp-lialo.json li-al-o/result.json --out li-al-o-matches.json
```

Use `--formula NaCl` to score only NaCl. Without a formula filter the report covers every reference, planned and predicted composition, including empty groups. The report hashes the exact search and snapshot files. Keep the original result for its seed, backend, warnings, time and evaluation budget.

- Each composition is ranked independently by energy per atom. The target is the lowest corrected MP energy at that composition. The input candidates are ReShiki's distinct converged representatives. Ranks start at one. A failed search with an empty candidate list counts as a miss. A composition without a reference has null recovery flags.
- `target_representable` checks whether any planned size at that composition is a multiple of the MP primitive atom count. A false value identifies an excluded size, while a missing plan gives null. Count misses for representable targets and disclose all other targets separately.
- [pymatgen StructureMatcher](https://pymatgen.org/pymatgen.core.html) checks elemental identity, primitive cells and supercells with volume scaling. Length tolerance is 0.2, site tolerance is 0.3 and angle tolerance is 5°. RMS displacement is normalized by the cube root of volume per atom. Signed volume errors use the original volumes per atom before scaling. A candidate can match multiple MP IDs within tolerance, so matched IDs and matched candidates are counted separately.
- For a matched polymorph, `gap_error_mev_per_atom` compares its predicted energy gap to the best target match with the corresponding MP gap. Binary and ternary formation energies and distances above the hull are compared only for matching structures when both values exist. Errors are prediction minus MP in meV/atom. Each side retains its own elemental references and competitors. The sampled MLIP hull may miss competing phases, and a low predicted energy does not establish DFT stability.

## Separate fixed-geometry diagnostic

Use this after freezing the blind runs to measure how the model scores the same set of structures as MP. It runs one energy calculation per eligible entry. The default is Orb-v3 Conservative 20 OMat on CPU. Pass `--model mace-mp-0b3` for MACE on Metal or `--model pet-oam-l` for the optional Python PET worker used by this script. Coordinates and lattice stay fixed.

```sh
uv run scripts/crystal_search/reference.py artifacts/crystal-search/mp-nacl.json --reshiki target/release/reshiki --out artifacts/crystal-search/nacl-reference-final.json
```

The program rejects duplicate IDs and checks elemental coverage. Before calling ReShiki, it rebuilds the corrected MP phase diagram with pymatgen and verifies every stored formation energy and distance above hull within 0.000001 eV/atom. It stops if a cell exceeds 64 atoms by default. Use `--max-atoms 232` to include the largest Si reference in this release. A failed calculation aborts the comparison. No partial hull is reported.

The model and corrected MP diagrams each use their own elemental minima and energy scales. With a single functional only, a third diagram uses the MP total energy minus the recorded correction per cell. The `uncorrected_mp` comparison shows how much compatibility corrections affect discrepancies. It is a diagnostic for that frozen set, and the official MP comparison remains `corrected_mp`. For mixed functionals the raw comparison is omitted. Each comparison reports signed model-minus-reference errors, mean absolute error and root mean square error, with equal weight per eligible material ID including elemental polymorphs.

## Li–Al–O performance and coverage

On an Apple M4 with the release xTB build and ORB-v3 Conservative 20 OMat on CPU (Apple Accelerate), the following short benchmark allows 102 attempts. It uses a smaller budget than the search example above. The reference snapshot is the Materials Project 2025.09.25 release, accessed 2 January 2027.

```sh
reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 --seed 42 --device cpu \
  --population 2 --max-relaxations-per-size 3 --steps 300 --out li-al-o-short
uv run scripts/crystal_search/validate.py artifacts/crystal-search/mp-lialo.json li-al-o-short/result.json --out li-al-o-short-matches.json
```

| Method                                                               | Wall time | Evaluations | Converged attempts |
| -------------------------------------------------------------------- | --------: | ----------: | -----------------: |
| 34 fixed-formula calls with FIRE at `bdd9692f6`                      |  144.88 s |      15,968 |             67/102 |
| Same 34 calls with L-BFGS, FIRE fallback and molecular oxygen starts |   48.10 s |       4,825 |             80/102 |
| One native ternary sweep                                             |   39.33 s |       3,727 |             88/102 |

The first two rows ran each exact atom list once using `--formula` and one formula unit, resetting seed 42 each time. The native run uses one random sequence and can substitute species across compositions. Its time includes a different set of proposals. All runs used the same force and stress thresholds. The timings are single observations.

The native run retained 60 structures and recovered 3 of the 8 lowest-energy MP structures that fit the planned cells. The LiAlO₂ composition lay on the sampled hull, but its MP ground state needs 16 atoms. A separate eight-trial run with `--formula LiAlO2 --formula-units 4 --population 4` took 12.07 s and missed that structure even though all eight trials converged.

Prioritize broader starting structures and measure recovery across seeds at equal wall time. Track the fraction of evaluations spent on unconverged trials (23% in the native run) before tuning restart criteria. Check recovery and memory use when testing parallel relaxation. A faster run that misses important competitors can yield a misleading hull.

## Offline regression tests

```sh
uv run scripts/crystal_search/test_benchmark.py -v
```

The tests construct synthetic crystals and mock archive responses and the ReShiki CLI locally. They require no API key or MP snapshots. After the initial dependency installation, use `uv run --offline scripts/crystal_search/test_benchmark.py -v`.

## Pilot results on Apple Silicon

These small CPU runs used Orb-v3 Conservative 20 OMat and the public 2025.09.25 GGA/GGA+U release. The search never read the snapshots. For variable composition, `validate.py` first recomputes the sampled ReShiki hull with pymatgen. It checks every reported formation energy and distance above the hull to within 0.000001 eV/atom and rejects a populated hull if an elemental endpoint is absent.

- **Silicon.** Use `--formula Si --formula-units 2 --population 4 --max-relaxations-per-size 8 --device cpu` with seeds 42 through 51. Diamond (`mp-149`) ranked first in 9 of 10 searches with evolution and 8 of 10 with `--random-only`. Both modes used 80 attempts, with 4,603 and 4,860 model evaluations respectively. The sample is too small to conclude that either algorithm wins.
- **Na–Cl.** With `--elements Na,Cl --max-atoms 3 --population 3 --max-relaxations-per-size 6 --device cpu --seed 42`, 40 of 54 attempts converged and 37 representatives remained after duplicate removal. Rocksalt (`mp-22862`) ranked first at NaCl with a +0.41% volume error. The run missed the MP target for Na₂Cl. The atom limit excluded the lowest MP elemental structures. The resulting −1.8171 eV/atom NaCl formation energy depends on the sampled endpoints.
- **Fixed reference geometries.** All 30 eligible Na–Cl system entries used GGA. Against corrected MP, the mean absolute errors were 146.3 meV/atom for formation energy and 35.2 meV/atom for distance above hull. Against raw GGA the values were 22.3 and 21.3. One sodium structure (`mp-689577`) had a 437.6 meV/atom absolute residual. Compare individual structures as well as the means.

In the fixed-geometry experiment, NaCl formation energies in eV/atom were −1.8073 (Orb), −1.8026 (raw GGA) and −2.1096 (corrected MP). Corrected MP places NaCl₃ and NaCl₇ on the hull. The Orb values for these same structures were 72.6 and 282.9 meV/atom above its hull. Raw GGA gave 70.2 and 277.4 meV/atom. Only the fixed-geometry experiment included these larger cells.
