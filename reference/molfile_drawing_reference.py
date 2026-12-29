"""Native MOL-to-drawing passes, independent of the Rust parser and transport."""

import json
import sys
from pathlib import Path
from typing import TYPE_CHECKING
from unittest.mock import patch

from rdkit import Chem, RDLogger, rdBase
from rdkit.Chem import rdCIPLabeler

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import support.frozen_radicals  # noqa: F401  (before check_supported is imported)

from engine import worker

if TYPE_CHECKING or __package__:
    from .molfile_generic_reference import (
        drawing_snapshot,
        generic_drawing_addition,
        generic_molecule_extension,
    )
    from .molfile_import_reference import cases, read
    from .molfile_restrictions_reference import generic_restriction
    from .perception_reference import snapshot
    from .support.coordination import COORDINATION_STEREO_VERSION, configuration
    from .support.cx_stereo_groups import query_renumbering, unwrapped_collision
else:
    from molfile_generic_reference import (
        drawing_snapshot,
        generic_drawing_addition,
        generic_molecule_extension,
    )
    from molfile_import_reference import cases, read
    from molfile_restrictions_reference import generic_restriction
    from perception_reference import snapshot
    from support.coordination import COORDINATION_STEREO_VERSION, configuration
    from support.cx_stereo_groups import query_renumbering, unwrapped_collision

# ReShiki keeps RDKit's legacy ring symmetrization; child processes inherit it.
Chem.SetUseLegacyRingFinding(True)


def drawing_document(original):
    """Let the frozen converter draw RDKit's fully assigned 3D centers."""
    if not original.GetConformer().Is3D():
        return worker.to_document(original)
    sites = {
        atom.GetIdx(): assignment
        for atom in original.GetAtoms()
        if (assignment := configuration(atom))
    }
    if not sites:
        return worker.to_document(original)
    check = worker.check_supported

    def supported(mol):
        # Lift only this tag refusal on a copy. Keep the actual 3D molecule
        # intact for Kekulization, wedging, CIP and the ordered ligand IDs.
        copy = Chem.RWMol(mol)
        for idx in sites:
            copy.GetAtomWithIdx(idx).SetChiralTag(Chem.ChiralType.CHI_UNSPECIFIED)
        check(copy)

    with patch.object(worker, "check_supported", supported):
        document = worker.to_document(original)
    document["version"] = COORDINATION_STEREO_VERSION
    for idx, (symbol, permutation) in sites.items():
        stereo = document["atoms"][idx]["stereo"]
        assert stereo["winding"] == "ccw"  # Frozen non-CW fallback.
        assert stereo["neighbors"] == [
            atom.GetIdx() + 1 for atom in original.GetAtomWithIdx(idx).GetNeighbors()
        ]
        stereo["winding"] = f"{symbol}{permutation}"
    return document


def emit(name, text):
    expected, labels, document, failure = None, None, None, None
    try:
        original = read(text)
        work = Chem.Mol(original)
        Chem.Kekulize(work, clearAromaticFlags=True)
        Chem.WedgeMolBonds(work, work.GetConformer())
        for obj in list(work.GetAtoms()) + list(work.GetBonds()):
            if obj.HasProp("_CIPCode"):
                obj.ClearProp("_CIPCode")
        expected = snapshot(work, "symmetric")
        rdCIPLabeler.AssignCIPLabels(work, maxRecursiveIterations=1_250_000)
        labels = dict(
            rdkit_version=rdBase.rdkitVersion,
            atoms=[
                a.GetProp("_CIPCode") if a.HasProp("_CIPCode") else None for a in work.GetAtoms()
            ],
            bonds=[
                dict(
                    code=b.GetProp("_CIPCode") if b.HasProp("_CIPCode") else None,
                    stereo=int(b.GetStereo()),
                    stereo_atoms=list(b.GetStereoAtoms()),
                )
                for b in work.GetBonds()
            ],
        )
        document = drawing_document(original)
    except (ValueError, RuntimeError, KeyError, OverflowError) as error:
        expected, failure = None, str(error)
    restriction = generic_restriction(text, original=expected is not None)
    extension = None
    if expected is None and failure == "Outside the existing editable chemistry contract":
        supported = generic_molecule_extension(text)
        if supported is not None:
            extension = dict(failure=failure, **drawing_snapshot(supported))
    original_drawing = extension["document"] if extension else document
    generic = (
        generic_drawing_addition(text, original_drawing)
        if restriction is None and original_drawing is not None
        else None
    )
    print(
        json.dumps(
            dict(
                name=name,
                text=text,
                expected=expected,
                labels=labels,
                document=document,
                failure=failure,
                restriction=restriction,
                extension=extension,
                generic=generic,
                renumbered=query_renumbering(
                    text,
                    expected is not None,
                    read,
                    "Outside the existing editable chemistry contract",
                ),
                unwrapped=unwrapped_collision(text),
            )
        )
    )


if __name__ == "__main__":
    RDLogger.DisableLog("rdApp.*")
    print(json.dumps(dict(rdkit_version=rdBase.rdkitVersion)))
    cases(emit)
