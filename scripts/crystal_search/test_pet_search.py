# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["numpy==2.3.5", "ase==3.30.0"]
# ///
"""Offline checks of blind packing, quenching and chain selection."""

import json
import sys
import unittest
from itertools import product
from pathlib import Path
from unittest.mock import patch

import numpy as np
from ase.data import covalent_radii  # ty: ignore[import-not-found]
from ase.spacegroup import Spacegroup  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet_search import search
from crystal_search.pet_symmetry import _orbits


def flat(rows):
    return [
        dict(
            energy_ev=-len(r["species"]),
            forces_ev_per_ang=[[0] * 3] * len(r["species"]),
            stress_gpa=[[0] * 3] * 3,
        )
        for r in rows
    ]


class SearchTests(unittest.TestCase):
    def setUp(self):
        self.plan = dict(
            elements=["Au", "Pd", "O"],
            atom_counts=[[1, 0, 0], [0, 0, 2], [1, 2, 1]],
            method="random",
            seed=72,
            population=2,
            per_size=6,
            steps=8,
        )

    def test_reproducible_random_periodic_packings(self):
        report = search(self.plan, flat)
        self.assertEqual(report, search(self.plan, flat))
        self.assertEqual(report, json.loads(json.dumps(report, allow_nan=False)))
        self.assertTrue(report["variable_composition"])
        self.assertEqual(report["attempts"], 18)
        self.assertEqual(report["evaluations"], 18)
        self.assertEqual(len(report["candidates"]), 18)
        # Independently enumerate images, including the same atom in adjacent cells.
        shifts = np.array(list(product(range(-2, 3), repeat=3)))
        for i, row in enumerate(report["candidates"]):
            self.assertEqual(row["id"], i + 1)
            self.assertEqual(row["operator"], "random")
            self.assertEqual(row["parents"], [])
            self.assertEqual(row["energy_ev_per_atom"], -1.0)
            counts = [row["species"].count(s) for s in report["elements"]]
            self.assertEqual(counts, report["atom_counts"][i // 6])
            cell = np.array(row["cell_ang"])
            self.assertGreater(np.linalg.det(cell), 0)
            pos = np.array(row["positions_ang"])
            for j, zj in enumerate(row["numbers"]):
                for k, zk in enumerate(row["numbers"][: j + 1]):
                    images = shifts[shifts.any(axis=1)] if k == j else shifts
                    d = np.linalg.norm(pos[j] - pos[k] + images @ cell, axis=1)
                    self.assertGreaterEqual(
                        d.min(), 0.72 * (covalent_radii[zj] + covalent_radii[zk])
                    )
        other = search(dict(self.plan, seed=71), flat)
        self.assertNotEqual(report["candidates"][0]["cell_ang"], other["candidates"][0]["cell_ang"])

    def test_metropolis_rejection_leaves_the_correct_chain_parent(self):
        plan = dict(self.plan, method="basin-hop", atom_counts=[[1, 1, 0]])
        energies = iter([[0, 0], [2, -1], [0, 0]])

        def evaluate(rows):
            points = flat(rows)
            for point, energy in zip(points, next(energies), strict=True):
                point["energy_ev"] = energy
            return points

        report = search(plan, evaluate)
        log = report["journal"]
        self.assertEqual([r["chain"] for r in log], [1, 2, 1, 2, 1, 2])
        self.assertEqual([r["parents"] for r in log], [[], [], [1], [2], [1], [4]])
        self.assertAlmostEqual(log[2]["acceptance_probability"], np.exp(-1 / 0.05), places=14)
        self.assertFalse(log[2]["accepted"])
        self.assertTrue(log[3]["accepted"])
        self.assertEqual(len(report["candidates"]), 6)

    def test_primitive_symmetry_starts_preserve_species_and_metric(self):
        plan = dict(
            self.plan, method="symmetry", atom_counts=[[1, 0, 0], [0, 2, 1], [1, 2, 1]], per_size=16
        )
        report = search(plan, flat)
        self.assertEqual(len(report["candidates"]), 48)
        groups = set()
        centerings = set()
        free = False
        for row in report["candidates"]:
            self.assertEqual(row["operator"], "symmetry")
            self.assertIsNone(row["actual_space_group"])
            self.assertEqual(row["requested_space_group"], row["symmetry_attempts"][-1])
            group = Spacegroup(row["requested_space_group"])
            groups.add(group.no)
            centerings.add(group.lattice)
            counts = report["atom_counts"][(row["id"] - 1) // 16]
            self.assertEqual([sum(m) for m in row["orbit_multiplicities"]], counts)
            self.assertEqual([row["species"].count(s) for s in report["elements"]], counts)
            # Verify in the original ASE conventional setting, including
            # translations lost on conversion to a primitive basis.
            rotations, shifts = group.get_op()
            cell = np.array(row["cell_ang"])
            conventional = np.linalg.solve(group.scaled_primitive_cell, cell)
            metric = conventional @ conventional.T
            rotated = rotations.transpose(0, 2, 1) @ metric @ rotations
            np.testing.assert_allclose(rotated - metric, 0, atol=1e-9)
            volume = np.linalg.det(cell)
            nominal = np.maximum((2 * covalent_radii[row["numbers"]]) ** 3, 6.5).sum()
            self.assertTrue(0.8 <= volume / nominal <= 1.45)
            for species in set(row["species"]):
                positions = np.array(row["positions_ang"])[np.array(row["species"]) == species]
                frac = positions @ np.linalg.inv(conventional)
                images = frac @ rotations.transpose(0, 2, 1) + shifts[:, None, :]
                delta = (images[:, :, None, :] @ conventional - positions) @ np.linalg.inv(cell)
                distances = np.linalg.norm(delta - delta.round(), axis=-1)
                self.assertLess(distances.min(axis=-1).max(), 1e-8)
                probes = 24 * positions @ np.linalg.inv(cell)
                free |= bool(np.abs(probes - probes.round()).max() > 1e-5)
        self.assertTrue(free)
        self.assertGreater(len(groups), 20)
        self.assertTrue({"P", "F", "I"}.issubset(centerings))

    def test_symmetry_fallback_records_exhausted_attempts(self):
        plan = dict(self.plan, method="symmetry", atom_counts=[[1, 0, 0]], per_size=1)
        # Every orbit in group 194 has at least two sites per primitive cell.
        with patch("crystal_search.pet_symmetry._orbits", return_value=_orbits(194)):
            report = search(plan, flat)
        (row,) = report["candidates"]
        self.assertEqual(row["operator"], "random")
        self.assertIsNone(row["requested_space_group"])
        self.assertEqual(len(set(row["symmetry_attempts"])), 20)
        self.assertTrue(report["warnings"])

    def test_adding_compositions_does_not_change_chains(self):
        plan = dict(self.plan, method="basin-hop", atom_counts=[[2, 2, 0]], per_size=11)
        first = search(plan, flat)
        both = search(dict(plan, atom_counts=[[2, 2, 0], [1, 1, 0]]), flat)
        self.assertFalse(both["variable_composition"])
        self.assertEqual(first["candidates"], both["candidates"][:11])
        self.assertEqual(both["attempts"], 22)
        operators = {r["operator"] for r in both["journal"]}
        self.assertEqual(operators, {"random", "swap", "displacement", "strain"})

    def test_bounded_batches_and_mixed_convergence(self):
        plan = dict(self.plan, atom_counts=[[1, 0, 0], [0, 0, 2]], per_size=26, steps=2)
        sizes = []

        def evaluate(rows):
            sizes.append(len(rows))
            points = flat(rows)
            for row, point in zip(rows, points, strict=True):
                if len(row["species"]) == 1:
                    point["forces_ev_per_ang"] = [[0.1, 0, 0]]
            return points

        report = search(plan, evaluate)
        self.assertEqual(sizes, [48, 28, 26, 2])
        self.assertEqual(report["evaluations"], sum(sizes))
        self.assertEqual(len(report["candidates"]), 26)
        self.assertEqual({r["stop"] for r in report["journal"][:26]}, {"step_limit"})
        self.assertEqual({r["stop"] for r in report["candidates"]}, {"converged"})

    def test_bad_first_point_and_failed_generation(self):
        def evaluate(rows):
            points = flat(rows)
            points[0]["energy_ev"] = float("nan")
            return points

        report = search(self.plan, evaluate)
        self.assertEqual(report["journal"][0]["status"], "evaluation_failed")
        self.assertEqual(report["evaluations"], 18)
        self.assertEqual(len(report["candidates"]), 17)
        json.dumps(report, allow_nan=False)
        with patch("crystal_search.pet_search._valid", return_value=False):
            report = search(dict(self.plan, atom_counts=[[1, 0, 0]], per_size=1), self.fail)
        self.assertEqual(report["attempts"], 1)
        self.assertEqual(report["journal"][0]["status"], "generation_failed")
        self.assertEqual(report["evaluations"], 0)
        self.assertEqual(report["candidates"], [])


if __name__ == "__main__":
    unittest.main()
