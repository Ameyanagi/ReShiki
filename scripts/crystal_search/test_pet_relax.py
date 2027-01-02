# SPDX-License-Identifier: MIT OR Apache-2.0
"""Analytic cell and ion relaxation tests. No PET weights or accelerator required."""

import copy
import sys
import unittest
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.pet_relax import relax


def structure(shear=0.0, offset=0.0):
    cell = np.array([[4.0, shear, 0], [0, 4, 0], [0, 0, 4]])
    positions = np.array([[0, 0, 0], [0.5, 0.5, 0.5]]) @ cell
    positions[1, 0] += offset
    return dict(species=["Au", "Pd"], positions_ang=positions.tolist(), cell_ang=cell.tolist())


def harmonic(row):
    """Harmonic in fractional displacement and metric strain, invariant to cell rotation."""
    cell = np.array(row["cell_ang"])
    inverse = np.linalg.inv(cell)
    shift = (row["positions_ang"] @ inverse - [[0, 0, 0], [0.5, 0.5, 0.5]]) * 4
    strain = (cell @ cell.T - 16 * np.eye(3)) / 8
    energy = 6 * (shift**2).sum() + 2 * (strain**2).sum()
    forces = -48 * shift @ inverse.T
    stress = cell.T @ strain @ cell * (160.21766208 / abs(np.linalg.det(cell)))
    return dict(
        energy_ev=float(energy), forces_ev_per_ang=forces.tolist(), stress_gpa=stress.tolist()
    )


class RelaxTests(unittest.TestCase):
    def test_independent_histories_and_shear(self):
        rows = [structure(0.48, 0.27), structure(), structure(offset=-0.11), structure(-0.28)]
        original = copy.deepcopy(rows)
        batches = []

        def evaluate(batch):
            batches.append(len(batch))
            return [harmonic(row) for row in batch]

        results = relax(rows, evaluate, 30)
        self.assertEqual(rows, original)
        self.assertEqual(batches[:2], [4, 3])
        self.assertEqual(results[1]["steps"], 0)
        self.assertEqual(sum(batches), sum(result["evaluations"] for result in results))
        for row, result in zip(rows, results, strict=True):
            self.assertEqual(result, relax([row], evaluate, 30)[0])
            self.assertTrue(result["converged"])
            self.assertEqual(result["stop"], "converged")
            self.assertLessEqual(result["evaluations"], 15)
            self.assertLessEqual(result["fmax_ev_per_ang"], 0.05)
            self.assertLessEqual(result["stress_max_gpa"], 0.1)
            self.assertAlmostEqual(result["energy_ev"], harmonic(result)["energy_ev"])
            cell = np.array(result["cell_ang"])
            np.testing.assert_allclose(cell @ cell.T, 16 * np.eye(3), atol=0.025)

    def test_rejected_trials_leave_last_accepted_geometry(self):
        bad = structure(offset=0.25)
        good = structure(-0.25)
        initial = harmonic(bad)

        def evaluate(batch):
            points = []
            for row in batch:
                point = harmonic(row)
                if row["cell_ang"][0][1] == 0 and row != bad:
                    point["stress_gpa"][0][1] = float("nan")
                points.append(point)
            return points

        rejected, converged = relax([bad, good], evaluate, 20)
        self.assertEqual(rejected["stop"], "nonfinite")
        self.assertFalse(rejected["converged"])
        self.assertEqual(rejected["positions_ang"], bad["positions_ang"])
        self.assertEqual(rejected["steps"], 0)
        self.assertEqual(rejected["evaluations"], 14)
        self.assertEqual(rejected["energy_ev"], initial["energy_ev"])
        self.assertTrue(converged["converged"])

    def test_backtrack_stiff_spring(self):
        def evaluate(batch):
            points = []
            for row in batch:
                dx = row["positions_ang"][1][0] - 2.0
                points.append(
                    dict(
                        energy_ev=500 * dx**2,
                        forces_ev_per_ang=[[0, 0, 0], [-1000 * dx, 0, 0]],
                        stress_gpa=np.zeros((3, 3)).tolist(),
                    )
                )
            return points

        (result,) = relax([structure(offset=0.04)], evaluate, 10)
        self.assertTrue(result["converged"])
        self.assertGreater(result["evaluations"], result["steps"] + 1)
        self.assertLess(result["energy_ev"], 1e-8)

    def test_volume_limit_and_affine_step(self):
        for sign in [-1, 1]:
            row = structure()
            previous = np.array(row["cell_ang"])

            def evaluate(batch):
                nonlocal previous
                cell = np.array(batch[0]["cell_ang"])
                volume = np.linalg.det(cell)
                self.assertLessEqual(
                    abs(np.linalg.solve(previous, cell) - np.eye(3)).max(), 0.02501
                )
                self.assertTrue(0.5 <= volume / 64 <= 2)
                np.testing.assert_allclose(batch[0]["positions_ang"][1], [0.5] * 3 @ cell)
                previous = cell
                return [
                    dict(
                        energy_ev=sign * volume,
                        forces_ev_per_ang=np.zeros((2, 3)),
                        stress_gpa=sign * 160.21766208 * np.eye(3),
                    )
                ]

            (result,) = relax([row], evaluate, 50)
            self.assertEqual(result["stop"], "volume_limit")
            self.assertFalse(result["converged"])
            self.assertEqual(result["steps"] + 1, result["evaluations"])

    def test_overlap_screen_across_boundary_and_step_limit(self):
        row = structure()
        row["positions_ang"][1] = [3.8, 0, 0]

        def evaluate(batch):
            x = batch[0]["positions_ang"][1][0]
            self.assertLessEqual(x, 3.99)
            return [
                dict(
                    energy_ev=-20 * x,
                    forces_ev_per_ang=[[0, 0, 0], [20, 0, 0]],
                    stress_gpa=np.zeros((3, 3)),
                )
            ]

        (result,) = relax([row], evaluate, 1)
        self.assertEqual(result["stop"], "step_limit")
        self.assertAlmostEqual(result["positions_ang"][1][0], 3.9)
        self.assertEqual(result["evaluations"], 2)

    def test_empty_batch_and_zero_steps(self):
        self.assertEqual(relax([], self.fail, 5), [])
        (result,) = relax([structure(0.35)], lambda batch: list(map(harmonic, batch)), 0)
        self.assertEqual(result["stop"], "step_limit")
        self.assertEqual(result["steps"], 0)
        self.assertEqual(result["evaluations"], 1)
        self.assertFalse(result["converged"])

    def test_force_norm_and_shear_thresholds_per_system(self):
        one = dict(structure(), species=["Au"], positions_ang=[[0, 0, 0]])

        def evaluate(batch):
            return [
                dict(
                    energy_ev=0.0,
                    forces_ev_per_ang=[force] * len(row["species"]),
                    stress_gpa=[[0, shear, 0], [shear, 0, 0], [0, 0, 0]],
                )
                for row, force, shear in zip(
                    batch,
                    [[0.03, 0.04, 0], [0.04, 0.04, 0], [0, 0, 0]],
                    [-0.1, 0.0, -0.101],
                    strict=True,
                )
            ]

        results = relax([one, structure(), one], evaluate, 0)
        self.assertEqual([row["converged"] for row in results], [True, False, False])
        self.assertAlmostEqual(results[1]["fmax_ev_per_ang"], np.sqrt(2) * 0.04)
        self.assertEqual(results[2]["stress_max_gpa"], 0.101)


if __name__ == "__main__":
    unittest.main()
