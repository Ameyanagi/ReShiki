# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare two ReShiki executables on a single blind generation per system and seed."""

import argparse
import hashlib
import json
import math
import subprocess
import time
from pathlib import Path

MODELS = ("mace-mp-0b3", "orb-v3-conservative-20-omat", "pet-oam-l")
# Separate invocations prevent larger cells from inheriting relaxed structures.
CELLS = (
    ("AuPdO2", 1),
    ("AuPdO2", 2),
    ("Au2PdO4", 1),
    ("Cu", 4),
    ("Si", 8),
    ("Si", 16),
    ("NaCl", 2),
    ("TiO2", 2),
)


def summarize(directory, wall_seconds):
    report = json.loads((directory / "result.json").read_bytes())
    trials = [json.loads(line) for line in (directory / "attempts.jsonl").read_bytes().splitlines()]
    options = report["options"]
    if (
        len(trials) != options["population"]
        or len(trials) != report["attempts"]
        or any(t["generation"] or t["parents"] for t in trials)
        or sum(t["evaluations"] for t in trials) != report["evaluations"]
    ):
        raise ValueError(f"Incomplete or unpaired generation in {directory}")
    # A duplicate is still a successful relaxation, and a failed trial still costs calls.
    energies = []
    for trial in trials:
        if trial["status"] in ("converged", "duplicate"):
            if not (
                trial["stop"] == "converged"
                and trial["fmax_ev_per_ang"] <= 0.05
                and trial["stress_max_gpa"] <= 0.1
                and math.isfinite(trial["energy_ev_per_atom"])
            ):
                raise ValueError(f"Invalid convergence in {directory}, attempt {trial['id']}")
            energies.append(trial["energy_ev_per_atom"])
        else:
            energies.append(None)
    valid = [e for e in energies if e is not None]
    summary = dict(
        wall_seconds=wall_seconds,
        evaluations=report["evaluations"],
        converged=len(valid),
        distinct=len(report["candidates"]),
        best_ev_per_atom=min(valid, default=None),
    )
    signature = {
        "model": report["model"],
        "weights_sha256": report["weights_sha256"],
        "options": options,
        "proposals": [
            (t["id"], t["numbers"], t["operator"], t.get("requested_space_group")) for t in trials
        ],
    }
    return signature, summary, energies


def compare(before, after):
    signature, old, initial = before
    other, new, final = after
    if not signature["weights_sha256"] or signature != other:
        raise ValueError("Model, weights, options or initial proposal sequence changed")
    differences = [
        1000 * (b - a)
        for a, b in zip(initial, final, strict=True)
        if a is not None and b is not None
    ]
    return dict(
        model=signature["model"],
        weights_sha256=signature["weights_sha256"],
        workers=signature["options"]["workers"],
        before=old,
        after=new,
        # ΔE is per start, within one model and composition, in meV per atom.
        lower=sum(x < -1 for x in differences),
        tied=sum(abs(x) <= 1 for x in differences),
        higher=sum(x > 1 for x in differences),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="New directory for all raw results")
    parser.add_argument("--model", choices=MODELS, action="append", help="Repeat to select models")
    parser.add_argument("--seeds", type=int, nargs="+", default=[107011])
    parser.add_argument("--starts", type=int, default=24, help="Population per seed and cell")
    parser.add_argument("--steps", type=int, default=120)
    parser.add_argument("--device", choices=("gpu", "cpu"), default="gpu")
    args = parser.parse_args()
    models = args.model or MODELS
    if len(set(args.seeds)) != len(args.seeds) or len(set(models)) != len(models):
        parser.error("Each seed and each model must be unique")
    if not 2 <= args.starts <= 256 or not 1 <= args.steps <= 2000:
        parser.error("Use 2–256 starts and 1–2000 relaxation steps")
    if args.device == "cpu" and "mace-mp-0b3" in models:
        parser.error("MACE requires Metal. Select PET or Orb for CPU runs.")
    executables = {"before": args.before.resolve(), "after": args.after.resolve()}
    hashes = {}
    for label, executable in executables.items():
        with executable.open("rb") as binary:
            hashes[label] = hashlib.file_digest(binary, "sha256").hexdigest()
    args.out.mkdir(parents=True)
    rows = []
    for index, seed in enumerate(args.seeds):
        for model in models:
            for case, (formula, units) in enumerate(CELLS):
                name = f"{model}-{formula}-x{units}-{seed}"
                pair = {}
                # Alternate which executable gets the first launch for each matched pair.
                order = (
                    list(executables) if (index + case) % 2 == 0 else list(reversed(executables))
                )
                for label in order:
                    directory = args.out / name / label
                    directory.parent.mkdir(exist_ok=True)
                    command = [
                        executables[label],
                        "--cli",
                        "crystal-search",
                        "--device",
                        args.device,
                        "--model",
                        model,
                        "--formula",
                        formula,
                        "--formula-units",
                        str(units),
                        "--population",
                        str(args.starts),
                        "--max-relaxations-per-size",
                        str(args.starts),
                        "--steps",
                        str(args.steps),
                        "--seed",
                        str(seed),
                        "--space-groups",
                        "--explore",
                        "--out",
                        directory,
                    ]
                    start = time.perf_counter()
                    run = subprocess.run(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                    wall = time.perf_counter() - start
                    directory.with_suffix(".log").write_bytes(run.stderr)
                    # The CLI also exits unsuccessfully on a completed, empty search.
                    if run.returncode and b"no converged crystals" not in run.stderr:
                        raise RuntimeError(run.stderr.decode(errors="replace"))
                    pair[label] = summarize(directory, wall)
                row = compare(pair["before"], pair["after"])
                rows.append(dict(formula=formula, units=units, seed=seed, first=order[0], **row))
                print(
                    name, row["before"]["evaluations"], "→", row["after"]["evaluations"], flush=True
                )
    output = dict(
        executables_sha256=hashes,
        starts=args.starts,
        steps=args.steps,
        device=args.device,
        runs=rows,
    )
    (args.out / "summary.json").write_text(json.dumps(output, indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
