# SPDX-License-Identifier: MIT OR Apache-2.0
"""Batched zero-pressure relaxation of periodic bulk cells with independent L-BFGS histories."""

from collections import deque
from math import sqrt

import numpy as np

GPA_PER_EV_ANG3 = 160.21766208


def _geometry_problem(cell, positions, volume, initial_volume):
    if not 0.5 <= volume / initial_volume <= 2:
        return "volume_limit"
    inverse = np.linalg.inv(cell)
    # ReShiki's 0.5 Å minimum face spacing also makes the overlap check exact.
    # At 0.01 Å, every fractional component must be within 0.02 of an integer.
    if np.linalg.norm(inverse, axis=0).max() > 2:
        return "cell_limit"
    i, j = np.triu_indices(len(positions), 1)
    delta = (positions[i] - positions[j]) @ inverse
    if np.any(np.linalg.norm((delta - np.rint(delta)) @ cell, axis=1) < 0.01):
        return "atom_overlap"
    return None


def _measure(species, cell, positions, volume, scale):
    geometry = dict(species=species, cell_ang=cell.tolist(), positions_ang=positions.tolist())
    point = yield geometry
    energy = float(point["energy_ev"])
    forces = np.asarray(point["forces_ev_per_ang"], dtype=float)
    stress = np.asarray(point["stress_gpa"], dtype=float)
    if forces.shape != positions.shape or stress.shape != (3, 3):
        raise ValueError("Expected one force per atom and a 3x3 stress tensor")
    if not (np.isfinite(energy) and np.isfinite(forces).all() and np.isfinite(stress).all()):
        return None

    strain_force = -volume / (GPA_PER_EV_ANG3 * scale) * stress
    force = np.concatenate((forces.ravel(), strain_force.ravel()))
    result = dict(
        geometry,
        energy_ev=energy,
        fmax_ev_per_ang=float(np.linalg.norm(forces, axis=1).max()),
        stress_max_gpa=float(np.abs(stress).max()),
    )
    return result, force


def _trajectory(row, steps):
    """Yield geometries for evaluation. Only accepted trials update this cell's history."""
    species = row["species"]
    n = len(species)
    positions = np.asarray(row["positions_ang"], dtype=float)
    cell = np.asarray(row["cell_ang"], dtype=float)
    if not n or positions.shape != (n, 3) or cell.shape != (3, 3):
        raise ValueError("Expected one Cartesian position per atom and a 3x3 cell")
    initial_volume = abs(np.linalg.det(cell))
    if not (np.isfinite(positions).all() and np.isfinite(initial_volume) and initial_volume > 0):
        raise ValueError("Expected finite positions and a nonzero cell volume")

    # Scale the strain coordinates by sqrt(N) so the extensive cell stiffness
    # in these coordinates stays comparable to an atomic stiffness as N changes.
    scale = sqrt(n)
    history = deque(maxlen=20)
    problem = _geometry_problem(cell, positions, initial_volume, initial_volume)
    if problem:
        raise ValueError(f"Invalid input geometry ({problem})")
    measured = yield from _measure(species, cell, positions, initial_volume, scale)
    if measured is None:
        raise ValueError("Nonfinite energy, forces or stress for input geometry")
    current, force = measured
    accepted = 0
    evaluations = 1
    while True:
        if current["fmax_ev_per_ang"] <= 0.05 and current["stress_max_gpa"] <= 0.1:
            stop = "converged"
            break
        if accepted >= steps:
            stop = "step_limit"
            break

        # L-BFGS two-loop recursion on the generalized force.
        direction = force.copy()
        alphas = []
        for s, y, sy in reversed(history):
            a = (s @ direction) / sy
            alphas.append(a)
            direction -= a * y
        if history:
            _, y, sy = history[-1]
            direction *= sy / (y @ y)
        else:
            direction /= 70
        for (s, y, sy), a in zip(history, reversed(alphas), strict=True):
            direction += (a - (y @ direction) / sy) * s

        atoms = direction[:-9].reshape(n, 3)
        strain = direction[-9:] / scale
        displacement = direction / max(
            1, np.linalg.norm(atoms, axis=1).max() / 0.2, np.abs(strain).max() / 0.025
        )

        for attempt in range(13):
            if attempt:
                displacement *= 0.5
            # Move the atoms non-affinely, then deform them with the lattice rows.
            deformation = np.eye(3) + displacement[-9:].reshape(3, 3) / scale
            trial_cell = cell @ deformation
            trial_positions = (positions + displacement[:-9].reshape(n, 3)) @ deformation
            volume = abs(np.linalg.det(trial_cell))
            problem = _geometry_problem(trial_cell, trial_positions, volume, initial_volume)
            if problem:
                stop = problem
                continue
            measured = yield from _measure(species, trial_cell, trial_positions, volume, scale)
            evaluations += 1
            if measured is None:
                stop = "nonfinite"
                continue
            trial, trial_force = measured
            # Allow for float32 energy noise near a stationary point.
            if trial["energy_ev"] > current["energy_ev"] + 2e-6 * n:
                stop = "rejected_steps"
                continue
            y = force - trial_force
            curvature = y @ displacement
            if curvature > 0:
                history.append((displacement, y, curvature))
            else:
                history.clear()
            current, force = trial, trial_force
            cell, positions = trial_cell, trial_positions
            accepted += 1
            break
        else:
            break

    return dict(
        current, steps=accepted, evaluations=evaluations, stop=stop, converged=stop == "converged"
    )


def relax(rows, evaluate, steps):
    """Evaluate one trial per active system per batch, preserving input order.

    The step limit counts accepted displacements. Evaluations include the
    initial point and any rejected trials submitted to the model.
    """
    if steps < 0:
        raise ValueError("Expected a nonnegative step limit")
    trajectories = [_trajectory(row, steps) for row in rows]
    pending = {index: next(run) for index, run in enumerate(trajectories)}
    results = [None] * len(trajectories)
    while pending:
        points = evaluate(list(pending.values()))
        active = {}
        for index, point in zip(pending, points, strict=True):
            try:
                active[index] = trajectories[index].send(point)
            except StopIteration as done:
                results[index] = done.value
        pending = active
    return results
