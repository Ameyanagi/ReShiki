"""Default native SMILES/CX chemistry and conformers, without worker code."""

import json
import math
import os
from pathlib import Path
from typing import TYPE_CHECKING

from rdkit import Chem, RDLogger, rdBase

if TYPE_CHECKING or __package__:
    from .cxsmarts_reference import cases as cx_cases
    from .cxsmiles_cases import cases as interaction_cases
    from .degenerate_cx_coordinates import CoordinateInput
    from .perception_reference import snapshot
    from .smiles_prepare_reference import all_cases as bare_cases
    from .support.coordination import TAG, unsupported_input
    from .support.cx_stereo_groups import renumber
    from .valence_reference import ORDERS
else:
    from cxsmarts_reference import cases as cx_cases
    from cxsmiles_cases import cases as interaction_cases
    from degenerate_cx_coordinates import CoordinateInput
    from perception_reference import snapshot
    from smiles_prepare_reference import all_cases as bare_cases
    from support.coordination import TAG, unsupported_input
    from support.cx_stereo_groups import renumber
    from valence_reference import ORDERS

# ReShiki keeps RDKit's legacy ring symmetrization; child processes inherit it.
Chem.SetUseLegacyRingFinding(True)


def cases():
    yield from bare_cases()
    for index, text in enumerate(cx_cases()):
        yield f"cx/{index}/{text}", text
    for index, text in enumerate(interaction_cases()):
        yield f"interactions/{index}/{text}", text
    for graph in ("C", "CCO", "[H]C", "F[C@](Cl)(Br)I", "[C:7]", "*", "[13*]"):
        for suffix in (" ethanol", "\tname", " | | named", " |$foo$|名前", "\nname", " \t酸\n"):
            yield f"names/{graph}{suffix!r}", graph + suffix
    if source := os.environ.get("RESHIKI_RDKIT_SOURCE"):
        directory = Path(source) / "Code/GraphMol/SmilesParse/test_data"
        for path in sorted(directory.glob("*.cxsmi")):
            for index, line in enumerate(path.read_text().splitlines()):
                if line:
                    yield f"source-cx/{path.name}/{index}", line


def without_degenerate_coordinates(text, mol):
    """Read the equivalent input before coordinates can affect CX stereo.

    Decide coincidence with explicit input hydrogens present, as #1046 does.
    Re-reading also restores wedge/wavy directions and stereo that RDKit may
    already have changed using the discarded conformers. Retained sections and
    every other annotation remain in their original order.
    """
    if not mol.GetNumConformers():
        return mol
    # Use the CX input that produced this oracle molecule, preserving any
    # earlier normalization (e.g. #1006 stereo-group IDs) when reading again.
    parsed_text = text[: text.index("|")] + mol.GetProp("_CXSMILES_Data")
    params = Chem.SmilesParserParams()
    params.sanitize = False
    params.removeHs = False
    source = Chem.MolFromSmiles(parsed_text, params)
    assert source is not None, "Accepted SMILES lost its coordinate source"
    coordinates = CoordinateInput(parsed_text)
    dropped = coordinates.dropped(source)
    if not dropped:
        return mol
    equivalent = Chem.MolFromSmiles(coordinates.without(dropped))
    assert equivalent is not None, "Removing coordinates rejected accepted SMILES"
    if mol.HasProp("_Name"):
        equivalent.SetProp("_Name", mol.GetProp("_Name"))
    return equivalent


def prepared_snapshot(mol):
    # Inspecting every optional property eagerly would reject otherwise valid
    # native reads: the algorithms convert these strings only when used. After
    # a successful native read, exclude unusable optional values from the typed
    # state projection. The full engine oracle separately checks drawing output.
    observed = Chem.Mol(mol)
    for atom in observed.GetAtoms():
        for name, getter in (
            ("_chiralPermutation", atom.GetUnsignedProp),
            ("_CanonicalRankingNumber", atom.GetIntProp),
            ("_UnknownStereo", atom.GetIntProp),
        ):
            if atom.HasProp(name):
                try:
                    getter(name)
                except (ValueError, RuntimeError, OverflowError):
                    atom.ClearProp(name)
    return snapshot(observed, "symmetric")


def restored_snapshot(mol, text):
    observed = prepared_snapshot(mol)
    if normalized := renumber(text):
        _, identities = normalized
        for group in observed["metadata"]["groups"]:
            group["read_id"] = identities.get((group["kind"], group["read_id"]), group["read_id"])
    return observed


def main():
    RDLogger.DisableLog("rdApp.*")
    print(json.dumps(dict(rdkit_version=rdBase.rdkitVersion)))
    for name, text in cases():
        try:
            source = (renumber(text) or (text,))[0]
            mol = Chem.MolFromSmiles(source)
            if (
                mol is None
                or any(a.HasQuery() for a in mol.GetAtoms())
                or any(b.HasQuery() for b in mol.GetBonds())
                or any(b.GetBondType() not in ORDERS.values() for b in mol.GetBonds())
            ):
                raise ValueError("Invalid or query SMILES")
            # The strict reader checks these tags before hydrogen removal and
            # sanitization. Full coordination occupancy is a later drawing check.
            if TAG.search(source):
                params = Chem.SmilesParserParams()
                params.sanitize = False
                params.removeHs = False
                raw = Chem.MolFromSmiles(source, params)
                assert raw is not None, "Accepted SMILES lost its raw coordination graph"
                if any(unsupported_input(atom) for atom in raw.GetAtoms()):
                    raise ValueError("Unsupported coordination ligand count or bracket hydrogen")
            mol = without_degenerate_coordinates(text, mol)
            conformers = []
            for conf in mol.GetConformers():
                points = [
                    dict(zip(("x", "y", "z"), conf.GetAtomPosition(a.GetIdx()), strict=True))
                    for a in mol.GetAtoms()
                ]
                # JSON null represents nonfinite coordinates in the Rust serializer.
                points = [
                    {k: v if math.isfinite(v) else None for k, v in point.items()}
                    for point in points
                ]
                conformers.append(dict(positions=points, is_3d=conf.Is3D()))
            expected = dict(
                prepared=dict(
                    state=restored_snapshot(mol, text),
                    dummy_labels=[
                        a.GetProp("dummyLabel") if a.HasProp("dummyLabel") else None
                        for a in mol.GetAtoms()
                    ],
                ),
                conformers=conformers,
                name=mol.GetProp("_Name") if mol.HasProp("_Name") else None,
            )
            failure = None
        except (ValueError, RuntimeError, OverflowError) as error:
            expected, failure = None, str(error)
        print(json.dumps(dict(name=name, text=text, expected=expected, failure=failure)))


if __name__ == "__main__":
    main()
