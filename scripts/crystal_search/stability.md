# Compare search candidates with Materials Project

Use `stability.py` after a fixed-formula or variable-composition search. It asks two questions. Where does each structure rank among candidates at its composition? How far above the model hull does it lie once known competing phases are included?

Use the [snapshot and fixed-geometry workflow](README.md) to prepare the inputs. The snapshot must cover exactly the elements in the run. Evaluate all eligible snapshot structures with `reference.py` using the same model and weights as the search. Each model needs its own fixed-reference report. The comparison itself runs locally without model evaluation.

```sh
uv run scripts/crystal_search/stability.py artifacts/crystal-search/mp-lialo.json \
  li-al-o/result.json --reference artifacts/crystal-search/lialo-reference.json \
  --out li-al-o-stability.json
```

Choose a new output path. The script checks the exact snapshot SHA-256, MP source, release, thermo type, material IDs, formulas, corrected MP metrics, model ID and weights SHA-256. It records hashes of all three files, the matcher settings and the search warnings.

## Reading the report

`candidates` is sorted by increasing distance above the augmented hull, then by formula and rank. Join `candidate_id` to `id` in the original result for coordinates. Energy differences are in meV/atom.

| Field                                                 | Interpretation                                                                                                                                                                                                                                                            |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `formula`, `rank`, `gap_mev_per_atom`                 | Reduced formula, one-based rank by model energy per atom within that formula and gap from the lowest search result there.                                                                                                                                                 |
| `energy_ev_per_atom`                                  | Model energy of the relaxed candidate in eV/atom.                                                                                                                                                                                                                         |
| `sampled_above_hull_mev_per_atom`                     | Distance above the hull of this run alone. Null if any pure element is missing, as in a fixed compound search.                                                                                                                                                            |
| `augmented_above_hull_mev_per_atom`                   | Distance above the hull built from all candidates plus every eligible MP structure evaluated at fixed geometry with the same model.                                                                                                                                       |
| `augmented_decomposition`                             | One minimum-energy mixture at this composition. Each component gives `source` (`candidate` or `reference`), `id`, `formula` and `fraction` of all atoms. A hull vertex can return itself with fraction 1.                                                                 |
| `vs_fixed_hull_mev_per_atom`, `fixed_decomposition`   | Signed difference from the model hull of fixed reference structures alone, and its mixture. A negative value means the candidate beats that baseline.                                                                                                                     |
| `hull_lowering_mev_per_atom`                          | How far adding the search candidates lowers the model hull at this composition. The explorer highlights shifts larger than the screening cutoff. Inspect the phases in both mixtures before trusting the ranking.                                                         |
| `best_reference_id`, `vs_best_reference_mev_per_atom` | Lowest model energy among fixed MP structures at this formula and the signed candidate-minus-reference difference. Both are null when the snapshot lacks this composition.                                                                                                |
| `mp_target_id`                                        | Lowest corrected MP energy ID at this formula, or null. The model can prefer a different polymorph.                                                                                                                                                                       |
| `mp_matches`                                          | All structure matches in corrected MP energy order. Each reports `material_id`, `mp_rank`, `gap_mev_per_atom` from the MP target, MP `above_hull_mev_per_atom`, `rms_normalized` and `volume_error_percent`. An empty array means no match under the recorded tolerances. |
| `low_energy_unmatched`                                | True when there are no structure matches and the augmented distance is at most 50 meV/atom. Adjust this screening cutoff with `--threshold-mev-per-atom`.                                                                                                                 |

The `compositions` section preserves the full report from `validate.py`, including missed targets and cell-size limits. Corrected MP energies stay on their own scale. The model hull can shift when a relaxed candidate beats a fixed reference, even for the same structure. A low-energy unmatched candidate merits further relaxation and independent checks. Neither novelty nor DFT stability follows from this flag.

Run the synthetic tests with `uv run --offline scripts/crystal_search/test_stability.py -v` once dependencies are cached.

## Check a second model on the same geometry

Prepare two fixed reports on the same snapshot, one per model. Pass the report matching the original search as `--reference`. Use `--cross-reference` for the other report. See the [Au–Pd–O CLI walkthrough](../../docs/cli-calculations.md#cross-check-au-pd-o-with-two-models).

The second model evaluates the first-ranked structure at each formula and all MP matches. Repeat `--cross-candidate ID` to select specific candidates instead. Both modes also evaluate the search candidates in the selected structures’ augmented decomposition. Use `--cross-all` for a complete second ranking within each reduced formula. The same-geometry cross-check supports Orb OMat, MACE and [PET-OAM-L](../../docs/crystal-campaigns.md). MACE and Orb hold their weights in memory for up to 1,000 structures per invocation. PET runs one Python worker for the selection. Use a small selection to reduce cost on large runs. The program verifies model identity and weight hashes against each model’s own report.

Each evaluated row gains a `cross_check` object. It gives the second model’s energy and signed distance to its own fixed reference hull, its competing mixture and the absolute difference between the two signed distances. The fields `rank_among_checked`, `checked_in_formula` and `gap_mev_per_atom` describe only the checked subset at that formula. With `--cross-all`, the second model also builds its own combined hull including all search candidates and fixed references. Its `augmented_above_hull_mev_per_atom`, `augmented_decomposition` and `hull_lowering_mev_per_atom` use those energies exclusively. Partial checks omit these fields because competitors may be missing. The primary ranking is unchanged. Missing values mean the candidate was skipped. The explorer can filter by the screening threshold for model disagreement. The threshold is a triage aid, without a statistical confidence interpretation. A model can have a wrong elemental minimum even when atomic forces and cell stress have converged.

Use each model’s relative energies on identical coordinates. Combining absolute energies from different models or subtracting corrected DFT energies directly from MLIP energies can give meaningless differences. For oxygen systems check the structure of the elemental endpoint and the other oxide competitors. A closed, static composition hull does not model equilibrium with a gas reservoir at specified temperature and oxygen partial pressure.
