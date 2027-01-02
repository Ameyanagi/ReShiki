# SPDX-License-Identifier: MIT OR Apache-2.0
"""Summarize paired PET fixed-cell runs from the pet_optimizer Rust example."""

import argparse
import json
import math
from collections import defaultdict
from pathlib import Path
from statistics import median
from typing import Any

import numpy as np
from ase.geometry import find_mic  # ty: ignore[import-not-found]

METHODS = ("anc", "fixed30", "adaptive", "lbfgs")


def summarize(rows, reference_method="anc"):
    """Count every trial, and compare endpoint quality only on common successes."""
    runs = defaultdict(dict)
    for row in rows:
        key = row["file"], row["repeat"]
        method = row["method"]
        if method not in METHODS or method in runs[key]:
            raise ValueError(f"Unknown or duplicate method {method} for {key}")
        runs[key][method] = row
    if not runs:
        raise ValueError("No PET optimizer runs")
    repeats = {index for _, index in runs}
    files = sorted({name for name, _ in runs})
    if repeats != set(range(len(repeats))) or len(runs) != len(files) * len(repeats):
        raise ValueError("Inconsistent repetition counts")
    first = next(iter(next(iter(runs.values())).values()))
    setup = {k: first[k] for k in ("weights_sha256", "device", "site_reuse", "level", "max_steps")}
    details: list[dict[str, Any]] = []
    for name in files:
        reference = runs[name, 0].get(reference_method)
        if reference is None:
            raise ValueError(f"Missing {reference_method} baseline for {name}")
        identity = {k: reference[k] for k in ("numbers", "cell_ang", "initial_positions_ang")}
        atoms = len(reference["numbers"])
        comparisons = defaultdict(list)
        for repeat in range(len(repeats)):
            batch = runs[name, repeat]
            if batch.keys() != set(METHODS):
                raise ValueError(f"Incomplete comparison for {name}, repeat {repeat}")
            baseline = batch[reference_method]
            for method, row in batch.items():
                if any(row[k] != v for k, v in (setup | identity).items()) or row["atoms"] != atoms:
                    raise ValueError(f"Mismatched setup or geometry for {name}, {method}")
                if row["steps"] > setup["max_steps"] or row["evaluations"] < row["steps"] + 1:
                    raise ValueError(f"Invalid step or evaluation count for {name}, {method}")
                if row["converged"] and baseline["converged"]:
                    delta = np.subtract(row["positions_ang"], baseline["positions_ang"])
                    _, distances = find_mic(delta, row["cell_ang"])
                    comparisons[method].append(
                        (
                            (row["energy_ev"] - baseline["energy_ev"]) * 1000 / atoms,
                            math.sqrt(float(np.mean(distances**2))),
                            float(max(distances)),
                        )
                    )
        cases = {}
        for method in METHODS:
            trials = [runs[name, i][method] for i in range(len(repeats))]
            common = comparisons[method]
            cases[method] = dict(
                converged=all(r["converged"] for r in trials),
                failed_repeats=[r["repeat"] for r in trials if not r["converged"]],
                switches=[r["lbfgs_start"] for r in trials],
                steps=median(r["steps"] for r in trials),
                evaluations=median(r["evaluations"] for r in trials),
                extra=median(r["evaluations"] - r["steps"] - 1 for r in trials),
                seconds=median(r["elapsed_seconds"] for r in trials),
                native_seconds=median(r["native_seconds"] for r in trials),
                common=len(common),
                delta_mev_atom=median(x[0] for x in common) if common else None,
                rms_ang=median(x[1] for x in common) if common else None,
                max_ang=median(x[2] for x in common) if common else None,
            )
        details.append(dict(file=name, atoms=atoms, methods=cases))
    totals = {}
    for method in METHODS:
        cells = [x["methods"][method] for x in details]
        pairs = [(x["methods"][method], x["methods"][reference_method]) for x in details]
        common = [x for x in cells if x["common"] == len(repeats)]
        totals[method] = dict(
            converged=sum(x["converged"] for x in cells),
            evaluations=sum(x["evaluations"] for x in cells),
            extra=sum(x["extra"] for x in cells),
            seconds=sum(x["seconds"] for x in cells),
            native_seconds=sum(x["native_seconds"] for x in cells),
            common=len(common),
            method_only=sum(x["converged"] and not y["converged"] for x, y in pairs),
            reference_only=sum(y["converged"] and not x["converged"] for x, y in pairs),
            higher_by_1_mev=sum(x["delta_mev_atom"] > 1 for x in common),
            lower_by_1_mev=sum(x["delta_mev_atom"] < -1 for x in common),
            rms_under_0_1_ang=sum(x["rms_ang"] < 0.1 for x in common),
        )
    return dict(
        reference=reference_method,
        setup=setup,
        inputs=len(files),
        repeats=len(repeats),
        totals=totals,
        cases=details,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument(
        "--reference",
        choices=METHODS,
        default="anc",
        help="Report energy and displacement relative to this method",
    )
    args = parser.parse_args()
    with args.input.open() as source:
        result = summarize((json.loads(line) for line in source), args.reference)
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
