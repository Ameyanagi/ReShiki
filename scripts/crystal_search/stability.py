# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Rank search candidates against fixed MP geometries evaluated with the same model."""

import argparse
import hashlib
import json
import math
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

from pymatgen.analysis.phase_diagram import PDEntry, PhaseDiagram  # ty: ignore[import-not-found]
from pymatgen.core import Composition  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet import PET
from crystal_search.reference import MACE, MODEL, fixed_energies
from crystal_search.validate import geometry, score


def model_entry(row, energy, source, identifier):
    return PDEntry(
        Counter(row["species"]),
        energy * len(row["species"]),
        attribute={"source": source, "id": identifier},
    )


def above_hull(energy, floor):
    difference = energy - float(floor)
    return 0.0 if difference < PhaseDiagram.numerical_tol else 1000 * difference


def competitors(diagram, composition):
    mixture, floor = diagram.get_decomp_and_hull_energy_per_atom(composition)
    return float(floor), [
        {**entry.attribute, "formula": entry.name, "fraction": float(fraction)}
        for entry, fraction in mixture.items()
    ]


def fixed_entries(snapshot, digest, reference):
    if reference["experiment"] != "fixed_reference_single_points":
        raise ValueError("Expected a fixed-reference report from reference.py")
    if reference["snapshot_sha256"] != digest:
        raise ValueError("Fixed-reference snapshot SHA-256 mismatch")
    for key in ("source", "database_version"):
        if reference[key] != snapshot["provenance"][key]:
            raise ValueError(f"Fixed-reference {key} mismatch")
    if reference["thermo_type"] != snapshot["thermo_type"]:
        raise ValueError("Fixed-reference thermo type mismatch")
    refs = {r["material_id"]: r for r in snapshot["references"]}
    fixed = {r["material_id"]: r for r in reference["references"]}
    if (
        fixed.keys() != refs.keys()
        or len(fixed) != len(reference["references"])
        or len(fixed) != reference["count"]
    ):
        raise ValueError("Expected exactly one fixed energy for every snapshot material ID")
    entries = []
    best_fixed = {}
    for material_id, ref in refs.items():
        row = fixed[material_id]
        energy = row["model_energy_ev_per_atom"]
        if not math.isfinite(energy):
            raise ValueError(f"Nonfinite model energy for {material_id}")
        entry = model_entry(ref, energy, "reference", material_id)
        if entry.name != row["formula"]:
            raise ValueError(f"Fixed-reference formula mismatch for {material_id}")
        for key in ("formation_ev_per_atom", "above_hull_ev_per_atom"):
            if not math.isclose(ref[key], row["corrected_mp"][key], abs_tol=1e-6):
                raise ValueError(f"Corrected MP {key} mismatch for {material_id}")
        entries.append(entry)
        if (
            entry.name not in best_fixed
            or energy < best_fixed[entry.name]["model_energy_ev_per_atom"]
        ):
            best_fixed[entry.name] = row

    return entries, best_fixed


def crosscheck(snapshot, result, report, reference_data, executable, selected, *, cross_all=False):
    """Re-evaluate identical candidate geometries, keeping each model on its own energy scale."""
    reference = json.loads(reference_data)
    entries, _ = fixed_entries(snapshot, report["snapshot_sha256"], reference)
    evaluator = reference["evaluator"]
    model = evaluator["model"]
    if model not in (MACE, MODEL, PET) or model == result["model"]:
        raise ValueError("Choose a different supported model for the cross-check")
    rows = {str(row["candidate_id"]): row for row in report["candidates"]}
    if cross_all:
        ids = set(rows)
    elif selected:
        unknown = set(selected) - rows.keys()
        if unknown:
            raise ValueError(f"Unknown cross-check candidate IDs: {sorted(unknown)}")
        ids = set(selected)
    else:
        ids = {key for key, row in rows.items() if row["rank"] == 1 or row["mp_matches"]}
    # Always include search phases forming the primary decomposition for each requested ID.
    ids.update(
        {
            str(part["id"])
            for key in ids
            for part in rows[key]["augmented_decomposition"]
            if part["source"] == "candidate"
        }
    )
    candidates = [c for c in result["candidates"] if str(c["id"]) in ids]
    if not candidates:
        raise ValueError("No candidates available for the cross-check")
    hull = PhaseDiagram(entries)
    structures = [geometry(c, result["elements"]) for c in candidates]
    actual, energies = fixed_energies(executable, structures, model)
    if actual["weights_sha256"] != evaluator["weights_sha256"] or actual["model"] != model:
        raise ValueError("Cross-check model or weights mismatch")
    groups = defaultdict(list)
    search = []
    for candidate, structure, total in zip(candidates, structures, energies, strict=True):
        row = rows[str(candidate["id"])]
        energy = total / len(structure)
        groups[row["formula"]].append((energy, row))
        if cross_all:
            search.append(model_entry(candidate, energy, "candidate", candidate["id"]))
    # A subset can omit the competing phase that sets a decomposition energy.
    # Compare combined hulls only after evaluating exactly the same phase set.
    augmented = PhaseDiagram(entries + search) if cross_all else None
    for formula, group in groups.items():
        composition = Composition(formula)
        floor, mixture = competitors(hull, composition)
        if augmented is not None:
            combined_floor, decomposition = competitors(augmented, composition)
        group.sort(key=lambda pair: pair[0])
        best = group[0][0]
        for rank, (energy, row) in enumerate(group, 1):
            gap = 1000 * (energy - floor)
            row["cross_check"] = {
                "model": model,
                "energy_ev_per_atom": energy,
                "rank_among_checked": rank,
                "checked_in_formula": len(group),
                "gap_mev_per_atom": 1000 * (energy - best),
                "vs_fixed_hull_mev_per_atom": gap,
                "fixed_decomposition": mixture,
                "absolute_disagreement_mev_per_atom": abs(gap - row["vs_fixed_hull_mev_per_atom"]),
            }
            if augmented is not None:
                row["cross_check"].update(
                    augmented_above_hull_mev_per_atom=above_hull(energy, combined_floor),
                    augmented_decomposition=decomposition,
                    hull_lowering_mev_per_atom=above_hull(floor, combined_floor),
                )
    report["cross_check"] = {
        "reference_sha256": hashlib.sha256(reference_data).hexdigest(),
        "evaluator": actual,
        "selection": "all" if cross_all else ("explicit" if selected else "winners_and_matches"),
        "count": len(candidates),
    }


def analyze(snapshot_data, result_data, reference_data, threshold=50.0):
    if not math.isfinite(threshold) or threshold < 0:
        raise ValueError("The screening threshold must be finite and nonnegative")
    snapshot, result, reference = map(json.loads, (snapshot_data, result_data, reference_data))
    digest = hashlib.sha256(snapshot_data).hexdigest()
    evaluator = reference["evaluator"]
    if not result["model"] or result["model"] != evaluator["model"]:
        raise ValueError("Search and fixed-reference model IDs must match")
    weights = result["weights_sha256"]
    if not re.fullmatch("[0-9a-fA-F]{64}", weights or "") or weights != evaluator["weights_sha256"]:
        raise ValueError("Search and fixed-reference weights must have identical SHA-256 hashes")

    entries, best_fixed = fixed_entries(snapshot, digest, reference)
    refs = {r["material_id"]: r for r in snapshot["references"]}
    candidates = result["candidates"]
    by_id = {c["id"]: c for c in candidates}
    if len(by_id) != len(candidates):
        raise ValueError("Duplicate candidate ID")
    variable = result["variable_composition"]
    if not isinstance(variable, bool):
        raise ValueError("Expected a boolean variable_composition flag")
    if not variable and any(
        c["formation_ev_per_atom"] is not None or c["above_hull_ev_per_atom"] is not None
        for c in candidates
    ):
        raise ValueError("Fixed-formula searches must have null sampled hull metrics")

    # This checks geometry, element sets and the native sampled hull before matching.
    report = score(snapshot, result)
    by_formula = defaultdict(list)
    search = []
    for candidate in candidates:
        entry = model_entry(
            candidate, candidate["energy_ev_per_atom"], "candidate", candidate["id"]
        )
        by_formula[entry.name].append(candidate)
        search.append(entry)
    if not variable and len(by_formula) > 1:
        raise ValueError("Fixed-formula results cannot contain multiple compositions")
    # The independent baseline isolates shifts caused by other search candidates.
    reference_hull = PhaseDiagram(entries)
    augmented = PhaseDiagram(entries + search)
    complete = variable and all(
        any(set(c["species"]) == {e} for c in candidates) for e in result["elements"]
    )
    endpoint_ids = result["elemental_references"]
    if complete:
        # score() has verified that the lowest pure phases have zero formation energy.
        for element, identifier in zip(result["elements"], endpoint_ids or [], strict=True):
            pure = by_id.get(identifier)
            if (
                not pure
                or set(pure["species"]) != {element}
                or abs(pure["formation_ev_per_atom"]) > 1e-6
            ):
                raise ValueError(f"Invalid elemental reference for {element}")
    elif endpoint_ids is not None:
        raise ValueError("Unexpected elemental references without a native sampled hull")
    sampled = PhaseDiagram(search) if complete else None
    rows = []
    for group in report["compositions"]:
        formula = group["formula"]
        ranked = sorted(by_formula[formula], key=lambda c: c["energy_ev_per_atom"])
        if not ranked:
            continue
        target = group["target_id"]
        matches = defaultdict(list)
        for phase in group["references"]:
            material_id = phase["material_id"]
            ref = refs[material_id]
            gap = ref["energy_ev_per_atom"] - refs[target]["energy_ev_per_atom"]
            for match in phase["matches"]:
                matches[match["candidate_id"]].append(
                    {
                        "material_id": material_id,
                        "mp_rank": phase["mp_rank"],
                        "gap_mev_per_atom": 1000 * gap,
                        "above_hull_mev_per_atom": 1000 * ref["above_hull_ev_per_atom"],
                        "rms_normalized": match["rms_normalized"],
                        "volume_error_percent": match["volume_error_percent"],
                        "close": match["close"],
                    }
                )

        best = best_fixed.get(formula)
        composition = Composition(formula)
        floor, decomposition = competitors(augmented, composition)
        fixed_floor, fixed_decomposition = competitors(reference_hull, composition)
        sampled_floor = sampled.get_hull_energy_per_atom(composition) if sampled else None
        for rank, candidate in enumerate(ranked, 1):
            identifier = candidate["id"]
            energy = candidate["energy_ev_per_atom"]
            above = above_hull(energy, floor)
            rows.append(
                {
                    "candidate_id": identifier,
                    "formula": formula,
                    "rank": rank,
                    "gap_mev_per_atom": 1000 * (energy - ranked[0]["energy_ev_per_atom"]),
                    "energy_ev_per_atom": energy,
                    "sampled_above_hull_mev_per_atom": (
                        above_hull(energy, sampled_floor) if sampled_floor is not None else None
                    ),
                    "augmented_above_hull_mev_per_atom": above,
                    "augmented_decomposition": decomposition,
                    "vs_fixed_hull_mev_per_atom": 1000 * (energy - fixed_floor),
                    "fixed_decomposition": fixed_decomposition,
                    "hull_lowering_mev_per_atom": above_hull(fixed_floor, floor),
                    "best_reference_id": best["material_id"] if best else None,
                    "vs_best_reference_mev_per_atom": (
                        1000 * (energy - best["model_energy_ev_per_atom"]) if best else None
                    ),
                    "mp_target_id": target,
                    "mp_matches": matches[identifier],
                    "low_energy_unmatched": not matches[identifier] and above <= threshold,
                }
            )
    rows.sort(key=lambda c: (c["augmented_above_hull_mev_per_atom"], c["formula"], c["rank"]))
    return {
        **report,
        "experiment": "search_stability",
        "snapshot_sha256": digest,
        "reference_sha256": hashlib.sha256(reference_data).hexdigest(),
        "result_sha256": hashlib.sha256(result_data).hexdigest(),
        "weights_sha256": weights,
        "elements": result["elements"],
        "reference_evaluator": evaluator,
        "variable_composition": variable,
        "sampled_hull_available": complete,
        "reference_count": len(entries),
        "threshold_mev_per_atom": threshold,
        "warnings": result["warnings"],
        "candidates": rows,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("result", type=Path)
    parser.add_argument("--reference", type=Path, required=True, help="report from reference.py")
    parser.add_argument("--cross-reference", type=Path, help="Fixed report from a second model")
    parser.add_argument("--reshiki", default="reshiki", help="Executable for cross-checks")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument(
        "--cross-all", action="store_true", help="Re-rank every retained candidate"
    )
    selection.add_argument(
        "--cross-candidate",
        action="append",
        help="ID to cross-check (repeatable). Defaults to each formula winner and all MP matches",
    )
    parser.add_argument("--threshold-mev-per-atom", type=float, default=50.0)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("choose a new output path")
    if (args.cross_candidate or args.cross_all) and not args.cross_reference:
        parser.error("--cross-candidate and --cross-all require --cross-reference")
    snapshot = args.snapshot.read_bytes()
    result = args.result.read_bytes()
    try:
        report = analyze(
            snapshot,
            result,
            args.reference.read_bytes(),
            args.threshold_mev_per_atom,
        )
        if args.cross_reference:
            crosscheck(
                json.loads(snapshot),
                json.loads(result),
                report,
                args.cross_reference.read_bytes(),
                args.reshiki,
                args.cross_candidate,
                cross_all=args.cross_all,
            )
    except (ValueError, KeyError, TypeError) as exc:
        parser.error(f"Invalid stability inputs ({exc})")
    data = json.dumps(report, indent=2, allow_nan=False)
    with args.out.open("x", encoding="utf-8") as output:
        print(data, file=output)


if __name__ == "__main__":
    main()
