# Compare independent and staged cell growth

[The benchmark plan](growth-plan.json) freezes formulas, atom limits, random seeds, population and attempts per cell. Run the two modes in alternating order. Keep Materials Project files out of the run directory until the searches finish. Record the machine, executable and weights so the results can be reproduced.

```sh
uv run scripts/crystal_search/benchmark_growth.py scripts/crystal_search/growth-plan.json \
  --section alloy --model mace-mp-0b3 --workers 2 \
  --reshiki target/release/reshiki --out runs/alloy
```

This section runs six formulas, three seeds and two modes. For example, AuPdO₂ gets 4, 8, 16, 32 and 64 atoms. The independent mode uses `--formula-units 1,2,4,8,16`. The staged mode uses `--grow-to 64`. Both enable `--explore`. In the first batch of a larger staged cell, up to two proposals use a smaller compatible parent with a displacement or periodic distortion. The other slots remain available for new structures. Each mode gets 16 attempts per cell. The number of energy and force evaluations can differ.

The `first` section covers six oxides up to 32–64 atoms. The `extended` section reaches 256 atoms and uses eight attempts per size. The `throughput` section is intended for separate, quiet-machine timing. Small, exactly repeated supercells can relax cheaply. A lower cost or a lower energy in the largest cell alone does not establish broader discovery.

The runner writes a manifest, logs, per-run metrics, candidate geometries, a replay and an attempt journal. Restart with the same command to skip completed runs. If a run was interrupted before its metrics were written, move its partial directory and log aside before restarting.

## Score a completed section

```sh
uv run scripts/crystal_search/snapshot.py Au-Pd-O --out runs/mp-au-pd-o.json
cat > runs/map.json <<'JSON'
{
  "AuPd": "mp-au-pd-o.json", "Au3Pd": "mp-au-pd-o.json",
  "AuPd3": "mp-au-pd-o.json", "PdO": "mp-au-pd-o.json",
  "Au2O3": "mp-au-pd-o.json", "AuPdO2": "mp-au-pd-o.json"
}
JSON
uv run scripts/crystal_search/score_growth.py runs/alloy runs/map.json --out runs/scores.json
jq '.summary, .by_formula' runs/scores.json
```

Map keys are the exact formula spellings from the plan. Snapshot paths are relative to the map. A ternary snapshot can supply a binary target. Use snapshots from one release. For each formula, the target is the lowest corrected MP energy structure in that snapshot. The scorer checks that every pair is complete. It reports whether a target fits, broad matches and a stricter subset with normalized RMS at most 0.10 and absolute volume error at most 10%. Missing targets and incompatible cell periods need separate attention.

Compare hit counts, rank, best energy per atom across all sizes, best energy at the largest size, retained structures, convergence and evaluations. Paired differences use staged minus independent. A negative best-energy difference favors staged growth. Count very small differences as numerical ties when interpreting results. Direct transfer wins count the generating operator of the winner. Later descendants can also benefit from inherited structures. Retained structures can include related polymorphs. Use [pool.py](pool.md) for tighter family grouping.

## Check whether the model choice changes the result

```sh
uv run scripts/crystal_search/score_growth.py runs/alloy runs/map.json \
  --cross-model orb-v3-conservative-20-omat --reshiki target/release/reshiki \
  --out runs/scores-checked.json
```

Keep each run's `live.js` with its journal. A large-cell minimum can disappear from the final list when it repeats a smaller cell. The scorer reads its recorded coordinates as JSON. It runs the second model on the same coordinates for both the overall winner and the winner at the largest size. A missing geometry gives a null comparison. Compare `largest_delta_mev_per_atom` with `cross_largest_delta_mev_per_atom` within each pair. Opposite signs beyond numerical noise warrant inspection. This is a check of the original winners. A full search or a new relaxation with the second model could also change the candidates.

On the six-oxide `first` plan with MACE-MP-0b3, staged growth improved the largest-cell energy in 26 of 30 pairs, with four ties within 1 meV/atom. At the best size across the whole search it won four, tied 22 and lost four. Staged growth used 157,391 evaluations versus 169,689 for independent starts. Close recovery of the MP target rose from 19 to 21 of 30. The second model (Orb-v3 Conservative 20 OMat) favored the staged largest-cell winner in 22 pairs, with four ties and four losses. The two models strongly disagreed on SiO₂. Keep independent proposals in the search and look at the runner-up structures before promoting very low predicted minima. These measurements predate the additional lattice decoration operator.
