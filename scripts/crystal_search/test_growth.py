# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Offline paired-growth scoring tests using synthetic search journals."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.benchmark_growth import summarize
from crystal_search.score_growth import analyze, check_winners


class GrowthTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.mapping = self.root / "map.json"
        self.mapping.write_text(json.dumps({"Si": "snapshot.json"}))
        self.manifest: dict = {
            "model": "test",
            "workers": 1,
            "plan": {"seeds": [42], "population": 2, "per_size": 1, "systems": {"Si": 2}},
        }
        (self.root / "plan.json").write_text(json.dumps(self.manifest))
        self.cubic = {
            "species": ["Si"],
            "cell_ang": [[3, 0, 0], [0, 3, 0], [0, 0, 3]],
            "positions_ang": [[0, 0, 0]],
            "energy_ev_per_atom": -4,
        }
        self.diamond = {
            "species": ["Si", "Si"],
            "cell_ang": [[0, 2.7, 2.7], [2.7, 0, 2.7], [2.7, 2.7, 0]],
            "positions_ang": [[0, 0, 0], [1.35, 1.35, 1.35]],
            "energy_ev_per_atom": -5,
        }
        # One larger snapshot also covers the fixed-formula subset.
        snapshot = {
            "schema": 1,
            "elements": ["Mg", "Si"],
            "thermo_type": "test",
            "provenance": {"source": "test", "database_version": "synthetic"},
            "references": [
                dict(self.cubic, material_id="cubic", thermo_type="test"),
                dict(self.cubic, species=["Mg"], material_id="Mg", thermo_type="test"),
                dict(self.diamond, material_id="diamond", thermo_type="test"),
            ],
        }
        (self.root / "snapshot.json").write_text(json.dumps(snapshot))

    def write_run(self, mode, rows, weights="weights"):
        path = self.root / f"Si-42-{mode}"
        path.mkdir()
        trials: list[dict] = []
        candidates = []
        for n, row in enumerate(rows, 1):
            if row:
                candidates.append(dict(row, id=n))
            trials.append(
                {
                    "id": n,
                    "numbers": [14] * n,
                    "operator": "supercell_ripple" if mode == "staged" and n == 2 else "random",
                    "evaluations": n,
                    "status": "converged" if row else "unconverged",
                    "energy_ev_per_atom": row["energy_ev_per_atom"] if row else None,
                    "fmax_ev_per_ang": 0,
                    "stress_max_gpa": 0,
                }
            )
        result = {
            "model": "test",
            "weights_sha256": weights,
            "elements": ["Si"],
            "variable_composition": False,
            "atom_counts": [[a["id"]] for a in trials],
            "options": {
                "seed": 42,
                "workers": 1,
                "steps": 300,
                "explore": True,
                "random_only": False,
                "population": 2,
                "max_relaxations_per_size": 1,
                "grow_to": len(rows) if mode == "staged" else None,
            },
            "attempts": len(rows),
            "evaluations": sum(a["evaluations"] for a in trials),
            "candidates": candidates,
        }
        (path / "result.json").write_text(json.dumps(result))
        (path / "attempts.jsonl").write_text("\n".join(map(json.dumps, trials)))
        metrics = dict(summarize(path, 1.25), formula="Si", seed=42, mode=mode)
        path.with_suffix(".metrics.json").write_text(json.dumps(metrics))
        events = [
            json.dumps({"id": c["id"], "candidate": c, "status": "converged"}) for c in candidates
        ]
        (path / "live.js").write_text("init({});\n" + "".join(f"record({e});\n" for e in events))

    def test_cross_check_uses_the_actual_winner_at_each_size(self):
        self.write_run("independent", [self.cubic, dict(self.diamond, energy_ev_per_atom=-3.9)])
        self.write_run("staged", [self.cubic, self.diamond])
        report = analyze(self.root, self.mapping)
        with patch(
            "crystal_search.score_growth.fixed_energies",
            return_value=({"model": "second"}, [-3.5, -7.8, -7.6]),
        ):
            check_winners(self.root, report, "unused", "second")
        self.assertEqual(report["cross_check"]["count"], 3)
        pair = report["pairs"][0]
        self.assertAlmostEqual(pair["cross_best_delta_mev_per_atom"], -300)
        self.assertAlmostEqual(pair["cross_largest_delta_mev_per_atom"], 100)
        self.assertAlmostEqual(pair["largest_delta_mev_per_atom"], -1100)
        with self.assertRaisesRegex(ValueError, "different model"):
            check_winners(self.root, report, "unused", "test")

    def test_strict_volume_and_paired_energy(self):
        expanded: dict = dict(self.diamond, energy_ev_per_atom=-3.9)
        for key in ("cell_ang", "positions_ang"):
            expanded[key] = [[x * 1.05 for x in row] for row in expanded[key]]
        self.write_run("independent", [self.cubic, expanded])
        self.write_run("staged", [self.cubic, self.diamond])
        report = analyze(self.root, self.mapping)
        self.assertEqual(report["targets"]["Si"]["material_id"], "diamond")
        (pair,) = report["pairs"]
        self.assertEqual(pair["independent"]["match"]["rank"], 2)
        self.assertIsNone(pair["independent"]["strict_match"])
        self.assertEqual(pair["staged"]["strict_match"]["rank"], 1)
        self.assertTrue(pair["staged"]["largest"]["transfer_won"])
        self.assertAlmostEqual(pair["largest_delta_mev_per_atom"], -1100)
        self.assertAlmostEqual(pair["best_delta_mev_per_atom"], -1000)
        self.assertAlmostEqual(
            pair["independent"]["largest"]["delta_from_smaller_mev_per_atom"], 100
        )
        summary = report["summary"]
        self.assertEqual(summary["match_top_5"]["both"], 1)
        self.assertEqual(summary["largest_delta_mev_per_atom"]["staged_lower_by_transfer"], 1)
        self.assertEqual(summary["strict_match_any"]["staged"], 1)
        self.assertEqual(summary["independent"]["evaluations"], 3)
        self.assertEqual(summary["independent"]["retained"], 2)

    def test_empty_run_is_a_miss_without_energy_wins(self):
        self.write_run("independent", [None, None])
        self.write_run("staged", [self.cubic, None])
        summary = analyze(self.root, self.mapping)["summary"]
        self.assertEqual(summary["match_any"]["neither"], 1)
        self.assertEqual(summary["staged"]["converged"], 1)
        self.assertEqual(summary["best_delta_mev_per_atom"]["missing"], 1)
        self.assertEqual(summary["largest_delta_mev_per_atom"]["missing"], 1)

    def test_no_admissible_size(self):
        self.manifest["plan"]["systems"]["Si"] = 1
        (self.root / "plan.json").write_text(json.dumps(self.manifest))
        self.write_run("staged", [self.cubic])
        self.write_run("independent", [self.cubic])
        summary = analyze(self.root, self.mapping)["summary"]
        self.assertEqual(summary["pairs"], 1)
        self.assertEqual(summary["representable_pairs"], 0)
        self.assertEqual(summary["match_any"]["neither"], 0)

    def test_missing_pair_and_weight_mismatch(self):
        self.write_run("independent", [None, self.diamond])
        with self.assertRaisesRegex(ValueError, "complete pairs"):
            analyze(self.root, self.mapping)
        self.write_run("staged", [None, self.diamond], weights="changed")
        with self.assertRaisesRegex(ValueError, "weights hash"):
            analyze(self.root, self.mapping)

    def test_reject_stale_metrics(self):
        self.write_run("independent", [self.cubic, self.diamond])
        self.write_run("staged", [self.cubic, self.diamond])
        path = self.root / "Si-42-staged.metrics.json"
        path.write_text(json.dumps(dict(json.loads(path.read_bytes()), evaluations=100)))
        with self.assertRaisesRegex(ValueError, "journal"):
            analyze(self.root, self.mapping)


if __name__ == "__main__":
    unittest.main()
