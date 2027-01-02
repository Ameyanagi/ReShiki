# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Measure MLIP energy errors on fixed MP structures, separately from blind search."""

import argparse
import hashlib
import json
import math
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

from pymatgen.analysis.phase_diagram import PDEntry, PhaseDiagram  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet import PET, predict
from crystal_search.validate import check_snapshot, geometry

MODEL = "orb-v3-conservative-20-omat"
MACE = "mace-mp-0b3"


def xyz_batches(structures):
    """Keep each ASCII input within both CLI limits, even for heterogeneous cells."""
    group, frames, size = [], [], 0
    for structure in structures:
        lattice = " ".join(map(str, structure.lattice.matrix.flat))
        frame = (
            f'{len(structure)}\nLattice="{lattice}" pbc="T T T" Properties=species:S:1:pos:R:3\n'
        )
        frame += "".join(
            f"{site.specie.symbol} {' '.join(map(str, site.coords))}\n" for site in structure
        )
        if group and (len(group) == 1000 or size + len(frame) > 16 * 1024 * 1024):
            yield group, "".join(frames)
            group, frames, size = [], [], 0
        group.append(structure)
        frames.append(frame)
        size += len(frame)
    if group:
        yield group, "".join(frames)


def fixed_energies(executable, structures, model=MODEL):
    if model == PET:
        rows = [
            {
                "species": [site.specie.symbol for site in s],
                "positions_ang": s.cart_coords.tolist(),
                "cell_ang": s.lattice.matrix.tolist(),
            }
            for s in structures
        ]
        metadata, predictions = predict(rows)
        return metadata, [row["energy_ev"] for row in predictions]

    energies, metadata, backends = [], {}, set()
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "reference.extxyz"
        for group, text in xyz_batches(structures):
            path.write_text(text, encoding="ascii")
            command = [
                executable,
                "--cli",
                "simulate",
                str(path),
                "--task",
                "energy",
                "--device",
                "gpu" if model == MACE else "cpu",
                "--model",
                model,
                "--batch",
            ]
            run = subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True)
            data = json.loads(run.stdout)
            if data["model"] != model or data["task"] != "energy":
                raise ValueError("Unexpected single-point model or task")
            if data.get("batch") is not True or data["frames"] != len(group):
                raise ValueError("Expected one energy result per input frame")
            results = data["results"]
            for structure, row in zip(group, results, strict=True):
                if (
                    row["atoms"] != len(structure)
                    or not math.isfinite(row["energy_ev"])
                    or row["cell_ang"] is None
                    or not all(
                        math.isclose(a, b, abs_tol=1e-9)
                        for ar, br in zip(row["cell_ang"], structure.lattice.matrix, strict=True)
                        for a, b in zip(ar, br, strict=True)
                    )
                ):
                    raise ValueError(
                        f"Invalid periodic single point for reference {len(energies) + 1}"
                    )
                energies.append(row["energy_ev"])
            current = {key: data[key] for key in ("model", "weights_sha256", "engine")}
            if metadata and current != metadata:
                raise ValueError("Inconsistent model or engine across single points")
            metadata = current
            backends.add(data["backend"])
    return {**metadata, "backend_labels": sorted(backends)}, energies


def diagnose(snapshot, executable, max_atoms, model_id=MODEL):
    refs = snapshot["references"]
    elements = snapshot["elements"]
    check_snapshot(snapshot)
    largest = max(len(ref["species"]) for ref in refs)
    if largest > max_atoms:
        raise ValueError(
            f"Largest reference has {largest} atoms. Increase --max-atoms to include all phases"
        )
    structures = [geometry(ref, elements) for ref in refs]

    def diagram(energies):
        entries = [
            PDEntry(s.composition, energy, name=ref["material_id"])
            for s, ref, energy in zip(structures, refs, energies, strict=True)
        ]
        hull = PhaseDiagram(entries)
        vertices = sorted(e.name for e in hull.stable_entries)
        values = [
            {
                "formation_ev_per_atom": hull.get_form_energy_per_atom(entry),
                "above_hull_ev_per_atom": hull.get_e_above_hull(entry),
            }
            for entry in entries
        ]
        return vertices, values

    # Detect missing competitors before launching the single points.
    totals = [ref["energy_ev_per_atom"] * len(s) for s, ref in zip(structures, refs, strict=True)]
    mp_vertices, corrected = diagram(totals)
    for ref, metrics in zip(refs, corrected, strict=True):
        for key, value in metrics.items():
            if ref[key] is None or not math.isclose(ref[key], value, abs_tol=1e-6):
                raise ValueError(
                    f"Cannot reproduce MP {key} for {ref['material_id']}. Check competing phases"
                )

    functionals = sorted({ref["functional"] for ref in refs})
    comparisons = {"corrected_mp": corrected}
    raw_vertices = None
    if len(functionals) == 1:
        raw_vertices, comparisons["uncorrected_mp"] = diagram(
            total - ref["correction_ev_per_cell"] for total, ref in zip(totals, refs, strict=True)
        )
    metadata, energies = fixed_energies(executable, structures, model_id)
    model_vertices, model = diagram(energies)
    rows = []
    for i, structure in enumerate(structures):
        row = {
            "material_id": refs[i]["material_id"],
            "formula": structure.composition.reduced_formula,
            "model_energy_ev_per_atom": energies[i] / len(structure),
            "model": model[i],
        }
        for label, records in comparisons.items():
            row[label] = dict(records[i])
            for key, value in records[i].items():
                metric = key.removesuffix("_ev_per_atom")
                row[label][f"{metric}_error_mev_per_atom"] = 1000 * (model[i][key] - value)
        rows.append(row)

    aggregates = {}
    for label in comparisons:
        summary = {}
        for metric in ("formation", "above_hull"):
            errors = [row[label][f"{metric}_error_mev_per_atom"] for row in rows]
            summary[f"{metric}_mae_mev_per_atom"] = statistics.fmean(map(abs, errors))
            summary[f"{metric}_rmse_mev_per_atom"] = math.sqrt(
                statistics.fmean(e * e for e in errors)
            )
        aggregates[label] = summary
    return {
        "experiment": "fixed_reference_single_points",
        "evaluator": metadata,
        "source": snapshot["provenance"]["source"],
        "database_version": snapshot["provenance"]["database_version"],
        "thermo_type": snapshot["thermo_type"],
        "functionals": functionals,
        "count": len(rows),
        "corrected_mp_hull_vertices": mp_vertices,
        "uncorrected_mp_hull_vertices": raw_vertices,
        "model_hull_vertices": model_vertices,
        "errors": aggregates,
        "references": rows,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("--model", choices=(MODEL, MACE, PET), default=MODEL)
    parser.add_argument("--reshiki", default="reshiki", help="ReShiki executable")
    parser.add_argument(
        "--max-atoms", type=int, default=64, help="abort if any cell exceeds this size"
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("choose a new output path")
    data = args.snapshot.read_bytes()
    report = diagnose(json.loads(data), args.reshiki, args.max_atoms, args.model)
    report["snapshot_sha256"] = hashlib.sha256(data).hexdigest()
    with args.out.open("x", encoding="utf-8") as output:
        print(json.dumps(report, indent=2, allow_nan=False), file=output)
    print(json.dumps(report["errors"], indent=2))


if __name__ == "__main__":
    main()
