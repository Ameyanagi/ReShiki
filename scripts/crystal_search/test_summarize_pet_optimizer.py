# SPDX-License-Identifier: MIT OR Apache-2.0
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.summarize_pet_optimizer import METHODS, summarize


def rows():
    for method in METHODS:
        yield dict(
            method=method,
            file="example",
            repeat=0,
            numbers=[79, 46],
            atoms=2,
            cell_ang=[[3.0, 0, 0], [2.0, 2.0, 0], [0, 0, 4.0]],
            initial_positions_ang=[[0, 0, 0], [1, 1, 1]],
            weights_sha256="example",
            device="cpu",
            site_reuse=True,
            level="normal",
            max_steps=300,
            lbfgs_start=None,
            steps=4,
            evaluations=7,
            elapsed_seconds=0.1,
            native_seconds=0.09,
            energy_ev=-8.0,
            positions_ang=[[0, 0, 0], [1, 1, 1]],
            converged=True,
        )


class SummaryTests(unittest.TestCase):
    def test_periodic_images_and_per_atom_normalization(self):
        trials = list(rows())
        trials[2].update(energy_ev=-8.004, positions_ang=[[2, 2, 0], [4.1, 1, 1]])
        report = summarize(trials)
        case = report["cases"][0]["methods"]["adaptive"]
        self.assertAlmostEqual(case["delta_mev_atom"], -2.0)
        self.assertAlmostEqual(case["rms_ang"], 0.1 / 2**0.5)
        self.assertAlmostEqual(case["max_ang"], 0.1)
        self.assertEqual(report["totals"]["adaptive"]["lower_by_1_mev"], 1)

    def test_failed_repeat_costs_calls_but_cannot_win(self):
        trials = list(rows()) + [r | {"repeat": 1} for r in rows()]
        trials[-1].update(converged=False, energy_ev=-42.0, evaluations=21)
        report = summarize(trials)
        totals = report["totals"]["lbfgs"]
        self.assertEqual(totals["evaluations"], 14)
        self.assertEqual(totals["extra"], 9)
        self.assertEqual(totals["common"], 0)
        self.assertEqual(totals["converged"], 0)
        self.assertEqual(totals["lower_by_1_mev"], 0)

    def test_input_identity_and_completeness(self):
        trials = list(rows())
        for invalid in [
            trials[:-1],
            trials + trials,
            trials[1:] + [trials[0] | {"device": "metal"}],
        ]:
            with self.assertRaises(ValueError):
                summarize(invalid)
        trials[1]["initial_positions_ang"][0][1] = 0.1
        with self.assertRaises(ValueError):
            summarize(trials)

    def test_direct_comparison_when_anc_fails(self):
        trials = list(rows())
        trials[0].update(converged=False)
        trials[1].update(energy_ev=-7.98)
        trials[3].update(converged=False)
        report = summarize(trials, "adaptive")
        self.assertEqual(report["totals"]["anc"]["reference_only"], 1)
        self.assertEqual(report["totals"]["fixed30"]["higher_by_1_mev"], 1)
        self.assertEqual(report["totals"]["fixed30"]["common"], 1)
        self.assertEqual(report["totals"]["lbfgs"]["common"], 0)
        self.assertEqual(summarize(trials)["totals"]["adaptive"]["method_only"], 1)


if __name__ == "__main__":
    unittest.main()
