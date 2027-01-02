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

from crystal_search.validate import check_snapshot, geometry

MODEL = "orb-v3-conservative-20-omat"


def fixed_energies(executable, structures):
    energies, metadata, backends = [], {}, set()
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "reference.extxyz"
        for index, structure in enumerate(structures, 1):
            lattice = " ".join(map(str, structure.lattice.matrix.flat))
            with path.open("w", encoding="utf-8") as file:
                print(len(structure), file=file)
                print(f'Lattice="{lattice}" pbc="T T T" Properties=species:S:1:pos:R:3', file=file)
                for site in structure:
                    print(site.specie.symbol, *site.coords, file=file)
            command = [
                executable,
                "--cli",
                "simulate",
                str(path),
                "--task",
                "energy",
                "--device",
                "cpu",
                "--model",
                MODEL,
            ]
            run = subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True)
            data = json.loads(run.stdout)
            if (
                data["model"] != MODEL
                or data["task"] != "energy"
                or data["atoms"] != len(structure)
                or not math.isfinite(data["energy_ev"])
                or data["cell_ang"] is None
            ):
                raise ValueError(f"Invalid periodic single point for reference {index}")
            current = {key: data[key] for key in ("model", "weights_sha256", "engine")}
            if metadata and current != metadata:
                raise ValueError("Inconsistent model or engine across single points")
            metadata = current
            backends.add(data["backend"])
            energies.append(data["energy_ev"])
    return {**metadata, "backend_labels": sorted(backends)}, energies


def diagnose(snapshot, executable, max_atoms):
    refs = snapshot["references"]
    elements = snapshot["elements"]
    check_snapshot(snapshot)
    largest = max(len(ref["species"]) for ref in refs)
    if largest > max_atoms:
        raise ValueError(
            f"Largest reference has {largest} atoms. Increase --max-atoms to include all phases"
        )
    structures = [geometry(ref, elements) for ref in refs]
    for symbol in elements:
        if not any(set(ref["species"]) == {symbol} for ref in refs):
            raise ValueError(f"Missing elemental endpoint {symbol}")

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
    metadata, energies = fixed_energies(executable, structures)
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
    parser.add_argument("--reshiki", default="reshiki", help="ReShiki executable")
    parser.add_argument(
        "--max-atoms", type=int, default=64, help="abort if any cell exceeds this size"
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists():
        parser.error("choose a new output path")
    data = args.snapshot.read_bytes()
    report = diagnose(json.loads(data), args.reshiki, args.max_atoms)
    report["snapshot_sha256"] = hashlib.sha256(data).hexdigest()
    with args.out.open("x", encoding="utf-8") as output:
        print(json.dumps(report, indent=2, allow_nan=False), file=output)
    print(json.dumps(report["errors"], indent=2))


if __name__ == "__main__":
    main()
