# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Offline tests of MP phase coverage and native journal evidence."""

import hashlib
import json
import sys
import tempfile
import unittest
from copy import deepcopy
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.misses import diagnose
from crystal_search.reference import diagnose as fixed_reference
from crystal_search.stability import analyze


def diamond_phase(report):
    return next(p for p in report["phases"] if p["material_id"] == "diamond")


class MissTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.snapshot = root / "snapshot.json"
        self.reference = root / "fixed.json"
        self.result = root / "result.json"
        self.log = root / "attempts.jsonl"

        # Two Si polymorphs with opposing model and corrected MP rankings.
        cubic = [[4, 0, 0], [0, 4, 0], [0, 0, 4]]
        diamond = [[0, 2.7, 2.7], [2.7, 0, 2.7], [2.7, 2.7, 0]]
        phases = [
            ("cubic", ["Si"], cubic, -5.9, 0.1, 0.1),
            ("diamond", ["Si", "Si"], diamond, -6, 0, 0),
            ("mg", ["Mg"], cubic, -3, 0, 0),
            ("silicide", ["Mg", "Si"], cubic, -5, -0.5, 0),
        ]
        references = []
        rows = []
        for i, (label, species, cell, energy, formation, above) in enumerate(phases, 1):
            geometry = {
                "species": species,
                "cell_ang": cell,
                "positions_ang": [[0] * 3, [1.35] * 3][: len(species)],
            }
            references.append(
                dict(
                    geometry,
                    material_id=label,
                    functional="GGA",
                    thermo_type="GGA_GGA+U",
                    energy_ev_per_atom=energy,
                    formation_ev_per_atom=formation,
                    above_hull_ev_per_atom=above,
                    correction_ev_per_cell=0,
                )
            )
            rows.append(
                dict(
                    geometry,
                    id=i,
                    energy_ev_per_atom=-1,
                    formation_ev_per_atom=0,
                    above_hull_ev_per_atom=0,
                )
            )
        snapshot = {
            "schema": 1,
            "elements": ["Mg", "Si"],
            "references": references,
            "thermo_type": "GGA_GGA+U",
            "provenance": {"source": "synthetic", "database_version": "test"},
        }
        self.snapshot.write_text(json.dumps(snapshot))
        evaluator = {"model": "test", "weights_sha256": "a" * 64}
        with patch(
            "crystal_search.reference.fixed_energies", return_value=(evaluator, [-1, -1.9, -1, -3])
        ):
            reference = fixed_reference(snapshot, "unused", 2)
        reference["snapshot_sha256"] = hashlib.sha256(self.snapshot.read_bytes()).hexdigest()
        self.reference.write_text(json.dumps(reference))
        self.diamond = dict(
            rows[1], energy_ev_per_atom=-0.9, formation_ev_per_atom=0.1, above_hull_ev_per_atom=0.1
        )
        self.run_data: dict = {
            **evaluator,
            "elements": ["Si", "Mg"],
            "atom_counts": [[1, 0], [2, 0], [0, 1]],
            "candidates": [rows[0], rows[2]],
            "attempts": 4,
            "evaluations": 4,
            "variable_composition": True,
            "elemental_references": [1, 3],
            "warnings": [],
        }
        self.trials: list[dict] = [
            {
                "id": i,
                "numbers": numbers,
                "status": status,
                "evaluations": 1,
                "energy_ev_per_atom": energy,
                "duplicate_of": duplicate,
            }
            for i, (numbers, status, energy, duplicate) in enumerate(
                [
                    ([14], "converged", -1, None),
                    ([14, 14], "unconverged", -0.9, None),
                    ([12], "converged", -1, None),
                    ([12], "duplicate", -0.99, 3),
                ],
                1,
            )
        ]

    def report(self, attempts_path=None, *, stability=None):
        self.result.write_text(json.dumps(self.run_data))
        return diagnose(
            self.snapshot, self.result, self.reference, attempts_path, stability=stability
        )

    def stability(self):
        self.result.write_text(json.dumps(self.run_data))
        return analyze(
            self.snapshot.read_bytes(), self.result.read_bytes(), self.reference.read_bytes()
        )

    def write_log(self):
        self.log.write_text("".join(json.dumps(row) + "\n" for row in self.trials))

    def test_reuse_report_without_matching(self):
        self.write_log()
        expected = self.report()
        stability = self.stability()
        path = self.result.with_name("stability.json")
        path.write_text(json.dumps(stability))
        with patch("crystal_search.validate.StructureMatcher.fit", side_effect=AssertionError):
            self.assertEqual(self.report(stability=path), expected)
            self.assertEqual(self.report(stability=stability), expected)
        self.trials[0]["energy_ev_per_atom"] = -99
        self.write_log()
        with self.assertRaisesRegex(ValueError, "candidate 1"):
            self.report(stability=stability)

    def test_reject_stale_stability_inputs(self):
        report = self.stability()
        for field, value in {
            "experiment": "fixed_reference_single_points",
            "snapshot_sha256": "a" * 64,
            "result_sha256": "b" * 64,
            "reference_sha256": "c" * 64,
            "weights_sha256": "d" * 64,
            "variable_composition": 1,
            "matcher": dict(report["matcher"], close_max_rms_normalized=0.2),
            "thermo_type": "R2SCAN",
        }.items():
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.report(stability={**report, field: value})

    def test_reject_incomplete_or_inconsistent_stability_evidence(self):
        report = self.stability()
        rows = report["candidates"]
        for changed in (
            rows[:-1],
            [rows[0], rows[0]],
            [dict(rows[0], candidate_id=99), rows[1]],
            [dict(rows[0], rank=42), rows[1]],
            [dict(rows[0], energy_ev_per_atom=-2), rows[1]],
            [dict(rows[0], mp_matches=[]), rows[1]],
        ):
            with self.subTest(candidate=changed[0]["candidate_id"]), self.assertRaises(ValueError):
                self.report(stability=dict(report, candidates=changed))

        for field, value in (
            ("material_id", "unexpected"),
            ("primitive_atoms", 42),
            ("candidate_id", 42),
            ("close", False),
        ):
            bad = deepcopy(report)
            phase = next(p for g in bad["compositions"] for p in g["references"] if p["matches"])
            target = phase if field in phase else phase["matches"][0]
            target[field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.report(stability=bad)

    def test_unconverged_and_duplicate_attempts(self):
        self.write_log()
        report = self.report()
        phases = {p["material_id"]: p for p in report["phases"]}
        self.assertEqual(report["summary"]["mp_hull"]["total"], 3)
        self.assertEqual(report["summary"]["mp_hull"]["recovered"], 1)
        self.assertEqual(report["summary"]["above_mp_hull"]["recovered"], 1)
        self.assertEqual(phases["silicide"]["classification"], "formula_not_planned")
        self.assertEqual(phases["diamond"]["classification"], "no_converged_compatible_cell")
        self.assertEqual(phases["diamond"]["attempted_atom_counts"], [1, 2])
        self.assertEqual(phases["diamond"]["compatible_attempt_outcomes"], {"unconverged": 1})
        self.assertEqual(phases["mg"]["classification"], "recovered_top1")
        self.assertEqual(report["attempts_by_formula"]["Mg"][1]["duplicate_of"], 3)
        self.assertAlmostEqual(phases["diamond"]["best_search_minus_fixed_mev_per_atom"], -50)

    def test_filtered_minimum_and_recovered_lower_rank(self):
        self.trials[1]["status"] = "converged"
        self.write_log()
        explicit = self.log.rename(self.log.with_name("custom.jsonl"))
        phase = diamond_phase(self.report(explicit))
        self.assertEqual(phase["material_id"], "diamond")
        self.assertEqual(phase["classification"], "converged_not_retained")
        self.run_data["candidates"].append(self.diamond)
        phase = diamond_phase(self.report(explicit))
        self.assertEqual(phase["classification"], "recovered_below_top1")
        self.assertEqual(phase["mp_rank"], 1)
        self.assertEqual(phase["fixed_model_rank"], 2)
        self.assertAlmostEqual(phase["fixed_model_above_hull_mev_per_atom"], 50)
        self.assertAlmostEqual(phase["matches"][0]["gap_mev_per_atom"], 100)
        self.assertEqual(phase["matches"][0]["rank"], 2)

    def test_volume_mismatch_preserves_broad_classification(self):
        mg = self.run_data["candidates"][1]
        mg["cell_ang"] = [[5, 0, 0], [0, 5, 0], [0, 0, 5]]
        report = self.report()
        phase = next(p for p in report["phases"] if p["material_id"] == "mg")
        self.assertEqual(phase["classification"], "recovered_top1")
        self.assertIsNone(phase["close_rank"])
        self.assertEqual(phase["close_match_count"], 0)
        (match,) = phase["matches"]
        self.assertFalse(match["close"])
        self.assertAlmostEqual(match["rms_normalized"], 0)
        self.assertAlmostEqual(match["volume_error_percent"], 95.3125)
        hull = report["summary"]["mp_hull"]
        self.assertEqual(hull["recovered"], 1)
        self.assertEqual(hull["close_recovered"], 0)
        self.assertEqual(report["summary"]["all"]["close_recovered"], 1)

    def test_retained_compatible_but_different_structure(self):
        self.run_data["candidates"].append(
            dict(
                self.diamond,
                cell_ang=[[8, 0, 0], [0, 4, 0], [0, 0, 4]],
                positions_ang=[[0, 0, 0], [4, 0, 0]],
            )
        )
        phase = diamond_phase(self.report())
        self.assertEqual(phase["classification"], "converged_without_match")
        self.assertEqual(phase["retained_compatible_candidate_ids"], [2])

    def test_no_journal_and_incompatible_cell(self):
        self.assertEqual(
            diamond_phase(self.report())["classification"], "no_retained_compatible_cell"
        )
        del self.run_data["atom_counts"][1]
        self.assertEqual(diamond_phase(self.report())["classification"], "no_compatible_cell")

    def test_budget_skipped_compatible_size(self):
        self.trials[1]["numbers"] = [14]
        self.write_log()
        phase = diamond_phase(self.report())
        self.assertEqual(phase["attempted_atom_counts"], [1])
        self.assertEqual(phase["classification"], "no_compatible_attempt")

    def test_pool_ignores_journals_and_source_paths(self):
        self.run_data["sources"] = [{"path": "never-read"}]
        self.log.write_text("unrelated log")
        report = self.report()
        self.assertIsNone(report["attempts_by_formula"])
        self.assertEqual(diamond_phase(report)["classification"], "no_retained_compatible_cell")
        with self.assertRaisesRegex(ValueError, "pool"):
            self.report(self.log)

    def test_reject_unrelated_log(self):
        self.trials[0]["energy_ev_per_atom"] = -2
        self.write_log()
        with self.assertRaisesRegex(ValueError, "candidate 1"):
            self.report()


if __name__ == "__main__":
    unittest.main()
