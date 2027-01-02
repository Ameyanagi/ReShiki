# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Offline stability comparisons using synthetic crystals and fixed model energies."""

import hashlib
import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.reference import MODEL, diagnose
from crystal_search.stability import analyze, crosscheck


def encode(data):
    return json.dumps(data).encode()


class StabilityTests(unittest.TestCase):
    def setUp(self):
        # MP and the model have different elemental baselines and opposite polymorph ranks.
        cube = [[4, 0, 0], [0, 4, 0], [0, 0, 4]]
        fcc = [[0, 2, 2], [2, 0, 2], [2, 2, 0]]
        phases = [
            ("na", ["Na"], cube, -30, 0, 0),
            ("cl", ["Cl"], cube, -32, 0, 0),
            ("ground", ["Na", "Cl"], fcc, -33, -2, 0),
            ("other", ["Na", "Cl"], cube, -32.9, -1.9, 0.1),
        ]
        snapshot = {
            "schema": 1,
            "provenance": {"source": "synthetic", "database_version": "test"},
            "elements": ["Cl", "Na"],
            "thermo_type": "GGA_GGA+U",
            "references": [],
        }
        candidates: list[dict] = []
        for i, (label, species, cell, energy, formation, above) in enumerate(phases, 1):
            geometry = {
                "species": species,
                "cell_ang": cell,
                "positions_ang": [[0, 0, 0], [2, 2, 2]][: len(species)],
            }
            snapshot["references"].append(
                dict(
                    geometry,
                    material_id=label,
                    functional="GGA",
                    thermo_type=snapshot["thermo_type"],
                    energy_ev_per_atom=energy,
                    formation_ev_per_atom=formation,
                    above_hull_ev_per_atom=above,
                    correction_ev_per_cell=0,
                )
            )
            candidates.append(dict(geometry, id=i))
        for c, energy, formation, above in zip(
            candidates, [-2, -4, -3.82, -3.97], [0, 0, -0.82, -0.97], [0, 0, 0.15, 0], strict=True
        ):
            c.update(
                energy_ev_per_atom=energy,
                formation_ev_per_atom=formation,
                above_hull_ev_per_atom=above,
            )
        evaluator = {"model": "mace-test", "weights_sha256": "a" * 64}
        self.result: dict = {
            **evaluator,
            "elements": ["Na", "Cl"],
            "variable_composition": True,
            "elemental_references": [1, 2],
            "warnings": [],
            "candidates": candidates,
        }
        self.snapshot = encode(snapshot)
        totals = [-2, -4, -7.8, -8]
        with patch("crystal_search.reference.fixed_energies", return_value=(evaluator, totals)):
            self.reference = diagnose(snapshot, "unused", 2)
        self.reference["snapshot_sha256"] = hashlib.sha256(self.snapshot).hexdigest()

    def report(self, threshold=50):
        return analyze(self.snapshot, encode(self.result), encode(self.reference), threshold)

    def test_independent_ranks_and_competing_reference(self):
        report = self.report()
        json.dumps(report, allow_nan=False)
        self.assertTrue(report["sampled_hull_available"])
        best, second = [c for c in report["candidates"] if c["formula"] == "NaCl"]
        self.assertEqual((best["candidate_id"], best["rank"], second["rank"]), (4, 1, 2))
        self.assertAlmostEqual(second["gap_mev_per_atom"], 150)
        self.assertEqual(best["mp_target_id"], "ground")
        self.assertEqual(best["best_reference_id"], "other")
        self.assertAlmostEqual(best["sampled_above_hull_mev_per_atom"], 0)
        self.assertAlmostEqual(best["augmented_above_hull_mev_per_atom"], 30)
        self.assertAlmostEqual(best["vs_best_reference_mev_per_atom"], 30)
        self.assertFalse(best["low_energy_unmatched"])
        (match,) = best["mp_matches"]
        self.assertEqual((match["material_id"], match["mp_rank"]), ("other", 2))
        self.assertAlmostEqual(match["gap_mev_per_atom"], 100)
        self.assertAlmostEqual(match["above_hull_mev_per_atom"], 100)

    def test_fixed_element_has_no_sampled_composition_hull(self):
        snapshot = json.loads(self.snapshot)
        snapshot["elements"] = ["Na"]
        snapshot["references"] = snapshot["references"][:1]
        self.snapshot = encode(snapshot)
        self.reference.update(
            count=1,
            references=self.reference["references"][:1],
            snapshot_sha256=hashlib.sha256(self.snapshot).hexdigest(),
        )
        self.result.update(
            elements=["Na"],
            variable_composition=False,
            elemental_references=None,
            candidates=[
                dict(
                    self.result["candidates"][0],
                    formation_ev_per_atom=None,
                    above_hull_ev_per_atom=None,
                )
            ],
        )
        report = self.report()
        self.assertFalse(report["sampled_hull_available"])
        self.assertIsNone(report["candidates"][0]["sampled_above_hull_mev_per_atom"])

    def test_fixed_formula_mixture_and_unmatched_threshold(self):
        salt = self.result["candidates"][3]
        self.result.update(
            variable_composition=False,
            elemental_references=None,
            candidates=[
                dict(
                    salt,
                    species=["Na", "Cl", "Na"],
                    positions_ang=[*salt["positions_ang"], [1, 0, 0]],
                    energy_ev_per_atom=-3.31,
                    formation_ev_per_atom=None,
                    above_hull_ev_per_atom=None,
                )
            ],
        )
        (row,) = self.report()["candidates"]
        self.assertIsNone(row["sampled_above_hull_mev_per_atom"])
        self.assertIsNone(row["vs_best_reference_mev_per_atom"])
        self.assertIsNone(row["mp_target_id"])
        self.assertTrue(row["low_energy_unmatched"])
        self.assertFalse(self.report(10)["candidates"][0]["low_energy_unmatched"])
        self.assertAlmostEqual(row["augmented_above_hull_mev_per_atom"], 70 / 3)
        mixture = {item["id"]: item for item in row["augmented_decomposition"]}
        self.assertAlmostEqual(mixture["na"]["fraction"], 1 / 3)
        self.assertAlmostEqual(mixture["other"]["fraction"], 2 / 3)
        self.assertEqual(mixture["other"]["formula"], "NaCl")
        self.assertEqual(mixture["other"]["source"], "reference")

    def test_missing_endpoint_and_search_hull_vertex(self):
        self.result["elemental_references"] = None
        rows = self.result["candidates"]
        del rows[0]
        for row in rows:
            row.update(above_hull_ev_per_atom=None, formation_ev_per_atom=None)
        rows[-1]["energy_ev_per_atom"] = -4.1
        report = self.report()
        self.assertFalse(report["sampled_hull_available"])
        best = next(r for r in report["candidates"] if r["candidate_id"] == 4)
        self.assertAlmostEqual(best["vs_best_reference_mev_per_atom"], -100)
        self.assertAlmostEqual(best["vs_fixed_hull_mev_per_atom"], -100)
        self.assertAlmostEqual(best["hull_lowering_mev_per_atom"], 100)
        self.assertEqual(best["fixed_decomposition"][0]["id"], "other")
        self.assertEqual(best["augmented_above_hull_mev_per_atom"], 0)
        self.assertEqual(
            best["augmented_decomposition"],
            [{"source": "candidate", "id": 4, "formula": "NaCl", "fraction": 1}],
        )

    def test_low_elemental_candidate_moves_mixture_without_changing_baseline(self):
        self.result["elemental_references"] = None
        rows = self.result["candidates"]
        del rows[0]
        for row in rows:
            row.update(above_hull_ev_per_atom=None, formation_ev_per_atom=None)
        rows[0]["energy_ev_per_atom"] = -7.0
        salt = next(r for r in self.report()["candidates"] if r["candidate_id"] == 4)
        self.assertAlmostEqual(salt["vs_fixed_hull_mev_per_atom"], 30)
        self.assertAlmostEqual(salt["hull_lowering_mev_per_atom"], 500)
        self.assertAlmostEqual(salt["augmented_above_hull_mev_per_atom"], 530)
        self.assertEqual({p["id"] for p in salt["augmented_decomposition"]}, {"na", 2})

    def test_cross_check_includes_competitors_and_uses_its_own_baseline(self):
        self.result["elemental_references"] = None
        rows = self.result["candidates"]
        del rows[0]
        for row in rows:
            row.update(above_hull_ev_per_atom=None, formation_ev_per_atom=None)
        rows[0]["energy_ev_per_atom"] = -7.0
        report = self.report()
        evaluator = {"model": MODEL, "weights_sha256": "b" * 64}
        reference = dict(self.reference, evaluator=evaluator)
        with patch("crystal_search.stability.fixed_energies", return_value=(evaluator, [-4, -8.2])):
            crosscheck(
                json.loads(self.snapshot), self.result, report, encode(reference), "cli", ["4"]
            )
        self.assertEqual(report["cross_check"]["count"], 2)
        by_id = {c["candidate_id"]: c for c in report["candidates"]}
        self.assertNotIn("cross_check", by_id[3])
        self.assertAlmostEqual(by_id[2]["cross_check"]["absolute_disagreement_mev_per_atom"], 3000)
        salt = by_id[4]["cross_check"]
        self.assertNotIn("augmented_above_hull_mev_per_atom", salt)
        self.assertAlmostEqual(salt["vs_fixed_hull_mev_per_atom"], -100)
        self.assertAlmostEqual(salt["absolute_disagreement_mev_per_atom"], 130)
        with (
            patch(
                "crystal_search.stability.fixed_energies",
                return_value=(dict(evaluator, weights_sha256="c" * 64), [-4, -8.2]),
            ),
            self.assertRaisesRegex(ValueError, "weights mismatch"),
        ):
            crosscheck(
                json.loads(self.snapshot), self.result, report, encode(reference), "cli", ["4"]
            )

    def test_cross_all_reports_reordered_polymorphs_without_overwriting_ranks(self):
        report = self.report()
        evaluator = {"model": "pet-oam-l", "weights_sha256": "b" * 64}
        reference = dict(self.reference, evaluator=evaluator)
        with patch(
            "crystal_search.stability.fixed_energies",
            return_value=(evaluator, [-2, -4, -8.2, -7.8]),
        ) as evaluate:
            crosscheck(
                json.loads(self.snapshot),
                self.result,
                report,
                encode(reference),
                "unused",
                None,
                cross_all=True,
            )
        self.assertEqual(evaluate.call_count, 1)
        self.assertEqual(report["cross_check"]["selection"], "all")
        by_id = {r["candidate_id"]: r for r in report["candidates"]}
        self.assertEqual(by_id[4]["rank"], 1)
        self.assertEqual(by_id[3]["cross_check"]["rank_among_checked"], 1)
        self.assertEqual(by_id[4]["cross_check"]["rank_among_checked"], 2)
        self.assertEqual(by_id[4]["cross_check"]["checked_in_formula"], 2)
        self.assertAlmostEqual(by_id[4]["cross_check"]["gap_mev_per_atom"], 200)
        winner = by_id[3]["cross_check"]
        runner_up = by_id[4]["cross_check"]
        self.assertAlmostEqual(winner["augmented_above_hull_mev_per_atom"], 0)
        self.assertAlmostEqual(runner_up["augmented_above_hull_mev_per_atom"], 200)
        self.assertAlmostEqual(runner_up["hull_lowering_mev_per_atom"], 100)
        self.assertEqual(runner_up["augmented_decomposition"][0]["id"], 3)
        self.assertNotEqual(
            by_id[4]["augmented_decomposition"], runner_up["augmented_decomposition"]
        )

    def test_reject_mismatched_inputs(self):
        for obj, key, value, message in (
            (self.reference, "experiment", "relaxed", "fixed-reference"),
            (self.reference, "snapshot_sha256", "0" * 64, "snapshot SHA"),
            (self.reference, "database_version", "old", "database_version"),
            (self.result, "model", "orb-test", "model"),
            (self.result, "weights_sha256", "b" * 64, "weights"),
            (self.result, "weights_sha256", None, "weights"),
            (self.reference["references"][0], "material_id", "cl", "material ID"),
            (self.reference["references"][0], "formula", "O2", "formula"),
            (self.result["candidates"][0], "id", 2, "candidate ID"),
            (self.result, "variable_composition", False, "null sampled"),
            (self.result, "elemental_references", [2, 1], "elemental reference"),
            (self.result["candidates"][2], "above_hull_ev_per_atom", 0.2, "sampled"),
        ):
            with self.subTest(key=key), patch.dict(obj, {key: value}):
                with self.assertRaisesRegex(ValueError, message):
                    self.report()
        with self.assertRaisesRegex(ValueError, "threshold"):
            self.report(-1)


if __name__ == "__main__":
    unittest.main()
