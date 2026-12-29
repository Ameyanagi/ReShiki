import unittest

from rdkit import rdBase
from support.coordination_import import NOTICE, expected_import

from engine.worker import handle


class CoordinationImportTests(unittest.TestCase):
    def reference(self, text, fmt="smiles"):
        with rdBase.BlockLogs():
            try:
                response = handle(dict(protocol=1, operation="import", format=fmt, text=text))
            except ValueError as error:
                return expected_import(text, fmt, None, str(error))
            return expected_import(text, fmt, response, None)

    def test_generated_coordination_drawing_version(self):
        result = self.reference("F[Pt@SP1](Cl)(Br)I")
        self.assertEqual(result["document"]["version"], 65)

    def test_axial_ligands_follow_the_trans_pair_without_changing_winding(self):
        for winding, opposite in (("TB10", 4), ("TB11", 5)):
            text = f"[Pt@{winding}](F)(Cl)(Br)(I)N"
            for fmt, source in (("smiles", text), ("rsmi", text + ">>C")):
                with self.subTest(winding=winding, fmt=fmt):
                    result = self.reference(source, fmt)
                    atoms = result["document"]["atoms"]
                    center = atoms[0]
                    self.assertEqual(center["stereo"]["winding"], winding)
                    for axis in ("x", "y"):
                        midpoint = (
                            atoms[2]["position"][axis] + atoms[opposite]["position"][axis]
                        ) / 2
                        self.assertAlmostEqual(midpoint, center["position"][axis])

    def test_ordered_ligands_and_mixed_validity(self):
        result = self.reference("F[Pt@'SP1](Cl)(Br)I>>F[Pt@SP1]", "rsmi")
        atoms = result["document"]["atoms"]
        self.assertEqual(atoms[1]["stereo"], dict(winding="SP1", neighbors=[1, 3, 4, 5]))
        self.assertIsNone(atoms[6]["stereo"])
        self.assertEqual(len(result["warnings"]), 2)
        self.assertIn("at Pt7", result["warnings"][0])
        self.assertEqual(result["warnings"][1], NOTICE)
        self.assertIn("@SP", result["analysis"]["smiles"])
        self.assertEqual(result["analysis"]["inchi"], "")
        self.assertEqual(result["analysis"]["inchikey"], "")

    def test_extension_does_not_promote_unsupported_assignments(self):
        for text in (
            "F[Pt@SP](Cl)(Br)I",
            "F[Pt@SP1](Cl)Br",
            "F[Pt@SP1](Cl)(Br)I |&1:1|",
            "F[Pt@SP1](Cl)(Br)I~C",
        ):
            with self.subTest(text=text):
                self.assertIsNone(self.reference(text))

    def test_organic_import_keeps_all_frozen_fields(self):
        text = "N[C@@H](C)C(=O)O"
        original = handle(dict(protocol=1, operation="import", format="smiles", text=text))
        self.assertEqual(self.reference(text), original)
