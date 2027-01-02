# SPDX-License-Identifier: MIT OR Apache-2.0
"""Blind random packing and independent basin-hopping chains for periodic cells."""

from math import exp, gcd

import numpy as np
from ase.data import atomic_numbers, covalent_radii  # ty: ignore[import-not-found]
from ase.geometry import find_mic, minkowski_reduce  # ty: ignore[import-not-found]
from crystal_search.pet_relax import _trajectory
from crystal_search.pet_symmetry import propose as symmetry_start

CONTACT = 0.72
KT_EV_PER_ATOM = 0.05


def _valid(cell, positions, radii):
    # Guard against thin slabs and contacts with a periodic image of the same atom.
    if np.linalg.det(cell) <= 0.08 * np.linalg.norm(cell, axis=1).prod():
        return False
    if np.linalg.norm(np.linalg.inv(cell), axis=0).max() > 2:
        return False
    reduced, _ = minkowski_reduce(cell)
    if np.linalg.norm(reduced, axis=1).min() < 2 * CONTACT * radii.max():
        return False
    i, j = np.triu_indices(len(positions), 1)
    _, distances = find_mic(positions[i] - positions[j], reduced)
    return np.all(distances >= CONTACT * (radii[i] + radii[j]))


def _propose(rng, radii, parent):
    n = len(radii)
    for _ in range(24):
        if parent is None:
            operator = "random"
            # Generic lattice shapes, independent of element identity.
            family = rng.integers(6)
            if family == 0:
                cell = np.eye(3)
            elif family == 1:
                cell = np.ones((3, 3)) - np.eye(3)
            elif family == 2:
                cell = np.array(
                    [[1, 0, 0], [-0.5, np.sqrt(0.75), 0], [0, 0, rng.uniform(0.7, 1.7)]]
                )
            else:
                cell = np.diag(rng.uniform(0.75, 1.25, 3))
                cell[np.tril_indices(3, -1)] = rng.uniform(-0.5, 0.5, 3)
            volume = np.maximum((2 * radii) ** 3, 6.5).sum() * rng.uniform(0.8, 1.45)
            cell *= np.cbrt(volume / np.linalg.det(cell))
            # Place the largest atoms first, retaining the original species order.
            positions = np.zeros((n, 3))
            order = np.argsort(-radii, kind="stable")
            for k in range(1, n):
                sites = rng.random((32, 3)) @ cell
                prior = order[:k]
                delta = sites[:, None, :] - positions[prior]
                _, distances = find_mic(delta.reshape(-1, 3), cell)
                allowed = distances.reshape(-1, k) >= CONTACT * (radii[order[k]] + radii[prior])
                choices = np.flatnonzero(allowed.all(axis=1))
                if not len(choices):
                    break
                positions[order[k]] = sites[choices[0]]
            # An incomplete packing has coincident unplaced and first sites.
        else:
            cell = np.array(parent["cell_ang"])
            positions = np.array(parent["positions_ang"])
            move = rng.integers(3)
            if move == 0 and len(set(parent["species"])) > 1:
                operator = "swap"
                i = rng.integers(n)
                j = rng.choice(np.flatnonzero(np.array(parent["species"]) != parent["species"][i]))
                positions[[i, j]] = positions[[j, i]]
            elif move != 2 and n > 1:
                operator = "displacement"
                positions += rng.normal(0, rng.uniform(0.12, 0.45), positions.shape)
            else:
                operator = "strain"
                strain = rng.uniform(-0.16, 0.16, (3, 3))
                deformation = np.eye(3) + 0.5 * (strain + strain.T)
                cell = cell @ deformation
                positions = positions @ deformation
        if _valid(cell, positions, radii):
            return operator, cell, positions
    return None


def _walk(plan, group, slot, stride, journal, candidates):
    counts = plan["atom_counts"][group]
    species = [s for s, count in zip(plan["elements"], counts, strict=True) for _ in range(count)]
    numbers = [atomic_numbers[s] for s in species]
    radii = covalent_radii[numbers]
    hopping = plan["method"] == "basin-hop"
    stream = {"random": 0, "basin-hop": 1, "symmetry": 2}[plan["method"]]
    parent = None
    for index in range(slot, plan["per_size"], stride):
        # Give each attempt its own stream so neither batching nor the run
        # length of another chain perturbs the proposals or Metropolis draws.
        rng = np.random.default_rng([plan["seed"], stream, index, *counts])
        record = dict(
            id=group * plan["per_size"] + index + 1,
            numbers=numbers,
            method=plan["method"],
            operator="mutation" if parent else "random",
            parents=[parent["id"]] if parent else [],
            chain=group * stride + slot + 1 if hopping else None,
            generation=index // plan["population"],
            status="generation_failed",
            stop="packing_failed",
            evaluations=0,
            steps=0,
            accepted=False,
            duplicate_of=None,
        )
        journal.append(record)
        proposal = None
        if plan["method"] == "symmetry":
            proposal = symmetry_start(rng, counts, radii, _valid, record)
        if proposal is None:
            proposal = _propose(rng, radii, parent)
        if proposal is None:
            continue
        operator, cell, positions = proposal
        record["operator"] = operator
        row = dict(species=species, cell_ang=cell.tolist(), positions_ang=positions.tolist())
        try:
            result = yield from _trajectory(row, plan["steps"])
        except ValueError as error:
            # An invalid first evaluation has no accepted point to fall back to.
            # Exceptions from the batch evaluator itself propagate to the worker.
            record.update(status="evaluation_failed", stop=str(error), evaluations=1)
            continue
        final_cell = np.array(result["cell_ang"])
        energy = result["energy_ev"] / len(species)
        record.update(
            evaluations=result["evaluations"],
            steps=result["steps"],
            stop=result["stop"],
            energy_ev_per_atom=energy,
            fmax_ev_per_ang=result["fmax_ev_per_ang"],
            stress_max_gpa=result["stress_max_gpa"],
            volume_ratio=float(np.linalg.det(final_cell) / np.linalg.det(cell)),
        )
        if not result["converged"]:
            record["status"] = "unconverged"
            continue
        if not _valid(final_cell, np.array(result["positions_ang"]), radii):
            record["status"] = "invalid_geometry"
            continue
        record["status"] = "converged"
        probability = 1.0
        if parent:
            probability = exp(min(0.0, (parent["energy_ev_per_atom"] - energy) / KT_EV_PER_ATOM))
        record["accepted"] = rng.random() < probability
        if hopping:
            record["acceptance_probability"] = probability
        # Keep all valid minima for ranking. Metropolis controls the next
        # parent only, so a rejected uphill minimum is still inspectable.
        candidate = dict(result, **record)
        candidates.append(candidate)
        if hopping and record["accepted"]:
            parent = candidate


def search(plan, evaluate):
    """Quench fresh packings or walk independent basins for each count vector."""
    method = plan["method"]
    if method not in ("random", "basin-hop", "symmetry"):
        raise ValueError("Expected random, symmetry or basin-hop")
    elements, groups = plan["elements"], plan["atom_counts"]
    budget, population = plan["per_size"], plan["population"]
    if min(population, budget) < 1 or plan["steps"] < 0:
        raise ValueError("Invalid search budget")
    if not groups or any(len(c) != len(elements) or min(c) < 0 or sum(c) == 0 for c in groups):
        raise ValueError("Expected a nonempty composition for each count vector")
    formulas = {tuple(n // gcd(*counts) for n in counts) for counts in groups}
    journal, candidates, warnings = [], [], []
    stride = min(population, budget) if method == "basin-hop" else budget
    if method == "basin-hop" and stride == budget:
        warnings.append(
            "The budget only covers initial packings. Increase per_size to attempt hops."
        )
    walks = (
        _walk(plan, group, slot, stride, journal, candidates)
        for slot in range(stride)
        for group in range(len(groups))
    )
    # Refill as soon as a walk ends, without waiting for slower relaxations.
    active = {}
    while True:
        while len(active) < 48 and (walk := next(walks, None)) is not None:
            row = next(walk, None)
            if row is not None:
                active[walk] = row
        if not active:
            break
        points = evaluate(list(active.values()))
        pending = {}
        for walk, point in zip(active, points, strict=True):
            try:
                pending[walk] = walk.send(point)
            except StopIteration:
                pass
        active = pending
    journal.sort(key=lambda entry: entry["id"])
    candidates.sort(key=lambda entry: entry["id"])
    if method == "symmetry":
        fallbacks = sum(row["operator"] == "random" for row in journal)
        if fallbacks:
            warnings.append(f"{fallbacks} symmetry attempts fell back to random packing.")
    failed = sum(row["status"] == "evaluation_failed" for row in journal)
    if failed:
        warnings.append(f"{failed} initial evaluations failed. See the journal for details.")
    return dict(
        elements=elements,
        atom_counts=groups,
        variable_composition=len(formulas) > 1,
        attempts=len(journal),
        evaluations=sum(row["evaluations"] for row in journal),
        candidates=candidates,
        journal=journal,
        warnings=warnings,
        kt_ev_per_atom=KT_EV_PER_ATOM if method == "basin-hop" else None,
    )
