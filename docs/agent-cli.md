# Command-line reference

**Experimental. In ReShiki 0.12.0 and later.** Commands,
options and output may change in any build.

`reshiki --cli` runs one command and exits. It converts, renders, lays out
and analyzes structures with the same operations as the
[MCP server](agent-api.md), and names them with the app's local naming engine,
without opening the app window. To connect an AI client instead, follow
[Connect AI agents](https://reshiki.com/guide/agents/).

```text
reshiki --cli <command> [options]
```

`--cli` must be the first argument. Use the full path of the executable in
place of `reshiki`, such as `/Applications/ReShiki.app/Contents/MacOS/reshiki`
on macOS ([where to find it](https://reshiki.com/guide/agents/#1-find-the-reshiki-executable)).
`reshiki --cli help` lists the commands, and `reshiki --cli help <command>`
shows one command's help. The [generated reference](agent-reference.md#command-line)
has every help text as the program prints it.

For runnable xTB and MLIP examples, start with [Calculations from the command
line](cli-calculations.md). It includes water, silicon and a mapped HCN → HNC
reaction, with checks for convergence and transition-state verification.

## Commands

| Command                           | What it does                                                        |
| --------------------------------- | ------------------------------------------------------------------- |
| [convert](#convert)               | Convert a structure or drawing to another file format               |
| [render](#render)                 | Render a preview image of a structure or drawing                    |
| [render-orbital](#render-orbital) | Render a molecular orbital surface to SVG or PNG                    |
| [compose](#compose)               | Lay out a Proposal (JSON) and write it as a file                    |
| [analyze](#analyze)               | Print molecular properties as one JSON line                         |
| [reactions](#reactions)           | Export recorded steps from a native or ChemDraw drawing             |
| [predict-nmr](#predict-nmr)       | Print predicted NMR shifts as one JSON line                         |
| [calculate](#calculate)           | Print a compact xTB calculation summary as one JSON line            |
| [conformers](#conformers)         | Search one molecule and write ranked conformers as XYZ              |
| [read-output](#read-output)       | Print quantum-chemistry job summaries as one JSON line              |
| [export-input](#export-input)     | Write a quantum-chemistry input from an XYZ structure               |
| [name](#name)                     | Print the systematic name of a structure                            |
| [download-model](#download-model) | Download and verify PET-OAM-L weights from Hugging Face             |
| [simulate](#simulate)             | Run xTB, MLIP or polymer calculations, cell relaxation and dynamics |
| [crystal-search](#crystal-search) | Search crystals at fixed, binary or ternary compositions            |
| [calc](#calc)                     | Print an xTB calculation as one JSON line                           |
| [ts](#ts)                         | Search for a transition state with xTB or OrbMol-v2                 |
| [scheme](#scheme)                 | Calculate a scheme and add its energy profile to a drawing          |
| [path-orbitals](#path-orbitals)   | Compute the orbitals along a `ts` path, as the Path tab does        |
| [pieces](#pieces)                 | Check or render equipment piece files                               |
| [info](#info)                     | Print versions, limits and formats as one JSON line                 |
| [tools](#tools)                   | Print the agent tool catalog as one JSON line                       |
| [schema](#schema)                 | Print the Proposal JSON Schema                                      |
| [skill](#skill)                   | Write an Agent Skill folder that teaches AI agents to use ReShiki   |
| [help](#help)                     | Show the help, or one command's help, as text or JSON               |

## Rules for every command

- Each run takes one command. A command accepts only its own options; any
  other option is a usage error, such as `render does not take --pages`.
- `--scf-retry` can repeat on `calc` and `ts`. `--form` and `--break` can repeat on `ts`. Other options are allowed once each.
- An option that takes a value uses the next argument as the value, even one
  that starts with `-`.
- `--` ends the options. Every argument after it is the input, so a file
  whose name starts with `-` still works: `reshiki --cli analyze -- -sample.mol`.
- A lone `-` means standard input, or standard output after `-o`.
- Exit 2 means the command line, including the selected object, needs to change.
  Not every flag problem uses it: a charge or spin the method cannot run, such as
  `--method gfnff --uhf 2`, exits 1.

## Input

`convert`, `render`, `analyze`, `predict-nmr` and `name` read exactly one input:

| Input           | Meaning                                                           |
| --------------- | ----------------------------------------------------------------- |
| `INPUT`         | A file. Without `--from`, its extension picks the format (below). |
| `-`             | Standard input. Needs `--from`.                                   |
| `--smiles TEXT` | SMILES text. Cannot be combined with `--from`.                    |

`INPUT` must be a regular file. A named pipe, a folder or a device fails with
`not a regular file; use - to read standard input`, because a pipe with no
writer would keep the command waiting. Pipe such input to `-` instead.

The input extension picks the format, ignoring case:

| Extension                                                                 | Format                             |
| ------------------------------------------------------------------------- | ---------------------------------- |
| `.rsk`, `.reshiki`, `.moruno`                                             | `reshiki`, a ReShiki drawing       |
| `.mol`                                                                    | `mol`                              |
| `.rxn`                                                                    | `rxn`                              |
| `.rsmi`                                                                   | `rsmi`, reaction SMILES            |
| `.cdxml`                                                                  | `cdxml`                            |
| `.cdx`, `.cds`                                                            | `cdx`                              |
| `.smarts`                                                                 | `smarts`, a substructure query     |
| `.inchi`                                                                  | `inchi`                            |
| `.cif`, `.pdb`, `.ent`, `.vasp`, `.poscar`, `.contcar`, `.xyz`, `.extxyz` | Unsupported crystal input (exit 2) |
| Any other, or none                                                        | `smiles`                           |

Filenames beginning with `POSCAR` or `CONTCAR` are also recognized as crystal input,
ignoring case, when no supported molecular extension identifies the file.
For example, `POSCAR.mol` remains MOL input and `CONTCAR.rsk` remains a
ReShiki drawing. The CLI rejects crystal inputs before reading them or writing
output, including when `--from auto` is used. Open crystal files in the
desktop or browser editor instead.

A PNG, SVG or PDF that ReShiki exported with
[the editable drawing inside](figure-export.md#keep-the-drawing-editable-inside-a-picture)
is read as that drawing, also when `--from` names another format. A picture
without one fails with `This picture has no ReShiki drawing inside`. The
16 MB input limit applies to the whole picture file.

By default, [convert](#convert), [compose](#compose) and [render](#render)
include the editable drawing in PNG and SVG files. `convert` and `compose`
also include it in single-figure PDFs.
**Use `--no-editable-drawing` to share a figure without its source.**
Page PDFs and pictures whose compressed drawing exceeds 2 MB omit it.

`--from FORMAT` sets the format instead: `auto`, `smiles`, `smarts`, `mol`, `rxn`,
`rsmi`, `inchi`, `cdxml`, `cdx`, `reshiki`, `rsk` or `name`. `auto` tells
SMILES, MOL, RXN, reaction SMILES, InChI and CDXML apart. `rsk` is another
name for `reshiki`, the one the Python and JavaScript packages use.

`--from name` reads a chemical name, such as `caffeine` or
`2-methylpropan-1-ol`, with the app's offline
[Chemical names](chemical-naming-rust.md) parser. Pass the name on standard
input or in a file:

```sh
echo caffeine | reshiki --cli convert - --from name --to smiles
```

`auto` never reads text as a name. A name the parser cannot read fails with
`reshiki: error[failed]: …` and exit 1.

An input is at most 16,777,216 bytes (16 MiB), or 16,777,218 bytes for CDX.
A ReShiki drawing with large embedded pictures can open in the app and still
be too large here. Files are read with your own permissions: the
[folder grants](agent-api.md#folder-grants) of the MCP server do not apply.

### SMARTS queries

Use `--from smarts` or a `.smarts` file for one substructure pattern. Automatic
detection still treats ordinary line notation as SMILES.

```sh
printf '%s\n' '[#6;R](=[#8])' | reshiki --cli convert - --from smarts --to svg -o ring.svg
reshiki --cli convert --smiles 'CC(=O)C' --to smarts
reshiki --cli convert edited.rsk --to smarts
```

The first query matches a carbonyl whose carbon is in a ring. Change `R` to
`!R` to match a non-ring carbon instead. You can edit the predicates in the
[desktop or browser editor](clipboard.md#edit-a-smarts-query).

The reader keeps atom expressions, including atomic numbers, Boolean and
recursive tests, branches, ring closures and disconnected parts. Each atom
label can contain up to 128 ASCII bytes. Omitted bonds mean single or aromatic.
Explicit bonds can be single (`-`), double (`=`) or triple (`#`). Other bond
predicates, stereo, names and CX annotations are unsupported. A query can be
rendered or exported as SMARTS. Export may change branch placement and ring
numbers. Run searches in a SMARTS matcher.

## Output

`convert`, `render`, `compose` and `pieces render` write one file.

- `-o OUTPUT` writes the file to OUTPUT. Without `--to`, `pieces render`
  writes SVG. The other commands use the extension of OUTPUT (below) and
  need `--to` when the extension is missing or unsupported.
- Without `-o`, or with `-o -`, the file goes to standard output. `convert`,
  `render` and `compose` require `--to` for standard output. Redirect PDF,
  PNG and CDX output or use `-o` to write those formats.
- An existing OUTPUT is kept and the command fails, with
  `reshiki: error: OUTPUT exists; pass --force to replace`. `--force` replaces
  it.
- ReShiki writes a temporary file next to OUTPUT and then moves it into place,
  so OUTPUT is either unchanged or complete.

| Output extension  | Format   |
| ----------------- | -------- |
| `.svg`            | `svg`    |
| `.pdf`            | `pdf`    |
| `.png`            | `png`    |
| `.cdxml`          | `cdxml`  |
| `.cdx`            | `cdx`    |
| `.mol`            | `mol`    |
| `.rxn`            | `rxn`    |
| `.smi`, `.smiles` | `smiles` |
| `.smarts`         | `smarts` |
| `.rsmi`           | `rsmi`   |
| `.inchi`          | `inchi`  |
| `.rsk`            | `rsk`    |

`rxn` and `rsmi` (reaction SMILES) need a drawing with a reaction. `render`
and `pieces render` write only `png` or `svg`. Use `convert` or `compose` with
`-o drawing.rsk` to keep the editable native drawing. EMF output is unavailable.

## Options

| Option                  | Commands                                    | Meaning                                                                                    |
| ----------------------- | ------------------------------------------- | ------------------------------------------------------------------------------------------ |
| `--smiles TEXT`         | convert, render, analyze, predict-nmr, name | Read SMILES text instead of a file or standard input                                       |
| `--from FORMAT`         | convert, render, analyze, predict-nmr, name | Set the input format                                                                       |
| `--nucleus NUCLEUS`     | predict-nmr, convert                        | The nucleus to predict: `1H` or `13C`; required by predict-nmr, and by convert `--labels`  |
| `--labels FORMAT`       | convert                                     | Write predicted shifts as `value`, `numbers`, `ppm` or `both`; needs `--nucleus`           |
| `--decimals N`          | convert                                     | The ppm decimal places of `--labels`, 0 to 4: 2 for `1H` and 1 for `13C` by default        |
| `--to FORMAT`           | convert, render, compose, pieces            | Set the output format. Use `png` or `svg` for `render` and `pieces render`                 |
| `-o OUTPUT`             | convert, render, compose, pieces            | Write to OUTPUT, or to standard output with `-`                                            |
| `--dark`                | pieces                                      | Use dark canvas colors with `pieces render`                                                |
| `--pages`               | convert, compose                            | Export every publication page as one PDF; PDF output only                                  |
| `--svg-text MODE`       | convert, render, compose                    | SVG text as `outline` (default) or `live` `<text>` elements; other formats ignore it       |
| `--no-editable-drawing` | convert, compose, render                    | Leave the editable ReShiki drawing out of the picture                                      |
| `--width N`             | render                                      | The widest the PNG may be, in pixels: 1 to 8192, default 1600                              |
| `--height N`            | render                                      | The tallest the PNG may be, in pixels: 1 to 8192, default 1000                             |
| `--force`               | convert, render, compose, pieces            | Replace OUTPUT if it exists                                                                |
| `--receipt`             | convert, compose                            | Print one receipt JSON line after writing OUTPUT; needs `-o OUTPUT`                        |
| `-o FOLDER`             | skill                                       | The existing folder that receives the skill folder                                         |
| `--name NAME`           | skill                                       | The skill's name and folder name; default `reshiki`                                        |
| `--executable PATH`     | skill                                       | The absolute path of the executable the skill runs; default this executable                |
| `--force`               | skill                                       | Replace the generated files of an existing skill folder                                    |
| `--receipt`             | skill                                       | Print one receipt JSON line after writing the skill                                        |
| `--isotope-style STYLE` | name                                        | Isotope notation: `iupac` (default), as in (2H3)methanol, or `boughton`, as in methanol-d3 |
| `--json`                | name                                        | Print the name and its status as one JSON line                                             |
| `--locants`             | name                                        | Print JSON with parent locants in input atom order                                         |
| `--json`                | help                                        | Print the command catalog as one JSON line                                                 |

A rendered PNG has at most 16,000,000 pixels. A `--width` or `--height` that
is not a whole number is a usage error. A number outside 1 to 8192 fails, as
in `reshiki: error[invalid_arguments]: max_width must be from 1 to 8192 pixels`.

## convert

```text
reshiki --cli convert (INPUT | - | --smiles TEXT) [--from FORMAT] [--to FORMAT]
                      [-o OUTPUT|-] [--svg-text MODE] [--pages]
                      [--no-editable-drawing] [--force] [--receipt]
                      [--nucleus NUCLEUS --labels FORMAT [--decimals N]]
```

`reshiki --cli help convert` prints the [full help](agent-reference.md#reshiki---cli-convert).

Converts a structure or drawing and makes the file as the app's Export does.

```sh
reshiki --cli convert --smiles 'CCO' -o ethanol.mol
reshiki --cli convert scheme.rsk -o figure.pdf
reshiki --cli convert reaction.cdxml --to smiles
```

SVG text is drawn as outlines by default: the glyphs, positions and sizes of
the PNG, whatever fonts the viewer has. `--svg-text live` keeps `<text>`
elements, which stay editable and searchable, but a viewer without the
drawing's font (usually Arial) substitutes its own and labels can shift.
The CLI passes the mode to the `export` and `render` tools as their `svg_text`
argument. MCP clients set it the same way, and also for `file_save`.

By default, `convert` includes the editable drawing in PNG, SVG and
single-figure PDF files. You can open the picture in ReShiki or convert it
back to a structure, even when the SVG text is outlined.

```sh
reshiki --cli convert --smiles 'CCO' -o ethanol.png
reshiki --cli convert ethanol.png -o restored.mol
reshiki --cli convert scheme.rsk -o journal.pdf --no-editable-drawing
```

Anyone with the picture can recover the drawing. Use
`--no-editable-drawing` before publishing a figure or sending it to a
journal. If the compressed drawing exceeds 2 MB, the CLI silently omits it
and still writes the picture. Page PDFs (`--pages`) always omit the drawing.
See [Keep the drawing editable inside a picture](figure-export.md#keep-the-drawing-editable-inside-a-picture).

For PNG, the size is printed to stderr as a warning, such as
`reshiki: warning: PNG: 737 × 352 pixels at 1200 dpi`. A warning does not mean
the command failed.

With `--receipt`, stdout gets one line that describes the written file. This
receipt is from `convert --smiles 'CCO' -o ethanol.mol --receipt`, shown on
several lines:

```json
{
  "api": {
    "operation_api": 2,
    "stability": "experimental"
  },
  "experimental": true,
  "receipt": {
    "byte_len": 308,
    "detail": null,
    "format": "mol"
  }
}
```

`detail` is the PNG size line for PNG output and `null` otherwise.

### NMR labels

`--nucleus` with `--labels` predicts ¹H or ¹³C shifts, as
[predict-nmr](#predict-nmr) does, and writes them onto the atoms before the
file is made:

```sh
reshiki --cli convert --smiles 'CCOC(C)=O' --nucleus 13C --labels value -o assigned.svg
```

| `--labels` | Label on atom 3 (¹H) |
| ---------- | -------------------- |
| `value`    | `1.28`               |
| `numbers`  | `#3`                 |
| `ppm`      | `1.28 ppm`           |
| `both`     | `#3 · 1.28 ppm`      |

`value` is the bare shift, as journals print it; they usually state
"δ (ppm)" once in the figure caption. The others are the formats of the app's
**Show labels** menu. `--decimals N` sets the ppm decimal places, 0 to 4; by
default ¹H labels get 2 (`7.26`) and ¹³C labels 1 (`128.4`). The labels are
written as atom numbers, at 65% of the drawing's atom-label size, and replace
the numbers of the atoms that have a prediction. Each sits right beside its
atom, clear of bonds and other labels, and gets a thin leader line only when
no spot beside it is free.
Sites without a ppm get no label. The input must be exactly one molecule.

The CLI writes labelled files only in `svg`, `png`, `pdf`, `cdxml` and `cdx`.
For an editable ReShiki drawing (`.rsk`) with labels, use
[Python `rsk()`](python.md#label-the-atoms) or the
[MCP `file_save` tool](agent-api.md#folder-grants).
SVG, PNG and PDF draw the labels. CDXML and CDX write them as ChemDraw atom
numbers, which ChemDraw places itself, without leader lines. `--labels`
without `--nucleus`, `--nucleus` without `--labels`, `--decimals` without
`--labels` or outside 0 to 4, or another output format is a usage error.
The command runs the `import`, `predict_nmr`, `label_atoms` and `export`
tools; see [NMR prediction](nmr-prediction.md#labels-from-scripts).
When you publish a labelled figure, cite the prediction's `credit`, which
`predict-nmr` prints; no caption is added for you.

## render

```text
reshiki --cli render (INPUT | - | --smiles TEXT) [--from FORMAT] [--to FORMAT]
                     [-o OUTPUT|-] [--svg-text MODE] [--width N]
                     [--height N] [--no-editable-drawing] [--force]
```

`reshiki --cli help render` prints the [full help](agent-reference.md#reshiki---cli-render).

Renders the preview an agent looks at: PNG on white, scaled to fit
`--width` × `--height`, or SVG with a transparent surround. Use `convert` for
figures to publish. PNG and SVG previews include the editable drawing by
default, with the same 2 MB limit as [convert](#convert). Pass
`--no-editable-drawing` to omit it.

```sh
reshiki --cli render scheme.rsk -o preview.png
reshiki --cli render --smiles 'c1ccccc1O' -o phenol.png --width 800 --height 600
```

## render-orbital

```text
reshiki --cli render-orbital FILE -o OUT.svg|OUT.png [--force]
    [--orbital NAME] [--spin alpha|beta] [--iso X] [--result N]
    [--rotation W,X,Y,Z] [--theme light|dark] [--background #rrggbb] [--size PX]
    [--method gfn2|gxtb] [--charge N] [--uhf N] [--alpb NAME]
```

Draws one orbital from a calculation result in a ReShiki `.rsk` file. By
default it uses the first result that keeps coefficient rows: a single-geometry
result, else a reaction path at its transition state. When no result keeps
rows, it uses the first single-geometry result with orbitals. Any build can
draw stored coefficient rows. A light save keeps only the rows of placed
orbitals; for any other orbital of a single-geometry xTB result, builds with
xTB recompute the coefficients from the calculation's stored settings, as the
app does. To draw such an orbital in a build without xTB, first select it in
full ReShiki and choose **Appearance → Pin to model**, or place it on the
drawing, then save. For reaction-path orbitals, choose **Keep full results**
when saving: a light save drops those even when placed.

With an XYZ file, an xTB build calculates the orbitals of the first frame.
The calculation options follow [calc](xtb-worker.md#command-line). For g-xTB
with ALPB, the command applies the app's GFN2-xTB solvent correction.

| Option                 | Commands       | Meaning                                                                                                      |
| ---------------------- | -------------- | ------------------------------------------------------------------------------------------------------------ |
| `-o OUT`               | render-orbital | Required output file ending in `.svg` or `.png`.                                                             |
| `--force`              | render-orbital | Replace an existing output file.                                                                             |
| `--orbital NAME`       | render-orbital | HOMO (default), LUMO, HOMO-n, LUMO+n or a 1-based MO number. Names ignore case and accept the Unicode minus. |
| `--spin SPIN`          | render-orbital | Select `alpha` (default) or `beta` for an open shell.                                                        |
| `--iso X`              | render-orbital | Surface isovalue in bohr⁻³⁄², from 0.005 to 0.2. Defaults to 0.05.                                           |
| `--result N`           | render-orbital | Zero-based index of a calculation result in the `.rsk` file.                                                 |
| `--rotation W,X,Y,Z`   | render-orbital | Nonzero quaternion, normalized before drawing. Defaults to the identity.                                     |
| `--theme THEME`        | render-orbital | Light (default) or dark drawing colors.                                                                      |
| `--background #rrggbb` | render-orbital | Background color. Defaults to transparent.                                                                   |
| `--size PX`            | render-orbital | Edge length of the square PNG, from 1 to 4096 pixels. Defaults to 1200.                                      |
| `--method METHOD`      | render-orbital | Use `gfn2` (default) or `gxtb` for XYZ input.                                                                |
| `--charge N`           | render-orbital | Molecular charge for XYZ input. Defaults to 0.                                                               |
| `--uhf N`              | render-orbital | Unpaired electrons for XYZ input. The worker infers the count when omitted.                                  |
| `--alpb NAME`          | render-orbital | ALPB solvent for XYZ input. Defaults to the gas phase.                                                       |

Standard output is one JSON line with `file` (the output path), `orbital`
(the name `--orbital` accepts, such as `HOMO-1`, or a 1-based MO number), `spin` (`alpha`, `beta` or `null` for a closed shell),
`energy_ev`, `iso`, `recomputed` and `near_degenerate`. `recomputed` is true
when xTB recomputed that orbital's row because the file did not keep it.
`near_degenerate` is true when an XYZ calculation found a near-degenerate
electronic structure; stderr then carries the same warning as `calc`. A
`.rsk` input may be up to 128 MiB, the limit for quantum-chemistry outputs.

```sh
reshiki --cli render-orbital butadiene.rsk --orbital LUMO -o lumo.svg
reshiki --cli render-orbital water.xyz --method gfn2 --size 800 -o homo.png
```

## compose

```text
reshiki --cli compose (PROPOSAL | -) [--to FORMAT] [-o OUTPUT|-] [--pages]
                      [--svg-text MODE] [--no-editable-drawing] [--force] [--receipt]
```

`reshiki --cli help compose` prints the [full help](agent-reference.md#reshiki---cli-compose).

Lays out a Proposal in the default style, as ReShiki's assistant composes its
drafts, then writes the drawing as `convert` does. PROPOSAL is a JSON file, or
`-` for standard input, of at most 16 MiB.

A Proposal is the JSON layout plan ReShiki's assistant uses: molecules and
reactions from SMILES, or one sketch diagram with explicit coordinates, plus
the arrangement of the figure. To write one:

1. Start from the complete example
   [esterification.json](images/agent-api-p1/esterification.json): acetic acid
   and ethanol give ethyl acetate and water, with H₂SO₄ and heat as conditions.
2. Check the rules in its JSON Schema. `reshiki --cli schema proposal` prints
   it, and the [generated reference](agent-reference.md#proposal) shows it.
   Every object lists all of its properties: give `[]`, `""` or `null` for the
   parts you do not use. `replace_ids` must be empty, and every structure is
   SMILES. For a compound you know only by name, get its SMILES with
   `convert - --from name --to smiles`. Labels and `conditions` are drawn
   as typed, so write formulas with Unicode subscripts: `H₂SO₄`, not `H2SO4`.
3. Look at the layout:

   ```sh
   reshiki --cli compose esterification.json -o preview.png
   ```

   It prints `reshiki: warning: PNG: 4773 × 1233 pixels at 1200 dpi` to stderr
   and writes this image:

   ![The esterification of acetic acid with ethanol, laid out from the example Proposal](images/agent-api-p1/esterification.png)

4. Change the Proposal and compose again until the scheme is right. The
   command never replaces a file without `--force`, so add it or give each
   preview a new name:

   ```sh
   reshiki --cli compose esterification.json -o preview.png --force
   ```

   Then write the file you need:

   ```sh
   reshiki --cli compose esterification.json -o esterification.svg --receipt
   ```

   ```json
   {
     "api": {
       "operation_api": 2,
       "stability": "experimental"
     },
     "experimental": true,
     "receipt": {
       "byte_len": 6594,
       "detail": null,
       "format": "svg"
     }
   }
   ```

### Draw a reaction mechanism

The [SN2 example](images/agent-api-p1/sn2-mechanism.json) shows chloride
displacing bromide. To make an editable drawing, download the JSON and run

```sh
reshiki --cli schema mechanism > mechanism-schema.json
reshiki --cli compose sn2-mechanism.json -o sn2.rsk
reshiki --cli convert sn2.rsk -o sn2.svg
```

Use `proposal.sketch` with empty `molecules` and `reactions`. Number atoms and
bonds from zero in the order they appear in their arrays. Positions are in
bond lengths.

- Set an atom's `lone_pairs` to a count from 0 to 4 or a list of distinct
  sides from `top`, `right`, `bottom` and `left`. Set `partial` to `"+"` or
  `"-"` for a δ mark. Formal charge comes from `charge`. Set `show_carbon`
  to `true` to draw the C label on one carbon.
- An electron arrow uses `kind: "curved"` for a pair or `kind: "fishhook"`
  for one electron. Its `from` and `to` can each be an atom, a bond or a
  lone pair on a named side. For example, the first attack in this drawing is
  `{"kind":"curved","from":{"lone_pair":{"atom":0,"side":"right"}},"to":{"atom":1}}`.
  The second arrow runs from `{"bond":0}` to `{"atom":2}`. These arrows
  stay attached as the atoms move. Use `start` and `end` for a reaction arrow.
- Use bond order `7` for forming or breaking bonds, with `display: "dashed"`
  for two dashed rails or `"plain"` for one solid and one dashed rail.
- In `brackets`, supply `{"atoms":[3,4,5],"superscript":"‡⁻"}` or replace
  `atoms` with `start` and `end` points at the top left and bottom right.
  The superscript gives this transition state a net charge of −1.

## analyze

```text
reshiki --cli analyze (INPUT | - | --smiles TEXT) [--from FORMAT]
```

`reshiki --cli help analyze` prints the [full help](agent-reference.md#reshiki---cli-analyze).

Prints the molecular properties of a structure or drawing as one JSON line.
The properties are under `value.analysis`, and `value.analyzed_atoms` lists the
IDs of the atoms analyzed. `mass`, `exact_mass`, `logp` and `tpsa` are rounded
to 9 decimal places to remove floating-point noise. This is
`reshiki --cli analyze --smiles 'c1ccccc1O'`, shown on several lines:

```json
{
  "api": {
    "operation_api": 2,
    "stability": "experimental"
  },
  "experimental": true,
  "validation": {
    "status": "valid"
  },
  "value": {
    "analysis": {
      "acceptors": 1,
      "display_formula": "C₆H₆O",
      "donors": 1,
      "exact_mass": 94.041864812,
      "formula": "C6H6O",
      "inchi": "InChI=1S/C6H6O/c7-6-4-2-1-3-5-6/h1-5,7H",
      "inchikey": "ISWSIDIOOBJBQZ-UHFFFAOYSA-N",
      "logp": 1.3922,
      "mass": 94.113,
      "rings": 1,
      "smiles": "Oc1ccccc1",
      "tpsa": 20.23,
      "unpaired_electrons": 0
    },
    "analyzed_atoms": ["1", "2", "3", "4", "5", "6", "7"]
  },
  "versions": {
    "app": "0.19.0",
    "document": 66,
    "engine_protocol": 1,
    "operation_api": 2
  },
  "warnings": []
}
```

The result has the same fields as the MCP `analyze` tool's
[result](agent-api.md#results), plus `experimental` and `api`.

## reactions

```text
reshiki --cli reactions FILE [-o FILE.json] [--force]
```

Read the recorded reaction steps in a `.rsk`, `.cdx` or `.cdxml` file.
Use the original ChemDraw file to keep its page, scheme, step and object IDs.
The command uses the roles recorded in the file. It never guesses them from
the positions of arrows or molecules.

| Option      | Command   | Effect                                                                    |
| ----------- | --------- | ------------------------------------------------------------------------- |
| `-o OUTPUT` | reactions | Write a JSON file. Omit this option to print one line to standard output. |
| `--force`   | reactions | Replace an existing JSON file.                                            |

The version 1 notebook lists the participants, coefficients, conditions,
source objects and links between steps. Check `summary.incomplete` even on
exit 0. It is true if there are no recorded steps, at least one step is
partial, or any reaction arrow has no assigned roles. Inspect the diagnostics
for each partial step before using the record.

To check a drawing visually, open the Reactions inspector, read the notebook
and choose a step to select its objects. Refresh the notebook after editing.

## predict-nmr

```text
reshiki --cli predict-nmr (INPUT | - | --smiles TEXT) [--from FORMAT] --nucleus NUCLEUS
```

`reshiki --cli help predict-nmr` prints the [full help](agent-reference.md#reshiki---cli-predict-nmr).

Predicts ¹H or ¹³C chemical shifts offline, as the app's
[Predict NMR](nmr-prediction.md) does, and prints them as one JSON line. The
input is read as for `convert` and must be exactly one molecule. `--nucleus`
is required. This is
`reshiki --cli predict-nmr --smiles 'CCOC(C)=O' --nucleus 1H`, shown on several
lines with the long text fields cut:

```json
{
  "api": {
    "operation_api": 2,
    "stability": "experimental"
  },
  "experimental": true,
  "validation": {
    "status": "valid"
  },
  "value": {
    "conditions": "CDCl3; recorded temperat…",
    "credit": "Contains information fro…",
    "data_access": "The derivative index and…",
    "data_version": "nmrshiftdb2 2026-03-15 · measured CDCl3 subset v1",
    "limitations": "Connectivity-only 2D env…",
    "method": "HOSE spherical environments · median · ReShiki v1",
    "nucleus": "1H",
    "revision": "0",
    "rows": [
      {
        "atom": "1",
        "broad": false,
        "hydrogen_count": 3,
        "hydrogens": [],
        "max": 1.4,
        "min": 1.17,
        "note": "Unresolved attached-H group; not a stereospecific peak assignment",
        "nucleus": "1H",
        "ppm": 1.28,
        "references": 17,
        "sd": 0.064495611,
        "shell": 4
      },
      …
    ],
    "solvent": "CDCl3"
  },
  "versions": {
    "app": "0.19.0",
    "document": 66,
    "engine_protocol": 1,
    "operation_api": 2
  },
  "warnings": []
}
```

`value.rows` has one row per site, in drawing order. `atom` is the drawing's
atom ID: for SMILES, the atom's position counting from 1 after explicit H
are removed as RDKit does, which is index `atom - 1` in RDKit's
`Chem.MolFromSmiles`; for a MOL file, the atom's
position in the atom block, counting from 1, which is the V2000 atom number
(V3000 record numbers are not kept); for a `.rsk` drawing, its stored ID. A ¹H row names the heavy
atom that carries the H, and `hydrogens` lists the IDs of H drawn as atoms.
`ppm`, `shell`, `references`, `sd`, `min` and `max` are `null` for a site
without reference data, and `note` says why. `broad` flags a short-shell
match with a wide spread. `hydrogen_count` is `null` for ¹³C. Values are
rounded to 9 decimal places. `revision` is the document revision the
prediction was made from.

A drawing that is not one molecule, chemistry the method does not support
(metals, charges, radicals, isotope labels) and a molecule without sites for
the nucleus fail with `error[failed]`; a site without reference data is a row
with `null` values. The result has the same fields as the MCP `predict_nmr`
tool's [result](agent-api.md#results), plus `experimental` and `api`. When you
publish predicted values, cite `credit` with them.

## calculate

```text
reshiki --cli calculate [--task energy|optimize|frequencies|opt+freq]
    [--method gfn2|gxtb|gfnff] [--charge N] [--uhf N] [--solvent NAME]
    [--conventions axtb|xtb-6.8] [--etemp K] [--accuracy X] [--max-iter N]
    [--threads N] [--convergence normal|tight] [--fix N,N,...] FILE.xyz
```

Calculates on the first XYZ frame, with coordinates in ångströms.

| Option                | Commands  | Meaning                                             |
| --------------------- | --------- | --------------------------------------------------- |
| `--task TASK`         | calculate | Energy (default), optimize, frequencies or opt+freq |
| `--method METHOD`     | calculate | gfn2 (default), gxtb or gfnff                       |
| `--charge N`          | calculate | Molecular charge (default 0)                        |
| `--uhf N`             | calculate | Unpaired electrons (default 0)                      |
| `--solvent NAME`      | calculate | Named ALPB solvent (default none)                   |
| `--conventions MODE`  | calculate | axtb (default) or xtb-6.8                           |
| `--etemp K`           | calculate | Electronic temperature in kelvin                    |
| `--accuracy X`        | calculate | Positive SCF accuracy multiplier                    |
| `--max-iter N`        | calculate | Positive SCF iteration limit                        |
| `--threads N`         | calculate | 1 to 64 threads (default available CPUs, up to 8)   |
| `--convergence LEVEL` | calculate | Optimization convergence, normal (default) or tight |
| `--fix N,N,...`       | calculate | 1-based atom numbers held fixed during optimization |

The command prints the MCP `calculate` result as one labelled JSON line. The
`value` contains the energy, available electronic properties and, for the
requested tasks, the optimized XYZ geometry or frequencies with
thermochemistry. The result includes any warnings.

The input limit is `max_text_bytes` (16 MiB by default), with at most 10,000
atoms or 682 for a task that computes frequencies. The calculation deadline
is 30 minutes. This command requires a build with xTB. A build without it
writes `reshiki: xTB is not included in this build` to stderr and exits 1.

### conformers

```text
reshiki --cli conformers (INPUT | - | --smiles S) [--from FORMAT] [--object ID]
    [--minimizer mmff94s|mmff94|uff|gfnff|gfn2] [--method gfn2|gxtb|gfnff]
    [--alpb NAME | --gbsa NAME] [--charge N] [--uhf N]
    [--starts N] [--window KCAL] [--representatives N] [--diversity fine|normal|coarse] [--per-cluster 1|3]
    [--keep N] [--seed N] [--threads N] -o OUT.xyz [--json REPORT.json] [--force]
```

Search one bonded molecule with the desktop's Calculate → Conformers pipeline
in a build with xTB. Give SMILES or a structure file such as MOL, single-record
SDF, CDXML or ReShiki `.rsk`. Read standard input with `-` and `--from FORMAT`,
as for [convert](#convert). To search one component of a drawing, pass its
atom or molecule group ID to `--object`. The search reuses a current 3D model
or builds a new model with the desktop's preparation settings.
Charge and spin come from the drawing unless overridden. If xTB refines a new
starting model, the search can adjust the drawn spin to match the electron count.
GFN-FF runs closed shells in the gas phase.

The defaults are 100 ETKDG starts minimized with MMFF94s, normal diversity
(0.75 Å heavy-atom RMSD), a 15 kcal/mol window, up to 20 representatives, and
one start per cluster. GFN2-xTB in the gas phase re-ranks the representatives.
An xTB minimizer sets the method for the whole search and keeps the lowest
member of each cluster before ranking. Auto threads use the available CPUs up
to eight. `--seed` sets the ETKDG base seed, which defaults to the desktop
card's fixed seed (5395275).

| Option                | Command    | Meaning                                                                  |
| --------------------- | ---------- | ------------------------------------------------------------------------ |
| `--smiles S`          | conformers | Read a SMILES string instead of a file or standard input.                |
| `--from FORMAT`       | conformers | Choose the input format. Required for standard input.                    |
| `--object ID`         | conformers | Select the molecule identified by an atom or molecule group.             |
| `--minimizer METHOD`  | conformers | Minimize starts with `mmff94s`, `mmff94`, `uff`, `gfnff` or `gfn2`.      |
| `--method METHOD`     | conformers | Re-rank with `gfn2`, `gxtb` or `gfnff` when using a classical minimizer. |
| `--alpb NAME`         | conformers | Use the named ALPB solvent.                                              |
| `--gbsa NAME`         | conformers | Use the named GBSA solvent.                                              |
| `--charge N`          | conformers | Override the drawn charge.                                               |
| `--uhf N`             | conformers | Override the drawn number of unpaired electrons.                         |
| `--starts N`          | conformers | Generate 1 to 300 starts.                                                |
| `--window KCAL`       | conformers | Keep starts within 0.1 to 100 kcal/mol of the lowest minimized start.    |
| `--representatives N` | conformers | Re-rank up to 60 representatives.                                        |
| `--diversity LEVEL`   | conformers | Use `fine` (0.5 Å), `normal` (0.75 Å) or `coarse` (1.25 Å).              |
| `--per-cluster N`     | conformers | Re-rank the lowest 1 or 3 starts per cluster.                            |
| `--keep N`            | conformers | Write up to N ranked conformers.                                         |
| `--seed N`            | conformers | Use a nonnegative ETKDG base seed.                                       |
| `--threads N`         | conformers | Run 1 to 8 xTB jobs concurrently.                                        |
| `-o OUT.xyz`          | conformers | Write a multi-frame XYZ. Required.                                       |
| `--json REPORT.json`  | conformers | Write a JSON report for the same conformers.                             |
| `--force`             | conformers | Replace existing output files.                                           |

The XYZ contains the lowest-energy conformer first. Its comments give
relative energy, population, cluster size, charge, multiplicity and absolute
energy in Eh. The title comes from the molecule label, the file stem for
`.rsk`, `.cdxml`, `.cdx` and `.mol` files, or the molecular formula, in that order.
By default the command writes up to 20 ranked conformers. `--keep N` limits
both outputs to the lowest N, within the desktop's
32-conformer export limit. Populations are calculated over the conformers
written. The JSON report adds the method, start and cluster counts,
re-ranking counts, notes, best optimization, ranked conformer data,
base seed and ReShiki version. Its `xyz` field contains the exported XYZ. The
command prints a short summary to stdout and notes to stderr. Output paths
must be new unless you pass `--force`.
XYZ input is refused because the search needs bonds.

```sh
reshiki --cli conformers --smiles 'CCCCC' -o pentane.xyz
reshiki --cli conformers mixture.rsk --object 12 --keep 1 -o lowest.xyz --json conformers.json
```

See the [full command help](agent-reference.md#reshiki---cli-conformers).

## read-output

```text
reshiki --cli read-output [--job N] FILE
```

Reads a quantum-chemistry output or geometry file and prints the MCP
`read_output` result as one labelled JSON line. `value.jobs` summarizes the
jobs in the file, and `value.job` contains available calculated values and their
XYZ geometry. A job without calculated results uses its last retained geometry.

| Option    | Commands    | Meaning                                       |
| --------- | ----------- | --------------------------------------------- |
| `--job N` | read-output | Zero-based job index (default chosen by file) |

The input limit is `max_text_bytes` (16 MiB by default), the same limit as the
MCP tool's `path` argument.

## export-input

```text
reshiki --cli export-input INPUT.xyz --program gaussian|orca|gamess|xyz
    [--job JOB] [--template N|--method M --basis B]
    [--refinement-method M] [--refinement-basis B]
    [--charge C] [--multiplicity M] [--cores N] [--memory-gb G] [--title T] [--extra TEXT]
    [--reactant R.xyz] [--product P.xyz] [--hessian H.hess] [--out PATH]
```

`reshiki --cli help export-input` prints the [full help](agent-reference.md#reshiki---cli-export-input).

The command shares its XYZ parser and input writer with the MCP `export_input`
tool. The command also supports XYZ output and transition-state jobs.
`--title` defaults to the input file's stem.

| Option                  | Commands     | Meaning                                                                                                                                                          |
| ----------------------- | ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--program PROGRAM`     | export-input | gaussian, orca, gamess or xyz                                                                                                                                    |
| `--job JOB`             | export-input | single-point, optimize, opt-freq, transition-state (ts), qst2, qst3, irc, neb-ts, excited-states, frequencies, stability, nmr, hirshfeld, nbo, nbo7 or two-level |
| `--template N`          | export-input | Built-in template 1 to 3                                                                                                                                         |
| `--method M`            | export-input | Method, with `--basis`                                                                                                                                           |
| `--basis B`             | export-input | Basis, which can be empty for ORCA composites                                                                                                                    |
| `--refinement-method M` | export-input | Method for the single-point step of `--job two-level`                                                                                                            |
| `--refinement-basis B`  | export-input | Basis for the single-point step of `--job two-level`                                                                                                             |
| `--charge C`            | export-input | Total charge (0)                                                                                                                                                 |
| `--multiplicity M`      | export-input | 2S + 1 (1)                                                                                                                                                       |
| `--cores N`             | export-input | Cores (8)                                                                                                                                                        |
| `--memory-gb G`         | export-input | Memory in GB (16)                                                                                                                                                |
| `--title T`             | export-input | Title                                                                                                                                                            |
| `--extra TEXT`          | export-input | More keywords                                                                                                                                                    |
| `--reactant R.xyz`      | export-input | First reactant XYZ frame. Required for Gaussian qst2/qst3 and ORCA neb-ts.                                                                                       |
| `--product P.xyz`       | export-input | First product XYZ frame. Required for Gaussian qst2/qst3 and ORCA neb-ts.                                                                                        |
| `--hessian H.hess`      | export-input | ORCA Cartesian Hessian for ORCA ts or irc.                                                                                                                       |
| `--out PATH`            | export-input | Replaces the main file and writes new companions beside it. Required for ORCA neb-ts or `--hessian`.                                                             |

For Gaussian and ORCA, `--job excited-states` requests ten TD-DFT roots and
uses CAM-B3LYP/def2-TZVP by default. A template or an explicit method and
basis can override it.

For Gaussian and ORCA, `--job two-level` writes optimization, frequencies,
and a single-point refinement in one input. The two refinement flags
override the program’s default method and basis for the single-point step.

Endpoint flags are only for Gaussian `qst2` and `qst3` and ORCA `neb-ts`.
All XYZ files are read in ångströms and must list the same elements in the
same order. Corresponding atoms must have the same index in every structure.
Gaussian QST2 writes the endpoints. QST3 adds `INPUT.xyz` as the TS guess.
ORCA NEB-TS puts the reactant inline and writes product and TS guess XYZ
companions.

For ORCA `ts` or `irc`, `--hessian` reads the `$hessian` and `$atoms` blocks
and writes a Hessian companion for `INPUT.xyz`. The matrix dimension must be
three times the number of input atoms. All entries must be finite, and
mirrored entries `a` and `b` may differ by at most
`1e-6 + 1e-6 × max(|a|, |b|)`. The atom count and element order must match
`INPUT.xyz`, and each coordinate must agree within `1e-3` Å in the original
coordinate frame. For example, use `ts.xyz` and `ts.hess` from
`reshiki --cli ts --out-dir DIR`.

ORCA companion filenames replace characters outside ASCII letters, digits,
`.`, `_` and `-` in the output stem with underscores.

```sh
reshiki --cli export-input --program gaussian --job qst3 --reactant reactant.xyz --product product.xyz ts.xyz
reshiki --cli export-input --program orca --job ts --hessian results/ts.hess --out opt-ts.inp results/ts.xyz
```

## name

```text
reshiki --cli name (INPUT | - | --smiles TEXT) [--from FORMAT] [--isotope-style STYLE]
                   [--json] [--locants]
```

`reshiki --cli help name` prints the [full help](agent-reference.md#reshiki---cli-name).

Prints the systematic name of one molecule or charge-balanced salt, followed
by a newline. The input is read as for `convert`. The name comes from the app's local
structure-to-name engine and is printed only after the OPSIN Rust port reads
it back to the same structure, as in the app's
[Chemical names](chemical-naming-rust.md#structure-to-name) inspector.
Mixtures, sets with a net charge and structures the engine declines are errors
(exit 1), and stdout stays empty.

```text
$ reshiki --cli name --smiles 'CCC#N'
propanenitrile
```

`--json` prints one JSON line with the name, its
[preferred IUPAC name status](chemical-naming-rust.md#preferred-iupac-name-status)
and any alternative generated names and curated aliases matching the exact isomeric graph.
`--locants` also prints JSON and adds a `locants` array in imported atom order,
with a string for each principal-parent atom and null for other atoms.
This is `name --smiles 'CC(=NN)C' --json`, shown on several lines:

```json
{
  "api": {
    "operation_api": 2,
    "stability": "experimental"
  },
  "experimental": true,
  "validation": {
    "status": "valid"
  },
  "value": {
    "aliases": [],
    "alternatives": [],
    "detail": "Uses a functional-class form such as a hydrazone, a chiral sulfoxide, a mixed chalcogen peroxide or a phosphane oxide with halide or alkoxy ligands; preferred IUPAC names use substitutive or acid-derived forms such as ethylidenehydrazine, (S)-(methanesulfinyl)ethane, [(phenylselanyl)tellanyl]benzene or dimethylphosphinic fluoride (P-68.3.1.2.2, P-93.3.4.1, P-63.3.2, P-68.3.2.3.1).",
    "name": "propan-2-one hydrazone",
    "preferred": false,
    "reason": "functional_class",
    "status": "not_preferred"
  },
  "versions": {
    "app": "0.19.0",
    "document": 66,
    "engine_protocol": 1,
    "operation_api": 2
  },
  "warnings": []
}
```

`warnings`, `validation` and `versions` are those of the import, as in the
[results](agent-api.md#results) of the MCP tools. `value` is what the MCP
`name` tool returns, with these fields:

| Field          | Meaning                                                                                                    |
| -------------- | ---------------------------------------------------------------------------------------------------------- |
| `name`         | The name, exactly as plain output prints it                                                                |
| `preferred`    | `true` only when `status` is `preferred`                                                                   |
| `status`       | `preferred`, `not_preferred` (known not to be the preferred IUPAC name) or `unverified`                    |
| `reason`       | The rule family behind `not_preferred` or `unverified`, such as `functional_class`; `null` for `preferred` |
| `detail`       | One sentence that explains the status                                                                      |
| `aliases`      | Curated alias names for this exact graph; an empty array when no catalog entry matches                     |
| `alternatives` | Other generated names independently reconstructed to this exact graph; otherwise an empty array            |

Locally reconstructed retained names use `reason: "retained_name"`. The
detail confirms the structure match and explains the IUPAC preference status.

If naming fails after parsing the command, `--json` and `--locants` print one
JSON object with `error.code` and `error.message` instead of a `value`.
The command still exits with a failure status and writes its diagnostic to stderr.

## pieces

```text
reshiki --cli pieces (check FILE...
                    | render FILE [--to svg|png] [-o OUTPUT|-] [--dark] [--force])
```

`reshiki --cli help pieces` prints the [full help](agent-reference.md#reshiki---cli-pieces).

`check` validates one or more lab equipment piece files (`.reshiki-piece`). It
checks the format, limits, references between shapes, joints, parts and
parameters, and whether each joint sits on the rim of its opening. It prints
one JSON line with an entry per file, `{"file", "ok", "id", "revision", "hash"}` or
`{"file", "ok": false, "error"}`, and exits 1 when any file fails. `hash` is
the piece's content identity. See the [piece file format](../presets/pieces/README.md).

`render` runs the same checks on one file, then draws the piece by itself in
the default line style. It writes SVG by default. Use `--to png` for PNG,
`--dark` for dark canvas colors (SVG only; PNG previews are drawn on white), and `-o OUTPUT` to save the preview to a file.
SVG has a transparent surround and PNG uses the white background of `render`.

```sh
reshiki --cli pieces check my-flask.reshiki-piece
reshiki --cli pieces render my-flask.reshiki-piece --to png -o my-flask.png
```

## info

```text
reshiki --cli info
```

`reshiki --cli help info` prints the [full help](agent-reference.md#reshiki---cli-info).

Prints ReShiki's versions, the limits it enforces and the formats as one JSON
line: the [result](agent-api.md#results) of the MCP `info` tool, with the
limits and formats under `value`. `cli`, beside `value`, lists the formats the
command line reads and writes. `grants` and `files` describe the file tools of
the MCP server; the command line uses neither.

`reshiki --version` (or `reshiki --cli --version`) prints the application
version, such as `reshiki 0.19.0`, followed by an xTB status line, and exits
without opening a window. The second line is `xTB: not included in this build`
or `xTB: included (axtb VERSION, LICENSE, source URL)`, with the engine version,
license and pinned fork source URL. See [xTB licensing and packaging](xtb-licensing.md)
for the builds that include it.

<details>
<summary>Output of <code>reshiki --cli info</code>, shown on several lines</summary>

```json
{
  "api": {
    "operation_api": 2,
    "stability": "experimental"
  },
  "cli": {
    "input_formats": [
      "auto",
      "smiles",
      "smarts",
      "mol",
      "rxn",
      "rsmi",
      "inchi",
      "cdxml",
      "cdx",
      "reshiki",
      "rsk",
      "name"
    ],
    "output_formats": [
      "svg",
      "pdf",
      "png",
      "cdxml",
      "cdx",
      "mol",
      "rxn",
      "smiles",
      "smarts",
      "rsmi",
      "inchi",
      "rsk"
    ]
  },
  "experimental": true,
  "validation": {
    "status": "valid"
  },
  "value": {
    "budgets": {
      "concurrency": 2,
      "export_png_pixels": 16000000,
      "history_depth": 20,
      "idempotency_receipts": 32,
      "idle_ttl_seconds": 3600,
      "max_cdx_base64": 22369624,
      "max_documents": 16,
      "max_idempotency_key_bytes": 128,
      "max_ids": 5000,
      "max_inspect_objects": 5000,
      "max_objects": 100000,
      "max_output_bytes": 16777216,
      "max_request_bytes": 25165824,
      "max_session_picture_bytes": 134217728,
      "max_session_weight": 2000000,
      "max_text_bytes": 16777216,
      "op_deadline_seconds": 120,
      "queue": 8,
      "render": {
        "default_height": 1000,
        "default_width": 1600,
        "max_pixels": 16000000,
        "max_side": 8192,
        "min_side": 1
      }
    },
    "files": {
      "read": [
        "rsk",
        "reshiki",
        "moruno",
        "mol",
        "rxn",
        "rsmi",
        "cdxml",
        "cdx",
        "smi",
        "smiles",
        "smarts",
        "inchi"
      ],
      "write": [
        "rsk",
        "mol",
        "rxn",
        "rsmi",
        "cdxml",
        "cdx",
        "smi",
        "smiles",
        "smarts",
        "inchi",
        "svg",
        "pdf",
        "png"
      ]
    },
    "formats": {
      "export": [
        "svg",
        "pdf",
        "png",
        "cdxml",
        "cdx",
        "mol",
        "rxn",
        "smiles",
        "smarts",
        "rsmi",
        "inchi"
      ],
      "import": [
        "auto",
        "smiles",
        "smarts",
        "mol",
        "rxn",
        "rsmi",
        "inchi",
        "cdxml",
        "cdx",
        "reshiki",
        "rsk",
        "name"
      ]
    },
    "grants": {
      "read": [],
      "write": []
    },
    "operation_api": 2,
    "stability": "experimental"
  },
  "versions": {
    "app": "0.19.0",
    "document": 66,
    "engine_protocol": 1,
    "operation_api": 2
  },
  "warnings": []
}
```

</details>

The [budget table](agent-reference.md#budgets) explains each limit.

## tools

```text
reshiki --cli tools
```

`reshiki --cli help tools` prints the [full help](agent-reference.md#reshiki---cli-tools).

Prints one JSON line with the MCP server's tool catalog: `notice`,
`data_not_instructions`, `guide_url` and `tools`, where each tool has its
`name`, `title`, `description`, `inputSchema` and `annotations`. It is the
same catalog `tools/list` returns, versioned by `api.operation_api`. The
[tool reference](agent-reference.md#tools) shows it as tables.

## schema

```text
reshiki --cli schema NAME
```

`reshiki --cli help schema` prints the [full help](agent-reference.md#reshiki---cli-schema).

NAME is `proposal` for the in-app Proposal schema or `mechanism` for the same
schema with [mechanism drawing fields](#draw-a-reaction-mechanism). The
MCP server publishes a shorter form of it, without `explanation` and
`replace_ids`, which `compose` fills in. The schema is one JSON line without
`experimental` and `api`, so you can save it as a schema file:

```sh
reshiki --cli schema proposal > proposal-schema.json
```

## skill

```text
reshiki --cli skill -o FOLDER [--name NAME] [--executable PATH] [--force] [--receipt]
```

`reshiki --cli help skill` prints the [full help](agent-reference.md#reshiki---cli-skill).

Writes an Agent Skill folder, `FOLDER/NAME`, that teaches AI agents to use
ReShiki. [Agent skill](agent-skill.md) explains where to install it.

- FOLDER must exist. ReShiki never creates it. A missing `-o`, or `-o -`, is a
  usage error: `skill writes a folder; pass -o FOLDER`.
- NAME is 1 to 64 lowercase letters, digits and hyphens, with no leading,
  trailing or double hyphen. It cannot contain `claude` or `anthropic`. The
  default is `reshiki`.
- PATH must be absolute. Without `--executable`, the skill runs the executable
  you started.
- If `FOLDER/NAME` exists, the command fails and writes nothing. `--force`
  replaces the generated files and keeps every other file in the folder. A
  symbolic link in place of the skill folder or one of its subfolders is
  refused.
- The command only formats text: nothing is sent over the network.

This receipt is from `reshiki --cli skill -o skills --receipt`, shown on
several lines:

```json
{
  "api": {
    "operation_api": 2,
    "stability": "experimental"
  },
  "experimental": true,
  "skill": {
    "files": [
      "SKILL.md",
      "references/cli.md",
      "references/mcp-tools.md",
      "references/limits-and-errors.md",
      "references/setup.md",
      "assets/proposal-schema.json",
      "assets/examples/esterification.json"
    ],
    "name": "reshiki",
    "path": "skills/reshiki"
  }
}
```

## download-model

```text
reshiki --cli download-model pet-oam-l
```

In a build with MLIP support, this command downloads the official PET-OAM-L
checkpoint from Hugging Face (about 772 MB). It verifies the SHA-256 digest
before installing `pet-oam-l-v0.1.1.ckpt` in the `mlip-models` directory
under ReShiki’s application data folder. A matching file is reused offline.
If the file differs, the command leaves it in place and exits with code 1.

The command prints a single JSON line with `model`, `path`, `weights_sha256`,
`bytes`, `license`, `experimental` and `api`. It needs no Python interpreter
and leaves your default model unchanged. Both `simulate` and `crystal-search`
use local weights and never download them automatically. A `warning` field
appears if `RESHIKI_PET_MODEL` overrides the downloaded file.

## simulate

```text
reshiki --cli simulate FILE.xyz --model MODEL
    [--task energy|gradient|optimize|cell-optimize|frequencies|md] [--batch]
    [--device auto|cpu|gpu] [--threads N] [--charge N] [--uhf N]
    [--steps N] [--convergence normal|tight] [--optimizer auto|anc|fixed30|adaptive|lbfgs]
    [--temperature K|--temperature-schedule STEP:K,...]
    [--timestep-fs FS] [--save-every N] [--seed N] [--out PATH]
```

By default, read the first XYZ or extended XYZ frame in ångströms. Choose an installed ML
potential, Polymer FF or an xTB method. For starting coordinates and complete commands, see
[molecular optimization](cli-calculations.md#optimize-with-orbmol),
[cell relaxation](cli-calculations.md#relax-a-periodic-cell) and
[molecular dynamics](cli-calculations.md#run-molecular-dynamics).

| Option                              | Command  | Meaning                                                                                                                                      |
| ----------------------------------- | -------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `--model MODEL`                     | simulate | Required. `orbmol-v2-fp16`, `orbmol-v2`, `orb-v3-conservative-20-omat`, `mace-mp-0b3`, `pet-oam-l`, `polymer-ff`, `gfn2`, `gfnff` or `gxtb`. |
| `--task TASK`                       | simulate | `energy` (default), `gradient`, `optimize`, `cell-optimize`, `frequencies` or `md`.                                                          |
| `--batch`                           | simulate | Evaluate all periodic frames with MACE, PET-OAM-L or Orb OMat (energy only).                                                                 |
| `--device DEVICE`                   | simulate | `auto` (default), `cpu` or `gpu`. GPU requires an ML potential.                                                                              |
| `--threads N`                       | simulate | 1 to 64 CPU threads. Defaults to available CPUs, up to 8. Omit for MACE, PET-OAM-L and Polymer FF.                                           |
| `--charge N`                        | simulate | Net charge, default 0.                                                                                                                       |
| `--uhf N`                           | simulate | Unpaired electrons. Defaults to zero for MACE and PET-OAM-L, otherwise the lowest spin for the electron count.                               |
| `--steps N`                         | simulate | Maximum optimization steps (default 300) or MD steps (default 100). Must be positive.                                                        |
| `--convergence LEVEL`               | simulate | For `--task optimize` only. Choose `normal` (default) or `tight`.                                                                            |
| `--optimizer METHOD`                | simulate | For PET-OAM-L fixed-cell optimization only. Choose `auto` (default), `anc`, `fixed30`, `adaptive` or `lbfgs`.                                |
| `--temperature K`                   | simulate | MD target temperature in kelvin, at least zero. Default 300.                                                                                 |
| `--temperature-schedule STEP:K,...` | simulate | Linear ramps and holds from step 0. Replaces `--temperature`. The final step sets the duration.                                              |
| `--timestep-fs FS`                  | simulate | Positive MD time step in femtoseconds. Default 0.5 for Polymer FF, otherwise 1.                                                              |
| `--save-every N`                    | simulate | Keep every Nth MD step plus the initial and final frames. By default the interval fits Studio's import limits.                               |
| `--seed N`                          | simulate | Unsigned 64-bit MD random seed. Default 42.                                                                                                  |
| `--out PATH`                        | simulate | Write retained frames to a new extended XYZ file. Existing files are preserved.                                                              |

For a periodic `Lattice`, use Orb-v3 OMat, [MACE Metal](mace-metal.md),
PET-OAM-L or [Polymer FF](polymer-force-field.md). All four support `energy`,
`gradient` and `md`. MACE, PET-OAM-L and Polymer FF require a neutral periodic
system with `--uhf 0`. MACE uses Metal on Apple Silicon. Polymer FF uses
one CPU thread.

`--model pet-oam-l` selects the native Rust engine `reshiki-pet`. Use
[`download-model`](#download-model) to install the checkpoint or set
`RESHIKI_PET_MODEL` to the path of an existing local copy. The environment
variable takes precedence. PET needs no Python or `uv` installation.

For PET `--task optimize`, the default switches from ANC-RFO to L-BFGS
based on progress below 64 atoms and starts with L-BFGS on larger cells.
The result records the resolved `optimizer`, the accepted step count
before the first L-BFGS trial (`lbfgs_start`, when used) and the sizes
of the final connected components (`pet_component_sizes`). See
[how to compare the methods](cli-calculations.md#choose-a-pet-fixed-cell-optimizer).

With `--device auto`, PET selects Metal on Apple Silicon and CPU elsewhere.
Set `RESHIKI_PET_DEVICE` to `cpu` or `metal` to change that default.
The legacy value `mps` is an alias for `metal`. Explicit `--device cpu` or
`--device gpu` takes precedence. PET GPU calculations require Apple Silicon.
CPU calculations use Accelerate on macOS and `faer` elsewhere. The backend
manages parallelism, so PET rejects `--threads` and omits `threads` from its
JSON summaries. Single-frame and batch energy calculations skip derivatives.
Use `--task gradient` for forces and stress.

```sh
reshiki --cli simulate cell.extxyz --model pet-oam-l --task gradient
reshiki --cli simulate cells.extxyz --model pet-oam-l --batch
```

With `--batch`, supply a `Lattice` for each frame and omit `--out`. Read the
ordered frame energies from `results` in the JSON summary.

For Orb-v3, MACE and PET-OAM-L, `optimize` keeps the lattice fixed. `cell-optimize` requires a lattice and
relaxes both the cell and the atoms. `frequencies` evaluates the supplied
isolated geometry. `md` runs fixed-volume Langevin dynamics with friction
0.01 fs⁻¹. Only `--task md` accepts `--temperature`, `--temperature-schedule`, `--timestep-fs`,
`--save-every` and `--seed`.
For `--model gfn2 --task md`, the JSON field `scf_accuracy` reports the
accuracy multiplier of 0.01 used to reduce energy drift.

For a single continuous run, pass `--temperature-schedule 0:300,200:500,400:500,600:300`.
Use strictly increasing integer steps starting at zero and finite, nonnegative
kelvin targets. An explicit `--steps` must equal the last step. The bath target
changes at each integration step, independently of `--save-every`. Equal targets
hold the bath steady. Velocities and random state carry across all stages.
The JSON field `temperature_schedule` lists the requested step and kelvin
pairs. Each scheduled frame records `target_temperature_k` alongside the
measured `temperature_k`. The summary reports their final values.
See [the polymer tutorial](cli-calculations.md#heat-and-cool-pe-pp-and-pet).

For a single input frame, the command prints one JSON line, including `model`, `backend`, `charge`, `uhf`,
`steps`, `frames`, final potential energy `energy_ev`, `cell_ang` and
`elapsed_seconds`. For reproducibility, record the `engine` name and version
and, for ML potentials, `weights_sha256`.
Gradients include `gradient_hartree_per_bohr` and `forces_ev_per_ang`.
For either optimization, check `converged` before using `positions_ang`.
Exit 0 can include an unconverged optimization at the step limit.
For `cell-optimize`, compare `fmax_ev_per_ang` and `stress_max_gpa` with
the limits of 0.05 eV/Å and 0.1 GPa. The latter is the largest absolute
stress component over the relaxed strain directions. A small mean pressure
alone does not establish convergence.
The MD summary includes `friction_per_fs`, final `time_fs`, `temperature_k`, `kinetic_ev` and
periodic `pressure_gpa`. For MD, `initial_seconds` covers setup through step
zero. Divide `integration_seconds` by `steps` for the mean cost of advancing
the trajectory. Use `elapsed_seconds` for total run time. `evaluations` includes
the initial geometry in MD and includes rejected trials in MACE and
PET-OAM-L optimization. The optional trajectory records step and energy,
plus time and temperature for MD. MD writes snapshots as the job runs and
publishes the trajectory at `--out` only on success.

## crystal-search

```text
reshiki --cli crystal-search
    (--formula FORMULA [--formula-units N,...] | --elements A,B[,C] [--max-atoms N])
    [--model MODEL] [--also-model MODEL] [--device auto|cpu|gpu] [--workers N]
    [--population N] [--max-relaxations-per-size N] [--steps N] [--seed N]
    [--random-only | --explore] [--space-groups]
    [--grow-to N [--restack]] [--budget N] [--live] --out DIR
```

Use a build with MLIP support and install Orb-v3 OMat, [MACE Metal](mace-metal.md)
or [PET-OAM-L](#simulate). PET uses the same native engine, local checkpoint
and device settings as `simulate`.
The search generates periodic structures and relaxes the atoms and lattice at zero
applied pressure. Choose one of the following modes.

- **Fixed formula.** Search one composition at one or more cell sizes. The silicon
  example allows 48 attempts each for 2, 4 and 8 atoms, or 144 attempts in total.
- **Binary system.** Search all ratios of two elements, including pure elements,
  from one atom per cell through the chosen limit. The sodium–chlorine example
  allows 48 attempts for each of 14 combinations of atom counts, or 672 in total.
- **Ternary system.** Include all three pure phases and binary pairs. The example
  uses three attempts per atom list for 34 lists, or 102 attempts.

```sh
reshiki --cli crystal-search --formula Si --formula-units 2,4,8 --out si
reshiki --cli crystal-search --formula AuPdO2 --grow-to 16 --explore --restack --out au-pd-o2
reshiki --cli crystal-search --formula AuPdO2 --model mace-mp-0b3 --also-model orb-v3-conservative-20-omat --out paired
reshiki --cli crystal-search --formula Si --formula-units 2 --model pet-oam-l --device cpu --out si-pet
reshiki --cli crystal-search --elements Na,Cl --max-atoms 4 --out na-cl
reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 --population 2 --max-relaxations-per-size 3 --out li-al-o
```

Open the [interactive ternary diagram](cli-calculations.md#read-a-ternary-diagram-in-3d-studio)
with `reshiki --open li-al-o/result.json`. Use **Compare…** to add a
stability report produced from that exact file.

| Option                         | Command        | Meaning                                                                                                                               |
| ------------------------------ | -------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `--formula FORMULA`            | crystal-search | Use element symbols and positive integer counts, e.g. `TiO2`. Each cell can have up to 256 atoms.                                     |
| `--formula-units N,...`        | crystal-search | With `--formula`, choose up to 16 distinct positive counts per cell. Default 1.                                                       |
| `--elements A,B[,C]`           | crystal-search | Choose two or three distinct element symbols for a sweep.                                                                             |
| `--max-atoms N`                | crystal-search | Set the atom limit to 2–12 for binary or 3–12 for ternary systems. Default 4.                                                         |
| `--model MODEL`                | crystal-search | Use `orb-v3-conservative-20-omat` (default), `mace-mp-0b3` on Apple Silicon or `pet-oam-l`.                                           |
| `--also-model MODEL`           | crystal-search | Give a different model its own search and relax its retained candidates again with `--model`.                                         |
| `--device DEVICE`              | crystal-search | Choose `auto` (default), `cpu` or `gpu` for the primary model. MACE requires Metal.                                                   |
| `--workers N`                  | crystal-search | Use 1 to 8 parallel relaxation workers. PET Metal defaults to a shared batch sized for the largest cell. Other backends default to 1. |
| `--population N`               | crystal-search | Candidates per generation, from 2 to 256. Default 12.                                                                                 |
| `--max-relaxations-per-size N` | crystal-search | Budget per exact composition and atom count, from 1 to 10000. Default 48. Failed proposals and relaxations count.                     |
| `--steps N`                    | crystal-search | Maximum steps per relaxation, from 1 to 2000. Default 300.                                                                            |
| `--seed N`                     | crystal-search | Unsigned 64-bit random seed. Default 42.                                                                                              |
| `--grow-to N`                  | crystal-search | Double the smallest cell per composition up to N atoms (maximum 256) and inherit structures. Enables --explore.                       |
| `--restack`                    | crystal-search | With `--grow-to`, try half-turns and translations of a repeat or join compatible smaller cells.                                       |
| `--budget N`                   | crystal-search | Adaptively share N attempts across cells after one initial population each. The per-size cap still applies.                           |
| `--live`                       | crystal-search | Write a separate `live.html` for each search to watch and replay its rankings.                                                        |
| `--space-groups`               | crystal-search | Sample space groups for some starting structures. Enables `--explore`. Relaxation is unconstrained.                                   |
| `--explore`                    | crystal-search | Mix additional lattice families with diverse parent selection. Incompatible with `--random-only`.                                     |
| `--random-only`                | crystal-search | Disable evolution and generate fresh random structures for all attempts.                                                              |
| `--out DIR`                    | crystal-search | Required. Choose a new directory for the search results.                                                                              |

Use `--grow-to 64` with `--formula LiAlO2` to try 4, 8, 16, 32 and 64 atoms.
Each stage introduces new structures and can perturb a supercell from a
previous stage. With `--restack`, the first generation at larger sizes
keeps independent starts and uses some of the same budget to try new
stacking arrangements. All three models support this option.

With `--space-groups`, the search tries symmetry-related sites and falls
back to generic packing. The `requested_space_group` field in `attempts.jsonl`
describes the starting structure only.

Using `--also-model` requires both selected models to be installed. Only
MACE requires Apple Silicon. Each model gets the full attempt budget.
The secondary search uses Orb on CPU, MACE on Metal or PET-OAM-L with
`auto` and increments the seed by one, wrapping at 64 bits. Each search
writes its own report, attempt log and optional replay in `primary/` or
`secondary/`. The primary model relaxes each retained secondary candidate
again before geometric deduplication. Only primary energies enter the
combined ranking and hull in `result.json`. Check `refinements.jsonl` for
the retained ID, duplicate or failure associated with each secondary ID.

`--live` writes `live.html` and `live.js` together. Move both
files together when sharing a replay. Keep `unconverged.extxyz` separate
from the ranked candidates. Its frame step is the attempt ID.

The search runs at most one worker per candidate in a generation, up to the
number of attempts left in the budget. To benchmark parallel Orb relaxations, use
`--device cpu` and compare worker counts with the same seed and budget.

The command prints a JSON summary and writes `result.json`. Each search writes
`attempts.jsonl` and candidate structures in extended XYZ format. Compare energy per
atom within one composition. For binary and ternary searches, the estimated convex hull
requires a converged reference for every pure element. It includes only the phases
found in this search. Model errors and missing phases can change the inferred
stability of a candidate.

## calc

```text
reshiki --cli calc [--task energy|gradient|hessian|orbitals] [--method gfn2|gfnff|gxtb]
    [--charge N] [--uhf N] [--conventions axtb|xtb-6.8]
    [--alpb NAME | --gbsa NAME] [--solvent-correction gfn2]
    [--etemp K] [--accuracy X] [--max-iter N] [--scf-retry K[:N]]... [--threads N]
    [--thermo-temperature K] [--gradient] [--wbo]
    [--cube DIR [--orbitals LIST] [--spacing BOHR] [--esp]] [--localize ibo] FILE.xyz
```

Runs one GFN2-xTB (default), GFN-FF or g-xTB 2.0.1 calculation through the
[isolated worker](xtb-worker.md) on the first frame of an XYZ file (1 to 10,000
atoms, Ångström). It has no MCP tool. `--task` is `energy` (default),
`gradient`, `hessian` (with vibrations and thermochemistry, at most 682 atoms)
or `orbitals` (every coefficient row and the basis; `--cube DIR` also writes
chosen orbitals as Gaussian cube files, `--esp` adds the density and its
electrostatic potential as `density.cube` and `esp.cube` on one grid, and
`--localize ibo` adds the localized orbitals and each occupied MO's share of
them); `--gradient` and `--wbo`
(bond orders) add to any task; `--energy` is accepted for compatibility.
`--scf-retry K[:N]` repeats to build an SCF retry ladder. g-xTB in solvent
needs `--solvent-correction gfn2`. GFN-FF takes no solvent, SCF settings,
orbitals or bond orders. Unsupported combinations exit 1 with the capability
message. The options and output are described in
[the worker's command line](xtb-worker.md#command-line).

The `--esp` potential is the solute's own, with no solvent reaction field.
With `--alpb` or `--gbsa`, GFN2-xTB's density is polarized by the solvent
through the SCF; g-xTB's is the gas-phase electronic structure, since only the
GFN2-xTB correction adds solvent to its energies. `esp.cube` is exact around
and inside the 0.0005 bohr^-3 density surface. Beyond that band it uses
interpolation at spacings up to 0.3 bohr. Coarser grids evaluate every node
directly. Check `esp_cube.fill` and `esp_cube.exact_nodes` in the JSON.
The potential runs on every
CPU unless `--threads` caps it, and the SCF keeps one thread by default. See
[the worker's command line](xtb-worker.md#command-line) for the grid and units.

It prints the worker's `Computed` JSON plus `engine`, with binary arrays as
`{"shape":[rows,columns],"values":[...]}`, and no experimental envelope. A gap
below 0.1 eV also writes a warning to stderr and leaves the exit status
unchanged. Use [`calculate`](#calculate) for a compact summary.

In a build without xTB, it writes `reshiki: xTB is not included in this build`
to stderr and exits 1.

## ts

```text
reshiki --cli ts [--reactant R.xyz] [--product P.xyz] [--form I-J]... [--break I-J]...
    [--method gfn2|gxtb|orbmol-v2] [--device auto|cpu|gpu] [--refine gxtb (--ts TS.xyz | --from DIR)]
    [--etemp K] [--max-iter N] [--scf-retry K[:N]]...
    [--charge N] [--uhf N] [--alpb NAME | --gbsa NAME] [--images N] [--workers N] [--remap-hydrogens]
    [--keep-endpoints] [--out-dir DIR] [--json FILE]
```

Search for a transition state with GFN2-xTB (default), g-xTB or OrbMol-v2.
The selected method computes the path, relaxed endpoints, saddle, Hessian,
frequencies and IRC. See the [worked HCN example](cli-calculations.md#find-a-transition-state)
and [worker reference](xtb-worker.md).

The xTB methods require the `xtb` feature and use axtb conventions.
Add `--alpb` or `--gbsa` for implicit solvent. OrbMol-v2 requires `mlip` or `xtb` and the
installed full FP32 weights. OrbMol searches run in the gas phase without
SCF options or orbital data. In an MLIP-only build, select
`--method orbmol-v2` explicitly.

Each endpoint uses the first plain XYZ frame with 2 to 682 atoms and
coordinates in ångströms. Two files must have the same element sequence.
Their atom order defines the map. `--remap-hydrogens` requires two XYZ files.
With one file, supply at least one bond change in the reactant-to-product
direction to construct the missing endpoint.

With one XYZ, the search first pulls distant forming pairs toward each other
(the `--break` pairs when starting from a product), then releases the restraints.
It uses the relaxed conformer as the barrier reference on that side if the original
bonds survive and the distant pairs move closer. `--keep-endpoints` skips this step.
An accepted fold appears on stderr and in the JSON `reactive_start` object, with
1-based `pairs`, parallel `before_angstrom` and `after_angstrom` arrays, and the
physical energy change `energy_change_kcal` in kcal/mol. Otherwise the field is `null`.

| Option              | Command | Meaning                                                                                                                          |
| ------------------- | ------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `--method METHOD`   | ts      | `gfn2` (default), `gxtb` or `orbmol-v2` for the full search and verification.                                                    |
| `--device DEVICE`   | ts      | OrbMol-v2 only. Select `auto` (default), `cpu` or `gpu`.                                                                         |
| `--refine gxtb`     | ts      | Start P-RFO from a supplied TS with a g-xTB Hessian; relax endpoints and rerun frequencies and IRC with g-xTB.                   |
| `--ts TS.xyz`       | ts      | TS geometry for `--refine gxtb`, with the usual endpoint files or one endpoint and bond changes.                                 |
| `--from DIR`        | ts      | Read `reactant.xyz`, `product.xyz`, `ts.xyz` and a verified GFN2-xTB `report.json` from a previous output directory.             |
| `--reactant R.xyz`  | ts      | Read the reactant XYZ.                                                                                                           |
| `--product P.xyz`   | ts      | Read the product XYZ.                                                                                                            |
| `--form I-J`        | ts      | Form a bond using 1-based atom numbers. Repeatable.                                                                              |
| `--break I-J`       | ts      | Break a bond using 1-based atom numbers. Repeatable.                                                                             |
| `--charge N`        | ts      | Molecular charge. Defaults to 0.                                                                                                 |
| `--uhf N`           | ts      | Unpaired electron count. The worker infers it from the valence electron count when omitted.                                      |
| `--alpb NAME`       | ts      | Run every step in ALPB solvent, as the app's Level block does. See [Solvent](#ts-solvent).                                       |
| `--gbsa NAME`       | ts      | Use GBSA for every step of an XYZ search. Omit `--alpb` when using this option.                                                  |
| `--etemp K`         | ts      | Initial electronic temperature in kelvin, finite and at least zero. Defaults to the selected method's temperature.               |
| `--max-iter N`      | ts      | Initial SCF iteration limit, a positive 32-bit unsigned integer. Defaults to the selected method's limit.                        |
| `--scf-retry K[:N]` | ts      | Replace automatic retries. Repeat in the desired order. The optional limit inherits the initial limit when omitted.              |
| `--images N`        | ts      | Use 5 to 24 NEB images, including the endpoints. Defaults to 15.                                                                 |
| `--workers N`       | ts      | Use 1 to 8 workers. Defaults to 1 for OrbMol or the smallest of 4, available CPUs and interior images for xTB.                   |
| `--remap-hydrogens` | ts      | Map heavy atoms by order and assign hydrogens by least motion. Print changed nearest heavy atoms on stderr.                      |
| `--keep-endpoints`  | ts      | Skip endpoint relaxation. A missing endpoint is still constructed. Incompatible with g-xTB and refinement.                       |
| `--out-dir DIR`     | ts      | Write the endpoints, available paths and `report.json`, plus `ts.xyz` and `ts.hess` if verified or `candidate.xyz` if available. |
| `--json FILE`       | ts      | Write the machine-readable report to a new file.                                                                                 |

When an SCF calculation fails, the worker retries it at 1000 K and then 3000 K
with a limit of 1000 iterations. Automatic retries respect higher explicit
initial temperatures and iteration limits. Explicit `--scf-retry` values
replace those retries and must be at least the explicit `--etemp`, if given.
Each evaluation starts with the initial settings. A successful retry supplies
that evaluation's energy and gradient at its retry temperature and the selected
xTB method.

For refinement, choose exactly one of `--ts` and `--from`, and omit `--method`,
`--keep-endpoints` and `--remap-hydrogens`. With `--from`, omit endpoint and bond
options. A verified source report supplies charge and unpaired electrons;
explicit `--charge` or `--uhf` must agree with it. Source atom order and the
exported coordinates must match the report. A present report with missing,
failed or mixed-method verification is rejected; use explicit `--ts` and
endpoint inputs to treat its geometry as a new seed.

<a id="ts-solvent"></a>
For an XYZ search, `--alpb NAME` and `--gbsa NAME` both accept water, methanol,
DMSO, chloroform, toluene, acetone, acetonitrile, THF and hexane, in any letter
case. Choose one model. A drawing opened with `ts --rsk` retains the app’s ALPB
level and accepts `--solvent NAME`. With g-xTB, which has no
solvation model of its own, the GFN2-xTB solvation energy is added, as in the
app. Every step uses the solvent: endpoint relaxation, the path, the saddle, both
frequency checks and the IRC. The table names the solvent after the method,
for example `Transition state · g-xTB · water · …`, and `settings.solvent` in the
JSON report records it (`null` in the gas phase). `irc-path.json` stores it too,
so `path-orbitals` computes the path's orbitals in the same solvent. On a
g-xTB path (`--method gxtb` or `--refine gxtb`), the solvent enters only through
the GFN2-xTB correction to the energies and gradients, so the g-xTB orbitals along
it are gas-phase. Refinement `--from` a solvated
GFN2-xTB directory keeps its solvent. A different solvent name or model is
an error. For example, a search using `--gbsa water` can be refined in the
same solvent by leaving both options out.

Older output directories have no `report.json`. For those directories only,
`--from` accepts their three XYZ files as geometry seeds, says so on stderr,
and uses explicit `--charge`/`--uhf` or their defaults. It assumes no previous
method, checks or barrier. The JSON `source_seed` records this distinction.
Source files are never replaced. Use a new output directory for the refinement.

Refinement always relaxes both endpoints with g-xTB and requires their
connectivity to preserve the supplied endpoint identities. Full g-xTB searches
make the same check before running NEB. Refinement uses a new g-xTB Hessian and
P-RFO saddle, then independently checks its spectrum and traces its IRC with
g-xTB. `path.xyz` contains a g-xTB R/TS/P profile for refinement; no NEB is run.
Single-point g-xTB energies at a GFN2 saddle never count as a g-xTB barrier.

The table on stdout gives energies in hartree, barriers in kcal/mol and
frequencies in cm⁻¹. The worker independently checks the frequencies at the
reported TS with the same atomic masses and cutoff of −50 cm⁻¹. Exit 0
requires a converged saddle refinement, exactly one imaginary mode in each
check, and IRC branches whose relaxed ends match the two endpoints. A failed
worker check or a count disagreement appears in the table and JSON report
and exits 1. Progress appears on stderr. Set `RESHIKI_TS_TRACE` to `1` or
lowercase `true` to enable detailed tracing. All other values disable it.
The NEB trace gives the peak energy across all images and the active climbing
image's energy (`pending` before climbing starts). Each P-RFO trial logs the
measured-to-predicted energy and squared-force ratios alongside the decision.
The trace also gives projected gradients, followed curvatures, mode overlaps,
trust radii and stopping reasons.

The JSON report has `status: "ok"` and `null` for `stage` and `image_index`
when verification succeeds. A failed run exits 1 and records `status: "failed"`,
`failure_reason`, and the stage (`input`, `worker`, `endpoint_build`,
`endpoints`, `interpolation`, `neb`, `saddle`, `frequencies`, or `irc`).
`image_index` is 1-based in band order including endpoints, or `null` if no
NEB image was identified. `endpoints_relaxed` contains two booleans in reactant,
product order. Each flag indicates whether the saved endpoint was relaxed.

With `--out-dir`, an interrupted search writes the available endpoints and
the last NEB band to `path.xyz` when available. Its `neb.iteration` is the
zero-based index of the saved band iteration, or `null` if NEB had no band.
`path_electronic_temperatures_k` follows the same image order as
`path_energies_eh`. Unavailable values are `null`. Images without a converged
energy have no energy in their XYZ comment. The `path.xyz` comment includes
`etemp=<value>K` when the image's electronic temperature is known.

`scf_retried_evaluations` maps stages to counts of completed evaluations that
used a retry rung. When retries are exhausted, the failure reason lists the
attempts. If endpoint, saddle, frequency or IRC evaluations used retry settings,
the report marks the barrier unverified, gives the reason in `barriers.reason`,
and withholds both numeric barriers. The candidate and its diagnostics remain
available.

An unverified candidate prints `Barrier unavailable`. Both numeric
`barriers` fields are `null` in JSON. Its structure is saved as `candidate.xyz`.
Its coordinates and energy are available under `structures.candidate` and
`energies.candidate`, with the corresponding `ts` fields set to `null`.
Use `candidate.hess` with `candidate.xyz` to retry the refinement in ORCA.
If refinement produces an unphysical geometry, the program skips frequency
analysis and saves the highest evaluated interior NEB image as `candidate.xyz`
when a band is available. The failed report's top-level `candidate` object
records its `kind` (`highest_neb_image`), 1-based `image`, `energy_eh`, atomic
`numbers`, and flattened Cartesian `positions_bohr`, including with `--json` alone.
The geometry check allows up to 100 kcal/mol above the evaluated band or,
for a supplied TS guess, 250 kcal/mol above the higher prepared endpoint.
If saddle refinement fails after NEB convergence, the search suggests
a larger `--images` value when the band can still be made finer. The suggestion
is part of the stderr diagnostic, `failure_reason`, and `barriers.reason`. A failed refinement
keeps the verified GFN2 result, its checks and barrier in `source_result` and
shows the retained result on stdout. Each result keeps its own method labels.

Refinement allows 10 kcal/mol of headroom by default. Library callers can set
`TsOptions::saddle_headroom_kcal`. The reference is the higher of the climbing
image and the midpoint accepted for a restart. A midpoint above the initial
ceiling is eligible when both images on its link have lower energies.
The restart shares the original accepted-step limit. Rejected trial checks,
force-only steps, stale-model refreshes and restart Hessians share a budget of
eight extra Hessian builds. The engine can also verify one final provisional
candidate. The JSON report records the
stopping reason in `saddle.reason` and optional SCF failures in
`saddle.diagnostics`.

`path.xyz` contains the final NEB band. When IRC connects, `irc.xyz` runs
from the reactant side through the TS to the product side. The two relaxed
ends are included when they fit within the 1,000-frame import limit. When refinement
is unconverged or the engine imaginary count differs from one, IRC is skipped.
For an unverified saddle, available branches are saved in `candidate-irc.xyz`.
The ORCA-format `ts.hess` or `candidate.hess` uses the worker's Cartesian Hessian
when available and the engine's Hessian otherwise.
The version 2 JSON report includes spectra, IRC branch labels and energies, convergence,
work counts and the hydrogen mapping review. `irc_error` and `worker_check_error`
record verification failures when present. For each of `irc.plus` and `irc.minus`,
`completed` records whether the downhill trace converged near a minimum
after leaving the saddle region. If endpoint relaxation fails, each finished
trace retains its diagnostics. Its `reached` field is null if relaxation failed,
and an untraced branch is null. The
`stop_reason` gives `converged`, `length cap`, `step budget`, or `step size exhausted`
if a downhill step could no longer be resolved. `steps` counts accepted steps,
`path_length_sqrt_amu_bohr` sums their mass-weighted arcs, and `gradient_calls`
counts all descent evaluations, including rejected trials. The run-wide
`evaluations` also includes endpoint relaxation and the other search stages.
The `methods` object names the method used for endpoint and TS energies,
barriers, saddle, spectra, Hessian, IRC, path and work. Energy and barrier
objects and each IRC branch also carry their method and units. `structures`
stores atom numbers and the R/TS/P coordinates in bohr for provenance checks;
`verified` reports the combined saddle, spectrum and connectivity checks.
Output files must be new. The JSON destination must differ from the output
directory and its structure, path, and Hessian files. `--json DIR/report.json` may name
the automatic report itself; it is written once.

<a id="irc-path-json"></a>
When an xTB search traces the IRC, `--out-dir` also writes `irc-path.json`, the input of
[path-orbitals](#path-orbitals). It is one JSON object, `schema_version` 1:

| Key                     | Meaning                                                                                                                                                                                                           |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `verified`              | The same combined check as `report.json`.                                                                                                                                                                         |
| `settings`              | The xTB settings the app stores with a path result: `method` (`gfn2_xtb` or `g_xtb`), `solvent` when set and `threads`.                                                                                           |
| `form`                  | 1-based atom pairs whose bonds form: the `--form` pairs, or, without `--form` and `--break`, the relaxed endpoints' bond changes.                                                                                 |
| `break`                 | 1-based atom pairs whose bonds break, chosen the same way.                                                                                                                                                        |
| `path`                  | The IRC as the app keeps it for its Path tab: ångström frames from the reactant side, hartree energies, arc lengths in √amu·bohr with the NEB band projected onto them, and the relaxed ends.                     |
| `positions_angstrom`    | The frames' positions at full precision, step-major. `path` stores its positions in the app's compact single-precision form; `path-orbitals` reads these instead, so it computes at the live search's geometries. |
| `relaxed_ends_angstrom` | The relaxed ends' positions at full precision, reactant end first, when the path has them.                                                                                                                        |

The path is built by the same code as the app's, so `path-orbitals` gives the
app's numbers. `irc.xyz` rounds coordinates and has no arc lengths, so it
cannot stand in for it.

The HCN examples use the [tutorial's H, C, N atom order](cli-calculations.md#find-a-transition-state).

```sh
reshiki --cli ts --reactant hcn.xyz --product hnc.xyz --out-dir results
reshiki --cli ts --reactant hcn.xyz --form 1-3 --break 1-2 --json ts.json
reshiki --cli ts --method orbmol-v2 --reactant hcn.xyz --product hnc.xyz --out-dir orbmol
reshiki --cli ts --method gxtb --reactant hcn.xyz --product hnc.xyz --out-dir gxtb
reshiki --cli ts --refine gxtb --from results --out-dir refined
reshiki --cli ts --refine gxtb --ts TS.xyz --reactant hcn.xyz --product hnc.xyz --out-dir refined
```

### Search a drawing

```text
reshiki --cli ts --rsk SCHEME.rsk [--arrow ID] (-o OUT.rsk | --force)
    [--accept-proposed] [--pin A:B]... [--keep-stereo-change] [--keep-full]
    [--method gfn2|gxtb|gfnff] [--solvent NAME|gas] [--unit kcal/mol|kJ/mol|eV]
```

Drawing mode requires xTB and runs one arrow using the desktop Calculate card's defaults. The
arrow must be forward, equilibrium or bent and have a valid reaction preview.
Omit `--arrow` when exactly one reaction step qualifies. Otherwise the command lists
the arrows with their stable IDs and reaction previews. Resting-state schemes
require the desktop app.

For a drawn A → [TS]‡ → B, either arrow ID selects one step when the bracket
encloses a partial bond and the composition and charge match both endpoints.
Some drawings record the same A and B on both arrows. When those arrows flank
the same marked molecule, ReShiki uses the recorded endpoints once. This also
works for an inversion without a partial bond. A barrier search still needs
a supported change in bonding. The search maps the atoms
of A to B and keeps the sketch and any original arrow assignments. The
bracket can carry a net charge such as `‡⁻`. Do not add it a second time
to formal charges that already give the same total. A partial charge mark
does not contribute to the total.

If Cl⁻ sits outside the row, attach the curved arrow to Cl⁻ at one end
and to the substrate at the other. When the inferred reactants are short
of chlorine, ReShiki can follow that link to include the ion. Assigning
the reactants explicitly also works.

Use `--pin A:B` for each reactant/product atom pair to fix, using drawing atom
IDs. `--accept-proposed` confirms an ambiguous mapping or a drawn endpoint
marked as a transition state. If Calculate switches to endpoint energy because
the automatic map cannot support a barrier, the command warns and runs the
endpoint jobs. If an endpoint optimization changes stereochemistry, its result
is discarded unless `--keep-stereo-change` is set.
The command prints review warnings and calculation diagnostics on stderr.

The saved level supplies the method and solvent, with GFN2-xTB in the gas
phase as the default. `--method` and `--solvent` save overrides to the drawing.
Use `--solvent gas` to clear the saved solvent. A barrier requires GFN2-xTB or
g-xTB. `--unit` applies to the summary and any refreshed reaction profiles.
The default is kcal/mol.

Use `-o OUT.rsk` for a new file. An existing output requires `--force`.
With only `--force`, the command saves in place. The drawing is saved once after
calculation, including available path orbitals. New calculation results use
the desktop's light save format unless `--keep-full` is set. Discovered-route
segments use the desktop's light format.

Exit 0 means the search verified a transition state or a discovered route.
Exit 1 includes unverified searches, endpoint-only calculations and failures.
An unverified search can still be saved along with independently optimized
endpoints. Exit 2 means a usage, arrow selection or review error. If nothing
was stored, the destination is left untouched.

### Animate a saved path

```text
reshiki --cli ts --from DIR|FILE.rsk --animate FILE.mp4 [--result N]
    [--orbital NAME]... [--localized NAME]... [--iso VALUE]
    [--size WIDTHxHEIGHT] [--camera W,X,Y,Z|fit-reacting-atoms] [--background white]
    [--fps N] [--duration SECONDS] [--ts-hold SECONDS] [--posters DIR]
```

Use a search directory with `report.json` and `irc-path.json`, or a drawing
saved with `--keep-full` that contains a traced path. If a drawing contains
several paths, pass the zero-based calculation index with `--result`. The
command writes a new H.264 movie and reports progress on standard error.
Existing movie and poster files are protected.

```sh
reshiki --cli ts --from results --animate path.mp4 --orbital HOMO-1 --orbital HOMO --posters stills
reshiki --cli ts --from results --animate ibo-path.mp4 --localized 1 --localized 2 --localized 3
```

Without orbital options the movie shows the moving structure. Choose up to
four panels by repeating `--orbital` or `--localized` in display order. A
frontier name selects the orbital at the saddle. A localized rank starts at
one in the `ibos.tracks` list from [path-orbitals](#path-orbitals). Check
the labels and populations for the reaction before choosing ranks. All
panels use the same `--iso` value (default 0.05) and camera. The marker
follows the energy profile in kcal/mol relative to the optimized reactant.

| Option                | Command | Meaning                                                                           |
| --------------------- | ------- | --------------------------------------------------------------------------------- |
| `--from PATH`         | ts      | Read a saved drawing or a search directory.                                       |
| `--animate FILE.mp4`  | ts      | Write the path as an H.264 video.                                                 |
| `--result N`          | ts      | Choose the calculation at index N in the drawing.                                 |
| `--orbital NAME`      | ts      | Follow a TS orbital or a named canonical track.                                   |
| `--localized NAME`    | ts      | Follow a localized track by label or one-based rank.                              |
| `--iso VALUE`         | ts      | Draw all surfaces at this isovalue.                                               |
| `--size WIDTHxHEIGHT` | ts      | Set even landscape dimensions, 320x180 to 3840x2160. Defaults to 1920x1080.       |
| `--camera VIEW`       | ts      | Supply a quaternion in W,X,Y,Z order or use the default `fit-reacting-atoms`.     |
| `--background white`  | ts      | Use white paper. H.264 has no alpha channel.                                      |
| `--fps N`             | ts      | Use 1 to 60 frames per second. Defaults to 30.                                    |
| `--duration SECONDS`  | ts      | Set the total running time, including the pause. Defaults to 6 seconds, up to 60. |
| `--ts-hold SECONDS`   | ts      | Pause at the saddle for 0.6 seconds by default. Leave time for both endpoints.    |
| `--posters DIR`       | ts      | Also write `R.png`, `TS.png` and `P.png` in this folder.                          |

## scheme

```text
reshiki --cli scheme INPUT.rsk -o OUT.rsk [--arrows IDS] [--force]
    [--energies-only] [--accept-proposed] [--free-energy] [--images N] [--threads N]
    [--method gfn2|gxtb|gfnff] [--solvent NAME|gas] [--unit kcal/mol|kJ/mol|eV]
```

Calculate consecutive reaction steps in a drawing with xTB. To start with
the endpoint energies, run
`reshiki --cli scheme chain.rsk -o profile.rsk --energies-only`.
Open `profile.rsk` in ReShiki to inspect the linked profile. Use [reactions](#reactions)
to look up the recorded arrow IDs before selecting part of a longer scheme.

| Option              | Command | Effect                                                                                                                         |
| ------------------- | ------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `-o OUT.rsk`        | scheme  | Save an editable drawing with the results and energy profile.                                                                  |
| `--force`           | scheme  | Allow an existing output file to be replaced.                                                                                  |
| `--arrows IDS`      | scheme  | Comma-separated positive drawing IDs, each used once. The default includes all reaction arrows.                                |
| `--energies-only`   | scheme  | Calculate the endpoints and skip the barrier searches.                                                                         |
| `--accept-proposed` | scheme  | Accept proposed atom maps and allow a species marked as a transition state to be used as an endpoint. Check the drawing first. |
| `--free-energy`     | scheme  | Request thermal corrections and Gibbs free energies.                                                                           |
| `--images N`        | scheme  | Set the number of points in each barrier search. The default is 15. Omit this with `--energies-only`.                          |
| `--threads N`       | scheme  | Use 1 to 64 worker threads. The default is 1.                                                                                  |
| `--method METHOD`   | scheme  | Override the drawing's method with `gfn2`, `gxtb` or `gfnff`.                                                                  |
| `--solvent NAME`    | scheme  | Choose an ALPB solvent by name, or use `gas` for the gas phase.                                                                |
| `--unit UNIT`       | scheme  | Use `kcal/mol`, `kJ/mol` or `eV` in the profile and summary.                                                                   |

The command prints progress to standard error and one JSON summary to standard
output. If a barrier search fails, the profile keeps the available energies,
the summary says why the step is incomplete and the command exits 1. Check
`complete` and the step records before using a result. A reaction with two
reactants and two products uses an encounter complex for the search and
measures the barrier from the separated reactants.

## path-orbitals

```text
reshiki --cli path-orbitals --from DIR|FILE.rsk [--result N] [--place-arrows OUT.rsk]
    [--json FILE] [--svg FILE] [--png FILE] [--diagram energy|symmetry|wh] [--light] [--coefficients]
```

Compute the canonical and localized orbitals shown in the app’s Path tab.
Use an xTB build with either a drawing containing a saved search or a
`ts --out-dir` containing [`irc-path.json`](#irc-path-json). Save the full
results when running `ts --rsk` to keep the path geometries.

```sh
reshiki --cli path-orbitals --from search.rsk --json tracks.json --place-arrows mechanism.rsk
```

The new drawing keeps its saved view and gains editable curved arrows for
electron pairs and fishhooks for single electrons. The command maps the
localized tracks back to the drawn reactants, reports any skipped arrows
and fails if none can be placed. It never replaces an existing output.
The read-only [`path_orbitals` tool](agent-api.md#tools) returns
the same report for a session document or shared live tab.

It runs at the path's own level: the method, solvent, charge and unpaired electrons
of the `ts` run. An `irc-path.json` from an earlier version has no
`solvent` key, so its orbitals are gas-phase even when `report.json` names a
solvent; rerun `ts` to fix it. There is no `--method` or `--alpb`, because the app never shows a
path's orbitals at another level. Rerun `ts` for another level, for example
`ts --refine gxtb --from DIR`.

| Option                   | Command       | Meaning                                                                                                                                                                                            |
| ------------------------ | ------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--from PATH`            | path-orbitals | A saved drawing or the directory produced by `ts --out-dir`.                                                                                                                                       |
| `--result N`             | path-orbitals | Zero-based index among all saved calculations. Required for a drawing with more than one saved path.                                                                                               |
| `--place-arrows OUT.rsk` | path-orbitals | Save editable electron-flow arrows in a new drawing. Requires a drawing as input.                                                                                                                  |
| `--json FILE`            | path-orbitals | Write the report below to a new file.                                                                                                                                                              |
| `--svg FILE`             | path-orbitals | Write the figure the Path tab exports for the view, the one "Place in drawing" adds, to a new file.                                                                                                |
| `--png FILE`             | path-orbitals | Write the same orbital diagram as a PNG. You can request JSON, SVG and PNG together.                                                                                                               |
| `--diagram VIEW`         | path-orbitals | `energy` (lines by energy and filling), `symmetry` (S/A mirror labels) or `wh` (Woodward–Hoffmann correlation diagram).                                                                            |
| `--light`                | path-orbitals | Promote one electron from HOMO to LUMO in the `wh` view, as the tab's light switch does: the verdict, figure, correlation levels and track summaries. Other views ignore it with a note on stderr. |
| `--coefficients`         | path-orbitals | Add each frame's AO basis and the phase-aligned MO and IBO coefficients to `--json`.                                                                                                               |

Without `--diagram`, a path with mirror planes through its forming bonds at the
saddle opens on `wh`, and any other path on `energy`; `symmetry.reason` says why
there are no labels. `--diagram wh` on such a path also shows `energy`, with a note
on stderr, so `--light` is then ignored.

The SVG is what the Path tab's Export writes from a new document, so it matches
the app's export when both use the same appearance:

- the drawing style: the CLI always uses the default style (JACS / ACS), while the
  app uses the open document's style;
- Settings › Export at their defaults: outlined text (`svg-office`), the canvas
  background, the editable drawing included, 1200 dpi.

Neither file holds the path result, so the figure in it links to no result.
`--json` and `--svg` must name different new files; both are checked before
any computation.

The stdout summary names the view, the verdict, the five top-ranked
tracks, the first five circled crossings and the localized orbitals the Path tab
lists (up to five that move at least 0.1 e). Progress goes to
stderr. A path whose `ts` checks failed gets a warning on stderr.

The JSON object (`schema_version` 1) has these keys:

| Key         | Meaning                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `view`      | The view reported: `energy`, `symmetry` or `wh`. `light` repeats `--light`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `path`      | `samples`, `ts_sample` (0-based), `ends` (`R`, `P` or `End`), `coordinate_units`, `span`, `atoms`, 1-based `forming` and `breaking` pairs, and `unrestricted`.                                                                                                                                                                                                                                                                                                                                                                                                 |
| `frames`    | One entry per sampled frame: `sample`, `path_index` (frame of the IRC), `coordinate`, `energy_hartree`, 0-based `homo` and `lumo`, and `channels` with each spin's `energies_ev` and `occupations` in energy order.                                                                                                                                                                                                                                                                                                                                            |
| `tracks`    | Each orbital followed by overlap: `id`, `channel`, `name`, `summary` (the tab's line), `rank` (1 is the largest energy span × reacting-atom share, `score_hartree`), `levels` (0-based energy rank per frame), `energies_ev`, `occupations`, `overlaps` (\|⟨ψ(k−1)\|ψ(k)⟩\|), characters, and `labels` per frame in the labelled views.                                                                                                                                                                                                                        |
| `crossings` | Each encounter: `tracks`, `sample`, `path_index`, `coordinate`, `kind` (`avoided_candidate`, `unresolved_exchange` or `degenerate`), `gap_ev`, `circled` (drawn in this view) and `text`.                                                                                                                                                                                                                                                                                                                                                                      |
| `symmetry`  | `status` (`labelled`; `unavailable`, with the `reason`; or `not_requested` for `--diagram energy`), `mirrors`, `legend`, `note`, `crossings` (the rings the Symmetry view draws: filled–empty crossings of different symmetry, with the two `samples` they lie between, `coordinate`, `energy_ev` and `resolved`, false where the path is too coarse to place it), and in the `wh` view `correlation`: the `verdict` (`allowed`, `forbidden` or `unknown`), its `text`, `columns`, the `samples` read, and `levels` with their energies, labels and electrons. |
| `ibos`      | `status`, `warning`, `listed` (how many the tab lists), and the localized `tracks` ranked by the electrons they move: `label` ("π C1=C2 → σ C1–C6 · 0.95 e", atoms named by element and XYZ number), `transferred_electrons`, `population_change` per frame (the tab's sparkline), `populations` per frame and atom, the candidate curly `arrow`, and each change of character.                                                                                                                                                                                |

Each frame also has `ibo_weights`, the makeup of every occupied canonical
track there from the localized orbitals. With `status` `complete`, `rows` has
one entry per occupied track (one per occupied spin for open shells that share
spatial orbitals): `track` (the `tracks` id), `spin`, `weights` (squared
overlaps keyed by the localized track's `rank`, those below 0.001 left out)
and `sum` over all of them. The sum is reported as is: the localized orbitals
span the occupied space at that frame, so a row sums to 1 unless tracking mixed
occupied and virtual parts into that level, which lowers it. A level that
simply swaps across the Fermi level joins or leaves `rows`. `status` is
`not_run` when the path was never localized, and `unavailable` when
localization failed or the path keeps no coefficients (a light save).

With `--coefficients`, each frame also has `basis` and `coefficients` (track id to
its AO row), and each localized track its rows per frame.

```sh
reshiki --cli ts --reactant butadiene-ethylene.xyz --form 1-6 --form 4-5 --out-dir da
reshiki --cli path-orbitals --from da --json orbitals.json --svg wh.svg --png wh.png
reshiki --cli path-orbitals --from da --diagram energy --svg energy.svg
```

## help

```text
reshiki --cli help [--json] [COMMAND]
```

Prints the overview, or one command's help. `--help` and `-h` work in place of
`help`. With `--json`, it prints the same catalog as one JSON line:

- `commands` lists each command's `name`, `summary`, `usage`, `operand` and
  `options`. Each option has its `flag`, `value`, `default` and `help`. `sets`
  names the MCP tool argument it sets, such as `render.max_width`, and
  `equivalent` names an MCP argument the command line handles itself, such as
  `file_save.overwrite` for `--force`.
- `options_rule`, `output`, `exit_codes` and `environment` state the rules on
  this page.

`reshiki --cli` without a command prints the overview to stderr and exits 2.

## Output and messages

Standard output carries only the result: a file, a text report, one JSON line,
or one receipt line with `--receipt`. With `-o OUTPUT` and no `--receipt` it
usually stays empty. `render-orbital` prints the orbital details.
`conformers` and `ts --rsk` print text summaries.
Every JSON line has `"experimental": true` and an `api` object with
`operation_api` and `stability`, except the raw schema from `schema proposal`,
the worker calculation result from `calc` and the orbital details from
`render-orbital`.

Messages go to standard error, one per line:

| Prefix                   | Meaning                                                                                                                                            |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `reshiki: warning: `     | A warning. The command still succeeds.                                                                                                             |
| `reshiki: error[code]: ` | The operation failed. `code` is the operation's [error code](agent-api.md#error-codes), such as `failed`, `invalid_arguments` or `budget`. Exit 1. |
| `reshiki: error: `       | The input or output could not be read or written. Exit 1.                                                                                          |
| `reshiki: `              | A usage error (exit 2), or standard output could not be written (`reshiki: could not write output: …`, exit 1).                                    |

## Exit status

| Exit | Meaning                                                                                                                                            |
| ---- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| 0    | Success                                                                                                                                            |
| 1    | The operation failed, the input could not be read, the output could not be written (or exists, without `--force`), or standard output closed early |
| 2    | A usage error, including an invalid `RESHIKI_AGENT_HEAP_MB` or an existing conformer output without `--force`.                                     |
| 75   | The memory ceiling was reached. Standard error has a `RESHIKI_HEAP_LIMIT <budget> <used> <requested>` line.                                        |

## Memory ceiling

`RESHIKI_AGENT_HEAP_MB` sets the Rust heap ceiling to a whole number of MiB
from 256 to 16384. The usual default is 2048 MiB. For `simulate` or
`crystal-search` with PET-OAM-L, the CLI uses half the available memory,
bounded to 2048–8192 MiB. If the system cannot report available memory,
the default remains 2048 MiB. This ceiling does not preallocate memory.
An explicit value always wins. The MCP default remains 2048 MiB.

An invalid value exits 2 with
`reshiki: RESHIKI_AGENT_HEAP_MB must be a whole number of MiB from 256 to 16384`.
For example, this command allows a large conversion to use up to 4 GiB.

```sh
RESHIKI_AGENT_HEAP_MB=4096 reshiki --cli convert large.cdxml -o large.pdf
```

In PowerShell, set `$env:RESHIKI_AGENT_HEAP_MB = 4096` first. The same
variable applies to the MCP server; set it in the client's server settings
([Connect AI agents](https://reshiki.com/guide/agents/#exit-codes)).

## Windows

Windows release builds have no console. Their output and error messages appear
only when you pipe or redirect them. In PowerShell, run the executable with `&`
and end the command with `2>&1 | Write-Output`. Piping also makes PowerShell
wait for the command, and `$LASTEXITCODE` then holds its exit status:

```powershell
& "$env:LOCALAPPDATA\Programs\ReShiki\reshiki.exe" --cli info 2>&1 | Write-Output
$LASTEXITCODE
```

To keep the output in files, redirect it instead:

```powershell
& "$env:LOCALAPPDATA\Programs\ReShiki\reshiki.exe" --cli convert --smiles CCO -o ethanol.mol 2> errors.txt
```

[Windows](windows.md) has more about the release build's console.
