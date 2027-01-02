# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "spglib==2.8.0"]
# ///
"""Offline synthetic tests for cross-model geometry coverage."""

import json
import sys
import unittest
from copy import deepcopy
from pathlib import Path
from unittest.mock import patch

from pymatgen.core import Lattice, Structure  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.coverage import coverage


def run(model, phases, elements=("Na", "Cl")):
    return {
        "elements": list(elements),
        "model": model,
        "weights_sha256": model[0] * 64,
        "attempts": len(phases) + 1,
        "evaluations": len(phases) * 5,
        "elapsed_seconds": 1.25,
        "candidates": [
            {
                "id": i,
                "species": [site.specie.symbol for site in s],
                "cell_ang": s.lattice.matrix.tolist(),
                "positions_ang": s.cart_coords.tolist(),
                "energy_ev_per_atom": -i,
            }
            for i, s in enumerate(phases, 1)
        ],
    }


class CoverageTests(unittest.TestCase):
    def setUp(self):
        lattice = Lattice.cubic(4)
        self.na = Structure(lattice, ["Na"], [[0] * 3])
        self.cl = Structure(lattice, ["Cl"], [[0] * 3])
        self.salt = Structure(lattice, ["Na", "Cl"], [[0] * 3, [0.5] * 3])

    def test_supercell_overlap_and_local_ids(self):
        supercell = self.salt * [2, 1, 1]
        supercell.translate_sites(range(4), [0.1, 0.2, 0.3])
        supercell = Structure.from_sites(list(reversed(supercell)))
        sources = [
            run("a", [supercell, self.na, self.na]),
            run("b", [self.salt, self.cl], ("Cl", "Na")),
            run("a", [self.salt]),
        ]
        original = deepcopy(sources)
        report = coverage(sources)
        self.assertEqual(sources, original)
        self.assertEqual(json.loads(json.dumps(report, allow_nan=False)), report)
        self.assertEqual(report["candidate_count"], 6)
        self.assertEqual(report["family_count"], 3)
        self.assertEqual(report["unique_families"], 2)
        self.assertEqual(report["shared_families"], 1)
        salt = next(f for f in report["families"] if f["formula"] == "NaCl")
        self.assertCountEqual(
            salt["members"], [{"source_index": i, "candidate_id": 1} for i in range(3)]
        )
        self.assertIn(salt["representative"], salt["members"])
        self.assertNotEqual(salt["representative"]["source_index"], 0)
        self.assertEqual([r["family_count"] for r in report["sources"]], [2, 2, 1])
        self.assertEqual([r["unique_families"] for r in report["sources"]], [1, 1, 0])
        self.assertEqual([r["shared_families"] for r in report["sources"]], [1, 1, 1])
        self.assertEqual([p["jaccard"] for p in report["pairwise"]], [1 / 3, 0.5, 0.5])
        self.assertEqual(report["pairwise"][0]["source_indices"], [0, 1])

    def test_order_and_energy_independence(self):
        # The endpoints differ by more than ltol, but the middle matches both.
        phases = [Structure(Lattice.cubic(a), ["Na"], [[0] * 3]) for a in (4, 4.25, 4.5)]
        sources = [run("a", phases[:2]), run("b", phases[2:])]
        baseline = coverage(sources)
        for source in sources:
            source["candidates"].reverse()
            for row in source["candidates"]:
                row["energy_ev_per_atom"] = -100 * row["energy_ev_per_atom"] + 1000
        self.assertEqual(coverage(sources), baseline)
        reversed_report = coverage(sources[::-1])
        for family in reversed_report["families"]:
            for member in [family["representative"], *family["members"]]:
                member["source_index"] = 1 - member["source_index"]
        self.assertEqual(reversed_report["families"], baseline["families"])
        endpoints = coverage([run("a", phases[::2])])
        self.assertEqual(endpoints["family_count"], 2)
        self.assertFalse(endpoints["matcher"]["scale"])

    def test_same_stoichiometry_different_sites(self):
        distorted = Structure(Lattice.cubic(4), ["Na", "Cl"], [[0] * 3, [0.5, 0.5, 0]])
        report = coverage([run("a", [self.salt]), run("a", [distorted])])
        self.assertEqual(report["shared_families"], 0)
        self.assertEqual(report["family_count"], 2)

    def test_no_comparison_limit(self):
        with patch("crystal_search.coverage.StructureMatcher.fit", return_value=False) as fit:
            report = coverage([run("a", [self.na] * 26)])
        self.assertEqual(fit.call_count, 26 * 25 // 2)
        self.assertEqual(report["matcher"]["comparisons"], fit.call_count)

    def test_empty_runs(self):
        report = coverage([run("a", []), run("b", [])])
        self.assertEqual(report["families"], [])
        self.assertIsNone(report["pairwise"][0]["jaccard"])

    def test_invalid_input(self):
        source = run("a", [self.salt, self.na])
        source["candidates"][1]["id"] = 1
        with self.assertRaisesRegex(ValueError, "Duplicate candidate ID"):
            coverage([source])
        with self.assertRaisesRegex(ValueError, "in-system"):
            coverage([run("a", [self.salt], ("Na",))])
        with self.assertRaisesRegex(ValueError, "distinct element"):
            coverage([run("a", [self.salt], ("Na", "Na"))])


if __name__ == "__main__":
    unittest.main()
