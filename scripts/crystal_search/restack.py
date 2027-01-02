# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0", "ase==3.30.0"]
# ///
"""Generate doubled and intergrown cells from independently discovered crystal candidates."""

import argparse
import hashlib
import json
import sys
import time
from itertools import combinations, zip_longest
from pathlib import Path

import numpy as np
from ase.data import covalent_radii  # ty: ignore[import-not-found]
from pymatgen.core import Composition, Structure  # ty: ignore[import-not-found]
from pymatgen.core.structure_matcher import StructureMatcher  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet_search import _valid
from crystal_search.refine import relax_selected
from crystal_search.validate import geometry


def layer(identifier, structure):
    """Use the widest face spacing of the reduced cell as the repeat direction."""
    s = structure.get_reduced_structure()
    cell = s.lattice.matrix
    axis = np.argmin(np.linalg.norm(np.linalg.inv(cell), axis=0))
    a, b, c = np.roll(cell, 2 - axis, axis=0)
    if np.linalg.norm(a) > np.linalg.norm(b):
        a, b = b, a
    if a @ b < 0:
        b = -b
    normal = np.cross(a, b)
    normal /= np.linalg.norm(normal)
    if c @ normal < 0:
        c = -c
    plane = np.array([a, b])
    # Separate in-plane registry from repeat height. Making the third
    # vector orthogonal too early loses rhombohedral stacking information.
    return dict(
        id=identifier,
        species=list(s.species),
        metric=plane @ plane.T,
        offset=c @ np.linalg.pinv(plane),
        height=c @ normal,
        frac=s.cart_coords @ np.linalg.inv(np.array([a, b, c])),
    )


def stacks(first, second):
    """Join two repeats across like atoms, allowing opposite layer orientations."""
    same = first is second
    metric = (first["metric"] + second["metric"]) / 2
    xy = np.zeros((2, 3))
    xy[:, :2] = np.linalg.cholesky(metric)
    a, b = xy
    species = first["species"] + second["species"]
    radii = covalent_radii[[el.Z for el in species]]
    c1 = first["offset"] @ xy + [0, 0, first["height"]]
    # A half-turn about the layer normal is a symmetry of any 2D Bravais
    # lattice. Also try two in-plane translations of the second repeat.
    if same:
        moves = [
            ("turn", -1, 1, np.zeros(3)),
            ("shift", -1, 1, (a - b) / 3),
            ("slide", -1, 1, a / 2),
        ]
    else:
        moves = [("join", sign, flip, np.zeros(3)) for sign in (1, -1) for flip in (1, -1)]
    for i, left in enumerate(first["species"]):
        p = (first["frac"] - first["frac"][i] + 1e-4) % 1 - 1e-4
        bottom = p[:, :2] @ xy + p[:, 2:] * c1
        for j, right in enumerate(second["species"]):
            if left != right or (same and i != j):
                continue
            diff = second["frac"] - second["frac"][j]
            for move, sign, flip, shift in moves:
                c2 = sign * flip * second["offset"] @ xy + [0, 0, second["height"]]
                cell = np.vstack([a, b, c1 + c2])
                z = (flip * diff[:, 2:] + 1e-4) % 1 - 1e-4
                top = sign * diff[:, :2] @ xy + z * c2 + c1 + shift
                structure = Structure(
                    cell,
                    species,
                    np.vstack([bottom, top]),
                    coords_are_cartesian=True,
                    to_unit_cell=True,
                )
                if _valid(cell, structure.cart_coords, radii):
                    yield (
                        structure,
                        dict(
                            parents=[first["id"], second["id"]],
                            anchors=[i, j],
                            move=move,
                            in_plane_sign=sign,
                            normal_sign=flip,
                        ),
                    )


def propose(source, formula, top, limit, max_atoms, mode):
    if not (1 <= top <= 16 and 1 <= limit <= 1000 and 2 <= max_atoms <= 256):
        raise ValueError("Choose 1–16 parents, 1–1000 proposals and 2–256 atoms")
    name = Composition(formula).reduced_formula
    candidates = source["candidates"]
    if len({str(c["id"]) for c in candidates}) != len(candidates):
        raise ValueError("Expected unique parent IDs")
    parents = []
    for row in sorted(candidates, key=lambda c: c["energy_ev_per_atom"]):
        if len(row["species"]) >= max_atoms or row.get("family_representative") is False:
            continue
        structure = geometry(row, source["elements"])
        if structure.composition.reduced_formula != name:
            continue
        parents.append(layer(row["id"], structure))
        if len(parents) == top:
            break
    pairs = []
    if mode in ("turn", "both"):
        pairs.extend((p, p) for p in parents)
    if mode in ("join", "both"):
        pairs.extend(combinations(parents, 2))
    streams = [stacks(a, b) for a, b in pairs if len(a["species"]) + len(b["species"]) <= max_atoms]
    # Distribute the budget across parent pairs. Only remove near-identical
    # starts, leaving distorted and symmetry-broken variants for relaxation.
    matcher = StructureMatcher(
        ltol=0.002, stol=0.005, angle_tol=0.2, scale=False, primitive_cell=False
    )
    chosen, seen = [], []
    for group in zip_longest(*streams):
        for item in group:
            if item is None:
                continue
            s, provenance = item
            if any(
                len(s) == len(other) and matcher.fit(s, other, skip_structure_reduction=True)
                for other in seen
            ):
                continue
            seen.append(s)
            ids = ", ".join(f"#{n}" for n in provenance["parents"])
            chosen.append(
                dict(
                    id=len(chosen) + 1,
                    label=f"{provenance['move']} · {ids}",
                    stack=provenance,
                    species=[el.symbol for el in s.species],
                    cell_ang=s.lattice.matrix.tolist(),
                    positions_ang=s.cart_coords.tolist(),
                )
            )
            if len(chosen) == limit:
                return chosen
    if not chosen:
        raise ValueError(
            "No compatible layers. Check the formula, parent count, mode and atom limit"
        )
    return chosen


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("result", type=Path)
    parser.add_argument("--formula", required=True, help="One ratio present in the input")
    parser.add_argument("--top", type=int, default=4, help="Maximum number of parent cells")
    parser.add_argument("--limit", type=int, default=48, help="Maximum number of new relaxations")
    parser.add_argument("--max-atoms", type=int, default=64)
    parser.add_argument("--mode", choices=["turn", "join", "both"], default="both")
    parser.add_argument("--steps", type=int, default=150)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.out.exists() or not 1 <= args.steps <= 2000:
        parser.error("Choose a new output file and 1–2000 steps")
    start = time.perf_counter()
    data = args.result.read_bytes()
    source = json.loads(data)
    options = {k: v for k, v in vars(args).items() if k not in ("out", "result")}
    try:
        chosen = propose(source, args.formula, args.top, args.limit, args.max_atoms, args.mode)
        print(f"Relaxing {len(chosen)} independent layer proposals", file=sys.stderr)
        report = relax_selected(
            chosen,
            dict(source, variable_composition=False),
            hashlib.sha256(data).hexdigest(),
            start,
            steps=args.steps,
            regroup=True,
            options=dict(options, method="restack"),
        )
    except (KeyError, TypeError, ValueError) as exc:
        parser.error(str(exc))
    with args.out.open("x") as file:
        print(json.dumps(report, allow_nan=False), file=file)
    print(
        f"{len(report['candidates'])} converged cells in {len(report['families'])} final families"
    )


if __name__ == "__main__":
    main()
