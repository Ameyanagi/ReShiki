# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = [
#   "upet==0.4.0", "metatrain==2026.5", "torch==2.8.0", "ase==3.30.0",
#   "vesin==0.6.3", "metatensor-torch==0.10.9", "metatomic-torch==0.1.21",
#   "metatomic-ase==0.1.5", "numpy==2.3.5",
# ]
# ///
"""Compare PET batches against UPETCalculator on identical periodic structures."""

import argparse
import json
import os
import statistics
import sys
import time
from contextlib import redirect_stdout
from pathlib import Path

import numpy as np
import torch  # ty: ignore[import-not-found]
from ase import Atoms  # ty: ignore[import-not-found]
from ase.build import bulk  # ty: ignore[import-not-found]
from ase.calculators.calculator import all_changes  # ty: ignore[import-not-found]
from ase.stress import voigt_6_to_full_3x3_stress  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet import PET_SHA256
from crystal_search.pet_worker import GPA, Predictor


def examples():
    # A skew cell with repeated images and a neighbor in the smooth cutoff region.
    skew = Atoms(
        "AuPdO2",
        positions=[[0, 0, 0], [2.74, 0.26, 0.04], [1.05, 1.86, 1.61], [3.8, 2.18, 2.16]],
        cell=[[5.6, 0, 0], [0.28, 4.42, 0], [0.55, 0.11, 4.88]],
        pbc=True,
    )
    silicon = bulk("Si", "diamond", a=5.43, cubic=True).repeat((2, 2, 2))
    silicon.positions[3, 1] += 0.05
    return [
        skew,
        bulk("Cu", "fcc", a=3.62),
        silicon,
        Atoms("O2", positions=[[0, 0, 0], [1.235, 0, 0]], cell=[7.1, 7.2, 7.3], pbc=True),
        skew.repeat((2, 1, 2)),
    ]


def frame(a):
    return {
        "species": a.get_chemical_symbols(),
        "positions_ang": a.positions.tolist(),
        "cell_ang": a.cell.tolist(),
    }


def derivatives(model):
    sample = examples()[0]
    point = model.evaluate([frame(sample)])[0]
    # Fixed Cartesian displacement and simultaneous affine shear of atoms and
    # cell. Use central differences large enough to resolve FP32 energy noise.
    displacements = []
    h = 0.001
    for sign in (1, -1):
        moved = sample.copy()
        moved.positions[1, 2] += sign * h
        shear = sample.copy()
        transform = np.eye(3)
        transform[0, 1] += sign * h
        shear.set_cell(sample.cell.array @ transform, scale_atoms=True)
        displacements.extend([frame(moved), frame(shear)])
    fp, sp, fm, sm = [r["energy_ev"] for r in model.evaluate(displacements, gradients=False)]
    errors = {
        "force_ev_per_ang": abs((fm - fp) / (2 * h) - point["forces_ev_per_ang"][1][2]),
        "shear_gpa": abs(
            (sp - sm) * GPA / (2 * h * sample.get_volume()) - point["stress_gpa"][0][1]
        ),
    }
    if not (errors["force_ev_per_ang"] < 0.01 and errors["shear_gpa"] < 0.02):
        raise ValueError(f"Finite-difference check failed {errors}")
    return errors


def benchmark(atoms, device, repeat):
    from upet.ase.calculator import UPETCalculator  # ty: ignore[import-not-found]

    path = Path(os.environ["RESHIKI_PET_MODEL"])
    torch.set_num_threads(2)
    # Predictor checks the checkpoint digest before either loader runs.
    start = time.perf_counter()
    model = Predictor(path, device)
    load_seconds = time.perf_counter() - start
    start = time.perf_counter()
    official = UPETCalculator(
        checkpoint_path=path, device="cpu", dtype=torch.float32, non_conservative=False
    )
    official_load = time.perf_counter() - start
    frames = [frame(a) for a in atoms]

    def direct(gradients):
        props = ["energy", "forces", "stress"] if gradients else ["energy"]
        out = []
        for a in atoms:
            official.calculate(a, system_changes=all_changes, properties=props)
            row = {"energy_ev": float(official.results["energy"])}
            if gradients:
                row["forces_ev_per_ang"] = official.results["forces"]
                row["stress_gpa"] = voigt_6_to_full_3x3_stress(official.results["stress"]) * GPA
            out.append(row)
        return out

    report = {
        "weights_sha256": PET_SHA256,
        "device": device,
        "threads": 2,
        "structures": len(atoms),
        "atoms": sum(len(a) for a in atoms),
        "repeat": repeat,
        "load_seconds": load_seconds,
        "ase_load_seconds": official_load,
    }
    for gradients in (False, True):
        tag = "energy_forces_stress" if gradients else "energy"
        times = {"ase_cpu": [], "batch": []}
        errors = {"ev_per_atom": 0.0, "ev_per_ang": 0.0, "gpa": 0.0}
        for trial in range(repeat + 1):
            results = {}
            for name in ["ase_cpu", "batch"] if trial % 2 == 0 else ["batch", "ase_cpu"]:
                start = time.perf_counter()
                results[name] = (
                    direct(gradients) if name == "ase_cpu" else model.evaluate(frames, gradients)
                )
                times[name].append(time.perf_counter() - start)
            for a, x, y in zip(atoms, results["ase_cpu"], results["batch"], strict=True):
                diff = {"ev_per_atom": abs(x["energy_ev"] - y["energy_ev"]) / len(a)}
                if gradients:
                    for metric, key in [("ev_per_ang", "forces_ev_per_ang"), ("gpa", "stress_gpa")]:
                        diff[metric] = float(np.max(np.abs(x[key] - y[key])))
                if not all(np.isfinite(v) for v in diff.values()):
                    raise ValueError("Nonfinite PET result")
                for key, val in diff.items():
                    errors[key] = max(errors[key], val)
            print(tag, trial, "done", file=sys.stderr, flush=True)
        if errors["ev_per_atom"] > 1e-5 or errors["ev_per_ang"] > 1e-4 or errors["gpa"] > 0.002:
            raise ValueError(f"PET parity check failed {errors}")
        report[tag] = {
            "first_pass_seconds": {k: v[0] for k, v in times.items()},
            "warm_seconds": {k: v[1:] for k, v in times.items()},
            "median_ms_per_structure": {
                k: statistics.median(v[1:]) * 1000 / len(atoms) for k, v in times.items()
            },
            "max_absolute_error": errors if gradients else {"ev_per_atom": errors["ev_per_atom"]},
        }
    report["finite_differences"] = derivatives(model)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "files",
        nargs="*",
        type=Path,
        help="Native results or reference snapshots. Defaults to five test cells",
    )
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--device", choices=["cpu", "mps"], default="cpu")
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("Use at least one timed repeat")
    atoms = []
    for path in args.files:
        data = json.loads(path.read_bytes())
        rows = data["candidates"] if "candidates" in data else data["references"]
        atoms.extend(
            Atoms(r["species"], positions=r["positions_ang"], cell=r["cell_ang"], pbc=True)
            for r in rows
        )
    if args.files and not atoms:
        parser.error("No structures to compare")
    # The optional Warp runtime prints its device banner on first use.
    with redirect_stdout(sys.stderr):
        report = benchmark(atoms or examples(), args.device, args.repeat)
    print(json.dumps(report, allow_nan=False, indent=2))


if __name__ == "__main__":
    main()
