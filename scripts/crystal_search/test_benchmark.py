# SPDX-License-Identifier: MIT OR Apache-2.0
# /// script
# requires-python = "==3.12.*"
# dependencies = ["pymatgen-core==2026.12.15", "requests==2.34.2"]
# ///
"""Offline tests using synthetic structures, energies and MP-shaped documents."""

import gzip
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from pymatgen.core import Lattice, Structure  # ty: ignore[import-not-found]

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search.reference import MACE, MODEL, diagnose
from crystal_search.snapshot import THERMO, archive_documents, freeze
from crystal_search.snapshot import main as snapshot_main
from crystal_search.validate import close_match, score

SOURCE = {"source": "synthetic", "database_version": "test"}


def document(label, structure, energy):
    return {
        "material_id": label,
        "energy_type": "GGA",
        "thermo_type": THERMO,
        "deprecated": False,
        "origins": [],
        "builder_meta": {},
        "energy_per_atom": energy,
        "formation_energy_per_atom": -1.1,
        "energy_above_hull": 0.0,
        "entries": {
            "GGA": {
                "data": {"task_id": "task-test"},
                "structure": structure.as_dict(),
                "energy": energy * len(structure) + 0.1,
                "correction": -0.1,
                "energy_adjustments": [],
            }
        },
    }


def candidate(idx, structure, energy):
    return {
        "id": idx,
        "species": [site.specie.symbol for site in structure],
        "cell_ang": structure.lattice.matrix.tolist(),
        "positions_ang": structure.cart_coords.tolist(),
        "energy_ev_per_atom": energy,
        "formation_ev_per_atom": None,
        "above_hull_ev_per_atom": None,
    }


class BenchmarkTests(unittest.TestCase):
    def setUp(self):
        self.si = Structure(
            [[0, 2.7, 2.7], [2.7, 0, 2.7], [2.7, 2.7, 0]],
            ["Si", "Si"],
            [[0, 0, 0], [0.25] * 3],
        )
        self.simple = Structure(Lattice.cubic(3), ["Si"], [[0] * 3])
        self.diamond = document("diamond", self.si, -6.0)
        self.snapshot = freeze(["Si"], [document("cubic", self.simple, -5.8), self.diamond], SOURCE)
        self.result = {
            "model": "test",
            "elements": ["Si"],
            "atom_counts": [[1], [4]],
            "candidates": [],
        }

    def test_rank_origin_supercell_and_independent_energy_offsets(self):
        shifted = self.si * [1, 2, 1]
        shifted.translate_sites(range(4), [0.43, 0.71, 0.91])
        shifted.scale_lattice(1.03 * shifted.volume)
        self.result["candidates"] = [candidate(8, self.simple, 50.0), candidate(9, shifted, 50.1)]
        group = score(self.snapshot, self.result, "Si")["compositions"][0]
        self.assertEqual(group["target_id"], "diamond")
        self.assertTrue(group["target_representable"])
        self.assertEqual(group["target_rank"], 2)
        self.assertTrue(group["top_5"])
        self.assertFalse(group["top_1"])
        diamond, cubic = group["references"]
        self.assertAlmostEqual(diamond["matches"][0]["volume_error_percent"], 3.0)
        self.assertAlmostEqual(diamond["matches"][0]["rms_normalized"], 0.0)
        self.assertNotIn("formation_error_mev_per_atom", diamond["matches"][0])
        self.assertAlmostEqual(cubic["matches"][0]["gap_error_mev_per_atom"], -300.0)

    def test_empty_search_and_unrepresentable_target(self):
        self.result["atom_counts"] = [[1]]
        group = score(self.snapshot, self.result)["compositions"][0]
        self.assertFalse(group["target_representable"])
        self.assertFalse(group["any_rank"])
        self.assertFalse(group["top_5"])
        self.assertIsNone(group["target_rank"])
        self.assertIsNone(group["close_target_rank"])
        self.assertEqual(group["close_target_count"], 0)

    def test_close_match_bounds_and_secondary_ranking(self):
        for error in (-10.0, 10.0):
            self.assertTrue(close_match(dict(rms_normalized=0.10, volume_error_percent=error)))
            self.assertFalse(close_match(dict(rms_normalized=0.101, volume_error_percent=error)))
            self.assertFalse(close_match(dict(rms_normalized=0, volume_error_percent=1.01 * error)))

        expanded = self.si.copy()
        expanded.scale_lattice(1.68 * expanded.volume)
        self.result["atom_counts"] = [[2], [4]]
        self.result["candidates"] = [
            candidate(1, expanded, -6.1),
            candidate(2, self.si, -6),
            candidate(3, self.si * [2, 1, 1], -5.9),
        ]
        group = score(self.snapshot, self.result, "Si")["compositions"][0]
        self.assertTrue(group["top_1"])
        self.assertEqual(group["target_rank"], 1)
        self.assertEqual(group["close_target_rank"], 2)
        self.assertEqual(group["close_target_count"], 2)
        self.assertEqual(group["matched_candidates"], 3)
        self.assertEqual(group["close_matched_candidates"], 2)
        self.assertEqual(group["close_matched_references"], 1)
        matches = group["references"][0]["matches"]
        self.assertEqual([m["close"] for m in matches], [False, True, True])
        self.assertAlmostEqual(matches[0]["volume_error_percent"], 68)

    def test_binary_comparison_requires_matching_geometry(self):
        salt = Structure(self.si.lattice, ["Na", "Cl"], [[0] * 3, [0.5] * 3])
        other = Structure(Lattice.cubic(3), ["Cl", "Na"], [[0] * 3, [0.5] * 3])
        docs = [document("salt", salt, -5.0)]
        for element in ("Cl", "Na"):
            docs.append(document(element, Structure(other.lattice, [element], [[0] * 3]), -3))
        snapshot = freeze(["Cl", "Na"], docs, SOURCE)
        hit = candidate(3, salt, -7)
        hit.update(formation_ev_per_atom=-1.0, above_hull_ev_per_atom=0.03)
        result = {
            "model": "test",
            "elements": ["Na", "Cl"],
            "atom_counts": [[1, 1], [1, 0], [0, 1]],
            "candidates": [candidate(1, other, -8), hit],
        }
        groups = {g["formula"]: g for g in score(snapshot, result)["compositions"]}
        self.assertEqual(groups["Na"]["candidate_count"], 0)
        self.assertEqual(groups["NaCl"]["matched_candidates"], 1)
        (match,) = groups["NaCl"]["references"][0]["matches"]
        self.assertEqual(match["rank"], 2)
        self.assertAlmostEqual(match["formation_error_mev_per_atom"], 100.0)
        self.assertAlmostEqual(match["above_hull_error_mev_per_atom"], 30.0)

    def test_sampled_hull_checked_independently(self):
        na = Structure(Lattice.cubic(3), ["Na"], [[0] * 3])
        cl = Structure(Lattice.cubic(4), ["Cl"], [[0] * 3])
        salt = Structure(self.si.lattice, ["Na", "Cl"], [[0] * 3, [0.5] * 3])
        phases = [na, cl, salt]
        snapshot = freeze(
            ["Na", "Cl"], [document(str(i), s, -2) for i, s in enumerate(phases)], SOURCE
        )
        rows = [
            candidate(i, s, e) for i, (s, e) in enumerate(zip(phases, [-2, -4, -5], strict=True))
        ]
        result = {
            "model": "test",
            "elements": ["Cl", "Na"],
            "variable_composition": True,
            "candidates": rows,
        }
        for row, formation in zip(rows, [0, 0, -2], strict=True):
            row.update(formation_ev_per_atom=formation, above_hull_ev_per_atom=0)
        score(snapshot, result)
        rows[2]["above_hull_ev_per_atom"] = 0.02
        with self.assertRaisesRegex(ValueError, "above_hull"):
            score(snapshot, result)
        rows.pop(0)
        with self.assertRaisesRegex(ValueError, "formation"):
            score(snapshot, result)
        for row in rows:
            row.update(formation_ev_per_atom=None, above_hull_ev_per_atom=None)
        score(snapshot, result)

    def test_exclusions_and_inconsistent_corrections(self):
        mixed = Structure(self.si.lattice, [{"Na": 0.5, "Si": 0.5}], [[0] * 3])
        docs = [
            self.diamond,
            dict(self.diamond, material_id="old", deprecated=True),
            dict(self.diamond, material_id="scan", thermo_type="R2SCAN"),
            document("disordered", mixed, -5),
        ]
        frozen = freeze(["Si"], docs, SOURCE)
        self.assertEqual(len(frozen["references"]), 1)
        self.assertEqual(len(frozen["excluded"]), 3)
        with self.assertRaisesRegex(ValueError, "inconsistent"):
            freeze(["Si"], [dict(self.diamond, energy_per_atom=999)], SOURCE)
        with self.assertRaisesRegex(ValueError, "elemental"):
            freeze(["Si", "Na"], [self.diamond], SOURCE)
        self.snapshot["references"][0]["thermo_type"] = "R2SCAN"
        with self.assertRaisesRegex(ValueError, "Mixed"):
            score(self.snapshot, self.result)

    def test_ternary_snapshot_includes_all_subsystems(self):
        systems = {"Al", "Li", "O", "Al-Li", "Al-O", "Li-O", "Al-Li-O"}
        docs = [
            document(e, Structure(self.simple.lattice, [e], [[0] * 3]), -2)
            for e in ("Li", "Al", "O")
        ]
        for source, args in [("archive_documents", []), ("api_documents", ["--live"])]:
            with self.subTest(source=source), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "snapshot.json"
                argv = ["snapshot.py", "Li-Al-O", "--out", str(path), *args]
                with (
                    patch(
                        f"crystal_search.snapshot.{source}", return_value=(docs, SOURCE)
                    ) as fetch,
                    patch.object(sys, "argv", argv),
                    patch("builtins.print"),
                ):
                    snapshot_main()
                fetch.assert_called_once_with(systems)
                self.assertEqual(json.loads(path.read_text())["elements"], ["Al", "Li", "O"])

    def test_ternary_hulls_include_binary_competitors(self):
        # Equal parts of the three binaries give LiAlO at -1 eV/atom formation energy.
        phases = [
            (["Li"], -1, 0, 0),
            (["Al"], -2, 0, 0),
            (["O"], -3, 0, 0),
            (["Li", "Al"], -2.5, -1, 0),
            (["Li", "O"], -3, -1, 0),
            (["Al", "O"], -3.5, -1, 0),
            (["Li", "Al", "O"], -2.75, -0.75, 0.25),
        ]
        positions = [[0] * 3, [0.5] * 3, [0.2, 0.4, 0.7]]
        docs, rows, totals = [], [], []
        for i, (species, energy, formation, above) in enumerate(phases):
            structure = Structure(Lattice.cubic(4), species, positions[: len(species)])
            doc = document(str(i), structure, energy)
            doc.update(formation_energy_per_atom=formation, energy_above_hull=above)
            docs.append(doc)
            row = candidate(i, structure, energy)
            row.update(formation_ev_per_atom=formation, above_hull_ev_per_atom=above)
            rows.append(row)
            totals.append(energy * len(species))

        snapshot = freeze(["Al", "Li", "O"], docs, SOURCE)
        result = {
            "model": "test",
            "elements": ["Li", "Al", "O"],
            "atom_counts": [[1, 1, 1], [1, 1, 2]],
            "variable_composition": True,
            "candidates": rows,
        }
        (group,) = score(snapshot, result, "LiAlO")["compositions"]
        self.assertTrue(group["target_representable"])
        self.assertTrue(group["top_1"])
        (match,) = group["references"][0]["matches"]
        self.assertAlmostEqual(match["above_hull_ev_per_atom"], 0.25)
        rows[-1]["above_hull_ev_per_atom"] = 0
        with self.assertRaisesRegex(ValueError, "above_hull"):
            score(snapshot, result)
        del rows[2]
        with self.assertRaisesRegex(ValueError, "formation"):
            score(snapshot, result)
        for row in rows:
            row.update(formation_ev_per_atom=None, above_hull_ev_per_atom=None)
        score(snapshot, result)

        with patch("crystal_search.reference.fixed_energies", return_value=({}, totals)) as run:
            report = diagnose(snapshot, "reshiki", 3)
            self.assertEqual(report["model_hull_vertices"], ["0", "1", "2", "3", "4", "5"])
            del snapshot["references"][3]
            with self.assertRaisesRegex(ValueError, "Cannot reproduce MP above_hull"):
                diagnose(snapshot, "reshiki", 3)
            run.assert_called_once()

    def test_duplicate_material_and_thermo_ids(self):
        with self.assertRaisesRegex(ValueError, "Duplicate MP material_id"):
            freeze(["Si"], [self.diamond, self.diamond], SOURCE)
        first = dict(self.diamond, thermo_id="shared")
        second = dict(first, material_id="different")
        with self.assertRaisesRegex(ValueError, "Duplicate MP thermo_id"):
            freeze(["Si"], [first, second], SOURCE)

    def test_reference_single_points_and_independent_hulls(self):
        lattice = Lattice.cubic(4)
        salt = Structure(lattice, ["Na", "Cl"], [[0] * 3, [0.5] * 3])
        other = Structure(lattice, ["Na", "Cl"], [[0] * 3, [0.4] * 3])
        docs = [
            dict(
                document("a", Structure(lattice, ["Na"], [[0] * 3]), -3),
                formation_energy_per_atom=0,
            ),
            dict(
                document("b", Structure(lattice, ["Cl"], [[0] * 3]), -3),
                formation_energy_per_atom=0,
            ),
            dict(document("c", salt, -4), formation_energy_per_atom=-1),
            dict(document("d", other, -3.8), formation_energy_per_atom=-0.8, energy_above_hull=0.2),
        ]
        snapshot = freeze(["Na", "Cl"], docs, SOURCE)
        # Total energies on the model's own scale. Its endpoints average to zero.
        totals = iter([-1.0, 1.0, -1.8, 0.2])

        device, model = "cpu", MODEL

        def simulate(command, **kwargs):
            self.assertEqual(command[1:3], ["--cli", "simulate"])
            options = ["--task", "energy", "--device", device, "--model", model]
            self.assertEqual(command[4:], options + ["--batch"])
            lines = Path(command[3]).read_text().splitlines()
            frames = []
            while lines:
                self.assertIn('pbc="T T T"', lines[1])
                n = int(lines[0])
                frames.append(
                    {"atoms": n, "cell_ang": lattice.matrix.tolist(), "energy_ev": next(totals)}
                )
                lines = lines[n + 2 :]
            data = {
                "model": model,
                "task": "energy",
                "engine": "test",
                "weights_sha256": "abc",
                "backend": device,
            }
            self.assertEqual([r["atoms"] for r in frames], [1, 1, 2, 2])
            data.update(batch=True, frames=len(frames), results=frames)
            return Mock(stdout=json.dumps(data))

        with patch("crystal_search.reference.subprocess.run", side_effect=simulate):
            report = diagnose(snapshot, "reshiki", 2)
        self.assertEqual(report["model_hull_vertices"], ["a", "b", "c"])
        self.assertAlmostEqual(report["references"][-1]["model"]["above_hull_ev_per_atom"], 1.0)
        self.assertAlmostEqual(
            report["errors"]["corrected_mp"]["formation_mae_mev_per_atom"], 250.0
        )
        self.assertAlmostEqual(
            report["errors"]["corrected_mp"]["above_hull_mae_mev_per_atom"], 200.0
        )
        self.assertAlmostEqual(
            report["errors"]["uncorrected_mp"]["formation_mae_mev_per_atom"], 275.0
        )
        device, model = "gpu", MACE
        snapshot["references"][0]["functional"] = "GGA+U"
        totals = iter([-1.0, 1.0, -1.8, 0.2])
        with patch("crystal_search.reference.subprocess.run", side_effect=simulate):
            mixed = diagnose(snapshot, "reshiki", 2, MACE)
        self.assertIsNone(mixed["uncorrected_mp_hull_vertices"])
        self.assertNotIn("uncorrected_mp", mixed["errors"])
        with patch("crystal_search.reference.subprocess.run") as launch:
            with self.assertRaisesRegex(ValueError, "Largest reference"):
                diagnose(snapshot, "reshiki", 1)
            del snapshot["references"][2]
            with self.assertRaisesRegex(ValueError, "Cannot reproduce MP"):
                diagnose(snapshot, "reshiki", 2)
            launch.assert_not_called()

    def test_archive_requires_all_manifest_records(self):
        record = {
            "thermo_id": "test",
            "thermo_type": THERMO,
            "nelements": 1,
            "symmetry_number": 1,
            "chemsys": "Si",
        }
        manifest = Mock(content=gzip.compress(json.dumps(record).encode()))
        missing = Mock(content=gzip.compress(b""))
        with patch("crystal_search.snapshot.requests.get", side_effect=[manifest, missing]):
            with self.assertRaisesRegex(ValueError, "manifest"):
                archive_documents({"Si"})


if __name__ == "__main__":
    unittest.main()
