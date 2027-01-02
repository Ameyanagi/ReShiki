# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15"]
# ///
"""Offline tests for substitutional doping of synthetic crystals."""

import contextlib
import io
import json
import math
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from pymatgen.core import Lattice, Structure  # ty: ignore[import-not-found]
from pymatgen.core.structure_matcher import StructureMatcher  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search import dope

ROCKSALT = Structure.from_spacegroup(
    "Fm-3m", Lattice.cubic(5.64), ["Na", "Cl"], [[0, 0, 0], [0.5, 0.5, 0.5]]
)
# Distinct sites with no symmetry beyond lattice translations.
TRICLINIC = Structure(
    Lattice.from_parameters(4, 5, 6, 80, 95, 105),
    ["Na", "Na", "Cl"],
    [[0.03, 0.01, 0.02], [0.41, 0.56, 0.37], [0.71, 0.23, 0.68]],
)


def search_result(structure):
    return {
        "model": dope.MODEL,
        "candidates": [
            {
                "id": 7,
                "species": [site.specie.symbol for site in structure],
                "cell_ang": structure.lattice.matrix.tolist(),
                "positions_ang": structure.cart_coords.tolist(),
                "energy_ev_per_atom": -1.0,
            }
        ],
    }


class DopeTests(unittest.TestCase):
    def run_cli(self, *extra, structure=ROCKSALT, run=None):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        source, out = directory / "result.json", directory / "out"
        source.write_text(json.dumps(search_result(structure)))
        arguments = ["--result", str(source), "--candidate", "7", "--host", "Na"]
        arguments += ["--dopant", "K", "--repeat", "1,1,1", "--out", str(out), *extra]
        with (
            patch.object(subprocess, "run", side_effect=run or AssertionError("unexpected run")),
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            code = dope.main(arguments)
        return code, out, json.loads((out / "result.json").read_text())

    def test_equivalent_sites_collapse_to_one(self):
        rows, coverage = dope.generate(ROCKSALT, "Na", "K", (2, 1, 1))
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["equivalent_combinations"], 8)
        self.assertEqual(coverage["fraction_represented"], 1)
        self.assertEqual(rows[0]["species"].count("K"), 1)
        self.assertEqual(rows[0]["species"].count("Na"), 7)
        self.assertAlmostEqual(coverage["unrelaxed_image_distance_ang"], 5.64)
        self.assertIsNone(rows[0]["unrelaxed_min_dopant_distance_ang"])
        nearest = rows[0]["unrelaxed_dopant_nearest_ang"][0]
        self.assertAlmostEqual(nearest["Cl"], 2.82)
        self.assertAlmostEqual(nearest["Na"], 5.64 / math.sqrt(2))

    def test_low_symmetry_sites_stay_distinct(self):
        rows, coverage = dope.generate(TRICLINIC, "Na", "K", (2, 2, 1))
        self.assertEqual([row["equivalent_combinations"] for row in rows], [4, 4])
        self.assertEqual(coverage["undoped_supercell_space_group"], "P1")

    def test_pairs_match_an_independent_structure_comparison(self):
        for parent, repeat in ((ROCKSALT, (2, 1, 1)), (TRICLINIC, (2, 2, 1))):
            with self.subTest(parent.formula):
                rows, coverage = dope.generate(parent, "Na", "K", repeat, 2, max_structures=999)
                self.assertEqual(
                    sum(row["equivalent_combinations"] for row in rows), math.comb(8, 2)
                )
                self.assertEqual(coverage["fraction_represented"], 1)
                matcher = StructureMatcher(
                    ltol=1e-3, stol=1e-3, angle_tol=0.01, primitive_cell=False, scale=False
                )
                structures = [
                    Structure(
                        row["cell_ang"],
                        row["species"],
                        row["positions_ang"],
                        coords_are_cartesian=True,
                    )
                    for row in rows
                ]
                self.assertEqual(len(matcher.group_structures(structures)), len(rows))

    def test_truncation_spans_distances_and_reports_coverage(self):
        full, _ = dope.generate(ROCKSALT, "Na", "K", (2, 2, 2), 2, max_structures=999)
        rows, coverage = dope.generate(ROCKSALT, "Na", "K", (2, 2, 2), 2, max_structures=2)
        key = "unrelaxed_min_dopant_distance_ang"
        self.assertEqual([row[key] for row in rows], [full[0][key], full[-1][key]])
        self.assertEqual(coverage["inequivalent_total"], len(full))
        self.assertLess(coverage["fraction_represented"], 1)

    def test_large_spaces_are_sampled_reproducibly(self):
        def sample():
            return dope.generate(ROCKSALT, "Na", "K", (2, 2, 2), 6, max_combinations=100)

        rows, coverage = sample()
        self.assertEqual((rows, coverage), sample())
        self.assertEqual(coverage["method"], "sampled")
        self.assertIsNone(coverage["inequivalent_total"])
        self.assertEqual(coverage["combinations"], math.comb(32, 6))
        self.assertLess(coverage["fraction_represented"], 1)

    def test_minimum_distance(self):
        rows, coverage = dope.generate(
            ROCKSALT, "Na", "K", (2, 2, 2), 2, min_dopant_distance=5, max_structures=999
        )
        self.assertGreater(coverage["below_min_dopant_distance"], 0)
        self.assertTrue(all(row["unrelaxed_min_dopant_distance_ang"] >= 5 for row in rows))
        with self.assertRaisesRegex(ValueError, "Increase --repeat"):
            dope.generate(ROCKSALT, "Na", "K", (1, 1, 1), 1, min_dopant_distance=6)
        with self.assertRaisesRegex(ValueError, "largest separation found"):
            dope.generate(ROCKSALT, "Na", "K", (2, 2, 2), 2, min_dopant_distance=10)

    def test_rejects_invalid_requests(self):
        for arguments in (("Na", "Na"), ("Li", "K"), ("Na", "K", (1, 1, 1), 5)):
            with self.subTest(arguments), self.assertRaises(ValueError):
                dope.generate(ROCKSALT, *arguments)
        with self.assertRaisesRegex(ValueError, "limit"):
            dope.generate(ROCKSALT, "Na", "K", (9, 9, 9))
        with self.assertRaisesRegex(ValueError, "Available: 7"):
            dope.parent_structure(search_result(ROCKSALT), 1)

    def test_unrelaxed_files_claim_no_energy(self):
        code, out, report = self.run_cli()
        self.assertEqual(code, 0)
        row = report["candidates"][0]
        self.assertEqual(row["status"], "unrelaxed")
        for key in ("energy_ev_per_atom", "fmax_ev_per_ang", "stress_max_gpa", "backend"):
            self.assertIsNone(row[key])
        self.assertIsNone(report["model"])
        self.assertEqual(report["source"]["candidate_id"], 7)
        count, comment, *atoms = (out / "candidate-1.extxyz").read_text().splitlines()
        self.assertEqual(int(count), len(atoms))
        self.assertIn("status=unrelaxed", comment)
        self.assertNotIn("energy", comment)
        self.assertEqual([line.split()[0] for line in atoms], row["species"])
        cif = Structure.from_file(out / "candidate-1.cif")
        self.assertEqual(cif.composition.as_dict(), {"Na": 3, "K": 1, "Cl": 4})
        self.assertIn("unrelaxed", (out / "candidate-1.cif").read_text().splitlines()[0])
        # A doped result can seed another substitution.
        self.assertEqual(len(dope.parent_structure(report, 1)), 8)

    def test_relaxation_records_measured_values(self):
        commands = []

        def simulate(command, **_):
            commands.append(command)
            lines = Path(command[3]).read_text().splitlines()
            positions = [[float(x) + 0.1 for x in line.split()[1:4]] for line in lines[2:]]
            summary = {
                "model": dope.MODEL,
                "task": "cell-optimize",
                "atoms": len(positions),
                "positions_ang": positions,
                "cell_ang": [[5.8, 0, 0], [0, 5.8, 0], [0, 0, 5.8]],
                "energy_ev": -24.0,
                "fmax_ev_per_ang": 0.04,
                "pressure_gpa": 0.02,
                "converged": len(commands) > 1,
                "steps": 9,
                "backend": "synthetic CPU",
            }
            return subprocess.CompletedProcess(command, 0, json.dumps(summary), "")

        code, out, report = self.run_cli(
            "--count", "2", "--relax", "cell-optimize", "--device", "cpu", "--steps", "9",
            structure=TRICLINIC * (2, 1, 1), run=simulate,
        )  # fmt: skip
        self.assertEqual(code, 0)
        self.assertEqual(
            commands[0][4:],
            ["--model", dope.MODEL, "--task", "cell-optimize", "--device", "cpu", "--steps", "9"],
        )
        rows = report["candidates"]
        self.assertEqual(len(rows), len(commands))
        # The first job did not converge, so it sorts last.
        self.assertEqual((rows[-1]["id"], rows[-1]["status"]), (1, "unconverged"))
        self.assertEqual(rows[0]["status"], "relaxed")
        self.assertEqual(rows[0]["energy_ev_per_atom"], -4.0)
        self.assertEqual(rows[0]["fmax_ev_per_ang"], 0.04)
        self.assertEqual(rows[0]["cell_ang"][0], [5.8, 0, 0])
        final = (out / f"candidate-{rows[0]['id']}.extxyz").read_text()
        self.assertIn("status=relaxed energy=-24.0", final)
        self.assertTrue((out / f"candidate-{rows[0]['id']}-unrelaxed.extxyz").is_file())

    def test_failed_relaxation_keeps_the_unrelaxed_structure(self):
        def fail(command, **_):
            return subprocess.CompletedProcess(command, 1, "", "download the model")

        code, out, report = self.run_cli("--relax", "optimize", run=fail)
        self.assertEqual(code, 1)
        row = report["candidates"][0]
        self.assertEqual(row["status"], "unrelaxed")
        self.assertIsNone(row["energy_ev_per_atom"])
        self.assertEqual(row["relaxation"]["error"], "download the model")
        self.assertTrue((out / "candidate-1.cif").is_file())


if __name__ == "__main__":
    unittest.main()
