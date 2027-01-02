# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0"]
# ///
"""Run independent blind crystal generators and compare their geometries on a common model."""

import argparse
import hashlib
import json
import re
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

from pymatgen.core import Element  # ty: ignore[import-not-found]
from pymatgen.symmetry.analyzer import SymmetryUndeterminedError  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.coverage import coverage
from crystal_search.pet import PET, PET_SHA256, run_worker
from crystal_search.pool import sampled_hull
from crystal_search.reference import MACE, MODEL, fixed_energies
from crystal_search.validate import geometry

METHODS = {
    MACE: ("evolution", "explore", "random"),
    MODEL: ("evolution", "explore", "random"),
    PET: ("random", "basin-hop", "symmetry"),
}


def cells(spec):
    """Match the exact unit-cell lists used by the native CLI."""
    if "formula" in spec:
        if "elements" in spec or "max_atoms" in spec:
            raise ValueError("Choose a fixed formula or an element set")
        formula = spec["formula"]
        if not re.fullmatch(r"(?:[A-Z][a-z]?(?:[1-9][0-9]*)?)+", formula):
            raise ValueError("Use a flat formula such as AuPdO2")
        sizes = spec.get("formula_units", [1])
        counts = Counter()
        for element, n in re.findall(r"([A-Z][a-z]?)([0-9]*)", formula):
            counts[element] += int(n or 1)
        elements = sorted(counts, key=lambda e: Element(e).Z)
        if (
            not 1 <= len(sizes) <= 16
            or len(set(sizes)) != len(sizes)
            or any(type(n) is not int or not 1 <= n * sum(counts.values()) <= 256 for n in sizes)
        ):
            raise ValueError("Use 1–16 distinct sizes of 1–256 atoms")
        groups = [[counts[e] * n for e in elements] for n in sizes]
        args = ["--formula", formula, "--formula-units", ",".join(map(str, sizes))]
    else:
        elements, limit = spec["elements"], spec["max_atoms"]
        if (
            "formula_units" in spec
            or not isinstance(elements, list)
            or len(elements) not in (2, 3)
            or len(set(elements)) != len(elements)
            or not all(Element.is_valid_symbol(e) for e in elements)
            or type(limit) is not int
            or not len(elements) <= limit <= 12
        ):
            raise ValueError(
                "Choose two or three distinct elements and a compatible atom limit up to 12"
            )
        groups = []
        for n in range(1, limit + 1):
            for rest in range(n + 1):
                if len(elements) == 2:
                    groups.append([n - rest, rest])
                else:
                    groups.extend([n - rest, rest - c, c] for c in range(rest + 1))
        args = ["--elements", ",".join(elements), "--max-atoms", str(limit)]
    return elements, groups, args


def validate_plan(plan):
    elements, groups, args = cells(plan)
    unknown = set(plan) - {
        "formula",
        "formula_units",
        "elements",
        "max_atoms",
        "population",
        "per_size",
        "steps",
        "runs",
    }
    if unknown:
        raise ValueError(f"Unknown plan fields {sorted(unknown)}")
    limits = {"steps": (1, 2000), "population": (2, 256), "per_size": (1, 10000)}
    for item in [plan, *plan["runs"]]:
        for key, (low, high) in limits.items():
            if item is not plan and key not in item:
                continue
            if type(item[key]) is not int or not low <= item[key] <= high:
                raise ValueError(f"{key} must be {low} to {high}")
    if not plan["runs"]:
        raise ValueError("At least one run is required")
    for run in plan["runs"]:
        if (
            set(run) - limits.keys() != {"model", "method", "seed"}
            or run["method"] not in METHODS.get(run["model"], ())
            or type(run["seed"]) is not int
            or not 0 <= run["seed"] < 2**64
        ):
            raise ValueError(f"Invalid generator {run}. Supported choices are {METHODS}")
    return elements, groups, args


def generate(plan, root, executable, workers):
    elements, groups, params = validate_plan(plan)
    root.mkdir(parents=True)
    (root / "plan.json").write_text(json.dumps(plan, indent=2))
    paths = []
    for i, run in enumerate(plan["runs"]):
        settings = {**{k: plan[k] for k in ("population", "per_size", "steps")}, **run}
        model, method = run["model"], run["method"]
        directory = root / f"{i + 1:02}-{model}-{method}"
        path = directory / "result.json"
        paths.append(path)
        print(
            f"Generating {directory.name} ({len(groups) * settings['per_size']} attempts)",
            file=sys.stderr,
            flush=True,
        )
        if model == PET:
            directory.mkdir()
            start = time.perf_counter()
            evaluator, result = run_worker(
                {"search": {**settings, "elements": elements, "atom_counts": groups}}
            )
            result.update(
                experimental=True,
                model=PET,
                weights_sha256=PET_SHA256,
                evaluator=evaluator,
                options=settings,
                elapsed_seconds=time.perf_counter() - start,
                elemental_references=None,
            )
            if not result["candidates"]:
                result["warnings"].append(
                    "No converged PET structures. Inspect attempts.jsonl before tuning the search."
                )
            for row in result["candidates"]:
                row.update(formation_ev_per_atom=None, above_hull_ev_per_atom=None)
            structures = [geometry(c, elements) for c in result["candidates"]]
            if method == "symmetry":
                for row, structure in zip(result["candidates"], structures, strict=True):
                    try:
                        _, row["actual_space_group"] = structure.get_space_group_info(
                            symprec=0.1, angle_tolerance=3
                        )
                    except SymmetryUndeterminedError:
                        row["actual_space_group"] = None
            if result["variable_composition"]:
                result["elemental_references"] = sampled_hull(
                    elements, result["candidates"], structures, result["warnings"]
                )
            with (directory / "attempts.jsonl").open("x") as log:
                for trial in result.pop("journal"):
                    print(json.dumps(trial, allow_nan=False), file=log)
            path.write_text(json.dumps(result, allow_nan=False))
        else:
            cmd = [
                executable,
                "--cli",
                "crystal-search",
                *params,
                "--model",
                model,
                "--device",
                "gpu" if model == MACE else "cpu",
                "--population",
                str(settings["population"]),
                "--max-relaxations-per-size",
                str(settings["per_size"]),
                "--steps",
                str(settings["steps"]),
                "--workers",
                str(workers),
                "--seed",
                str(run["seed"]),
                "--live",
                "--out",
                str(directory),
            ]
            if method != "evolution":
                cmd.append("--explore" if method == "explore" else "--random-only")
            with directory.with_suffix(".log").open("x") as log:
                completed = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=log)
            if not path.exists():
                raise ValueError(f"Search failed. See {directory.with_suffix('.log')}")
            result = json.loads(path.read_bytes())
            if completed.returncode and result["candidates"]:
                raise ValueError(f"Search ended abnormally. See {directory.with_suffix('.log')}")
        if (
            result["elements"] != elements
            or result["atom_counts"] != groups
            or result["model"] != model
            or result["attempts"] != len(groups) * settings["per_size"]
        ):
            raise ValueError(f"Search result differs from plan in {path}")
    return paths


def combine(paths, root, executable, scorer):
    sources, hashes = [], []
    for path in paths:
        data = path.read_bytes()
        hashes.append(hashlib.sha256(data).hexdigest())
        sources.append(json.loads(data))
    report = coverage(sources)
    for item, path, digest, source in zip(report["sources"], paths, hashes, sources, strict=True):
        item.update(path=str(path), sha256=digest, options=source.get("options", {}))
    with (root / "coverage.json").open("x") as output:
        print(json.dumps(report, indent=2, allow_nan=False), file=output)
    if not report["families"]:
        raise ValueError("No converged candidates. Inspect coverage.json and the search journals")
    if not scorer:
        return
    # Score every member. Geometry matching is approximate, so choose a family's
    # lowest member only AFTER applying one common Hamiltonian.
    entries = {}
    elements = list(dict.fromkeys(e for source in sources for e in source["elements"]))
    for i, source in enumerate(sources):
        for row in source["candidates"]:
            entries[i, row["id"]] = (geometry(row, elements), row)
    evaluator, totals = fixed_energies(executable, [s for s, _ in entries.values()], scorer)
    energies = {
        key: total / len(entries[key][0]) for key, total in zip(entries, totals, strict=True)
    }
    ranked, structures = [], []
    for family in report["families"]:
        members = []
        for member in family["members"]:
            key = (member["source_index"], member["candidate_id"])
            members.append({**member, "energy_ev_per_atom": energies[key]})
        winner = min(members, key=lambda m: m["energy_ev_per_atom"])
        index, local = winner["source_index"], winner["candidate_id"]
        structure, row = entries[index, local]
        structures.append(structure)
        ranked.append(
            {
                "id": family["id"],
                "family_id": family["id"],
                "formula": family["formula"],
                "family_size": len(members),
                "source_index": index,
                "source_candidate_id": local,
                "label": f"{sources[index]['model']} · run {index + 1} · #{local}",
                "members": members,
                "energy_ev_per_atom": winner["energy_ev_per_atom"],
                "formation_ev_per_atom": None,
                "above_hull_ev_per_atom": None,
                **{k: row[k] for k in ("species", "cell_ang", "positions_ang")},
            }
        )
    plans = set()
    for source in sources:
        for counts in source["atom_counts"]:
            by_element = dict(zip(source["elements"], counts, strict=True))
            plans.add(tuple(by_element.get(e, 0) for e in elements))
    variable = (
        any(source["variable_composition"] for source in sources)
        or len({f["formula"] for f in report["families"]}) > 1
    )
    warnings = [
        "Fixed geometries rescored on a common model. The lowest member represents each approximate family. Relax finalists before interpreting stability."
    ]
    refs = sampled_hull(elements, ranked, structures, warnings) if variable else None
    ranked.sort(
        key=lambda row: (
            row["above_hull_ev_per_atom"] if refs else 0,
            row["formula"],
            row["energy_ev_per_atom"],
        )
    )
    result = {
        "experiment": "campaign_single_points",
        "experimental": True,
        "elements": elements,
        "atom_counts": sorted(plans, key=lambda a: (sum(a), a)),
        "variable_composition": variable,
        "model": scorer,
        "weights_sha256": evaluator["weights_sha256"],
        "sources": report["sources"],
        "evaluator": evaluator,
        "elemental_references": refs,
        "warnings": warnings,
        "single_points": len(entries),
        "candidates": ranked,
    }
    with (root / "ranked.json").open("x") as output:
        print(json.dumps(result, allow_nan=False), file=output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    choice = parser.add_mutually_exclusive_group(required=True)
    choice.add_argument("--plan", type=Path, help="Run a JSON search plan")
    choice.add_argument("--combine", nargs="+", type=Path, help="Compare existing result files")
    parser.add_argument(
        "--score-model", choices=list(METHODS), help="Score every member on this model"
    )
    parser.add_argument(
        "--workers", type=int, choices=range(1, 9), default=2, help="Workers per native search"
    )
    parser.add_argument("--reshiki", default="reshiki")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("Choose a new output directory")
    try:
        paths = args.combine
        if args.plan:
            paths = generate(
                json.loads(args.plan.read_bytes()), args.out, args.reshiki, args.workers
            )
        else:
            args.out.mkdir(parents=True)
        combine(paths, args.out, args.reshiki, args.score_model)
    except (KeyError, TypeError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
