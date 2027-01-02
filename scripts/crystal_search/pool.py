# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0"]
# ///
"""Combine independent crystal searches and group their minima without reevaluating them."""

import argparse
import hashlib
import json
import re
import sys
from bisect import bisect_left, insort
from collections import defaultdict
from importlib.metadata import version
from pathlib import Path

from pymatgen.analysis.phase_diagram import PDEntry, PhaseDiagram  # ty: ignore[import-not-found]
from pymatgen.core import Composition, Element  # ty: ignore[import-not-found]
from pymatgen.core.structure_matcher import (  # ty: ignore[import-not-found]
    ElementComparator,
    StructureMatcher,
)
from pymatgen.symmetry.analyzer import SymmetryUndeterminedError  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.validate import geometry

MATCH = dict(ltol=0.08, stol=0.12, angle_tol=3, scale=False, attempt_supercell=True)
SYMPREC = 0.1
MAX_COMPARISONS = 24


def sampled_hull(elements, candidates, structures, warnings):
    """Recompute all energies from a single model, choosing the best pure phases."""
    endpoints = {}
    for row in sorted(candidates, key=lambda c: c["energy_ev_per_atom"]):
        if len(set(row["species"])) == 1:
            endpoints.setdefault(row["species"][0], row["id"])
    missing = [e for e in elements if e not in endpoints]
    if missing:
        warnings.append(
            f"Missing elemental references for {', '.join(missing)}. Sampled hull unavailable."
        )
        return None
    entries = [
        PDEntry(s.composition, c["energy_ev_per_atom"] * len(s))
        for s, c in zip(structures, candidates, strict=True)
    ]
    diagram = PhaseDiagram(entries)
    for entry, row in zip(entries, candidates, strict=True):
        row["formation_ev_per_atom"] = diagram.get_form_energy_per_atom(entry)
        row["above_hull_ev_per_atom"] = max(0.0, diagram.get_e_above_hull(entry))
    warnings.append(
        "The sampled hull only includes phases found in these runs. "
        "Missing competitors can change stability."
    )
    return [endpoints[e] for e in elements]


def pool(paths):
    sources, candidates, structures, warnings = [], [], [], []
    digests = set()
    for index, path in enumerate(paths):
        data = path.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        run = json.loads(data)
        if not isinstance(run["model"], str) or not run["model"].strip():
            raise ValueError(f"{path} has no model ID")
        if not re.fullmatch("[0-9a-fA-F]{64}", run["weights_sha256"] or ""):
            raise ValueError(f"{path} needs a weights SHA-256")
        if sources and any(run[k] != sources[0][k] for k in ("model", "weights_sha256")):
            raise ValueError(f"{path} has a different model or weights")
        elements = run["elements"]
        if (
            not elements
            or len(set(elements)) != len(elements)
            or not all(Element.is_valid_symbol(e) for e in elements)
        ):
            raise ValueError(f"{path} needs distinct element symbols")
        plan = {tuple(counts) for counts in run["atom_counts"]}
        if not plan or any(
            len(counts) != len(elements)
            or any(type(n) is not int or n < 0 for n in counts)
            or not sum(counts)
            for counts in plan
        ):
            raise ValueError(f"Invalid planned atom counts in {path}")
        if digest in digests:
            warnings.append(f"Repeated input {path} increases family sizes.")
        digests.add(digest)
        rows = run.pop("candidates")
        sources.append({**run, "path": str(path), "sha256": digest, "candidate_count": len(rows)})
        seen = set()
        for row in rows:
            if row["id"] in seen:
                raise ValueError(f"Duplicate candidate ID in {path}")
            seen.add(row["id"])
            structure = geometry(row, elements)
            if tuple(row["species"].count(e) for e in elements) not in plan:
                raise ValueError(f"Candidate {row['id']} in {path} was not in the plan")
            if "numbers" in row and row["numbers"] != list(structure.atomic_numbers):
                raise ValueError(f"Candidate {row['id']} in {path} has inconsistent species")
            candidates.append(
                {
                    **row,
                    "id": len(candidates) + 1,
                    "source_index": index,
                    "source_candidate_id": row["id"],
                    "source_sha256": digest,
                    "formation_ev_per_atom": None,
                    "above_hull_ev_per_atom": None,
                }
            )
            structures.append(structure)

    # Keep the widest run's element order and append any additional elements.
    elements = list(
        dict.fromkeys(
            e for run in sorted(sources, key=lambda r: -len(r["elements"])) for e in run["elements"]
        )
    )
    plans = set()
    for run in sources:
        for counts in run["atom_counts"]:
            by_element = dict(zip(run["elements"], counts, strict=True))
            plans.add(tuple(by_element.get(e, 0) for e in elements))
    plans = sorted(plans, key=lambda counts: (sum(counts), counts))
    formulas = {
        Composition(dict(zip(elements, counts, strict=True))).reduced_formula for counts in plans
    }
    variable = len(formulas) > 1
    found = {tuple(row["species"].count(e) for e in elements) for row in candidates}
    for counts in plans:
        if counts not in found:
            warnings.append(f"No converged candidates for atom counts {list(counts)}.")

    matcher = StructureMatcher(comparator=ElementComparator(), **MATCH)
    representatives = defaultdict(list)
    families = {}
    reduced = {}
    truncated = 0
    # Representatives are the lowest-energy members by construction.
    for row in sorted(candidates, key=lambda c: c["energy_ev_per_atom"]):
        identifier = row["id"]
        structure = structures[identifier - 1]
        formula = structure.composition.reduced_formula
        try:
            row["space_group_symbol"], row["space_group_number"] = structure.get_space_group_info(
                symprec=SYMPREC, angle_tolerance=MATCH["angle_tol"]
            )
        except SymmetryUndeterminedError:
            row["space_group_symbol"] = row["space_group_number"] = None
            warnings.append(f"Could not estimate symmetry for candidate {identifier}.")

        # Reduce once per structure. Bound matcher calls even for large single-formula pools.
        primitive = structure.get_reduced_structure().get_primitive_structure(tolerance=SYMPREC)
        volume = structure.volume / len(structure)
        reps = representatives[formula]
        start = bisect_left(reps, (volume,))
        nearby = reps[max(0, start - MAX_COMPARISONS) : start + MAX_COMPARISONS]
        nearby.sort(key=lambda pair: (abs(pair[0] - volume), pair[1]))
        if len(reps) > MAX_COMPARISONS:
            truncated += 1
        for _, family_id in nearby[:MAX_COMPARISONS]:
            other = reduced[family_id]
            if max(len(primitive), len(other)) % min(len(primitive), len(other)):
                continue
            if matcher.fit(other, primitive, skip_structure_reduction=True):
                break
        else:
            family_id = identifier
            insort(reps, (volume, identifier))
            reduced[identifier] = primitive
            families[identifier] = {
                "representative_id": identifier,
                "formula": formula,
                "min_energy_ev_per_atom": row["energy_ev_per_atom"],
                "member_ids": [],
            }
        row["family_id"] = family_id
        row["family_representative"] = family_id == identifier
        families[family_id]["member_ids"].append(identifier)
    for row in candidates:
        row["family_size"] = len(families[row["family_id"]]["member_ids"])
    if truncated:
        warnings.append(
            f"Limited family matching for {truncated} candidates to the {MAX_COMPARISONS} "
            "closest volumes per atom. Some families may be split."
        )

    references = sampled_hull(elements, candidates, structures, warnings) if variable else None

    return {
        "experimental": True,
        "model": sources[0]["model"],
        "weights_sha256": sources[0]["weights_sha256"],
        "sources": sources,
        "elements": elements,
        "atom_counts": [list(counts) for counts in plans],
        "variable_composition": variable,
        "elemental_references": references,
        "warnings": warnings,
        "matcher": {
            **MATCH,
            "comparator": "ElementComparator",
            "max_comparisons": MAX_COMPARISONS,
            "symprec_ang": SYMPREC,
            "primitive_tolerance_ang": SYMPREC,
            "pymatgen_core": version("pymatgen-core"),
            "spglib": version("spglib"),
        },
        "families": list(families.values()),
        "candidates": candidates,
        **{
            k: sum(run[k] for run in sources)
            for k in ("attempts", "evaluations", "elapsed_seconds")
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", nargs="+", type=Path)
    parser.add_argument("--out", required=True, type=Path, help="new pooled JSON file")
    args = parser.parse_args()
    if args.out.exists():
        parser.error("choose a new output path")
    try:
        report = pool(args.results)
        data = json.dumps(report, indent=2, allow_nan=False)
    except (ValueError, KeyError, TypeError) as exc:
        parser.error(f"Invalid search inputs ({exc})")
    with args.out.open("x", encoding="utf-8") as output:
        print(data, file=output)
    print(f"{len(report['candidates'])} minima in {len(report['families'])} families")


if __name__ == "__main__":
    main()
