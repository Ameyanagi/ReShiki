# ReShiki for Python

Draw, convert and analyze chemical structures with the same Rust engine as the
ReShiki editor. Python 3.10 or later is required. The API is experimental until 1.0.

```sh
uv add reshiki  # or: pip install reshiki
```

```python
import reshiki

aspirin = reshiki.Molecule.from_smiles("CC(=O)Oc1ccccc1C(=O)O")
figure = aspirin.clean().with_style("JACS / ACS", font_size=12)
figure.save("aspirin.png", width=300)
print(aspirin.properties().formula)
```

Transforms return new objects. The original molecule keeps its geometry and
style. In Jupyter, displaying an object shows its SVG drawing.

Labels use the requested font when available, then the system's default sans-serif
font. Where Arial is not installed, as in most Linux containers, the bundled
Liberation Sans, which has Arial's character widths, stands in for it, so labels are laid out as on macOS and Windows even without installed
fonts. To choose a specific installed family, use, for example,
`aspirin.with_style(font_family="DejaVu Sans")`. After installing fonts, restart
Python or the Jupyter kernel before rendering again.

SVG output draws text as outlines, so it looks the same in every viewer. Pass
`svg_text="live"`, as in `aspirin.svg(svg_text="live")`, to keep editable
`<text>` elements instead.

PNG, SVG and PDF include the editable drawing by default. Reopen one with
`reshiki.Drawing.open("aspirin.png")` or `reshiki.parse(figure.png())`.
Anyone with the picture can recover that drawing. For journal submissions
or publication, use `figure.save("aspirin.pdf", editable=False)`.
If the compressed drawing exceeds 2 MB, the picture is saved without it.

## Predict NMR

`reshiki.Molecule.from_smiles("CCOC(C)=O").predict_nmr("13C")` predicts ¹³C,
or with `"1H"` ¹H, chemical shifts offline, one row per site with its atom ID.
The reference data comes from nmrshiftdb2 under the
[nmrshiftdb2 Database License](https://github.com/Ameyanagi/ReShiki/blob/main/licenses/nmrshiftdb2/DATABASE-LICENSE.txt),
which the wheel includes. Cite the prediction's `credit` with published values.

`molecule.with_labels(shifts)` writes the shifts onto the atoms as atom
numbers, by default the bare value journals print (`1.28`; `format` also
offers `#3`, `1.28 ppm` or `#3 · 1.28 ppm`), which `.rsk`, SVG, PNG, PDF,
CDXML and CDX output keep.

## Calculations (xTB)

Install with `pip install "reshiki[xtb]"` on Windows, macOS or Linux with a matching engine wheel. Geometry positions
are in ångströms, energies in hartree and frequencies in cm⁻¹.

```python
from reshiki import qc, xtb

water = qc.Geometry.from_symbols(
    ["O", "H", "H"],
    [[0, 0, 0], [0.757, 0, 0.586], [-0.757, 0, 0.586]],
)
initial = xtb.energy(water)
relaxed = xtb.optimize(water)
modes = xtb.frequencies(relaxed.geometry)
print(initial.energy, relaxed.energy, modes.frequencies)
```

## Reaction paths and energy profiles

These three functions run a native ReShiki CLI built with xTB. Put `reshiki`
on `PATH` or pass `executable="/path/to/reshiki"` to each call. The optional
`reshiki-xtb` wheel provides the calculation worker only. Choose new output
filenames to protect existing results.

```python
import reshiki

search = reshiki.ts("reaction.rsk", output="path.rsk", arrow=19)
if search.complete:
    orbitals = reshiki.path_orbitals("path.rsk", svg="levels.svg", png="levels.png")
    print(orbitals.report["ibos"]["tracks"])

profile = reshiki.calculate_scheme("scheme.rsk", "profile.rsk", energies_only=True)
print(profile.report)
```

Drawing searches save full results by default. For a drawing with multiple
paths, pass a zero-based calculation index as `result=` to `path_orbitals`.
Use `place_arrows="arrows.rsk"` to save orbital arrows in a new drawing.

For XYZ input, supply `reactant=` and `product=` in the same atom order, or
one endpoint and one-based bond changes. An XYZ search writes its report
and geometries to `out_dir`.

```python
search = reshiki.ts(
    reactant="hcn.xyz", form=[(2, 3)], break_=[(1, 3)], out_dir="hcn-path",
    solvent="water", solvent_model="alpb",
)
if search.complete:
    orbitals = reshiki.path_orbitals("hcn-path", diagram="energy")
```

Each call returns a `PathResult`. Its `report` is the saved drawing JSON for a
drawing search, `report.json` for XYZ, or the orbital or scheme JSON. Check
`complete` before relying on a result. Exit 1 with a JSON result returns
`complete=False` so available energies and failure details remain accessible.
`stdout` and `stderr` retain the CLI summary and diagnostics. A failed run
without a usable report raises `ReShikiError`.

## Reuse a style

Create a style context once and reuse its constructors and export functions:

```python
custom_style = reshiki.with_style("JACS / ACS", font_family="sans-serif", font_size=12)
aspirin = custom_style.Molecule.from_smiles("CC(=O)Oc1ccccc1C(=O)O")
aspirin.clean().save("aspirin.png", width=300)
images = custom_style.render_many(["CCO", "c1ccccc1O"], width=300)
```

The context also provides `Drawing`, `Reaction`, `parse`, `render` and `convert`.
It returns the usual immutable drawing objects. Configure a drawing before or
after construction: `custom_style.Molecule.from_smiles(text)` and
`reshiki.Molecule.from_smiles(text).with_style(custom_style.style)` apply the same
settings. `custom_style.with_style(font_size=14)` derives another context;
keyword overrides merge with its saved settings, and the latest value wins.
An explicit style name or `Style` selects a new base. Per-call export overrides
take precedence over context settings.

## Spreadsheets

Install the Excel integration with `uv add 'reshiki[excel]'`, then add drawings
beside a column of SMILES:

```python
import reshiki

reshiki.excel.add_structures(
    "compounds.xlsx",
    smiles="A",
    into="B",
    out="compounds-drawn.xlsx",
    width=300,
    header=True,
)
```

The helper uses openpyxl and embeds PNG images. Editable Office pictures are a
follow-up to [issue #462](https://github.com/Ameyanagi/ReShiki/issues/462).
Use `header=False` for a sheet whose first row contains a structure, or
`start_row=` to choose an explicit first row.

## Other entry points

```python
crystal = reshiki.Drawing.open("rutile.vasp")
svg = crystal.svg()
png = reshiki.render("c1ccccc1O", format="png", width=300)
mol = reshiki.convert("CCO", to="mol")
properties = reshiki.properties("CCO")
pngs = reshiki.render_many(["CCO", "C1CC"], format="png", width=300)
print(pngs.errors)
```

`reshiki.parse(text, format=None)` detects chemical text, native drawings and
crystal structures. Explicit constructors include `from_smiles`, `from_molfile`,
`from_inchi`, `from_cdxml` and `from_name`. Names resolve offline by default.
Use `reshiki.Molecule.from_name("aspirin", online=True)` or
`custom_style.Molecule.from_name("aspirin", online=True)` to query PubChem.
Online lookup requires one complete-name match and checks that importing its
stereospecific structure preserves molecular identity. Ambiguous names and
unsupported structures raise `ValueError`; network failures raise a connection
or timeout error. Each network request has a 15-second timeout.

Errors from ReShiki itself are `reshiki.ReShikiError`, a `ValueError` whose
`code` is `invalid_arguments` for a format, option or style that is not
accepted, or for a constructor given another kind of content (a reaction for
`Molecule`), and `failed` when a structure cannot be read, drawn or written.

An input that imports with a change or an assumption, such as a SMILES bond of
any order (`~`), issues a `reshiki.StructureWarning` through
Python's `warnings` module with the app's message; the import still returns
the drawing. `render_many` collects these as `(index, message)` pairs in
`.warnings` instead.

PNG dimensions follow the drawing style's physical bond length and `dpi` by
default. `width` and `height` optionally fit the image into a pixel box without
changing its aspect ratio. `reshiki.styles()` lists the app's drawing presets;
`reshiki.Style(name, **overrides)` makes a reusable style.

Each PNG is limited to 16 million pixels. Batch PNG rendering also shares a
128 MiB raw output bitmap budget across concurrent `render_many` calls in the
same process. A row waits for enough space before allocating its RGBA bitmap
and keeps that space through PNG encoding. This budget excludes documents,
SVG trees, rasterizer/encoder scratch space and encoded results; it is not a
limit on total process memory. Single-image rendering retains the per-image
pixel limit.

Install `reshiki[pandas]` and explicitly `import reshiki.pandas` to register
the pandas Series `.reshiki` accessor with `png()`, `svg()` and `properties()`.
Optional dependencies load when their integration is used.
RDKit conversion uses `Molecule.from_rdkit(mol)` and
`molecule.to_rdkit()` when RDKit is already installed.

Outputs include PNG, SVG, PDF, CDXML, MOL/SDF, SMILES, InChI and native `.rsk`.
EMF raises `NotImplementedError` pending a headless exporter. Wheels for macOS,
Windows and Linux on x64 and ARM64 follow each ReShiki release.

See the [Python guide](../../docs/python.md) for the API and local build commands.
