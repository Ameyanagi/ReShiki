# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0"]
# ///
"""Offline synthetic regression tests for pooling independent searches."""

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from pymatgen.core import Lattice, Structure  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.explore import build_payload
from crystal_search.pool import pool


class PoolTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        lattice = Lattice.cubic(4)
        self.na = Structure(lattice, ["Na"], [[0] * 3])
        self.cl = Structure(lattice, ["Cl"], [[0] * 3])
        self.salt = Structure(lattice, ["Na", "Cl"], [[0] * 3, [0.5] * 3])

    def write_run(self, name, elements, phases, **overrides):
        candidates, plan = [], []
        for i, (s, energy) in enumerate(phases, 1):
            species = [site.specie.symbol for site in s]
            counts = [species.count(e) for e in elements]
            if counts not in plan:
                plan.append(counts)
            candidates.append(
                {
                    "id": i,
                    "species": species,
                    "numbers": list(s.atomic_numbers),
                    "cell_ang": s.lattice.matrix.tolist(),
                    "positions_ang": s.cart_coords.tolist(),
                    "energy_ev_per_atom": energy,
                    "formation_ev_per_atom": 99,
                    "above_hull_ev_per_atom": 99,
                }
            )
        run = {
            "model": "synthetic",
            "weights_sha256": "a" * 64,
            "elements": elements,
            "atom_counts": plan,
            "variable_composition": len(plan) > 1,
            "attempts": len(candidates),
            "evaluations": len(candidates) * 5,
            "elapsed_seconds": 1,
            "candidates": candidates,
            **overrides,
        }
        path = self.root / name
        path.write_text(json.dumps(run))
        return path

    def test_subset_and_reversed_order_refresh_endpoints_and_hull(self):
        search = self.write_run(
            "sweep", ["Na", "Cl"], [(self.na, -1), (self.cl, -4), (self.salt, -4)]
        )
        subset = self.write_run("element", ["Na"], [(self.na * [1, 2, 1], -2)])
        compound = Structure(Lattice.cubic(5), ["Cl", "Na", "Na"], [[0] * 3, [0.3] * 3, [0.6] * 3])
        fixed = self.write_run("larger", ["Cl", "Na"], [(compound, -3)])
        paths = [search, subset, fixed]
        result = pool(paths)
        self.assertEqual(json.dumps(result, allow_nan=False), json.dumps(pool(paths)))
        self.assertEqual(result["elements"], ["Na", "Cl"])
        self.assertIn([2, 1], result["atom_counts"])
        self.assertIn([2, 0], result["atom_counts"])
        self.assertEqual(result["elemental_references"], [4, 2])
        self.assertTrue(result["variable_composition"])
        self.assertEqual(result["attempts"], 5)
        rows = result["candidates"]
        self.assertEqual([c["id"] for c in rows], [1, 2, 3, 4, 5])
        self.assertAlmostEqual(rows[0]["above_hull_ev_per_atom"], 1)
        self.assertAlmostEqual(rows[2]["formation_ev_per_atom"], -1)
        self.assertAlmostEqual(rows[4]["above_hull_ev_per_atom"], 1 / 3)
        self.assertEqual(rows[4]["source_index"], 2)
        self.assertEqual(rows[4]["source_candidate_id"], 1)
        self.assertEqual(rows[4]["source_sha256"], hashlib.sha256(fixed.read_bytes()).hexdigest())
        self.assertEqual(len(build_payload(result, "pool.json")["candidates"]), 5)

    def test_fixed_formula_supercell_and_distinct_polymorph(self):
        repeated = self.salt * [2, 1, 1]
        repeated.translate_sites(range(4), [0.4, 0.2, 0.1])
        fcc = Structure([[0, 3, 3], [3, 0, 3], [3, 3, 0]], ["Na", "Cl"], [[0] * 3, [0.5] * 3])
        first = self.write_run("seed1", ["Cl", "Na"], [(self.salt, -4), (fcc, -4.2)])
        second = self.write_run("seed2", ["Na", "Cl"], [(repeated, -4.1)])
        result = pool([first, second])
        self.assertFalse(result["variable_composition"])
        self.assertIsNone(result["elemental_references"])
        self.assertEqual(len(result["families"]), 2)
        first, distinct, better = result["candidates"]
        self.assertEqual(first["space_group_number"], 221)
        self.assertEqual(distinct["space_group_number"], 225)
        self.assertEqual(first["family_id"], better["id"])
        self.assertEqual(first["family_size"], 2)
        self.assertTrue(better["family_representative"])
        self.assertFalse(first["family_representative"])
        self.assertEqual(distinct["family_size"], 1)
        self.assertIsNone(first["above_hull_ev_per_atom"])
        self.assertEqual(result["families"][1]["member_ids"], [3, 1])

    def test_incomplete_search_clears_inherited_hull(self):
        search = self.write_run(
            "sweep",
            ["Na", "Cl"],
            [(self.na, -1), (self.salt, -4)],
            atom_counts=[[1, 0], [0, 1], [1, 1]],
        )
        result = pool([search])
        self.assertTrue(result["variable_composition"])
        self.assertIsNone(result["elemental_references"])
        self.assertIn("Missing elemental references for Cl", " ".join(result["warnings"]))
        self.assertIn("[0, 1]", " ".join(result["warnings"]))
        for row in result["candidates"]:
            self.assertIsNone(row["formation_ev_per_atom"])
            self.assertIsNone(row["above_hull_ev_per_atom"])

    def test_model_and_plan_validation(self):
        first = self.write_run("first", ["Na"], [(self.na, -2)])
        for override, error in (
            ({"model": "other"}, "different model"),
            ({"weights_sha256": None}, "SHA-256"),
            ({"weights_sha256": "0" * 64}, "weights"),
            ({"atom_counts": [[2]]}, "plan"),
        ):
            with self.subTest(override=override):
                second = self.write_run("second", ["Na"], [(self.na, -1)], **override)
                with self.assertRaisesRegex(ValueError, error):
                    pool([first, second])

    def test_bounded_comparisons_keep_all_minima(self):
        search = self.write_run("search", ["Na"], [(self.na, -i) for i in range(8)])
        with (
            patch("crystal_search.pool.MAX_COMPARISONS", 2),
            patch("crystal_search.pool.StructureMatcher.fit", return_value=False) as fit,
        ):
            result = pool([search])
        self.assertLessEqual(fit.call_count, 2 * 8)
        self.assertEqual(len(result["candidates"]), 8)
        self.assertIn("Limited family matching", " ".join(result["warnings"]))


if __name__ == "__main__":
    unittest.main()
