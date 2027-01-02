# Substitutional dopants

`dope.py` replaces atoms of one element in a `crystal-search` candidate. It builds a periodic supercell, finds the symmetry-inequivalent ways to place the dopants and writes each one for 3D viewing, relaxation or reverse Monte Carlo (RMC) fitting.

From the repository root:

```sh
uv run scripts/crystal_search/dope.py \
  --result artifacts/crystal-search/ternary/new-4/result.json --candidate 3 \
  --host Al --dopant Fe --repeat 2,2,2 --count 1 --out artifacts/crystal-search/fe-doped
```

This example replaces 1 of 32 Al atoms in a 128-atom cell. The parent has no symmetry beyond its lattice translations, so the 32 choices reduce to 4 structures. The structures are unrelaxed copies of the parent geometry and have null energies.

## Options

| Option                     | Meaning                                                                                              |
| -------------------------- | ---------------------------------------------------------------------------------------------------- |
| `--result FILE`            | Required. A `crystal-search` `result.json`, or one from `dope.py` to add a second dopant element.    |
| `--candidate ID`           | Required. The `id` of the parent candidate.                                                          |
| `--host El`, `--dopant El` | Required. Element to replace and its replacement.                                                    |
| `--out DIR`                | Required. A new directory.                                                                           |
| `--repeat A,B,C`           | Supercell repeats along the cell vectors. Default `2,2,2`. The supercell can have up to 2,000 atoms. |
| `--count N`                | Number of host atoms to replace. Default 1.                                                          |
| `--max-structures N`       | Maximum structures to write. Default 20.                                                             |
| `--max-combinations N`     | Enumerate every placement up to this number. Default 200,000.                                        |
| `--min-dopant-distance Å`  | Skip configurations with closer dopants. Periodic images count too. Default 0.                       |
| `--symprec Å`              | Symmetry tolerance. Default 0.01.                                                                    |
| `--seed N`                 | Random seed for sampling. Default 42.                                                                |
| `--relax TASK`             | `optimize` relaxes the atoms in a fixed cell. `cell-optimize` also relaxes the cell.                 |
| `--reshiki PATH`           | ReShiki executable for `--relax`. Default `reshiki`.                                                 |
| `--device DEVICE`          | `auto` (default), `cpu` or `gpu` for `--relax`.                                                      |
| `--steps N`                | Relaxation step limit. Default 300.                                                                  |

## Output

- `candidate-ID.extxyz` has the full cell and coordinates for ReShiki's 3D Studio. Its comment line gives the `status`.
- `candidate-ID.cif` has the same structure in P1 with every site fully occupied.
- `candidate-ID-unrelaxed.extxyz` is the starting geometry, written only with `--relax`.
- `result.json` uses the candidate fields from `crystal-search`, including `id`, `species`, `numbers`, `cell_ang` and `positions_ang`. It also records the source file hash, parent ID, options, coverage and warnings.

Each candidate has these additional fields.

| Field                               | Meaning                                                                                                     |
| ----------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `status`                            | `unrelaxed`, `relaxed` or `unconverged`.                                                                    |
| `dopant_sites`                      | Zero-based atom indices of the dopants.                                                                     |
| `equivalent_combinations`           | Number of placements this structure stands for. Use it as the weight when averaging over random placements. |
| `unrelaxed_min_dopant_distance_ang` | Shortest distance between two dopants before relaxation. Null for one dopant.                               |
| `unrelaxed_dopant_nearest_ang`      | For each dopant, the distance to the nearest atom of each element before relaxation.                        |

## Coverage

With up to `--max-combinations` placements, the script checks all of them and `inequivalent_total` is exact. If there are more structures than `--max-structures`, it writes an even selection from the closest to the most separated dopants.

Above that limit, the script draws 1,000 random placements using `--seed`. In that case `method` is `sampled` and `inequivalent_total` is null. Sampling favors low-symmetry arrangements and can miss rare ones, such as tight clusters. In both cases `fraction_represented` is the share of all placements covered by the structures written.

`unrelaxed_image_distance_ang` is the distance from a dopant to its own periodic image. Increase `--repeat` if it is too short for an isolated dopant.

## Relax the structures

Relaxation needs a ReShiki build with ML potentials and the Orb-v3 Conservative OMat model installed.

```sh
uv run scripts/crystal_search/dope.py \
  --result artifacts/crystal-search/ternary/new-4/result.json --candidate 6 \
  --host Al --dopant Ga --repeat 2,1,1 --count 2 --relax optimize --device cpu \
  --reshiki target/release/reshiki --out artifacts/crystal-search/ga-doped
```

Relaxation inherits the parent model. MACE requires Apple Silicon and `--device auto` or `--device gpu`. For each structure the script runs `reshiki --cli simulate FILE --model PARENT_MODEL --task TASK --device DEVICE --steps N`. It saves the reported energy, maximum force, backend and convergence, and sorts converged structures first by energy. Maximum stress stays null because `simulate` does not report it. If a job fails, the candidate keeps its unrelaxed geometry and the script exits with status 1 after finishing the others.

Compare energies only between structures with the same composition and relaxation task. A substitution energy also needs elemental or compound references, which this script does not calculate. Formation energy and distance above the hull are therefore null. `validate.py` needs an energy for every candidate and rejects unrelaxed results.

## Use the structures in rexafs

- **Desktop RMC.** Import `candidate-ID.cif` as the structure and keep the supercell at 1 × 1 × 1, since the repeats are already applied. The desktop importer does not read `.extxyz`. Choose the absorbing element to match your measured edge.
- **Scripted RMC.** Pass `result.json` and `--candidate-id ID` to [`rmc.py`](rmc.py) and leave its `--repeat` at 1 1 1. The template's absorbing element must be present in the doped structure.

CIF stores cell lengths and angles, so the axes can be rotated or mirrored relative to the `.extxyz` file. Distances and angles between atoms are unchanged.

## Assumptions

- Dopants only replace host atoms. The script adds no vacancies, interstitials or charge compensation. It warns if the two elements share no common oxidation state.
- Unrelaxed structures keep the host's bond lengths, which can be wrong by tenths of an ångström around a dopant of a different size.
- Relaxation starts from the symmetric substituted geometry and may miss distortions that break its symmetry.

## Tests

```sh
uv run scripts/crystal_search/test_dope.py -v
```

The tests use synthetic crystals and a mock ReShiki command.
