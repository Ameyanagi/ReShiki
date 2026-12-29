from __future__ import annotations

import base64
import io
import json
import math
import os
import random
import re
import struct
import subprocess
import warnings
import xml.etree.ElementTree as ET
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import FrozenInstanceError, asdict
from pathlib import Path
from threading import Event, Thread

import pytest
import reshiki
from PIL import Image

ASPIRIN = "CC(=O)Oc1ccccc1C(=O)O"
ETHANOL_INCHI = "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3"
ANY_BOND_SMILES = "C~C"
ANY_BOND_WARNING = "Bond C1–C2 has any order (~); bond order assumed single"
CUMULENE_WARNING = "Extended double-bond stereochemistry (e.g. C=C=C=C) ignored"


def png_size(data: bytes) -> tuple[int, int]:
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    return struct.unpack(">II", data[16:24])


@pytest.mark.parametrize("mode", ["auto", "letters", "mass_numbers"])
def test_hydrogen_isotope_style_modes_preserve_chemical_identity(mode: str) -> None:
    style = reshiki.Style("JACS / ACS", hydrogen_isotopes=mode)
    assert style.values.get("hydrogen_isotopes", "auto") == mode
    molecule = reshiki.Molecule.from_smiles("[2H]C").with_style(style)
    atom = next(atom for atom in json.loads(molecule.rsk())["atoms"] if atom["element"] == "H")
    assert atom["isotope"] == 2
    assert "[2H]" in molecule.smiles()
    reset = molecule.with_style(hydrogen_isotopes="auto")
    assert "hydrogen_isotopes" not in json.loads(reset.rsk()).get("drawing_style", {})
    with pytest.raises(ValueError):
        reshiki.Style("JACS / ACS", hydrogen_isotopes="D/T")


@pytest.mark.parametrize(
    ("smiles", "formula", "inchi", "unpaired"),
    [
        ("[C]", "C", "InChI=1S/C", 4),
        ("[CH]", "CH", "InChI=1S/CH/h1H", 3),
        ("[Si]", "Si", "InChI=1S/Si", 4),
        ("[N]", "N", "InChI=1S/N", 3),
    ],
)
def test_bracket_radicals_import_as_written(
    smiles: str, formula: str, inchi: str, unpaired: int
) -> None:
    # As RDKit reads them: a bracket atom has only the written hydrogens.
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        molecule = reshiki.Molecule.from_smiles(smiles)
    properties = molecule.properties()
    assert properties.formula == formula
    assert properties.inchi == inchi
    assert properties.unpaired_electrons == unpaired
    assert molecule.smiles() == smiles
    assert json.loads(molecule.rsk())["version"] == 37


@pytest.mark.parametrize(
    ("filename", "formula"),
    [
        ("ethanol.mol", "C2H6O"),
        ("reference-ethanol.cdxml", "C2H6O"),
        ("assistant-benchmark/v1/ethanol.rsk", "C2H6O"),
    ],
)
def test_open_molecular_fixtures(fixtures: Path, filename: str, formula: str) -> None:
    drawing = reshiki.Drawing.open(fixtures / filename)
    assert drawing.properties().formula == formula
    assert "<svg" in drawing.svg(width=180)


@pytest.mark.parametrize(
    "filename",
    [
        "ligand-exchange/native.cdx",
        "crystal/co2.cif",
        "crystal/urea.pdb",
        "crystal/rutile.vasp",
        "crystal/water.xyz",
        "crystal/silicon.extxyz",
    ],
)
def test_open_all_binary_and_crystal_families(fixtures: Path, filename: str) -> None:
    drawing = reshiki.Drawing.open(fixtures / filename)
    assert isinstance(drawing, reshiki.Drawing)
    assert "<svg" in drawing.svg(width=160, height=160)
    assert drawing.rsk()


@pytest.mark.parametrize("extension", ["png", "svg", "pdf"])
def test_open_picture_with_the_editable_drawing_inside(fixtures: Path, extension: str) -> None:
    # Exported by the app's figure export with "Include editable drawing".
    picture = fixtures / "editable-drawing" / f"ethanol.{extension}"
    for drawing in (
        reshiki.Drawing.open(picture),
        reshiki.parse(picture.read_bytes()),
        reshiki.parse(picture.read_bytes(), extension),
    ):
        assert drawing.properties().formula == "C2H6O"
        assert "<svg" in drawing.svg(width=180)


@pytest.mark.parametrize("extension", ["png", "svg", "pdf"])
def test_picture_restores_the_rendered_drawing(tmp_path: Path, extension: str) -> None:
    molecule = reshiki.Molecule.from_smiles("CCO")
    styled = molecule.with_style(font_size=15, bond_length=24)
    path = molecule.save(tmp_path / f"figure.{extension}", width=192, font_size=15, bond_length=24)
    assert reshiki.Drawing.open(path).rsk() == styled.rsk()

    converted = reshiki.convert(styled, to=extension)
    assert reshiki.parse(converted).rsk() == styled.rsk()
    batch = reshiki.render_many([molecule, styled], extension, width=192, errors="raise")
    assert [reshiki.parse(item).rsk() for item in batch] == [molecule.rsk(), styled.rsk()]

    for plain in (
        reshiki.convert(styled, to=extension, editable=False),
        reshiki.render_many([styled], extension, editable=False, errors="raise")[0],
    ):
        with pytest.raises(reshiki.ReShikiError, match="no ReShiki drawing"):
            reshiki.parse(plain)


def test_editable_picture_preserves_output_dimensions_and_svg_text() -> None:
    molecule = reshiki.Molecule.from_smiles("CCO")
    png = molecule.png(width=192)
    plain = molecule.png(width=192, editable=False)
    assert png_size(png) == png_size(plain)
    with pytest.raises(reshiki.ReShikiError, match="no ReShiki drawing"):
        reshiki.parse(plain)
    assert reshiki.parse(png).rsk() == molecule.rsk()
    with pytest.raises(reshiki.ReShikiError, match="16 million pixel budget"):
        molecule.png(width=100_000)
    live = molecule.svg(width=192, svg_text="live")
    assert ET.fromstring(live).find("{http://www.w3.org/2000/svg}metadata") is not None
    assert reshiki.parse(live).rsk() == molecule.rsk()
    with pytest.raises(reshiki.ReShikiError, match="no ReShiki drawing"):
        reshiki.parse(molecule.svg(width=192, svg_text="live", editable=False))
    for editable in (True, False):
        pdf = molecule.pdf(width=192, editable=editable)
        assert (b"/Metadata" in pdf) == editable
        # A width of 192 CSS pixels is 144 PDF points.
        assert re.search(rb"/MediaBox\s*\[0 0 144 ", pdf)


def test_detailed_picture_too_large_to_embed_still_renders() -> None:
    # A small illustration with over 2 MB of incompressible pixels.
    source = io.BytesIO()
    image = Image.frombytes("RGB", (900, 900), random.Random(42).randbytes(900 * 900 * 3))
    image.save(source, "PNG")
    data = json.loads(reshiki.parse("CCO").rsk())
    data["graphics"] = [
        {
            "id": 100,
            "kind": "picture",
            "picture": base64.b64encode(source.getvalue()).decode("ascii"),
            "origin": {"x": 100, "y": 0},
            "axis_x": {"x": 30, "y": 0},
            "axis_y": {"x": 0, "y": 30},
        }
    ]
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        drawing = reshiki.parse(json.dumps(data))
        png = drawing.png(width=192)
        svg = drawing.svg(width=192)
        pdf = drawing.pdf(width=192)
    with Image.open(io.BytesIO(png)) as output:
        output.load()
        assert output.width == 192
    assert ET.fromstring(svg).tag == "{http://www.w3.org/2000/svg}svg"
    assert pdf.startswith(b"%PDF-")
    for picture in (png, svg, pdf):
        with pytest.raises(reshiki.ReShikiError, match="no ReShiki drawing"):
            reshiki.parse(picture)


@pytest.mark.parametrize("extension", ["png", "svg", "pdf"])
def test_picture_without_a_drawing_says_so(tmp_path: Path, extension: str) -> None:
    picture = reshiki.Molecule.from_smiles("CCO").save(
        tmp_path / f"plain.{extension}", editable=False
    )
    readers: list[Callable[[], object]] = [
        lambda: reshiki.Drawing.open(picture),
        lambda: reshiki.parse(picture.read_bytes()),
        lambda: reshiki.parse(picture.read_bytes(), extension),
    ]
    for read in readers:
        with pytest.raises(reshiki.ReShikiError) as raised:
            read()
        assert str(raised.value) == "This picture has no ReShiki drawing inside"
        assert raised.value.code == "failed"


@pytest.mark.parametrize("filename", ["POSCAR", "CONTCAR", "rutile.VASP"])
def test_poscar_filenames(fixtures: Path, tmp_path: Path, filename: str) -> None:
    target = tmp_path / filename
    target.write_bytes((fixtures / "crystal/rutile.vasp").read_bytes())
    assert "<svg" in reshiki.Drawing.open(target).svg(width=150)


@pytest.mark.parametrize("extension", ["ent", "pdb"])
def test_pdb_alias(fixtures: Path, tmp_path: Path, extension: str) -> None:
    target = tmp_path / f"urea.{extension}"
    target.write_bytes((fixtures / "crystal/urea.pdb").read_bytes())
    assert reshiki.Drawing.open(target).rsk()


def test_explicit_and_automatic_molecular_constructors(fixtures: Path) -> None:
    molfile = (fixtures / "ethanol.mol").read_text()
    cdxml = (fixtures / "reference-ethanol.cdxml").read_bytes()
    for molecule in (
        reshiki.Molecule.from_smiles("CCO"),
        reshiki.Molecule.from_molfile(molfile),
        reshiki.Molecule.from_inchi(ETHANOL_INCHI),
        reshiki.Molecule.from_cdxml(cdxml),
        reshiki.parse("CCO"),
        reshiki.parse(b"CCO"),
        reshiki.parse(molfile),
        reshiki.parse(molfile + "\n$$$$\n", format="sdf"),
        reshiki.parse(ETHANOL_INCHI),
        reshiki.parse(cdxml),
    ):
        assert isinstance(molecule, reshiki.Drawing)
        assert molecule.properties().formula == "C2H6O"


def test_offline_name_resolution() -> None:
    assert reshiki.Molecule.from_name("ethanol").properties().formula == "C2H6O"


@pytest.mark.parametrize(
    ("load", "smiles", "message"),
    [
        (reshiki.Molecule.from_smiles, ANY_BOND_SMILES, ANY_BOND_WARNING),
        (reshiki.parse, "C/C=C=C=C/C", CUMULENE_WARNING),
    ],
)
def test_structure_import_warnings(
    load: Callable[[str], reshiki.Drawing], smiles: str, message: str
) -> None:
    with pytest.warns(reshiki.StructureWarning) as captured:
        molecule = load(smiles)
    assert isinstance(molecule, reshiki.Molecule)
    assert len(captured) == 1
    assert str(captured[0].message) == message
    assert Path(captured[0].filename).resolve() == Path(__file__).resolve()


def test_ordinary_structure_import_has_no_warning() -> None:
    with warnings.catch_warnings(record=True) as captured:
        warnings.simplefilter("always")
        molecule = reshiki.Molecule.from_smiles("CCO")
    assert isinstance(molecule, reshiki.Molecule)
    assert not captured


@pytest.mark.parametrize(
    "entrypoint",
    ["parse", "render", "convert", "properties", "context_parse", "context_constructor", "open"],
)
def test_structure_warning_points_to_callers(entrypoint: str, tmp_path: Path) -> None:
    source = tmp_path / "any-bond.smi"
    source.write_text(ANY_BOND_SMILES)
    context = reshiki.with_style(font_size=12)
    actions = {
        "parse": lambda: reshiki.parse(ANY_BOND_SMILES),
        "render": lambda: reshiki.render(ANY_BOND_SMILES, "svg"),
        "convert": lambda: reshiki.convert(ANY_BOND_SMILES, to="svg"),
        "properties": lambda: reshiki.properties(ANY_BOND_SMILES),
        "context_parse": lambda: context.parse(ANY_BOND_SMILES),
        "context_constructor": lambda: context.Molecule.from_smiles(ANY_BOND_SMILES),
        "open": lambda: reshiki.Drawing.open(source),
    }
    with pytest.warns(reshiki.StructureWarning) as captured:
        actions[entrypoint]()
    assert len(captured) == 1
    assert str(captured[0].message) == ANY_BOND_WARNING
    assert Path(captured[0].filename).resolve() == Path(__file__).resolve()


def test_structure_warning_can_be_promoted_to_error() -> None:
    with warnings.catch_warnings():
        warnings.simplefilter("error", reshiki.StructureWarning)
        with pytest.raises(reshiki.StructureWarning) as raised:
            reshiki.Molecule.from_smiles(ANY_BOND_SMILES)
    assert str(raised.value) == ANY_BOND_WARNING


@pytest.mark.parametrize("smiles", ["N->[Cu]<-N", "N->[Cu]1<-NCCN->1", "N->[Cu] |$a>>b;c$|"])
def test_dative_smiles_are_molecules(smiles: str) -> None:
    expected = reshiki.parse(smiles, format="smiles")
    assert reshiki.Molecule.from_smiles(smiles).rsk() == expected.rsk()


@pytest.mark.parametrize("smiles", ["N->[Cu]<-N>>N", "C>N->[Cu]<-N>O", "N>>N->[Cu]"])
def test_reaction_smiles_with_dative_bonds(smiles: str) -> None:
    expected = reshiki.parse(smiles, format="rsmi")
    assert reshiki.Reaction.from_smiles(smiles).rsk() == expected.rsk()


def test_reaction_smiles_and_rxn(fixtures: Path) -> None:
    assert isinstance(reshiki.parse("CCO>>CC=O"), reshiki.Reaction)
    reaction = reshiki.Reaction.from_smiles("CCO>>CC=O")
    assert "<svg" in reaction.clean().svg(width=240)
    assert reaction.smiles() == "CCO>>CC=O"
    assert reshiki.Reaction.from_cdxml(reaction.cdxml()).smiles() == "CCO>>CC=O"
    mol = (fixtures / "ethanol.mol").read_text()
    rxn = f"$RXN\n\nReShiki\n\n  1  1\n$MOL\n{mol}$MOL\n{mol}"
    assert "<svg" in reshiki.Reaction.from_rxn(rxn).svg(width=240)
    assert isinstance(reshiki.parse(rxn), reshiki.Reaction)


def test_auto_detection_binary_and_crystal(fixtures: Path) -> None:
    for filename in (
        "ligand-exchange/native.cdx",
        "crystal/co2.cif",
        "crystal/urea.pdb",
        "crystal/rutile.vasp",
        "crystal/water.xyz",
        "crystal/silicon.extxyz",
    ):
        assert reshiki.parse((fixtures / filename).read_bytes()).rsk()


def test_open_sdf_rxn_smiles_and_inchi(fixtures: Path, tmp_path: Path) -> None:
    mol = (fixtures / "ethanol.mol").read_text()
    rxn = f"$RXN\n\nReShiki\n\n  1  1\n$MOL\n{mol}$MOL\n{mol}"
    for extension, text in (
        ("sdf", mol + "\n$$$$\n"),
        ("smi", "CCO"),
        ("rsmi", "CCO>>CC=O"),
        ("rxn", rxn),
        ("inchi", ETHANOL_INCHI),
    ):
        path = tmp_path / f"structure.{extension}"
        path.write_text(text)
        drawing = reshiki.Drawing.open(path)
        assert "<svg" in drawing.svg(width=180)
        expected = reshiki.Reaction if extension in {"rsmi", "rxn"} else reshiki.Molecule
        assert isinstance(drawing, expected)


def test_chain_is_immutable_and_preserves_type() -> None:
    original = reshiki.Molecule.from_smiles(ASPIRIN)
    original_bytes = original.rsk()
    cleaned = original.clean()
    styled = cleaned.with_style("JACS / ACS", font_size=12)
    assert original.rsk() == original_bytes
    assert cleaned is not original and styled is not cleaned
    assert isinstance(styled, reshiki.Molecule)
    assert styled.properties().formula == "C9H8O4"
    with pytest.raises(FrozenInstanceError):
        styled._data = b"changed"  # type: ignore[misc]
    assert float(ET.fromstring(styled.cdxml()).attrib["LabelSize"]) == 12


def test_styles_share_app_presets_and_accept_overrides() -> None:
    presets = reshiki.styles()
    assert "JACS / ACS" in presets
    style = reshiki.Style("JACS / ACS", font_size=12, bond_length=18)
    assert style.values["font_size_pt"] == 12
    assert style.values["bond_length_pt"] == 18
    assert style.name == "JACS / ACS"
    with pytest.raises(TypeError):
        style.values["font_size_pt"] = 99  # type: ignore[index]
    first = style.as_dict()
    first["font_size_pt"] = 99
    assert style.values["font_size_pt"] == 12
    assert "<svg" in reshiki.render("CCO", "svg", style=style, font_size=14)
    xml = reshiki.convert("CCO", to="cdxml", font_size=14)
    assert float(ET.fromstring(xml).attrib["LabelSize"]) == 14
    with pytest.raises(ValueError):
        reshiki.Style("missing-style")
    with pytest.raises(ValueError):
        reshiki.Style("JACS / ACS", mystery_setting=3)


def test_chain_double_bond_centering_style_overrides() -> None:
    centered = reshiki.Style("JACS / ACS", center_chain_double_bonds=True)
    assert centered.values["center_chain_double_bonds"] is True
    uncentered = reshiki.Style("JACS / ACS", center_chain_double_bonds=False)
    assert uncentered.values["center_chain_double_bonds"] is False
    molecule = reshiki.Molecule.from_smiles("CC=CC").with_style(centered)
    assert molecule.properties().formula == "C4H8"
    assert "<svg" in molecule.svg()
    with pytest.raises(ValueError):
        reshiki.Style("JACS / ACS", center_chain_double_bonds="yes")


def test_binary_and_text_outputs_and_save(tmp_path: Path) -> None:
    molecule = reshiki.Molecule.from_smiles(ASPIRIN).clean()
    assert png_size(molecule.png(width=300))[0] <= 300
    assert molecule.pdf(width=300).startswith(b"%PDF-")
    assert "<svg" in molecule.svg(width=300)
    assert "<CDXML" in molecule.cdxml()
    assert "M  END" in molecule.mol()
    assert "$$$$" in molecule.sdf()
    assert molecule.smiles()
    assert molecule.inchi().startswith("InChI=1S/")
    assert reshiki.parse(molecule.rsk()).properties().formula == "C9H8O4"
    for extension in ("png", "svg", "pdf", "cdxml", "mol", "sdf", "smi", "inchi", "rsk"):
        target = tmp_path / f"aspirin.{extension}"
        assert molecule.save(target, width=200) == target
        assert target.stat().st_size > 0
    assert molecule._repr_svg_().startswith("<")
    with pytest.raises(ValueError, match="extension"):
        molecule.save(tmp_path / "aspirin")
    with pytest.raises(NotImplementedError, match="follow-up.*462"):
        molecule.emf()


@pytest.mark.parametrize("width", [None, 180])
def test_svg_outlines_labels_by_default_and_preserves_live_text(width: int | None) -> None:
    molecule = reshiki.Molecule.from_smiles("O")
    outlined = ET.fromstring(molecule.svg(width=width))
    assert not list(outlined.iter("{http://www.w3.org/2000/svg}text"))
    assert list(outlined.iter("{http://www.w3.org/2000/svg}path"))

    live = ET.fromstring(molecule.svg(width=width, text="live"))
    assert list(live.iter("{http://www.w3.org/2000/svg}text"))


def test_svg_text_option_passes_through_render_and_convert() -> None:
    molecule = reshiki.Molecule.from_smiles("O")
    for output in (
        molecule.render("svg", text="live"),
        reshiki.render("O", "svg", text="live"),
        reshiki.convert("O", to="svg", text="live"),
    ):
        assert isinstance(output, str)
        assert list(ET.fromstring(output).iter("{http://www.w3.org/2000/svg}text"))


def test_invalid_svg_text_option_raises() -> None:
    molecule = reshiki.Molecule.from_smiles("O")
    with pytest.raises(ValueError, match="text must be 'outline' or 'live'"):
        molecule.svg(text="invalid")
    with pytest.raises(ValueError, match="text must be 'outline' or 'live'"):
        reshiki.render_many([], "svg", text="invalid")


def test_size_fit_and_dpi() -> None:
    molecule = reshiki.Molecule.from_smiles(ASPIRIN)
    low = png_size(molecule.png(dpi=72))
    high = png_size(molecule.png(dpi=144))
    assert high[0] == pytest.approx(low[0] * 2, abs=2)
    assert high[1] == pytest.approx(low[1] * 2, abs=2)
    fit = png_size(molecule.png(width=180, height=90))
    assert 0 < fit[0] <= 180 and 0 < fit[1] <= 90
    for options in (
        {"width": 0},
        {"height": -1},
        {"width": 1.5},
        {"dpi": 0},
        {"dpi": math.nan},
        {"dpi": math.inf},
        {"width": True},
    ):
        with pytest.raises(ValueError):
            molecule.png(**options)


def test_aspirin_properties() -> None:
    value = reshiki.properties(ASPIRIN)
    assert isinstance(value, reshiki.Properties)
    assert value.formula == "C9H8O4"
    assert value.display_formula == "C₉H₈O₄"
    assert value.mass == pytest.approx(180.16, abs=0.02)
    assert value.exact_mass == pytest.approx(180.04226, abs=0.0001)
    assert value.donors == 1 and value.acceptors == 3 and value.rings == 1
    assert value.tpsa == pytest.approx(63.6, abs=0.1)
    assert value.unpaired_electrons == 0
    assert value.smiles_notice is None
    assert value.inchi.startswith("InChI=1S/C9H8O4/")
    assert value.inchikey == "BSYNRYMUTXBXSQ-UHFFFAOYSA-N"
    with pytest.raises(FrozenInstanceError):
        value.mass = 1.0  # type: ignore[misc]


@pytest.mark.parametrize("winding", ["wU", "wD"])
def test_axial_smiles_properties_notice(winding: str) -> None:
    molecule = reshiki.Molecule.from_smiles(
        f"c1(-c2c(Br)cccc2Cl)c([C@H](O)C)cccc1[C@@H](O)C |{winding}:0.9|"
    )
    assert molecule.properties().smiles_notice == (
        "SMILES has no notation for atropisomer axes; the axial configuration was dropped."
    )


def test_properties_match_cli() -> None:
    # Captured from this source with:
    # reshiki --cli analyze --smiles 'CC(=O)Oc1ccccc1C(=O)O'
    result = json.loads((Path(__file__).parent / "fixtures/aspirin-cli.json").read_text("utf-8"))
    analysis = {"smiles_notice": None, **result["value"]["analysis"]}
    actual = asdict(reshiki.properties(ASPIRIN))
    assert actual.keys() == analysis.keys()
    for field, value in actual.items():
        assert analysis[field] == (round(value, 9) if isinstance(value, float) else value)


def test_properties_match_live_cli() -> None:
    candidate = os.environ.get("RESHIKI_CLI")
    if not candidate:
        default = Path(__file__).resolve().parents[3] / "target/debug/reshiki"
        if not default.is_file():
            pytest.skip("Set RESHIKI_CLI to compare descriptors with a built CLI")
        candidate = str(default)
    completed = subprocess.run(
        [candidate, "--cli", "analyze", "--smiles", ASPIRIN],
        check=True,
        capture_output=True,
        encoding="utf-8",
    )
    result = json.loads(completed.stdout)
    analysis = {"smiles_notice": None, **result["value"]["analysis"]}
    for field, value in asdict(reshiki.properties(ASPIRIN)).items():
        assert analysis[field] == (round(value, 9) if isinstance(value, float) else value)


def test_batch_errors_and_order() -> None:
    results = reshiki.render_many(["CCO", "C1CC", reshiki.Molecule.from_smiles("O"), None])
    assert isinstance(results, list)
    assert isinstance(results[0], bytes) and results[1] is None
    assert isinstance(results[2], bytes) and results[3] is None
    assert [index for index, _ in results.errors] == [1, 3]
    assert all(message for _, message in results.errors)
    with pytest.raises(ValueError, match="Row 1"):
        reshiki.render_many(["CCO", "C1CC"], errors="raise")
    with pytest.raises(ValueError, match="errors"):
        reshiki.render_many(["CCO"], errors="ignore")
    assert reshiki.render_many([]) == []
    assert reshiki.render_many([], format="svg").errors == []
    assert reshiki.render_many([], format="svg").warnings == []
    assert all(isinstance(item, str) for item in reshiki.render_many(["CCO", "O"], "svg"))


@pytest.mark.parametrize("format", ["png", "svg", "mol", "sdf", "rsk"])
def test_batch_output_matches_individual_renders(format: str) -> None:
    molecules = [reshiki.Molecule.from_smiles(smiles) for smiles in ["CCO", "O", ASPIRIN]]
    expected = [molecule.render(format, width=160) for molecule in molecules]
    batch = reshiki.render_many(molecules, format, width=160)
    assert batch == expected
    assert not batch.errors and not batch.warnings


def test_concurrent_png_batches_keep_results_and_failure_indexes() -> None:
    inputs = ["CCO", "C1CC", "O", ASPIRIN, ANY_BOND_SMILES]
    expected = reshiki.render_many(inputs, "png", width=180)
    with ThreadPoolExecutor(max_workers=3) as workers:
        calls = [workers.submit(reshiki.render_many, inputs, "png", width=180) for _ in range(3)]
        for call in calls:
            batch = call.result(timeout=30)
            assert batch == expected
            assert batch.errors == expected.errors
            assert batch.warnings == expected.warnings


@pytest.mark.parametrize("text", ["outline", "live"])
def test_batch_svg_text_mode(text: str) -> None:
    results = reshiki.render_many(["O", "N"], "svg", text=text)
    assert not results.errors
    for output in results:
        assert isinstance(output, str)
        svg = ET.fromstring(output)
        assert bool(list(svg.iter("{http://www.w3.org/2000/svg}text"))) == (text == "live")
        if text == "outline":
            assert list(svg.iter("{http://www.w3.org/2000/svg}path"))


def test_batch_collects_structure_warnings_without_emitting() -> None:
    with warnings.catch_warnings(record=True) as captured:
        warnings.simplefilter("always")
        results = reshiki.render_many([ANY_BOND_SMILES, "CCO"], "svg")
    assert all(isinstance(value, str) for value in results)
    assert results.errors == []
    assert results.warnings == [(0, ANY_BOND_WARNING)]
    assert not captured


def test_batch_path_warnings_retain_input_order(tmp_path: Path) -> None:
    source = tmp_path / "any-bond.smi"
    source.write_text(ANY_BOND_SMILES)
    with warnings.catch_warnings(record=True) as captured:
        warnings.simplefilter("error", reshiki.StructureWarning)
        results = reshiki.render_many([ANY_BOND_SMILES, source, "C/C=C=C=C/C", "CCO"], "svg")
    assert all(isinstance(value, str) for value in results)
    assert results.errors == []
    assert results.warnings == [
        (0, ANY_BOND_WARNING),
        (1, ANY_BOND_WARNING),
        (2, CUMULENE_WARNING),
    ]
    assert not captured


def test_batch_allows_other_python_threads_to_run() -> None:
    stop = Event()
    started = Event()
    ticks: list[None] = []

    def heartbeat() -> None:
        started.set()
        while not stop.wait(0.001):
            ticks.append(None)

    thread = Thread(target=heartbeat)
    thread.start()
    started.wait()
    before = len(ticks)
    try:
        results = reshiki.render_many([ASPIRIN] * 256, width=120)
        progress = len(ticks) - before
    finally:
        stop.set()
        thread.join()
    assert len(results) == 256 and not results.errors
    assert progress > 5


def test_invalid_single_calls_raise() -> None:
    for action in (
        lambda: reshiki.parse("C1CC"),
        lambda: reshiki.parse(b"bad", format="unknown"),
        lambda: reshiki.render("C1CC"),
        lambda: reshiki.properties("C1CC"),
        lambda: reshiki.convert("CCO", to="unknown"),
    ):
        with pytest.raises(ValueError):
            action()
    with pytest.raises(TypeError):
        reshiki.parse(None)
