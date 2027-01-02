# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0"]
# ///
"""Exercise mixed-model selection and provenance without any weights."""

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.campaign import MACE, MODEL, PET, combine, generate, validate_plan
from crystal_search.pet import PET_SHA256, predict
from crystal_search.refine import refine

EVALUATOR = {"model": PET, "weights_sha256": PET_SHA256}


def frame(identifier, a, energy):
    return {
        "id": identifier,
        "cell_ang": [[a, 0, 0], [0, a, 0], [0, 0, a]],
        "positions_ang": [[0, 0, 0]],
        "species": ["Cu"],
        "energy_ev_per_atom": energy,
    }


def run_data(model, candidates):
    return {
        "model": model,
        "weights_sha256": "a" * 64,
        "elements": ["Cu"],
        "variable_composition": False,
        "atom_counts": [[1]],
        "candidates": candidates,
        "attempts": 3,
        "evaluations": 10,
        "elapsed_seconds": 1.5,
    }


class CampaignTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.plan = json.loads(Path(__file__).with_name("au-pd-o.json").read_bytes())
        self.source = json.dumps(run_data(MACE, [frame(4, 3, -6), frame(8, 5, -5)])).encode()

    def test_plan_sizes_and_incompatible_method(self):
        elements, groups, _ = validate_plan(self.plan)
        self.assertEqual(elements, ["Au", "Pd", "O"])
        self.assertEqual(len(groups), 34)
        self.assertIn([1, 1, 2], groups)
        self.plan["max_atoms"] = 12
        self.assertEqual(len(validate_plan(self.plan)[1]), 454)
        for field in ("max_atoms", "elements"):
            del self.plan[field]
        self.plan.update(formula="AuPdO2", formula_units=[1, 2])
        self.assertEqual(validate_plan(self.plan)[:2], (["O", "Pd", "Au"], [[2, 1, 1], [4, 2, 2]]))
        self.plan["runs"][2]["method"] = "evolution"
        with self.assertRaisesRegex(ValueError, "generator"):
            validate_plan(self.plan)

    def test_overrides_share_a_search_budget(self):
        self.plan["runs"][1]["per_size"] = 2
        self.plan["runs"][2].update(population=2, per_size=4)
        self.plan["runs"][0]["per_size"] = 18
        _, groups, _ = validate_plan(self.plan)
        self.assertEqual(sum(r["per_size"] for r in self.plan["runs"]) * len(groups), 816)
        self.plan["runs"][1]["per_size"] = 0
        with self.assertRaisesRegex(ValueError, "per_size"):
            validate_plan(self.plan)

    def test_pet_only_campaign_is_independent(self):
        self.plan["runs"] = self.plan["runs"][2:]

        def worker(request):
            cfg = request["search"]
            self.assertNotIn("rows", request)
            self.assertEqual(cfg["method"], "basin-hop")
            return EVALUATOR, dict(
                elements=cfg["elements"],
                atom_counts=cfg["atom_counts"],
                candidates=[],
                attempts=272,
                evaluations=272,
                journal=[],
                warnings=[],
                variable_composition=True,
            )

        with (
            patch("crystal_search.campaign.run_worker", side_effect=worker),
            patch("crystal_search.campaign.subprocess.run") as native,
        ):
            paths = generate(self.plan, self.root / "blind", "unused", 1)
        native.assert_not_called()
        self.assertEqual(json.loads(paths[0].read_bytes())["model"], PET)
        with self.assertRaisesRegex(ValueError, "No converged"):
            combine(paths, self.root, "unused", None)

    def test_family_winner_after_common_scoring_preserves_both_origins(self):
        paths = [self.root / "a", self.root / "b"]
        paths[0].write_bytes(self.source)
        paths[1].write_text(json.dumps(run_data(MODEL, [frame(4, 3.01, 500)])))
        with patch(
            "crystal_search.campaign.fixed_energies", return_value=(EVALUATOR, [-1, -2, -3])
        ) as evaluate:
            combine(paths, self.root, "unused", PET)
        self.assertEqual(len(evaluate.call_args.args[1]), 3)
        report = json.loads((self.root / "ranked.json").read_bytes())
        self.assertEqual(report["single_points"], 3)
        low, high = report["candidates"]
        self.assertEqual((low["energy_ev_per_atom"], high["energy_ev_per_atom"]), (-3, -2))
        self.assertEqual(low["source_index"], 1)
        self.assertEqual(low["source_candidate_id"], 4)
        self.assertEqual(len(low["members"]), 2)
        self.assertNotIn("fmax_ev_per_ang", low)
        self.assertEqual(report["sources"][0]["sha256"], hashlib.sha256(self.source).hexdigest())

    def test_refine_excludes_rejections_and_keeps_ids(self):
        def evaluate(rows, steps):
            return EVALUATOR, [
                dict(
                    r,
                    energy_ev=-5,
                    fmax_ev_per_ang=0.01,
                    stress_max_gpa=i,
                    evaluations=3,
                    steps=2,
                    converged=i == 0,
                    stop="step_limit" if i else "converged",
                )
                for i, r in enumerate(rows)
            ]

        with patch("crystal_search.refine.predict", side_effect=evaluate):
            r = refine(self.source, steps=2)
            self.assertEqual(r["candidates"][0]["id"], 4)
            self.assertEqual(r["failed"][0]["id"], 8)
            self.assertEqual(r["evaluations"], 6)
            with self.assertRaisesRegex(ValueError, "Unknown candidate"):
                refine(self.source, steps=2, selected=["7"])
            rep = {
                "experiment": "search_stability",
                "result_sha256": r["source_sha256"],
                "cross_check": {"evaluator": EVALUATOR, "selection": "all"},
                "candidates": [
                    {"candidate_id": n, "cross_check": {"energy_ev_per_atom": -n}} for n in [4, 8]
                ],
            }
            top = refine(self.source, steps=2, top=1, ranking=json.dumps(rep).encode())
            self.assertEqual(top["candidates"][0]["id"], 8)
            rep["result_sha256"] = "0" * 64
            with self.assertRaisesRegex(ValueError, "exact result"):
                refine(self.source, steps=2, top=1, ranking=json.dumps(rep).encode())

    def test_regroup_matches_final_cells_and_preserves_provenance(self):
        source = json.loads(self.source)
        source["candidates"][1].update(label="Orb #71", source_index=1, source_candidate_id=71)
        points = [
            dict(
                frame(0, 3, e),
                energy_ev=e,
                fmax_ev_per_ang=0.0,
                stress_max_gpa=0.0,
                evaluations=2,
                steps=1,
                converged=True,
                stop="converged",
            )
            for e in (-6, -6.01)
        ]
        with patch("crystal_search.refine.predict", return_value=(EVALUATOR, points)):
            report = refine(json.dumps(source).encode(), steps=5, regroup=True)
        (family,) = report["families"]
        self.assertEqual(family["representative_id"], 8)
        self.assertCountEqual(family["member_ids"], [4, 8])
        a, b = report["candidates"]
        self.assertFalse(a["family_representative"])
        self.assertTrue(b["family_representative"])
        self.assertEqual(a["space_group_number"], 221)
        self.assertEqual((b["label"], b["source_candidate_id"]), ("Orb #71", 71))

    def test_worker_rejects_wrong_identity_or_count(self):
        rows = [frame(1, 3, 0)]
        for meta in [dict(EVALUATOR, weights_sha256="1" * 64), EVALUATOR]:
            with (
                patch.dict("os.environ", {"RESHIKI_PET_MODEL": "unused"}),
                patch(
                    "crystal_search.pet.subprocess.run",
                    return_value=Mock(returncode=0, stdout=json.dumps([meta, []])),
                ),
                self.assertRaises(ValueError),
            ):
                predict(rows)


if __name__ == "__main__":
    unittest.main()
