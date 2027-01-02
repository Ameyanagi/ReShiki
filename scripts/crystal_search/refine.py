# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0"]
# ///
"""Independently relax frozen crystal finalists with PET-OAM-L and rebuild their sampled hull."""

import argparse
import hashlib
import json
import math
import sys
import time
from collections import Counter, defaultdict
from pathlib import Path

from pymatgen.symmetry.analyzer import SymmetryUndeterminedError  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.coverage import coverage
from crystal_search.pet import PET, PET_SHA256, predict
from crystal_search.pool import MATCH, SYMPREC, sampled_hull
from crystal_search.validate import geometry


def refine(data, *, steps, top=None, selected=None, ranking=None, regroup=False):
    start = time.perf_counter()
    source = json.loads(data)
    digest = hashlib.sha256(data).hexdigest()
    elements = source["elements"]
    if steps < 1 or (top is not None and top < 1):
        raise ValueError("Steps and the number per formula must be positive")
    candidates = source["candidates"]
    ids = {str(c["id"]) for c in candidates}
    if not candidates or len(ids) != len(candidates):
        raise ValueError("Expected nonempty candidates with distinct IDs")
    if selected and set(selected) - ids:
        raise ValueError("Unknown candidate ID")
    # Ranking is optional. Only a complete second pass can be used to select
    # finalists. No MP match, MP energy or reference composition enters selection.
    scores = {}
    if ranking is not None:
        report = json.loads(ranking)
        meta = report["cross_check"]
        if (
            report["experiment"] != "search_stability"
            or report["result_sha256"] != digest
            or meta["selection"] != "all"
            or meta["evaluator"]["model"] != PET
            or meta["evaluator"]["weights_sha256"] != PET_SHA256
            or top is None
        ):
            raise ValueError("Use a PET --cross-all report for this exact result with --top")
        scores = {
            str(r["candidate_id"]): r["cross_check"]["energy_ev_per_atom"]
            for r in report["candidates"]
        }
        if (
            set(scores) != ids
            or len(report["candidates"]) != len(ids)
            or not all(map(math.isfinite, scores.values()))
        ):
            raise ValueError("Missing or duplicate PET scores")
    groups = defaultdict(list)
    for c in candidates:
        if selected and str(c["id"]) not in selected:
            continue
        structure = geometry(c, elements)
        groups[structure.composition.reduced_formula].append(c)
    chosen = []
    for group in groups.values():
        group.sort(key=lambda c: scores.get(str(c["id"]), c["energy_ev_per_atom"]))
        chosen.extend(group[:top])
    return relax_selected(
        chosen,
        source,
        digest,
        start,
        steps=steps,
        regroup=regroup,
        options={"steps": steps, "top_per_formula": top, "selected": selected},
        ranking=ranking,
    )


def relax_selected(chosen, source, digest, start, *, steps, regroup, options, ranking=None):
    """Quench the supplied cells without treating new trial geometries as scored parents."""
    elements = source["elements"]
    inputs = [{key: c[key] for key in ("species", "positions_ang", "cell_ang")} for c in chosen]
    evaluator, points = predict(inputs, steps=steps)
    retained, failed, structures = [], [], []
    plans = set()
    for initial, point in zip(chosen, points, strict=True):
        identifier = initial["id"]
        if point["species"] != initial["species"]:
            raise ValueError(f"Species changed during relaxation of candidate {identifier}")
        counts = tuple(initial["species"].count(e) for e in elements)
        plans.add(counts)
        row = {
            **point,
            **{
                k: initial[k]
                for k in ("label", "source_index", "source_candidate_id", "stack")
                if k in initial
            },
            "id": identifier,
            "energy_ev_per_atom": point["energy_ev"] / sum(counts),
            "source_energy_ev_per_atom": initial.get("energy_ev_per_atom"),
            "formation_ev_per_atom": None,
            "above_hull_ev_per_atom": None,
        }
        if point["converged"]:
            if point["stop"] != "converged" or not (
                0 <= point["fmax_ev_per_ang"] <= 0.05 and 0 <= point["stress_max_gpa"] <= 0.1
            ):
                raise ValueError(f"Inconsistent convergence for candidate {identifier}")
            retained.append(row)
            structures.append(geometry(row, elements))
        else:
            failed.append(row)

    warnings = [
        "Only selected, converged PET refinements enter the ranking. Distinct starts may reach the same minimum."
    ]
    if failed:
        warnings.append(f"{len(failed)} refinements did not converge. See failed in the report.")
    variable = source["variable_composition"]
    references = sampled_hull(elements, retained, structures, warnings) if variable else None
    result = {
        "experiment": "pet_refinement",
        "experimental": True,
        "source_sha256": digest,
        "source_model": source["model"],
        "ranking_sha256": hashlib.sha256(ranking).hexdigest() if ranking is not None else None,
        "model": PET,
        "weights_sha256": PET_SHA256,
        "evaluator": evaluator,
        "options": options,
        "elements": elements,
        "variable_composition": variable,
        "atom_counts": sorted(plans, key=lambda counts: (sum(counts), counts)),
        "elemental_references": references,
        "warnings": warnings,
        "attempts": len(points),
        "evaluations": sum(p["evaluations"] for p in points),
        "stops": dict(Counter(p["stop"] for p in points)),
        "candidates": retained,
        "failed": failed,
    }
    if regroup:
        for row, structure in zip(retained, structures, strict=True):
            try:
                row["space_group_symbol"], row["space_group_number"] = (
                    structure.get_space_group_info(
                        symprec=SYMPREC, angle_tolerance=MATCH["angle_tol"]
                    )
                )
            except SymmetryUndeterminedError:
                warnings.append(f"Could not estimate symmetry for candidate {row['id']}.")
        result["elapsed_seconds"] = time.perf_counter() - start
        matched = coverage([result])
        rows = {r["id"]: r for r in retained}
        families = []
        for family in matched["families"]:
            ids = [m["candidate_id"] for m in family["members"]]
            best = min(ids, key=lambda i: rows[i]["energy_ev_per_atom"])
            families.append(
                {
                    "formula": family["formula"],
                    "member_ids": ids,
                    "matching_anchor_id": family["representative"]["candidate_id"],
                    "representative_id": best,
                    "min_energy_ev_per_atom": rows[best]["energy_ev_per_atom"],
                }
            )
            for i in ids:
                rows[i].update(
                    family_id=best, family_size=len(ids), family_representative=i == best
                )
        result.update(families=families, matcher=matched["matcher"])
    result["elapsed_seconds"] = time.perf_counter() - start
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("result", type=Path)
    selection = parser.add_mutually_exclusive_group(required=True)
    selection.add_argument("--candidate", action="append", help="Candidate ID (repeatable)")
    selection.add_argument("--top", type=int, help="Choose the N lowest energies per formula")
    selection.add_argument("--all", action="store_true", help="Relax every retained candidate")
    parser.add_argument("--ranking", type=Path, help="With --top, rank by a PET --cross-all report")
    parser.add_argument(
        "--regroup",
        action="store_true",
        help="Match final geometries and mark each family's minimum",
    )
    parser.add_argument("--steps", type=int, default=100, help="Maximum accepted steps per cell")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("Choose a new output path")
    try:
        report = refine(
            args.result.read_bytes(),
            steps=args.steps,
            top=args.top,
            selected=args.candidate,
            ranking=args.ranking.read_bytes() if args.ranking else None,
            regroup=args.regroup,
        )
    except (ValueError, TypeError, KeyError) as exc:
        parser.error(str(exc))
    data = json.dumps(report, indent=2, allow_nan=False)
    with args.out.open("x", encoding="utf-8") as output:
        print(data, file=output)
    print(
        json.dumps(
            {key: report[key] for key in ("attempts", "evaluations", "elapsed_seconds", "stops")}
        )
    )


if __name__ == "__main__":
    main()
