"""Expected SMILES import responses for numbered coordination configurations.

The frozen converter only encodes tetrahedral winding. Use RDKit's original
graph for layout, ligand order and analysis. Clear the new tags only on the
copy passed through the frozen converter, which still checks everything else.
"""

from rdkit import Chem, rdBase
from rdkit.Chem import rdChemReactions, rdDepictor

from engine import reactions, worker

from .coordination import (
    COORDINATION_STEREO_VERSION,
    TAG,
    configuration,
    coordination_class,
    unsupported_input,
)

NAMES = {"SP": "square-planar", "TB": "trigonal-bipyramidal", "OH": "octahedral"}
NOTICE = (
    "InChI and InChIKey cannot preserve coordination stereochemistry. "
    "Use stereochemical SMILES or native ReShiki."
)


def expected_import(text, fmt, expected, failure):
    if not TAG.search(text):
        return expected
    if expected is None and failure != "This stereochemistry class is not supported yet.":
        return None
    # Sanitization can erase an invalid tag even when a second center has
    # a valid configuration. Get warning positions from the unsanitized graph.
    if fmt == "smiles":
        raw = [Chem.MolFromSmiles(text, sanitize=False)]
    else:
        rxn = rdChemReactions.ReactionFromSmarts(text, useSmiles=True)
        raw = [*rxn.GetReactants(), *rxn.GetAgents(), *rxn.GetProducts()]
    warnings = []
    atoms = (a for mol in raw for a in mol.GetAtoms())
    for index, atom in enumerate(atoms, 1):
        if unsupported_input(atom):
            symbol = coordination_class(atom)
            warnings.append(
                f"ReShiki cannot draw the {NAMES[symbol]} configuration (@{symbol}) "
                f"at {atom.GetSymbol()}{index}; it imported that atom without a configuration"
            )
    if expected is not None:
        expected["warnings"].extend(warnings)
        return expected

    parts = []

    def untagged(mol):
        copy = Chem.RWMol(mol)
        for atom in copy.GetAtoms():
            if configuration(atom):
                atom.SetChiralTag(Chem.ChiralType.CHI_UNSPECIFIED)
        return copy

    def prepare(mol):
        worker.check_supported(untagged(mol))
        if fmt == "rsmi" and mol.GetNumConformers():
            return
        # RDKit 2026.09.1's reverse axial table swaps TB10 and TB11 relative
        # to its across table (NontetrahedralStereo.cpp). Seed only the 2D
        # coordinates with the other winding of the correct axial pair.
        layout = Chem.Mol(mol)
        for atom in layout.GetAtoms():
            if seed := {("TB", 10): 12, ("TB", 11): 9}.get(configuration(atom)):
                atom.SetUnsignedProp("_chiralPermutation", seed)
        rdDepictor.Compute2DCoords(layout)
        mol.RemoveAllConformers()
        mol.AddConformer(layout.GetConformer())

    def draw(mol):
        doc = worker.to_document(untagged(mol))
        ids = [a["id"] for a in doc["atoms"]]
        for atom in mol.GetAtoms():
            if tag := configuration(atom):
                symbol, permutation = tag
                doc["atoms"][atom.GetIdx()]["stereo"] = dict(
                    winding=f"{symbol}{permutation}",
                    neighbors=[ids[n.GetIdx()] for n in atom.GetNeighbors()],
                )
        if ids:
            parts.append(mol)
        return doc

    try:
        if fmt == "smiles":
            molecule = Chem.MolFromSmiles(text)
            prepare(molecule)
            doc = draw(molecule)
            # Generated molecules carry the native coordination stereo version.
            # Reaction assembly sets the file version separately on save.
            doc["version"] = COORDINATION_STEREO_VERSION
        else:
            doc = reactions.import_reaction(text, fmt, draw, prepare)
            molecule = parts[0]
            for part in parts[1:]:
                molecule = Chem.CombineMols(molecule, part)
            Chem.SanitizeMol(molecule)
    except ValueError:
        # Another refusal (e.g. a query bond or an incomplete second center)
        # stays on the original failure/partial import comparison path.
        return None
    analysis = worker.analyze(molecule)
    analysis.update(inchi="", inchikey="")
    return dict(
        document=doc,
        analysis=analysis,
        warnings=[*warnings, NOTICE],
        engine_version=rdBase.rdkitVersion,
    )
