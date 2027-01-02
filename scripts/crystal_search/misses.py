# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Explain coverage and ranking of each MP phase in a native or pooled search."""

import argparse
import hashlib
import json
import math
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

from pymatgen.core import Composition, Element  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.stability import analyze, fixed_entries
from crystal_search.validate import close_match, matcher_settings, score

HULL_TOL = 1e-6
SUCCESS = {"converged", "duplicate"}


def read_attempts(result, data):
    """Validate the complete native journal before inferring missing outcomes."""
    plan = {}
    for counts in result["atom_counts"]:
        composition = Composition(dict(zip(result["elements"], counts, strict=True)))
        numbers = tuple(
            sorted(el.Z for el in composition.elements for _ in range(int(composition[el])))
        )
        plan[numbers] = composition.reduced_formula
    journal = [json.loads(line) for line in data.splitlines() if line.strip()]
    if (
        len(journal) != result["attempts"]
        or sum(a["evaluations"] for a in journal) != result["evaluations"]
    ):
        raise ValueError("Attempt log totals disagree with the result")
    retained = {c["id"]: c for c in result["candidates"]}
    by_formula = defaultdict(list)
    for i, attempt in enumerate(journal, 1):
        numbers = tuple(sorted(attempt["numbers"]))
        status = attempt["status"]
        if attempt["id"] != i or numbers not in plan:
            raise ValueError(f"Attempt {i} disagrees with the search plan or ID sequence")
        if status not in SUCCESS | {
            "unconverged",
            "generation_failed",
            "invalid_geometry",
            "evaluation_failed",
        }:
            raise ValueError(f"Unknown outcome at attempt {i}")
        duplicate = attempt["duplicate_of"]
        if status == "duplicate" and not (
            duplicate
            and 0 < duplicate < i
            and journal[duplicate - 1]["status"] in SUCCESS
            and sorted(journal[duplicate - 1]["numbers"]) == list(numbers)
        ):
            raise ValueError(f"Invalid duplicate link at attempt {i}")
        candidate = retained.pop(i, None)
        if candidate is not None and (
            status not in SUCCESS
            or tuple(sorted(Element(e).Z for e in candidate["species"])) != numbers
            or candidate["energy_ev_per_atom"] != attempt["energy_ev_per_atom"]
        ):
            raise ValueError(f"Attempt log disagrees with candidate {i}")
        by_formula[plan[numbers]].append(
            {
                "id": i,
                "atoms": len(numbers),
                "status": status,
                "duplicate_of": duplicate,
                "retained": candidate is not None,
            }
        )
    if retained:
        raise ValueError("Candidate IDs missing from attempt log")
    return by_formula


def check_stability(report, snapshot, result, reference, digests):
    """Check reused evidence against source data without repeating structure matching."""
    if not isinstance(report, dict) or report.get("experiment") != "search_stability":
        raise ValueError("Expected a search_stability report from stability.py")
    expected = {
        **digests,
        "source": snapshot["provenance"]["source"],
        "database_version": snapshot["provenance"]["database_version"],
        "thermo_type": snapshot["thermo_type"],
        "matcher": matcher_settings(),
        "reference_evaluator": reference["evaluator"],
        "reference_count": len(snapshot["references"]),
        **{
            k: result[k]
            for k in ("model", "weights_sha256", "elements", "variable_composition", "warnings")
        },
    }
    for key, value in expected.items():
        # JSON comparison also distinguishes booleans from numbers in nested settings.
        if json.dumps(report[key], sort_keys=True) != json.dumps(value, sort_keys=True):
            raise ValueError(f"Stability {key} mismatch. Regenerate with stability.py")
    if not re.fullmatch("[0-9a-fA-F]{64}", result["weights_sha256"] or "") or any(
        result[k] != reference["evaluator"][k] for k in ("model", "weights_sha256")
    ):
        raise ValueError("Search and fixed-reference model or weights mismatch")
    fixed_entries(snapshot, digests["snapshot_sha256"], reference)

    # Rebuild the planned sizes, MP ranks and primitive atom counts independently.
    # No candidate fits or sampled hull are needed to check the reference metadata.
    baseline = score(snapshot, dict(result, candidates=[], variable_composition=False))
    source = defaultdict(list)
    for c in result["candidates"]:
        source[Composition(Counter(c["species"])).reduced_formula].append(c)
    rows = {c["candidate_id"]: c for c in report["candidates"]}
    if (
        len(rows) != len(report["candidates"])
        or len(rows) != len(result["candidates"])
        or any(type(i) is not int for i in rows)
        or set(rows) != {c["id"] for c in result["candidates"]}
    ):
        raise ValueError("Stability report needs one row per candidate ID")

    for group, expected_group in zip(report["compositions"], baseline["compositions"], strict=True):
        formula = group["formula"]
        ranked = sorted(source[formula], key=lambda c: c["energy_ev_per_atom"])
        if group["candidate_count"] != len(ranked) or any(
            group[k] != expected_group[k] for k in ("formula", "planned_atom_counts", "target_id")
        ):
            raise ValueError(f"Stability composition mismatch for {formula}")
        for rank, c in enumerate(ranked, 1):
            row = rows[c["id"]]
            gap = 1000 * (c["energy_ev_per_atom"] - ranked[0]["energy_ev_per_atom"])
            if (
                row["formula"] != formula
                or type(row["rank"]) is not int
                or row["rank"] != rank
                or row["energy_ev_per_atom"] != c["energy_ev_per_atom"]
                or row["gap_mev_per_atom"] != gap
            ):
                raise ValueError(f"Stability candidate rank or energy mismatch for {c['id']}")
        matched = defaultdict(list)
        for phase, original in zip(group["references"], expected_group["references"], strict=True):
            if any(phase[k] != original[k] for k in ("material_id", "mp_rank", "primitive_atoms")):
                raise ValueError(f"Stability MP phase mismatch for {formula}")
            previous = 0
            close = []
            for hit in phase["matches"]:
                rank = hit["rank"]
                if (
                    type(rank) is not int
                    or not previous < rank <= len(ranked)
                    or type(hit["candidate_id"]) is not int
                    or hit["candidate_id"] != ranked[rank - 1]["id"]
                    or len(ranked[rank - 1]["species"]) % original["primitive_atoms"]
                    or not math.isfinite(hit["rms_normalized"])
                    or hit["rms_normalized"] < 0
                    or not math.isfinite(hit["volume_error_percent"])
                    or hit["close"] is not close_match(hit)
                ):
                    raise ValueError(f"Invalid stability match for {phase['material_id']}")
                previous = rank
                if hit["close"]:
                    close.append(rank)
                matched[hit["candidate_id"]].append(
                    (
                        phase["material_id"],
                        hit["rms_normalized"],
                        hit["volume_error_percent"],
                        hit["close"],
                    )
                )
            if (phase["close_rank"], phase["close_match_count"]) != (
                close[0] if close else None,
                len(close),
            ):
                raise ValueError(f"Invalid close matches for {phase['material_id']}")
        for c in ranked:
            if matched[c["id"]] != [
                (m["material_id"], m["rms_normalized"], m["volume_error_percent"], m["close"])
                for m in rows[c["id"]]["mp_matches"]
            ]:
                raise ValueError(f"Stability match lists disagree for candidate {c['id']}")


def diagnose(snapshot_path, result_path, reference_path, attempts_path=None, *, stability=None):
    snapshot, result_data, reference = (
        path.read_bytes() for path in (snapshot_path, result_path, reference_path)
    )
    result = json.loads(result_data)
    pooled = "sources" in result
    if pooled and attempts_path is not None:
        raise ValueError("A native attempt log cannot be attached to a pool")
    if not pooled and attempts_path is None:
        sibling = result_path.with_name("attempts.jsonl")
        if sibling.is_file():
            attempts_path = sibling
    attempts = digest = None
    if attempts_path is not None:
        data = attempts_path.read_bytes()
        attempts = read_attempts(result, data)
        digest = hashlib.sha256(data).hexdigest()

    snapshot_doc, reference_doc = json.loads(snapshot), json.loads(reference)
    if stability is None:
        scored = analyze(snapshot, result_data, reference)
    else:
        scored = json.loads(stability.read_bytes()) if isinstance(stability, Path) else stability
        digests = {
            "snapshot_sha256": hashlib.sha256(snapshot).hexdigest(),
            "result_sha256": hashlib.sha256(result_data).hexdigest(),
            "reference_sha256": hashlib.sha256(reference).hexdigest(),
        }
        check_stability(scored, snapshot_doc, result, reference_doc, digests)
    mp = {r["material_id"]: r for r in snapshot_doc["references"]}
    fixed = {r["material_id"]: r for r in reference_doc["references"]}
    sizes = {c["id"]: len(c["species"]) for c in result["candidates"]}
    by_formula = defaultdict(list)
    for candidate in scored["candidates"]:
        by_formula[candidate["formula"]].append(candidate)

    phases = []
    for group in scored["compositions"]:
        if not group["references"]:
            continue
        formula = group["formula"]
        planned = group["planned_atom_counts"]
        trials = attempts.get(formula, []) if attempts is not None else None
        ranked = sorted(by_formula[formula], key=lambda c: c["rank"])
        best = ranked[0] if ranked else None
        model_order = sorted(
            (p["material_id"] for p in group["references"]),
            key=lambda key: fixed[key]["model_energy_ev_per_atom"],
        )
        model_rank = {key: i for i, key in enumerate(model_order, 1)}
        model_min = fixed[model_order[0]]["model_energy_ev_per_atom"]
        mp_min = mp[group["target_id"]]["energy_ev_per_atom"]
        for phase in group["references"]:
            key = phase["material_id"]
            primitive = phase["primitive_atoms"]
            compatible = [n for n in planned if n % primitive == 0]
            retained = [
                c["candidate_id"] for c in ranked if sizes[c["candidate_id"]] % primitive == 0
            ]
            outcomes = (
                None
                if trials is None
                else Counter(trial["status"] for trial in trials if trial["atoms"] % primitive == 0)
            )
            matches = [
                {
                    "candidate_id": match["candidate_id"],
                    "rank": match["rank"],
                    "rms_normalized": match["rms_normalized"],
                    "volume_error_percent": match["volume_error_percent"],
                    "close": match["close"],
                    "gap_mev_per_atom": ranked[match["rank"] - 1]["gap_mev_per_atom"],
                }
                for match in phase["matches"]
            ]
            if matches:
                reason = "recovered_top1" if matches[0]["rank"] == 1 else "recovered_below_top1"
            elif not planned:
                reason = "formula_not_planned"
            elif not compatible:
                reason = "no_compatible_cell"
            elif retained:
                reason = "converged_without_match"
            elif outcomes is None:
                reason = "no_retained_compatible_cell"
            elif not outcomes:
                reason = "no_compatible_attempt"
            elif SUCCESS.intersection(outcomes):
                reason = "converged_not_retained"
            else:
                reason = "no_converged_compatible_cell"

            energy = fixed[key]["model_energy_ev_per_atom"]
            above = mp[key]["above_hull_ev_per_atom"]
            phases.append(
                {
                    "material_id": key,
                    "formula": formula,
                    "on_mp_hull": above <= HULL_TOL,
                    "classification": reason,
                    "close_rank": phase["close_rank"],
                    "close_match_count": phase["close_match_count"],
                    "primitive_atoms": primitive,
                    "planned_atom_counts": planned,
                    "compatible_atom_counts": compatible,
                    "attempted_atom_counts": sorted({t["atoms"] for t in trials})
                    if trials is not None
                    else None,
                    "compatible_attempt_outcomes": outcomes,
                    "retained_compatible_atom_counts": sorted({sizes[i] for i in retained}),
                    "retained_compatible_candidate_ids": retained,
                    "best_candidate_id": best["candidate_id"] if best else None,
                    "best_search_minus_fixed_mev_per_atom": (
                        1000 * (best["energy_ev_per_atom"] - energy) if best else None
                    ),
                    "matches": matches,
                    "mp_rank": phase["mp_rank"],
                    "mp_gap_mev_per_atom": 1000 * (mp[key]["energy_ev_per_atom"] - mp_min),
                    "mp_above_hull_mev_per_atom": 1000 * above,
                    "fixed_model_rank": model_rank[key],
                    "fixed_model_gap_mev_per_atom": 1000 * (energy - model_min),
                    "fixed_model_above_hull_mev_per_atom": 1000
                    * fixed[key]["model"]["above_hull_ev_per_atom"],
                }
            )

    phases.sort(key=lambda p: not p["on_mp_hull"])
    summary = {}
    for label, subset in (
        ("all", phases),
        ("mp_hull", [p for p in phases if p["on_mp_hull"]]),
        ("above_mp_hull", [p for p in phases if not p["on_mp_hull"]]),
    ):
        summary[label] = {
            "total": len(subset),
            "recovered": sum(bool(p["matches"]) for p in subset),
            "close_recovered": sum(p["close_rank"] is not None for p in subset),
            "by_classification": Counter(p["classification"] for p in subset),
        }
    return {
        **{
            k: scored[k]
            for k in (
                "source",
                "database_version",
                "thermo_type",
                "model",
                "weights_sha256",
                "matcher",
                "snapshot_sha256",
                "result_sha256",
                "reference_sha256",
                "warnings",
            )
        },
        "pooled": pooled,
        "attempts_sha256": digest,
        "mp_hull_tolerance_ev_per_atom": HULL_TOL,
        "summary": summary,
        "phases": phases,
        "attempts_by_formula": attempts,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("result", type=Path)
    parser.add_argument("--reference", required=True, type=Path, help="report from reference.py")
    parser.add_argument(
        "--attempts", type=Path, help="native journal, defaults to sibling attempts.jsonl"
    )
    parser.add_argument(
        "--stability", type=Path, help="reuse this stability.py report for the same three inputs"
    )
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("choose a new output path")
    try:
        report = diagnose(
            args.snapshot, args.result, args.reference, args.attempts, stability=args.stability
        )
        data = json.dumps(report, indent=2, allow_nan=False)
    except (ValueError, KeyError, TypeError, OSError) as exc:
        parser.error(f"Invalid diagnostic inputs ({exc})")
    with args.out.open("x", encoding="utf-8") as output:
        print(data, file=output)
    print(json.dumps(report["summary"], indent=2))


if __name__ == "__main__":
    main()
