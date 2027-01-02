# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Pair independent and inherited cell searches at identical budgets, without reference data."""

import argparse
import hashlib
import json
import subprocess
import time
from collections import Counter
from pathlib import Path

from pymatgen.core import Composition  # ty: ignore[import-not-found]


def summarize(path, seconds):
    result = json.loads((path / "result.json").read_bytes())
    attempts = [json.loads(line) for line in (path / "attempts.jsonl").read_bytes().splitlines()]
    if sum(a["evaluations"] for a in attempts) != result["evaluations"]:
        raise ValueError("Inconsistent evaluation count")
    stages = []
    for counts in result["atom_counts"]:
        n = sum(counts)
        trials = [a for a in attempts if len(a["numbers"]) == n]
        if len(trials) != result["options"]["max_relaxations_per_size"]:
            raise ValueError(f"Incomplete stage at {n} atoms")
        ok = [a for a in trials if a["status"] in ("converged", "duplicate")]
        if any(a["fmax_ev_per_ang"] > 0.05 or a["stress_max_gpa"] > 0.1 for a in ok):
            raise ValueError("Relaxation exceeded force or stress thresholds")
        winner = min(ok, key=lambda a: a["energy_ev_per_atom"], default=None)
        stages.append(
            {
                "atoms": n,
                "evaluations": sum(a["evaluations"] for a in trials),
                "converged": len(ok),
                "distinct_within_cell": sum(a["status"] == "converged" for a in ok),
                "transfers": sum(a["operator"].startswith("supercell_") for a in trials),
                "stops": Counter(a.get("stop") or a["status"] for a in trials),
                "best_ev_per_atom": winner["energy_ev_per_atom"] if winner else None,
                "best_id": winner["id"] if winner else None,
                "best_operator": winner["operator"] if winner else None,
            }
        )
    return {
        "model": result["model"],
        "weights_sha256": result["weights_sha256"],
        "attempts": len(attempts),
        "evaluations": result["evaluations"],
        "distinct": len(result["candidates"]),
        "stages": stages,
        "wall_seconds": seconds,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "plan", type=Path, help="JSON mapping names to seeds, systems, population and per_size"
    )
    parser.add_argument("--section", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--reshiki", type=Path, required=True)
    parser.add_argument(
        "--model", choices=["orb-v3-conservative-20-omat", "mace-mp-0b3"], required=True
    )
    parser.add_argument("--workers", type=int, default=2)
    args = parser.parse_args()
    plan = json.loads(args.plan.read_bytes())[args.section]
    binary = args.reshiki.resolve()
    manifest = {
        "plan": plan,
        "workers": args.workers,
        "model": args.model,
        "executable_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
    }
    args.out.mkdir(exist_ok=True, parents=True)
    config = args.out / "plan.json"
    if config.exists():
        if json.loads(config.read_bytes()) != manifest:
            parser.error("Plan, executable or model changed. Choose a new output directory")
    else:
        config.write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    for index, seed in enumerate(plan["seeds"]):
        for j, (formula, limit) in enumerate(plan["systems"].items()):
            size = int(Composition(formula).num_atoms)
            if not 1 <= size <= limit <= 256:
                parser.error(f"Invalid cell limit for {formula}")
            units = [1]
            while 2 * units[-1] * size <= limit:
                units.append(units[-1] * 2)
            modes = ["independent", "staged"]
            if (index + j) % 2:
                modes.reverse()
            pair = []
            for mode in modes:
                path = args.out / f"{formula}-{seed}-{mode}"
                metrics = path.with_suffix(".metrics.json")
                if metrics.is_file():
                    pair.append(json.loads(metrics.read_bytes()))
                    continue
                sizing = (
                    ["--grow-to", str(limit)]
                    if mode == "staged"
                    else ["--formula-units", ",".join(map(str, units))]
                )
                cmd = [
                    str(binary),
                    "--cli",
                    "crystal-search",
                    "--formula",
                    formula,
                    *sizing,
                    "--seed",
                    str(seed),
                    "--population",
                    str(plan["population"]),
                    "--max-relaxations-per-size",
                    str(plan["per_size"]),
                    "--steps",
                    "300",
                    "--model",
                    args.model,
                    "--device",
                    "gpu" if args.model == "mace-mp-0b3" else "cpu",
                    "--workers",
                    str(args.workers),
                    "--explore",
                    "--live",
                    "--out",
                    str(path),
                ]
                with path.with_suffix(".log").open("x") as log:
                    start = time.monotonic()
                    run = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=log)
                    elapsed = time.monotonic() - start
                # A search with zero retained structures still counts as a miss.
                if not (path / "result.json").exists():
                    run.check_returncode()
                row = summarize(path, elapsed)
                if run.returncode and row["distinct"]:
                    run.check_returncode()
                row.update(formula=formula, seed=seed, mode=mode, command=cmd)
                metrics.write_text(json.dumps(row, indent=2, allow_nan=False), encoding="utf-8")
                print(path.name, row["distinct"], row["evaluations"], f"{elapsed:.3f}s", flush=True)
                pair.append(row)
            for row in pair:
                if (
                    row["weights_sha256"] != pair[0]["weights_sha256"]
                    or row["model"] != args.model
                    or [s["atoms"] for s in row["stages"]] != [size * n for n in units]
                    or row["attempts"] != plan["per_size"] * len(units)
                ):
                    raise ValueError(f"Inconsistent pair for {formula} seed {seed}")


if __name__ == "__main__":
    main()
