# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare geometry coverage across independent crystal generators and MLIPs."""

import hashlib
import json
import re
from collections import Counter, defaultdict
from importlib.metadata import version
from itertools import combinations

from crystal_search.pool import MATCH, SYMPREC
from crystal_search.validate import geometry
from pymatgen.core import Element  # ty: ignore[import-not-found]
from pymatgen.core.structure_matcher import (  # ty: ignore[import-not-found]
    ElementComparator,
    StructureMatcher,
)


def coverage(sources):
    """Choose one submitted geometry per family, without ranking across energy scales."""
    if not sources:
        raise ValueError("Expected at least one crystal search")
    summaries, candidates = [], []
    for index, source in enumerate(sources):
        model, weights = source["model"], source["weights_sha256"]
        if not isinstance(model, str) or not model.strip():
            raise ValueError(f"Source {index} needs a model ID")
        if not isinstance(weights, str) or not re.fullmatch("[0-9a-fA-F]{64}", weights):
            raise ValueError(f"Source {index} needs a weights SHA-256")
        elements = source["elements"]
        if (
            not elements
            or len(set(elements)) != len(elements)
            or not all(Element.is_valid_symbol(e) for e in elements)
        ):
            raise ValueError(f"Source {index} needs distinct element symbols")
        seen = set()
        for row in source["candidates"]:
            identifier = row["id"]
            if type(identifier) not in (int, str) or identifier == "":
                raise ValueError(f"Invalid candidate ID in source {index}")
            if identifier in seen:
                raise ValueError(f"Duplicate candidate ID in source {index}")
            seen.add(identifier)
            structure = geometry(row, elements)
            if "numbers" in row and row["numbers"] != list(structure.atomic_numbers):
                raise ValueError(
                    f"Candidate {identifier} in source {index} has inconsistent species"
                )

            # Prefer inexpensive small cells. Break ties by geometry before provenance
            # so neither a generator's ordering nor its energies privilege a phase.
            payload = [row["cell_ang"], row["species"], row["positions_ang"]]
            digest = hashlib.sha256(json.dumps(payload, separators=(",", ":")).encode()).digest()
            formula = structure.composition.reduced_formula
            key = (formula, len(structure), digest, model, weights, json.dumps(identifier), index)
            candidates.append((key, structure, {"source_index": index, "candidate_id": identifier}))
        summaries.append(
            {
                "source_index": index,
                "model": model,
                "weights_sha256": weights,
                "elements": elements,
                "candidate_count": len(seen),
                **{k: source[k] for k in ("attempts", "evaluations", "elapsed_seconds")},
            }
        )

    matcher = StructureMatcher(comparator=ElementComparator(), **MATCH)
    representatives = defaultdict(list)
    families: list[dict] = []
    owned = [set() for _ in sources]
    comparisons = 0
    # A tolerance match is non-transitive. Require every member to match its
    # representative directly, even when an intermediate geometry bridges two groups.
    for key, structure, member in sorted(candidates, key=lambda item: item[0]):
        formula = key[0]
        primitive = structure.get_reduced_structure().get_primitive_structure(tolerance=SYMPREC)
        volume = structure.volume / len(structure)
        reps = representatives[formula]
        # Volume orders the search only. Never truncate the list of possible matches.
        for _, family_id, other in sorted(reps, key=lambda rep: (abs(rep[0] - volume), rep[1])):
            if max(len(primitive), len(other)) % min(len(primitive), len(other)):
                continue
            comparisons += 1
            if matcher.fit(other, primitive, skip_structure_reduction=True):
                break
        else:
            family_id = len(families) + 1
            reps.append((volume, family_id, primitive))
            families.append(
                {
                    "id": family_id,
                    "formula": formula,
                    "representative": member.copy(),
                    "members": [],
                }
            )
        families[family_id - 1]["members"].append(member)
        owned[member["source_index"]].add(family_id)

    support = Counter(fid for ids in owned for fid in ids)
    for summary, ids in zip(summaries, owned, strict=True):
        unique = sum(support[fid] == 1 for fid in ids)
        summary.update(
            family_count=len(ids), unique_families=unique, shared_families=len(ids) - unique
        )
    pairwise = []
    for i, j in combinations(range(len(sources)), 2):
        shared = len(owned[i] & owned[j])
        union = len(owned[i]) + len(owned[j]) - shared
        pairwise.append(
            {
                "source_indices": [i, j],
                "shared_families": shared,
                "union_families": union,
                "jaccard": shared / union if union else None,
            }
        )
    unique = sum(count == 1 for count in support.values())
    return {
        "sources": summaries,
        "candidate_count": len(candidates),
        "family_count": len(families),
        "unique_families": unique,
        "shared_families": len(families) - unique,
        "pairwise": pairwise,
        "families": families,
        "matcher": {
            **MATCH,
            "comparator": "ElementComparator",
            "primitive_tolerance_ang": SYMPREC,
            "pymatgen_core": version("pymatgen-core"),
            "comparisons": comparisons,
            "max_comparisons": None,
            "representative_order": "atom count, geometry SHA-256, model, weights, ID, source index",
            "assignment": "First matching representative by nearest volume per atom, then family ID.",
        },
        "notes": [
            "Matches depend on tolerances and representative choice. Matching is non-transitive.",
            "Unique means observed in one submitted source only. This does not establish novelty.",
        ],
    }
