"""Editable coordination stereo from RDKit's atom and ordered ligand model."""

import re

from rdkit import Chem

COORDINATION_STEREO_VERSION = 65

# RDKit also allows apostrophes before the stereo class in a bracket atom.
TAG = re.compile(r"@[ ']*(?:SP|TB|OH)")

CLASSES = {
    Chem.ChiralType.CHI_SQUAREPLANAR: "SP",
    Chem.ChiralType.CHI_TRIGONALBIPYRAMIDAL: "TB",
    Chem.ChiralType.CHI_OCTAHEDRAL: "OH",
}
# Number of explicit ligand atoms and distinct arrangements.
LIMITS = {"SP": (4, 3), "TB": (5, 20), "OH": (6, 30)}


def coordination_class(atom) -> str | None:
    return CLASSES.get(atom.GetChiralTag())


def unsupported_input(atom) -> bool:
    """Catch bracket H and tags RDKit sanitization can silently erase."""
    symbol = coordination_class(atom)
    return symbol is not None and (
        atom.GetNumExplicitHs() != 0 or not 2 <= atom.GetDegree() <= LIMITS[symbol][0]
    )


def configuration(atom) -> tuple[str, int] | None:
    """Read a full, ungrouped, numbered assignment after RDKit sanitization."""
    symbol = coordination_class(atom)
    if symbol is None:
        return None
    degree, maximum = LIMITS[symbol]
    if atom.GetDegree() != degree or atom.GetTotalNumHs() or not atom.HasProp("_chiralPermutation"):
        return None
    try:
        permutation = atom.GetUnsignedProp("_chiralPermutation")
    except (ValueError, RuntimeError, OverflowError):
        return None
    if not 1 <= permutation <= maximum:
        return None
    if any(
        member.GetIdx() == atom.GetIdx()
        for group in atom.GetOwningMol().GetStereoGroups()
        for member in group.GetAtoms()
    ):
        return None
    return symbol, permutation
