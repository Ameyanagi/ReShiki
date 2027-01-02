# Pool independent crystal searches

Use `pool.py` to compare minima from different seeds, cell sizes and compositions. Supply one or more native `crystal-search` result files with the same model ID and weights SHA-256. The script reads local files and does no energy calculations.

For example, combine a Li–Al–O sweep with two larger LiAlO₂ searches and an elemental Li search. Choose a new output file. After the dependencies are cached, run offline from the repository root.

```sh
uv run --offline scripts/crystal_search/pool.py \
  li-al-o/result.json lialo2-42/result.json lialo2-43/result.json li/result.json \
  --out pooled.json
python3 scripts/crystal_search/explore.py pooled.json --no-attempts --out pooled.html
```

The pooled file can also serve as the result input to [stability.py](stability.md). Keep it separate from individual runs' attempt logs because candidate IDs change.

## Finding repeated structures

Every minimum remains in `candidates`. Set a filter on `family_representative` to see the lowest-energy member of each family. The following fields link each row to its family and original calculation.

| Field                                                  | Meaning                                                                                                                                                  |
| ------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`                                                   | New one-based ID in input file and candidate order.                                                                                                      |
| `source_index`, `source_candidate_id`, `source_sha256` | Zero-based index into `sources`, original candidate ID and SHA-256 of that input. Each source retains its run settings, plan and warnings.               |
| `family_id`, `family_size`                             | Pooled ID of the representative and number of retained minima assigned to it. The `families` table lists all member IDs and the minimum energy per atom. |
| `space_group_symbol`, `space_group_number`             | spglib estimates for this relaxed cell at 0.1 Å and 3° tolerance, or null if undetermined.                                                               |

The script processes minima by increasing energy per atom, breaking ties in input order. It reduces each cell to a primitive cell at 0.1 Å tolerance. At the same reduced formula, it tries family representatives in order of nearest volume per atom and joins the first structural match. Pymatgen's `StructureMatcher` compares elemental identity, allows supercells and uses 8% lattice length tolerance, normalized site tolerance 0.12 and angle tolerance 3°, without volume rescaling.

Each minimum is compared with at most 24 representatives. A warning marks pools where this limit could split equivalent structures into separate families. The `matcher` section records tolerances and library versions. Family sizes count retained minima, including repeats from the same run. They do not measure thermodynamic probability.

## Interpreting the pooled hull

The common element order starts with the first run having the most elements. Plans are remapped by symbol, with zeros for absent elements. Check `warnings` for planned atom counts with no converged minimum and for repeated files. The totals for attempts, evaluations and elapsed seconds are sums across inputs.

For multiple reduced compositions, the script recomputes formation energies and distances above the sampled hull using **all** minima. `elemental_references` lists the lowest-energy pure candidates in element order. A missing endpoint leaves the hull and formation energies null. A single reduced composition also keeps these fields null, so compare its energies per atom directly. Missing competing phases can change which structures lie on the hull.

Run the tests with `uv run --offline scripts/crystal_search/test_pool.py -v`.
