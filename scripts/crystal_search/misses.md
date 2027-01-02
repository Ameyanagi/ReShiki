# Diagnose phase recovery

Use `misses.py` after a search to see which Materials Project (MP) structures the search could represent, which it recovered and how it ranked them. It reads the same local inputs as [stability.py](stability.md) and uses its provenance checks and structure matches.

```sh
uv run --offline scripts/crystal_search/misses.py artifacts/crystal-search/mp-lialo.json \
  li-al-o/result.json --reference artifacts/crystal-search/lialo-reference.json \
  --out li-al-o-misses.json
```

Choose a new output file. For a native run, the command looks beside the result for `attempts.jsonl`. Use `--attempts PATH` for a separate log. The script checks totals, IDs, compositions, duplicate links and retained energies. A [pooled result](pool.md) uses its combined plan and retained candidates. It ignores sibling journals, rejects `--attempts` and never follows paths stored in the pool.

## Reuse a stability report

If you have already run [stability.py](stability.md), add `--stability li-al-o-stability.json` to the command above. A Python caller can pass the dictionary returned by `stability.analyze` as `diagnose(snapshot_path, result_path, reference_path, stability=report)`. Both routes skip the candidate structure comparisons and hull calculations. Journal checks still run.

Reuse a report you generated from the exact snapshot, search result and fixed-reference files. The command checks their SHA-256 hashes, the model and weights, the matcher version and tolerances, all candidate and reference IDs, ranks and the consistency of the match lists. An incompatible report fails. Omit `--stability` to recompute the matches, including when a report comes from an untrusted source. Input hashes alone cannot authenticate the reported matches.

## What the classifications mean

The JSON `summary` counts material IDs in `all`, `mp_hull` and `above_mp_hull`. A corrected MP distance of at most 0.000001 eV/atom counts as on the hull. An ID is recovered if at least one candidate matches it. One candidate may match multiple MP IDs.

The primary `recovered` count and classifications use the original volume-scaled StructureMatcher comparison. The secondary `close_recovered` count includes only IDs with a match satisfying **both** normalized RMS displacement ≤ 0.10 and absolute volume error per atom ≤ 10%. Each match records `close`, `rms_normalized` and the signed `volume_error_percent` before scaling. An expanded cell can match the atomic arrangement yet fail the volume check.

For each phase, `close_match_count` counts qualifying candidates and `close_rank` gives the best such candidate's original search rank, or null. In `validate.py`, `close_target_rank` and `close_target_count` refer to the lowest-energy MP phase at that formula. Both are null when no MP target exists. `close_matched_candidates` and `close_matched_references` count distinct candidates and MP IDs across all phases at the formula. A candidate can be close to one phase and a broader match for another.

Each row in `phases` describes one material ID. A compatible cell has the same reduced formula and a total atom count divisible by the MP primitive atom count.

| Classification                 | Evidence                                                                                                                                                    |
| ------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `formula_not_planned`          | No planned cell has this formula.                                                                                                                           |
| `no_compatible_cell`           | None of the planned sizes fit the primitive cell.                                                                                                           |
| `no_compatible_attempt`        | The plan fits, but the journal records no attempt at a compatible size.                                                                                     |
| `no_converged_compatible_cell` | The journal records compatible attempts with no usable converged structure. Check the outcomes for generation failures, invalid geometry or nonconvergence. |
| `converged_not_retained`       | Compatible attempts converged, but no compatible candidate remains. Cross-size duplicate removal can cause this.                                            |
| `no_retained_compatible_cell`  | A compatible size was planned, but no such candidate remains and no journal establishes why.                                                                |
| `converged_without_match`      | At least one compatible minimum remains, but none matched the MP structure.                                                                                 |
| `recovered_below_top1`         | A retained structure matched and the highest-ranked match was below first place.                                                                            |
| `recovered_top1`               | The lowest-energy candidate at that formula matched.                                                                                                        |

Compare `planned_atom_counts`, `attempted_atom_counts` and `retained_compatible_atom_counts` to locate the gap. For compatible sizes, `compatible_attempt_outcomes` counts each status. Look up the formula under `attempts_by_formula` for individual attempt IDs, sizes, status, duplicate links and final retention. A lower-energy duplicate can replace its predecessor. Journal fields are null when no journal applies.

## Reading the energies

All ranks start at one within a formula. All differences are in meV/atom.

- `matches` gives each matching candidate ID, search rank and gap above the best candidate at that formula.
- `best_search_minus_fixed_mev_per_atom` compares the best relaxed candidate at that formula with this fixed MP geometry under the same model. A negative value favors the candidate. It can differ in structure and cell size. The field is null if the formula has no candidate.
- `mp_rank` and `mp_gap_mev_per_atom` use corrected MP energies. `fixed_model_rank` and `fixed_model_gap_mev_per_atom` use model energies on the same fixed geometries. Each gap is measured from the lowest reference on its own energy scale.
- `mp_above_hull_mev_per_atom` and `fixed_model_above_hull_mev_per_atom` use the corresponding reference-only hulls, excluding search candidates.

Run `uv run --offline scripts/crystal_search/test_misses.py -v` for synthetic regression tests once dependencies are cached.
