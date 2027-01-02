# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Score a complete benchmark_growth.py section after freezing the blind searches.

Run with SECTION SNAPSHOTS.json --out NEW.json. Map each planned formula to an
absolute snapshot path or one relative to SNAPSHOTS.json. Geometry recovery uses
final retained candidates. Largest-stage energies include converged duplicates
before cross-size filtering. Only direct supercell_* proposals count as transfers.
Paired deltas are staged minus independent. The largest stage is also compared
to the best smaller cell in its own run. Only representable target pairs enter
recovery counts. Equal attempt budgets can use different evaluation counts.
An unavailable energy never counts as a win.
"""

import argparse
import hashlib
import json
import statistics
import sys
from collections import Counter
from pathlib import Path

from pymatgen.core import Composition  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.benchmark_growth import summarize
from crystal_search.pet import PET
from crystal_search.reference import MACE, MODEL, fixed_energies
from crystal_search.validate import check_snapshot, geometry, score

MODES = ("independent", "staged")


def target_snapshot(path, composition):
    data = path.read_bytes()
    snapshot = json.loads(data)
    check_snapshot(snapshot)
    refs = snapshot["references"]
    target = min(
        (
            r
            for r in refs
            if Composition(Counter(r["species"])).reduced_formula == composition.reduced_formula
        ),
        key=lambda r: r["energy_ev_per_atom"],
        default=None,
    )
    if target is None:
        raise ValueError(f"No MP reference for {composition.reduced_formula} in {path}")

    # Binary searches can use a ternary snapshot. Keep the required elemental
    # endpoints and only the target polymorph for validate.score.
    elements = sorted(composition.as_dict())
    if not set(elements) <= set(snapshot["elements"]):
        raise ValueError(f"Missing elements in {path}")
    selected = [target]
    if len(elements) > 1:
        for element in elements:
            selected.append(next(r for r in refs if set(r["species"]) == {element}))
    return dict(snapshot, elements=elements, references=selected), hashlib.sha256(data).hexdigest()


def score_run(path, manifest, formula, seed, mode, snapshot):
    plan = manifest["plan"]
    limit = plan["systems"][formula]
    composition = Composition(formula)
    sizes = [int(composition.num_atoms)]
    while 2 * sizes[-1] <= limit:
        sizes.append(2 * sizes[-1])
    raw = (path / "result.json").read_bytes()
    result = json.loads(raw)
    metrics = json.loads(path.with_suffix(".metrics.json").read_bytes())
    options = result["options"]
    elements = result["elements"]
    expected = [[int(composition[e]) * 2**i for e in elements] for i in range(len(sizes))]
    if (
        (metrics["formula"], metrics["seed"], metrics["mode"]) != (formula, seed, mode)
        or result["model"] != manifest["model"]
        or options["seed"] != seed
        or options["population"] != plan["population"]
        or options["workers"] != manifest["workers"]
        or options["steps"] != 300
        or not options["explore"]
        or options["random_only"]
        or options["max_relaxations_per_size"] != plan["per_size"]
        or options["grow_to"] != (limit if mode == "staged" else None)
        or result["variable_composition"]
        or result["atom_counts"] != expected
        or result["attempts"] != len(sizes) * plan["per_size"]
    ):
        raise ValueError(f"Run does not match the section plan: {path.name}")
    observed = summarize(path, metrics["wall_seconds"])
    if observed["attempts"] != result["attempts"] or any(
        metrics[key] != value for key, value in observed.items()
    ):
        raise ValueError(f"Metrics disagree with the result or journal: {path.name}")
    candidates = result["candidates"]
    if any([c["species"].count(e) for e in elements] not in expected for c in candidates):
        raise ValueError(f"Unexpected candidate composition in {path.name}")
    report = score(snapshot, result, formula)
    target = report["compositions"][0]["references"][0]
    matches = target["matches"]
    strict = next((m for m in matches if m["close"]), None)
    stages = metrics["stages"]
    largest = stages[-1]
    best = min(
        (s for s in stages if s["best_id"] is not None),
        key=lambda s: s["best_ev_per_atom"],
        default=None,
    )
    smaller = min(
        (s["best_ev_per_atom"] for s in stages[:-1] if s["best_id"] is not None),
        default=None,
    )
    best_energy = best["best_ev_per_atom"] if best else None
    if best_energy != min((c["energy_ev_per_atom"] for c in candidates), default=None):
        raise ValueError(f"Retained and journal minimum differ for {path.name}")
    row = {
        "result_sha256": hashlib.sha256(raw).hexdigest(),
        "attempts": metrics["attempts"],
        "evaluations": metrics["evaluations"],
        "wall_seconds": metrics["wall_seconds"],
        "converged": sum(s["converged"] for s in stages),
        "retained": len(candidates),
        "transfers": sum(s["transfers"] for s in stages),
        "best_ev_per_atom": best_energy,
        "best_id": best["best_id"] if best else None,
        "best_atoms": best["atoms"] if best else None,
        "best_operator": best["best_operator"] if best else None,
        "transfer_won": best is not None and best["best_operator"].startswith("supercell_"),
        "largest": {
            **largest,
            "retained": sum(len(c["species"]) == largest["atoms"] for c in candidates),
            "transfer_won": (largest["best_operator"] or "").startswith("supercell_"),
            "delta_from_smaller_mev_per_atom": (
                None
                if smaller is None or largest["best_id"] is None
                else 1000 * (largest["best_ev_per_atom"] - smaller)
            ),
        },
        "match": matches[0] if matches else None,
        "strict_match": strict,
    }
    return row, target, report["matcher"], result["weights_sha256"]


def summarize_pairs(pairs):
    eligible = [p for p in pairs if p["representable"]]
    totals: dict = {"pairs": len(pairs), "representable_pairs": len(eligible)}
    for mode in MODES:
        runs = [p[mode] for p in pairs]
        totals[mode] = {
            key: sum(run[key] for run in runs)
            for key in (
                "attempts",
                "evaluations",
                "converged",
                "retained",
                "transfers",
                "transfer_won",
                "wall_seconds",
            )
        }
        totals[mode]["largest"] = {
            key: sum(run["largest"][key] for run in runs)
            for key in ("evaluations", "converged", "retained", "transfers", "transfer_won")
        }
    for key in ("match", "strict_match"):
        for label, cutoff in (("any", None), ("top_1", 1), ("top_5", 5)):
            counts = dict(both=0, independent=0, staged=0, neither=0)
            for pair in eligible:
                hits = [
                    mode
                    for mode in MODES
                    if (m := pair[mode][key]) and (cutoff is None or m["rank"] <= cutoff)
                ]
                counts["both" if len(hits) == 2 else hits[0] if hits else "neither"] += 1
            totals[f"{key}_{label}"] = counts
    for key in ("best_delta_mev_per_atom", "largest_delta_mev_per_atom"):
        values = [p[key] for p in pairs if p[key] is not None]
        totals[key] = {
            "staged_lower": sum(v < 0 for v in values),
            "staged_lower_by_transfer": sum(
                p[key] is not None
                and p[key] < 0
                and (p["staged"] if key == "best_delta_mev_per_atom" else p["staged"]["largest"])[
                    "transfer_won"
                ]
                for p in pairs
            ),
            "independent_lower": sum(v > 0 for v in values),
            "equal": values.count(0),
            "missing": len(pairs) - len(values),
            "median": statistics.median(values) if values else None,
        }
    return totals


def analyze(section, mapping):
    manifest = json.loads((section / "plan.json").read_bytes())
    plan = manifest["plan"]
    paths = json.loads(mapping.read_bytes())
    if not plan["systems"] or not plan["seeds"] or len(set(plan["seeds"])) != len(plan["seeds"]):
        raise ValueError("Expected planned systems and distinct seeds")
    expected = {
        f"{formula}-{seed}-{mode}.metrics.json"
        for formula in plan["systems"]
        for seed in plan["seeds"]
        for mode in MODES
    }
    actual = {p.name for p in section.glob("*.metrics.json")}
    if expected != actual:
        raise ValueError(
            f"Expected complete pairs. Missing {sorted(expected - actual)}, extra {sorted(actual - expected)}"
        )

    pairs, targets, weights = [], {}, set()
    for formula in plan["systems"]:
        if formula not in paths:
            raise ValueError(f"Missing snapshot mapping for {formula}")
        snapshot, digest = target_snapshot(mapping.parent / paths[formula], Composition(formula))
        for seed in plan["seeds"]:
            pair = {"formula": formula, "seed": seed}
            for mode in MODES:
                path = section / f"{formula}-{seed}-{mode}"
                row, target, matcher, weight = score_run(
                    path, manifest, formula, seed, mode, snapshot
                )
                weights.add(weight)
                pair[mode] = row
                pair["representable"] = target["representable"]
                targets[formula] = {
                    "snapshot_sha256": digest,
                    "database_version": snapshot["provenance"]["database_version"],
                    "thermo_type": snapshot["thermo_type"],
                    "material_id": target["material_id"],
                    "primitive_atoms": target["primitive_atoms"],
                    "representable": target["representable"],
                }
            for label in ("best", "largest"):
                a, b = [
                    (pair[m] if label == "best" else pair[m]["largest"])["best_ev_per_atom"]
                    for m in MODES
                ]
                pair[f"{label}_delta_mev_per_atom"] = (
                    None if a is None or b is None else 1000 * (b - a)
                )
            pairs.append(pair)
    if len(weights) != 1 or not all(weights):
        raise ValueError("Expected one fixed model weights hash across all pairs")
    return {
        "manifest": manifest,
        "weights_sha256": weights.pop(),
        "matcher": matcher,
        "targets": targets,
        "summary": summarize_pairs(pairs),
        "by_formula": {
            f: summarize_pairs([p for p in pairs if p["formula"] == f]) for f in targets
        },
        "pairs": pairs,
    }


def check_winners(section, report, executable, model):
    """Evaluate the primary winners again without relaxing or changing their rank."""
    if model == report["manifest"]["model"]:
        raise ValueError("Choose a different model for the cross-check")
    structures, destinations = [], []
    for pair in report["pairs"]:
        for mode in MODES:
            run = pair[mode]
            if run["best_id"] is None:
                continue
            # The final representatives may have been reduced across cell sizes.
            # Read the original geometry from the JSON record, never execute JS.
            path = section / f"{pair['formula']}-{pair['seed']}-{mode}" / "live.js"
            lines = path.read_text().splitlines()
            ids = {run["best_id"], run["largest"]["best_id"]} - {None}
            for identifier in sorted(ids):
                line = lines[identifier]
                if not line.startswith("record(") or not line.endswith(");"):
                    raise ValueError(f"Invalid replay record in {path}")
                event = json.loads(line[7:-2])
                c = event["candidate"]
                if c is None and event["status"] == "duplicate":
                    # A duplicate can win a stage without a stored geometry.
                    continue
                targets = [r for r in (run, run["largest"]) if r["best_id"] == identifier]
                if (
                    not c
                    or c["id"] != identifier
                    or event["id"] != identifier
                    or any(c["energy_ev_per_atom"] != r["best_ev_per_atom"] for r in targets)
                ):
                    raise ValueError(f"Replay winner disagrees with journal in {path}")
                formula = Composition(pair["formula"])
                structure = geometry(c, list(formula.as_dict()))
                if structure.composition.reduced_formula != formula.reduced_formula or any(
                    len(structure) != r.get("atoms", r.get("best_atoms")) for r in targets
                ):
                    raise ValueError(f"Unexpected winner composition or cell size in {path}")
                structures.append(structure)
                destinations.append(targets)
    if not structures:
        raise ValueError("No winner geometries to compare")
    evaluator, totals = fixed_energies(executable, structures, model)
    for rows, structure, total in zip(destinations, structures, totals, strict=True):
        for row in rows:
            row["cross_ev_per_atom"] = total / len(structure)
    report["cross_check"] = {"evaluator": evaluator, "count": len(structures)}
    for label in ("best", "largest"):
        key = f"cross_{label}_delta_mev_per_atom"
        deltas = []
        for pair in report["pairs"]:
            runs = [pair[m] if label == "best" else pair[m]["largest"] for m in MODES]
            if all("cross_ev_per_atom" in r for r in runs):
                pair[key] = 1000 * (runs[1]["cross_ev_per_atom"] - runs[0]["cross_ev_per_atom"])
                deltas.append(pair[key])
            else:
                pair[key] = None
        report["cross_check"][key] = {
            "median": statistics.median(deltas) if deltas else None,
            "missing": len(report["pairs"]) - len(deltas),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("section", type=Path)
    parser.add_argument("snapshots", type=Path)
    parser.add_argument(
        "--cross-model", choices=[MODEL, MACE, PET], help="Rescore winners on the other model"
    )
    parser.add_argument(
        "--reshiki", default="reshiki", help="Executable for the optional cross-check"
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("Choose a new output path")
    report = analyze(args.section, args.snapshots)
    if args.cross_model:
        check_winners(args.section, report, args.reshiki, args.cross_model)
    data = json.dumps(report, indent=2, allow_nan=False)
    with args.out.open("x", encoding="utf-8") as output:
        print(data, file=output)
    print(json.dumps(report["summary"], indent=2))


if __name__ == "__main__":
    main()
