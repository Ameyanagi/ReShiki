# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Score a frozen ReShiki search against a separate, local MP snapshot."""

import argparse
import hashlib
import json
import math
from collections import defaultdict
from importlib.metadata import version
from pathlib import Path

from pymatgen.analysis.phase_diagram import PDEntry, PhaseDiagram  # ty: ignore[import-not-found]
from pymatgen.core import Composition, Structure  # ty: ignore[import-not-found]
from pymatgen.core.structure_matcher import (  # ty: ignore[import-not-found]
    ElementComparator,
    StructureMatcher,
)

TOLERANCES = dict(
    ltol=0.2, stol=0.3, angle_tol=5, primitive_cell=True, scale=True, attempt_supercell=True
)
CLOSE_RMS = 0.10
CLOSE_VOLUME_PERCENT = 10.0


def matcher_settings():
    return {
        **TOLERANCES,
        "comparator": "ElementComparator",
        "pymatgen_core": version("pymatgen-core"),
        "close_max_rms_normalized": CLOSE_RMS,
        "close_max_abs_volume_error_percent": CLOSE_VOLUME_PERCENT,
    }


def close_match(match):
    """Apply the secondary displacement and volume bounds to a StructureMatcher hit."""
    return bool(
        match["rms_normalized"] <= CLOSE_RMS
        and abs(match["volume_error_percent"]) <= CLOSE_VOLUME_PERCENT
    )


def check_snapshot(snapshot):
    refs = snapshot["references"]
    if snapshot["schema"] != 1 or not refs:
        raise ValueError("Expected a nonempty version 1 snapshot")
    if any(ref["thermo_type"] != snapshot["thermo_type"] for ref in refs):
        raise ValueError("Mixed MP thermo types")
    for element in snapshot["elements"]:
        if not any(set(ref["species"]) == {element} for ref in refs):
            raise ValueError(f"No eligible elemental reference for {element}")
    for key in ("material_id", "thermo_id"):
        ids = [ref[key] for ref in refs if key in ref]
        if len(ids) != len(set(ids)):
            raise ValueError(f"Duplicate MP {key}")


def geometry(row, elements):
    species = row["species"]
    if (
        not species
        or len(species) != len(row["positions_ang"])
        or not set(species) <= set(elements)
    ):
        raise ValueError("Expected one in-system element per position")
    if (
        not all(
            len(vector) == 3 and all(math.isfinite(x) for x in vector)
            for vector in row["cell_ang"] + row["positions_ang"]
        )
        or len(row["cell_ang"]) != 3
    ):
        raise ValueError("Expected finite 3D cell and position vectors")
    structure = Structure(row["cell_ang"], species, row["positions_ang"], coords_are_cartesian=True)
    if not structure.volume or not math.isfinite(row["energy_ev_per_atom"]):
        raise ValueError("Expected nonzero cell volume and finite energy")
    return structure


def score(snapshot, result, formula=None):
    elements = result["elements"]
    check_snapshot(snapshot)
    if sorted(elements) != sorted(snapshot["elements"]):
        raise ValueError("Snapshot element set does not match this run")
    planned = defaultdict(set)
    for counts in result.get("atom_counts", []):
        comp = Composition(dict(zip(elements, counts, strict=True)))
        planned[comp.reduced_formula].add(sum(counts))

    references, candidates = defaultdict(list), defaultdict(list)
    for ref in snapshot["references"]:
        structure = geometry(ref, elements)
        references[structure.composition.reduced_formula].append((ref, structure))
    for candidate in result["candidates"]:
        structure = geometry(candidate, elements)
        candidates[structure.composition.reduced_formula].append((candidate, structure))

    if result.get("variable_composition"):
        # Independently check Rust's lower envelope before comparing it with MP.
        rows = [pair for group in candidates.values() for pair in group]
        complete = all(any(set(c["species"]) == {z} for c, _ in rows) for z in elements)
        entries = [PDEntry(s.composition, c["energy_ev_per_atom"] * len(s)) for c, s in rows]
        diagram = PhaseDiagram(entries) if complete else None
        for (candidate, _), entry in zip(rows, entries, strict=True):
            for key, expected in (
                (
                    "formation_ev_per_atom",
                    diagram.get_form_energy_per_atom(entry) if diagram else None,
                ),
                ("above_hull_ev_per_atom", diagram.get_e_above_hull(entry) if diagram else None),
            ):
                actual = candidate[key]
                if (expected is None) != (actual is None) or (
                    expected is not None and not math.isclose(expected, actual, abs_tol=1e-6)
                ):
                    raise ValueError(f"Candidate {candidate['id']} has inconsistent sampled {key}")

    formulas = sorted(references.keys() | candidates.keys() | planned.keys())
    if formula:
        target = Composition(formula).reduced_formula
        if target not in references:
            raise ValueError(f"No eligible MP references for {target}")
        formulas = [target]
    matcher = StructureMatcher(comparator=ElementComparator(), **TOLERANCES)
    groups = []
    for name in formulas:
        # Each composition has its own ranking, even when the hull spans multiple systems.
        refs = sorted(references[name], key=lambda pair: pair[0]["energy_ev_per_atom"])
        ranked = sorted(candidates[name], key=lambda pair: pair[0]["energy_ev_per_atom"])
        phases, hits, close_hits = [], set(), set()
        target_energy = None
        for mp_rank, (ref, original) in enumerate(refs, 1):
            primitive_atoms = len(original.get_primitive_structure())
            possible = any(n % primitive_atoms == 0 for n in planned[name]) if planned else None
            matches = []
            for rank, (candidate, predicted) in enumerate(ranked, 1):
                if len(predicted) % primitive_atoms or not matcher.fit(original, predicted):
                    continue
                hits.add(candidate["id"])
                rms, _ = matcher.get_rms_dist(original, predicted)
                ratio = (predicted.volume / len(predicted)) / (original.volume / len(original))
                if mp_rank == 1 and not matches:
                    target_energy = candidate["energy_ev_per_atom"]
                match = {
                    "candidate_id": candidate["id"],
                    "rank": rank,
                    "rms_normalized": float(rms),
                    "volume_error_percent": 100 * (ratio - 1),
                }
                match["close"] = close_match(match)
                if match["close"]:
                    close_hits.add(candidate["id"])
                # Differences are internal to each scale before comparing models.
                if target_energy is not None and mp_rank > 1:
                    model_gap = candidate["energy_ev_per_atom"] - target_energy
                    mp_gap = ref["energy_ev_per_atom"] - refs[0][0]["energy_ev_per_atom"]
                    match["gap_error_mev_per_atom"] = 1000 * (model_gap - mp_gap)
                for metric in ("formation", "above_hull"):
                    key = f"{metric}_ev_per_atom"
                    if candidate.get(key) is not None and ref.get(key) is not None:
                        match[key] = candidate[key]
                        match[f"mp_{key}"] = ref[key]
                        match[f"{metric}_error_mev_per_atom"] = 1000 * (candidate[key] - ref[key])
                matches.append(match)
            close_ranks = [m["rank"] for m in matches if m["close"]]
            phases.append(
                {
                    "material_id": ref["material_id"],
                    "mp_rank": mp_rank,
                    "primitive_atoms": primitive_atoms,
                    "representable": possible,
                    "close_rank": close_ranks[0] if close_ranks else None,
                    "close_match_count": len(close_ranks),
                    "matches": matches,
                }
            )
        target = phases[0] if phases else None
        rank = target["matches"][0]["rank"] if target and target["matches"] else None
        groups.append(
            {
                "formula": name,
                "planned_atom_counts": sorted(planned.get(name, [])),
                "candidate_count": len(ranked),
                "matched_candidates": len(hits),
                "matched_references": sum(bool(phase["matches"]) for phase in phases),
                "close_matched_candidates": len(close_hits),
                "close_matched_references": sum(p["close_rank"] is not None for p in phases),
                "target_id": target["material_id"] if target else None,
                "target_representable": target["representable"] if target else None,
                "target_rank": rank,
                "close_target_rank": target["close_rank"] if target else None,
                "close_target_count": target["close_match_count"] if target else None,
                "any_rank": rank is not None if target else None,
                "top_1": rank == 1 if target else None,
                "top_5": rank is not None and rank <= 5 if target else None,
                "references": phases,
            }
        )
    return {
        "model": result["model"],
        "source": snapshot["provenance"]["source"],
        "database_version": snapshot["provenance"]["database_version"],
        "thermo_type": snapshot["thermo_type"],
        "matcher": matcher_settings(),
        "compositions": groups,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("result", type=Path)
    parser.add_argument("--formula", help="limit the report to this one reduced composition")
    parser.add_argument("--out", type=Path, help="write a new JSON report instead of stdout")
    args = parser.parse_args()
    snapshot, result = args.snapshot.read_bytes(), args.result.read_bytes()
    report = score(json.loads(snapshot), json.loads(result), args.formula)
    report["snapshot_sha256"] = hashlib.sha256(snapshot).hexdigest()
    report["result_sha256"] = hashlib.sha256(result).hexdigest()
    data = json.dumps(report, indent=2, allow_nan=False)
    if args.out:
        with args.out.open("x", encoding="utf-8") as output:
            print(data, file=output)
    else:
        print(data)


if __name__ == "__main__":
    main()
