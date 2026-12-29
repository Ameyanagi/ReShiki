"""Full RDKit expectations for narrowly supported MOL/RXN drawing extensions."""

import json
import sys
from pathlib import Path
from unittest.mock import patch

from rdkit import Chem, rdBase

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import reaction_drawing_reference as drawing  # noqa: E402
from atropisomer_axes import axes, molecules  # noqa: E402
from support.coordination import configuration, coordination_class  # noqa: E402
from support.coordination_import import NOTICE  # noqa: E402

from engine import worker  # noqa: E402


def reaction(text, kind):
    """Lift only the relevant refusal on a copy. Draw the untouched molecules."""
    check = worker.check_supported

    def supported(mol):
        copy = Chem.RWMol(mol)
        if kind == "axes":
            for bond in copy.GetBonds():
                if int(bond.GetStereo()) in (6, 7):
                    bond.SetStereo(Chem.BondStereo.STEREONONE)
        else:
            for atom in copy.GetAtoms():
                if coordination_class(atom):
                    atom.SetChiralTag(Chem.ChiralType.CHI_UNSPECIFIED)
        check(copy)

    parts = molecules("rxn", text)
    centers = []
    if kind != "axes":
        for index, part in enumerate(parts):
            for atom in part.GetAtoms():
                if int(atom.GetChiralTag()) <= 2:
                    continue
                assignment = configuration(atom)
                if not assignment or not part.GetConformer().Is3D():
                    return None
                centers.append((index, atom, assignment))
        if not centers:
            return None

    with (
        patch.object(worker, "check_supported", supported),
        patch.object(drawing, "check_supported", supported),
    ):
        try:
            expected = drawing.expected(text)
        except ValueError:
            # Lifting one refusal does not make other unsupported features editable.
            return None
        doc = expected["document"]
        [rxn] = doc["reactions"]
        # molecules() returns file order. The canvas places agents before products.
        roles = [
            (role, i, participant["atoms"])
            for role in ("Reactant", "Product", "Agent")
            for i, participant in enumerate(rxn[role.lower() + "s"], 1)
        ]
        if kind == "axes":
            warnings = lost_axes(doc, zip(roles, parts, strict=True))
            if not warnings:
                return None
            mol = worker.from_document(doc)
            assert not axes(mol)
        else:
            # The frozen converter copies the correct ligand order but only
            # knows cw/ccw. Restore RDKit's permutation in that same order.
            indices = {atom["id"]: i for i, atom in enumerate(doc["atoms"])}
            for part, center, (symbol, value) in centers:
                ids = roles[part][2]
                site = doc["atoms"][indices[ids[center.GetIdx()]]]
                assert site["element"] == center.GetSymbol()
                assert site["stereo"]["neighbors"] == [
                    ids[n.GetIdx()] for n in center.GetNeighbors()
                ]
                site["stereo"]["winding"] = f"{symbol}{value}"
            if kind == "drawing":
                return expected
            mol = worker.from_document(doc)
            for part, center, (_, value) in centers:
                index = indices[roles[part][2][center.GetIdx()]]
                atom = mol.GetAtomWithIdx(index)
                assert [int(n.GetProp("reshiki_id")) for n in atom.GetNeighbors()] == doc["atoms"][
                    index
                ]["stereo"]["neighbors"]
                atom.SetChiralTag(center.GetChiralTag())
                atom.SetUnsignedProp("_chiralPermutation", value)
            warnings = [NOTICE]
    analysis = worker.analyze(mol)
    if kind != "axes":
        analysis.update(inchi="", inchikey="")
    return dict(
        document=doc, analysis=analysis, warnings=warnings, engine_version=rdBase.rdkitVersion
    )


def lost_axes(doc, parts):
    """Only the 3D cases whose every axis vanishes or reverses on XY readback."""
    # A wedge on a double bond is an invalid drawing even before projection.
    if any(b["order"] != 1 and b["display"] in ("wedge", "hash") for b in doc["bonds"]):
        return None
    ids = [a["id"] for a in doc["atoms"]]
    # #1064: a crossed double bond leaves E/Z open. Only a wavy single
    # bond suppresses an adjacent axis. The frozen worker uses UNKNOWN
    # for both, so repeat perception with the double-specific direction.
    xy = worker.from_document(doc)
    for bond in xy.GetBonds():
        if (
            bond.GetBondType() == Chem.BondType.DOUBLE
            and bond.GetStereo() == Chem.BondStereo.STEREOANY
        ):
            bond.SetBondDir(Chem.BondDir.EITHERDOUBLE)
    Chem.AssignStereochemistry(xy, cleanIt=False, force=True)
    projected = {tuple(ids[i] for i in axis["atoms"]): axis["stereo"] for axis in axes(xy)}
    warnings = []
    lost = set()
    order = ("Reactant", "Agent", "Product")
    for (role, number, atoms), mol in sorted(parts, key=lambda pair: order.index(pair[0][0])):
        for axis in sorted(axes(mol), key=lambda a: a["atoms"]):
            i, j = axis["atoms"]
            pair = (atoms[i], atoms[j])
            if not mol.GetConformer().Is3D() or projected.pop(pair, None) == axis["stereo"]:
                return None
            lost.add(pair)
            names = "–".join(f"{mol.GetAtomWithIdx(k).GetSymbol()}{k + 1}" for k in (i, j))
            warnings.append(
                f"{role} {number} lost the atropisomer axis {names} in the 2D drawing. Check its configuration before export."
            )
    if projected:
        return None
    ends = {atom for pair in lost for atom in pair}
    for bond in doc["bonds"]:
        if bond["a"] in ends and bond["display"] in ("wedge", "hash"):
            bond["display"] = "plain"
        if tuple(sorted((bond["a"], bond["b"]))) in lost:
            assert bond["cip_label"] in (None, "M", "P")
            bond["cip_label"] = None
    return warnings


def expected(kind, text):
    if kind != "query":
        return reaction(text, kind)

    # Re-read the explicit order so RDKit computes the new valences and
    # stereochemistry, including the E alkene in bond-query3.mol.
    lines = text.splitlines(keepends=True)
    if lines[3].rstrip().endswith("V2000"):
        mol = Chem.MolFromMolBlock(text, removeHs=False)
        if mol is None:
            return None
        queries = [bond for bond in mol.GetBonds() if bond.HasQuery()]
        if len(queries) != 1:
            return None
        [bond] = queries
        # Match the complete RDKit query. A ring or chain constraint on
        # the same order (bond-query4/5.mol) must still be rejected.
        assumption = {
            "SingleOrDoubleBond 1 = val": ("single or double", 1),
            "SingleOrAromaticBond 1 = val": ("single or aromatic", 1),
            "DoubleOrAromaticBond 1 = val": ("double or aromatic", 2),
        }.get(bond.DescribeQuery().strip())
        row = 4 + mol.GetNumAtoms() + bond.GetIdx()
        if not assumption or lines[row][9:].split() != ["0"]:
            return None
        choices, number = assumption
        a, b = bond.GetBeginAtomIdx() + 1, bond.GetEndAtomIdx() + 1
        lines[row] = f"{lines[row][:6]}{number:3}{lines[row][9:]}"
        explicit = "".join(lines)
    else:
        # Leave the V3000 HYD data group intact.
        order = "M  V30 BEGIN BOND\nM  V30 1 8 1 2\nM  V30 END BOND"
        if text.count(order) != 1:
            return None
        a, b, choices, number = 1, 2, "any order", 1
        explicit = text.replace(order, order.replace("1 8 1 2", "1 1 1 2"))
    try:
        result = worker.handle(dict(protocol=1, operation="import", format="mol", text=explicit))
    except ValueError:
        return None  # Another unsupported feature remains after choosing the bond order.
    assumed = "single" if number == 1 else "double"
    result["warnings"].append(
        f"MOL query bond between atoms {a} and {b} allows {choices}. ReShiki assumed a {assumed} bond."
    )
    return result


if __name__ == "__main__":
    rdBase.DisableLog("rdApp.*")
    for line in sys.stdin:
        print(json.dumps(expected(**json.loads(line))), flush=True)
