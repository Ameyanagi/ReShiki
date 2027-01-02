# SPDX-License-Identifier: MIT OR Apache-2.0
"""Checks for paired crystal-search journals. No model weights needed."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.benchmark_optimizer import compare, summarize


class OptimizerBenchmark(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.out = Path(temporary.name)
        self.report = dict(
            options={"population": 3, "workers": 1},
            model="pet-oam-l",
            weights_sha256="a" * 64,
            evaluations=17,
            attempts=3,
            candidates=[{"id": 1}],
        )
        self.trials = [
            dict(
                id=i,
                parents=[],
                generation=0,
                operator="random",
                numbers=[14, 14],
                status=status,
                stop="step_limit" if i == 3 else "converged",
                evaluations=calls,
                energy_ev_per_atom=energy,
                fmax_ev_per_ang=0.05,
                stress_max_gpa=0.1,
            )
            for i, (status, calls, energy) in enumerate(
                [("converged", 4, -4), ("duplicate", 3, -3.99), ("unconverged", 10, -8)], 1
            )
        ]

    def result(self):
        (self.out / "result.json").write_text(json.dumps(self.report))
        (self.out / "attempts.jsonl").write_text("\n".join(map(json.dumps, self.trials)))
        return summarize(self.out, 1.0)

    def test_failed_runs_cost_calls_and_duplicates_count_as_converged(self):
        old = self.result()
        self.trials[0]["energy_ev_per_atom"] = -4.01
        self.trials[1]["energy_ev_per_atom"] = -3.9899
        row = compare(old, self.result())
        self.assertEqual(row["before"]["best_ev_per_atom"], -4)
        self.assertEqual(row["before"]["evaluations"], 17)
        self.assertEqual(row["before"]["converged"], 2)
        self.assertEqual(row["before"]["distinct"], 1)
        self.assertEqual((row["lower"], row["tied"], row["higher"]), (1, 1, 0))

    def test_mismatched_proposals_or_weights_are_rejected(self):
        old = self.result()
        self.trials[1]["requested_space_group"] = 225
        with self.assertRaises(ValueError):
            compare(old, self.result())
        self.trials[1].pop("requested_space_group")
        self.report["weights_sha256"] = "b" * 64
        with self.assertRaises(ValueError):
            compare(old, self.result())

    def test_incomplete_generation_or_invalid_convergence_is_rejected(self):
        self.trials[0]["stress_max_gpa"] = 0.11
        with self.assertRaises(ValueError):
            self.result()
        self.trials.pop(0)
        with self.assertRaises(ValueError):
            self.result()


if __name__ == "__main__":
    unittest.main()
