# Command line

## Overview

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli <command> [options]

Commands:
  convert         Convert a structure or drawing to another file format
  render          Render a preview image of a structure or drawing
  render-orbital  Render a molecular orbital surface to SVG or PNG
  compose         Lay out an assistant Proposal (JSON) and write it as a file
  analyze         Print molecular properties as one JSON line
  reactions       Export recorded reaction steps and source references as JSON
  predict-nmr     Print predicted NMR shifts as one JSON line
  calculate       Print a compact xTB calculation summary as one JSON line
  conformers      Search for conformers and write a ranked XYZ ensemble
  read-output     Print quantum chemistry job summaries and calculated values as one JSON line
  export-input    Write a quantum-chemistry input from an XYZ structure
  name            Print the systematic name of a structure
  download-model  Download and verify PET-OAM-L weights from Hugging Face
  simulate        Run molecular or periodic simulations with an ML potential, Polymer FF or xTB
  crystal-search  Search for low-energy crystals at fixed, binary or ternary compositions
  calc            Print an xTB calculation as one JSON line
  ts              Search for a transition state with xTB or OrbMol-v2, or refine with g-xTB
  scheme          Calculate a reaction scheme and place its energy profile in a drawing
  path-orbitals   Compute the orbitals along a ts path, as the app's Path tab shows them
  pieces          Check or render equipment piece files
  info            Print versions, limits and formats as one JSON line
  tools           Print the agent tool catalog as one JSON line
  schema          Print a JSON Schema for a proposal or mechanism drawing
  skill           Write an Agent Skill folder that teaches AI agents to use ReShiki
  help            Show this help, or a command's help: reshiki --cli help <command>

Repeatable options are --scf-retry (calc and ts) and --form and --break (ts). -- ends the options.

Examples:
  reshiki --cli convert --smiles 'CCO' -o ethanol.mol
  reshiki --cli convert scheme.rsk -o figure.pdf
  reshiki --cli render scheme.rsk -o preview.png
  reshiki --cli analyze --smiles 'c1ccccc1O'
  reshiki --cli predict-nmr --smiles 'CCOC(C)=O' --nucleus 13C
  reshiki --cli name --smiles 'CC(=O)O'
  reshiki --cli compose proposal.json -o scheme.svg

Output:
  stdout carries only the result: a file, a text report, one JSON line, or one receipt
  line with --receipt. With -o FILE and no --receipt it usually stays empty.
  conformers and ts --rsk print text summaries. render-orbital and scheme print one JSON line.
  Warnings and errors go to stderr.

Exit status:
  0   success
  1   the operation failed, or reading the input or writing the output failed
  2   usage error
  75  the memory ceiling was reached (see RESHIKI_AGENT_HEAP_MB)

Environment:
  RESHIKI_AGENT_HEAP_MB  memory ceiling in MiB, 256-16384
                         (default 2048); an invalid value exits 2
  PET defaults to half the available memory, bounded to 2048-8192 MiB.

Files named on the command line are read and written with your own
permissions. On Windows, release builds cannot write to a console window:
redirect the output, for example `reshiki --cli info > info.json`.

Documentation: https://reshiki.com/guide/agents/
```

## reshiki --cli convert

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli convert (INPUT | - | --smiles TEXT) [--from FORMAT] [--to FORMAT]
                             [-o OUTPUT|-] [--svg-text MODE] [--pages]
                             [--no-editable-drawing] [--force] [--receipt]
                             [--nucleus NUCLEUS --labels FORMAT [--decimals N]]

Converts a structure or drawing, making the file as the app's Export does.

Input, exactly one of:
  INPUT          A file. Without --from, its extension picks the format:
                 .rsk, .reshiki and .moruno are ReShiki drawings; .mol, .rxn,
                 .rsmi, .smarts, .cdxml, .cdx, .cds and .inchi are read as such. Crystal files
                 (.cif, .pdb, .ent, .vasp, .poscar, .contcar, .xyz, .extxyz,
                 or POSCAR/CONTCAR names without a molecular extension)
                 are not supported by convert, including with --from auto.
                 PNG, SVG and PDF pictures open the ReShiki drawing inside.
                 Other names are read as SMILES.
  -              Standard input; needs --from.
  --smiles TEXT  SMILES text; cannot be combined with --from.

Options:
  --from FORMAT  The input format: auto, smiles, smarts, mol, rxn, rsmi, inchi, cdxml, cdx, reshiki, rsk, name.
                 rsk is another name for reshiki. name reads a chemical
                 name, parsed offline:
                 echo caffeine | reshiki --cli convert - --from name --to smiles
  --to FORMAT    The output format: svg, pdf, png, cdxml, cdx, mol, rxn, smiles, smarts, rsmi, inchi, rsk.
                 rsmi is reaction SMILES; rxn and rsmi need a reaction.
                 Without --to, the extension of OUTPUT picks it (.smi is smiles).
  -o OUTPUT      Write the file to OUTPUT. Without -o, or with -o -, the file
                 goes to stdout and needs --to; pdf, png and cdx are never
                 written to a terminal.
  --pages        Export every publication page as one PDF (pdf only).
  --svg-text MODE
                 Draw svg text as outlines (outline, the default), the same
                 in every viewer, or keep it as text (live).
  --no-editable-drawing
                 Omit the editable drawing from PNG, SVG and single-figure PDF.
                 Use this for journal submissions. --pages always omits it.
  --force        Replace OUTPUT if it exists; otherwise that is an error.
  --receipt      With -o OUTPUT, print one JSON line to stdout:
                 {"receipt": {"format", "byte_len", "detail"}, "api": {…}}.
  --nucleus NUCLEUS --labels FORMAT
                 Predict 1H or 13C shifts as predict-nmr does and write
                 them as atom numbers, replacing any on those atoms.
                 Choose value (1.28), numbers (#3), ppm (1.28 ppm)
                 or both (#3 · 1.28 ppm). Only for svg, png, pdf, cdxml, cdx.
                 Cite predict-nmr's credit with published values.
  --decimals N   With --labels, the ppm decimal places, 0 to 4: by default
                 2 for 1H (7.26 ppm) and 1 for 13C (128.4 ppm).

Inputs are at most 16777216 bytes (16777218 for cdx), so a ReShiki drawing with
large embedded pictures that the app opens can be too large here. Use rsk
to keep an editable native drawing. EMF output is unavailable.

Export details, such as PNG size and dpi, are printed to stderr as a
`reshiki: warning:` line; this does not mean the command failed.
```

## reshiki --cli render

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli render (INPUT | - | --smiles TEXT) [--from FORMAT] [--to FORMAT]
                            [-o OUTPUT|-] [--svg-text MODE] [--width N]
                            [--height N] [--no-editable-drawing] [--force]

Renders the preview the assistant looks at: png on white, scaled to fit
--width × --height, or svg with a transparent surround. For figures to
publish, use convert. The input is read as for convert
(reshiki --cli help convert).

Options:
  --to FORMAT  The image format: png, svg.
               Without --to, the extension of OUTPUT picks it.
  -o OUTPUT    Write the image to OUTPUT. Without -o, or with -o -, it goes
               to stdout and needs --to; png is never written to a terminal.
  --svg-text MODE
               Draw svg text as outlines (outline, the default), the same
               in every viewer, or keep it as text (live).
  --no-editable-drawing
               Omit the editable drawing from PNG and SVG previews.
  --width N    The widest a png may be, in pixels (default 1600).
  --height N   The tallest a png may be, in pixels (default 1000).
               Each is 1 to 8192, and a png has at most 16000000 pixels.
  --force      Replace OUTPUT if it exists; otherwise that is an error.
```

## reshiki --cli render-orbital

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli render-orbital FILE -o OUT.svg|OUT.png [--force]
    [--orbital NAME] [--spin alpha|beta] [--iso X] [--result N]
    [--rotation W,X,Y,Z] [--theme light|dark] [--background #rrggbb] [--size PX]
    [--method gfn2|gxtb] [--charge N] [--uhf N] [--alpb NAME]

Draw one orbital from a single-geometry .rsk result or calculate the first
frame of an XYZ file with xTB. The calculation options --method, --charge,
--uhf and --alpb apply only to XYZ input. When a saved xTB result has no
coefficient rows, xTB recomputes them. Stored rows render in any build.

After writing the image, print one JSON line with file, orbital, spin,
energy_ev, iso and recomputed.

Options:
  -o OUT               Write to a .svg or .png file (required).
  --force              Replace the output file if it exists.
  --orbital NAME       HOMO (default), LUMO, HOMO-n, LUMO+n or a 1-based MO number.
  --spin SPIN          For an open shell, select alpha (default) or beta.
  --iso X              Surface isovalue from 0.005 to 0.2 (default 0.05).
  --result N           Zero-based result index in a .rsk (default first result with orbital coefficients).
  --rotation W,X,Y,Z   Nonzero view quaternion, normalized before drawing (default identity).
  --theme THEME        Use light (default) or dark drawing colors.
  --background #rrggbb Paint a background color (default transparent).
  --size PX            PNG edge length, 1 to 4096 pixels (default 1200).
  --method METHOD      For XYZ input, use gfn2 (default) or gxtb.
  --charge N           Set the molecular charge (default 0).
  --uhf N              Set unpaired electrons (default from valence count).
  --alpb NAME          Use the ALPB solvent model.
```

## reshiki --cli compose

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli compose (PROPOSAL | -) [--to FORMAT] [-o OUTPUT|-] [--pages]
                             [--svg-text MODE] [--no-editable-drawing] [--force] [--receipt]

Lays out a Proposal as ReShiki's assistant composes its drafts, in the
default style, then writes the drawing as convert does.

PROPOSAL is a JSON file, or - for standard input, of at most 16777216 bytes;
its replace_ids must be empty. The Proposal schema and an example are at
https://reshiki.com/developer/agent-reference/#proposal
Run `reshiki --cli schema proposal` for the schema.

Options:
  --to FORMAT  The output format: svg, pdf, png, cdxml, cdx, mol, rxn, smiles, smarts, rsmi, inchi, rsk.
               Without --to, the extension of OUTPUT picks it (.smi is smiles).
  -o OUTPUT    Write the file to OUTPUT. Without -o, or with -o -, the file
               goes to stdout and needs --to; pdf, png and cdx are never
               written to a terminal.
  --pages      Export every publication page as one PDF (pdf only).
  --svg-text MODE
               Draw svg text as outlines (outline, the default), the same
               in every viewer, or keep it as text (live).
  --no-editable-drawing
               Omit the drawing from PNG, SVG and single-figure PDF.
  --force      Replace OUTPUT if it exists; otherwise that is an error.
  --receipt    With -o OUTPUT, print one receipt JSON line to stdout, as
               convert does.

Use rsk for a native drawing with editable arrows, marks and brackets.

Export details, such as PNG size and dpi, are printed to stderr as a
`reshiki: warning:` line; this does not mean the command failed.
```

## reshiki --cli analyze

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli analyze (INPUT | - | --smiles TEXT) [--from FORMAT]

Prints the molecular properties of a structure or drawing as one JSON line:
SMILES, formula, mass, exact mass, logP, TPSA, hydrogen-bond donors and
acceptors, rings, unpaired electrons, InChI and InChIKey, under
value.analysis. The input is read as for convert (reshiki --cli help convert).
```

## reshiki --cli reactions

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli reactions FILE [-o FILE.json] [--force]

Export the reaction steps recorded in a drawing. The version 1 JSON includes
participants, coefficients, conditions, source references and links between steps.
Check summary.incomplete for partial records or arrows with no assigned roles.
ReShiki never infers roles from positions here.

Write one JSON line to standard output or use -o FILE.json. Add --force to
replace an existing JSON file. The input drawing stays unchanged.
```

## reshiki --cli predict-nmr

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli predict-nmr (INPUT | - | --smiles TEXT) [--from FORMAT] --nucleus NUCLEUS

Predicts 1H or 13C NMR chemical shifts offline, as the app's Predict NMR
does, and prints them as one JSON line. The input is read as for convert
(reshiki --cli help convert) and must be exactly one molecule.

Options:
  --nucleus NUCLEUS  1H or 13C. Required.

value.rows has one row per site, in drawing order. atom is the drawing's
atom ID: for SMILES, the atom's position counting from 1 after explicit H
are removed as RDKit does, which is RDKit MolFromSmiles index atom - 1;
for a MOL file, its position in the atom block, counting from 1. A 1H row
names the heavy atom that carries the H. ppm, shell, references, sd, min
and max are null for a site without reference data, and note says why.
value also carries the method, data version, conditions, limitations and
credit; cite credit with published values.

A molecule with no sites for the nucleus, or with metals, charges,
radicals or isotope labels, is an error.
```

## reshiki --cli calculate

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli calculate [--task energy|optimize|frequencies|opt+freq]
    [--method gfn2|gxtb|gfnff] [--charge N] [--uhf N] [--solvent NAME]
    [--conventions axtb|xtb-6.8] [--etemp K] [--accuracy X] [--max-iter N]
    [--threads N] [--convergence normal|tight] [--fix N,N,...] FILE.xyz

Runs the calculate tool and prints its labelled result as one JSON line.
Only available in builds with xTB. Reads at most 16777216 bytes and 10000 atoms.
Frequencies allow at most 682 atoms. The calculation deadline is 30 minutes.

Options:
  --task TASK                Calculate energy (default), optimize, frequencies or opt+freq.
  --method METHOD            Use gfn2 (default), gxtb or gfnff.
  --charge N                 Set the molecular charge (default 0).
  --uhf N                    Set unpaired electrons (default 0).
  --solvent NAME             Use the named ALPB solvent.
  --conventions MODE         Use axtb (default) or xtb-6.8 conventions.
  --etemp K                  Set the electronic temperature in kelvin.
  --accuracy X               Set a positive SCF accuracy multiplier.
  --max-iter N               Set a positive SCF iteration limit.
  --threads N                Use 1 to 64 worker threads (default available CPUs, at most 8).
  --convergence LEVEL        Optimization convergence: normal (default) or tight.
  --fix N,N,...              Fix unique XYZ atom numbers during optimization, counting from 1.
```

## reshiki --cli conformers

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli conformers (INPUT | - | --smiles S) [--from FORMAT] [--object ID]
    [--minimizer mmff94s|mmff94|uff|gfnff|gfn2] [--method gfn2|gxtb|gfnff]
    [--alpb NAME | --gbsa NAME] [--charge N] [--uhf N]
    [--starts N] [--window KCAL] [--representatives N] [--diversity fine|normal|coarse] [--per-cluster 1|3]
    [--keep N] [--seed N] [--threads N] -o OUT.xyz [--json REPORT.json] [--force]

Search one molecule with the same defaults as Calculate → Conformers.
Only available in builds with xTB. The search needs bonds and does not accept XYZ input.
Read standard input with - and --from FORMAT, as for convert.
The default is gas phase. GFN-FF requires closed shells and runs in the gas phase.
XYZ and JSON contain the same ranked conformers, lowest energy first.
A short summary goes to stdout and notes go to stderr.
The default ETKDG base seed is 5395275.

Options:
  --smiles S             Read SMILES text instead of a structure file or standard input.
  --from FORMAT          Choose the input format.
  --object ID            Select one molecule by atom or molecule group ID.
  --minimizer METHOD     Minimize starts with mmff94s (default), mmff94, uff, gfnff or gfn2.
  --method METHOD        Re-rank with gfn2 (default), gxtb or gfnff. An xTB minimizer sets the method for the whole search.
  --alpb NAME            Use the ALPB solvent model.
  --gbsa NAME            Use the GBSA solvent model.
  --charge N             Override the drawn molecular charge.
  --uhf N                Override the drawn number of unpaired electrons.
  --starts N             Generate 1 to 300 starts (default 100).
  --window KCAL          Keep starts within 0.1 to 100 kcal/mol of the lowest minimized start (default 15).
  --representatives N    Re-rank up to this many representatives (1 to 60, default 20).
  --diversity LEVEL      Set the clustering threshold to fine, normal (default) or coarse.
  --per-cluster N        Re-rank the lowest 1 (default) or 3 starts from each cluster.
  --keep N               Write up to N of the lowest ranked conformers (default 20).
  --seed N               Set the nonnegative ETKDG base seed. The default is the desktop card's fixed seed.
  --threads N            Run 1 to 8 xTB jobs concurrently. Auto uses available CPUs, up to 8.
  -o OUT.xyz             Write the ranked conformers as a multi-frame XYZ file. Required.
  --json REPORT.json     Write a JSON report with the conformers and search details.
  --force                Replace existing output files.
```

## reshiki --cli read-output

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli read-output [--job N] FILE

Runs the read_output tool and prints its labelled result as one JSON line,
including job summaries, calculated values and the selected XYZ geometry.

Options:
  --job N  Select a zero-based job index; omit for the default job.

Reads at most max_text_bytes (16777216 bytes).
```

## reshiki --cli export-input

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli export-input INPUT.xyz --program gaussian|orca|gamess|xyz
                                  [--job JOB] [--template N|--method M --basis B]
                                  [--refinement-method M] [--refinement-basis B]
                                  [--charge C] [--multiplicity M] [--cores N]
                                  [--memory-gb G] [--title T] [--extra TEXT]
                                  [--reactant R.xyz] [--product P.xyz] [--hessian H.hess]
                                  [--out PATH]

Writes input for another program from the first frame of INPUT.xyz (Å).
Without --out, the input goes to stdout. With --out, the main file is
replaced and new companions go beside it. An existing companion file
stops the export. Warnings go to stderr.

Endpoint files are only for Gaussian qst2/qst3 and ORCA neb-ts. They must
list the same elements as INPUT.xyz in the same order. Corresponding atoms
must have the same index in every structure.

Options:
  --program PROGRAM   gaussian, orca, gamess or xyz. Required.
  --job JOB           single-point, optimize, opt-freq, transition-state (ts), qst2, qst3, irc, neb-ts, excited-states, frequencies, stability, nmr, hirshfeld, nbo, nbo7 or two-level.
  --template N        Built-in template, 1 to 3. The default depends on the program.
  --method M          Method, given with --basis.
  --basis B           Basis; empty for an ORCA composite method.
  --refinement-method M Method for the single-point step in --job two-level.
  --refinement-basis B Basis for the single-point step in --job two-level.
  --charge C          Total charge.
  --multiplicity M    2S + 1.
  --cores N           Cores (8).
  --memory-gb G       Total memory in GB (16).
  --title T           Title (the input file name).
  --extra TEXT        More keywords, or GAMESS groups.
  --reactant R.xyz    First reactant XYZ frame. Required for Gaussian qst2/qst3 and ORCA neb-ts.
  --product P.xyz     First product XYZ frame. Required for Gaussian qst2/qst3 and ORCA neb-ts.
  --hessian H.hess    ORCA Cartesian Hessian. Requires --program orca with --job ts or irc.
  --out PATH          Main file. Required for ORCA neb-ts or when using --hessian.

Templates:
  1  B3LYP-D3BJ/def2-SVP opt+freq
  2  r2SCAN-3c opt+freq (ORCA only)
  3  HF/6-31G(d) single point

Example:
  reshiki --cli export-input --program gaussian --job qst3 --reactant reactant.xyz --product product.xyz ts.xyz
```

## reshiki --cli name

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli name (INPUT | - | --smiles TEXT) [--from FORMAT] [--isotope-style STYLE] [--json] [--locants]

Prints the systematic name of one molecule or charge-balanced salt. The
input is read as for convert (reshiki --cli help convert). The name is
generated locally by the openclatura port and printed only after the OPSIN
port reconstructs the same structure (for a radical ion, its neutral parent).

Options:
  --isotope-style STYLE  iupac (default), as in (2H3)methanol, or boughton,
                         as in methanol-d3.
  --json                 Print the name, status, alternatives and curated
                         aliases as one JSON line.
  --locants              Print JSON with parent locants in input atom order.

Without --json or --locants, prints only the name followed by a newline. With either,
prints one JSON line with value, the import's warnings and versions.
value contains name, preferred, status, reason, detail, alternatives and aliases:
  preferred      true only when status is preferred.
  status         preferred = the preferred IUPAC name (IUPAC 2013);
                 not_preferred = systematic, known not to be the preferred
                 IUPAC name, with the reason;
                 unverified = systematic, preference not verified.
  reason         The snake_case naming-rule reason, or null for preferred.
  detail         The status detail sentence.
  aliases        Curated names matching the exact isomeric graph, or [].
  alternatives   Other verified names, each with name, status and reason.
With --locants, value also contains locants: one string or null per imported
atom, in input atom order. Atoms outside the principal parent have null.
```

## reshiki --cli download-model

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli download-model pet-oam-l

Download the official PET-OAM-L checkpoint from Hugging Face (about 772 MB)
and verify its SHA-256 digest before installing it in ReShiki's mlip-models
directory. A matching file is reused offline. A different file is left intact
and the command fails. No Python interpreter is required.

Print one JSON receipt with model, path, weights_sha256, bytes and license.
A warning indicates when RESHIKI_PET_MODEL overrides the downloaded file.
Neither simulate nor crystal-search downloads weights automatically.
```

## reshiki --cli simulate

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli simulate FILE.xyz --model MODEL
    [--task energy|gradient|optimize|cell-optimize|frequencies|md] [--batch]
    [--device auto|cpu|gpu] [--threads N] [--charge N] [--uhf N]
    [--steps N] [--convergence normal|tight] [--optimizer auto|anc|fixed30|adaptive|lbfgs]
    [--temperature K|--temperature-schedule STEP:K,...]
    [--timestep-fs FS] [--save-every N] [--seed N] [--out PATH]

Read the first .xyz or .extxyz frame in angstroms by default. With --batch,
MACE, PET-OAM-L or Orb OMat returns one energy per frame in input order. Each
frame needs its own Lattice and can have a different composition.

Use Orb-v3 OMat, MACE or PET-OAM-L for fixed-cell relaxation with optimize
or cell-optimize to relax the atoms and cell. Polymer FF is an experimental
CPU model for explicit-H PE, iPP and PET polymers. It supports energy,
gradient and md. MACE, PET-OAM-L and polymer-ff require a neutral periodic
cell with a Lattice and zero unpaired electrons. Omit --threads for these
models. MACE requires Apple Silicon Metal. Frequencies use the input molecular
geometry. Langevin MD uses friction 0.01 per fs.

The native Rust engine reshiki-pet uses the local pet-oam-l-v0.1.1.ckpt file.
Run reshiki --cli download-model pet-oam-l to install it from Hugging Face
(about 772 MB) or set RESHIKI_PET_MODEL to its local path. Auto selects
Metal on Apple Silicon and CPU elsewhere. Set RESHIKI_PET_DEVICE to cpu or
metal (mps is an alias). An explicit --device cpu or --device gpu takes
precedence. PET GPU calculations require Apple Silicon.
PET can reuse exactly repeated sites in a periodic cell. Set
RESHIKI_PET_SITE_REUSE=0 for a full-cell run. Single-frame energy and
gradient results include network_sites, the number of centers evaluated.
The PET CLI heap defaults to half the available memory, bounded to 2-8 GiB.
RESHIKI_AGENT_HEAP_MB overrides it. Metal buffers have a separate device limit.
PET manages parallelism automatically and omits threads from its JSON output.
PET energy skips derivatives. Use --task gradient for forces and stress.

Print one JSON line including the backend, energy in eV, steps and frame count.
Gradient results include forces in eV/angstrom. Check converged after relaxation.

Options:
  --model MODEL        orbmol-v2-fp16, orbmol-v2, orb-v3-conservative-20-omat, mace-mp-0b3, pet-oam-l, polymer-ff or, with xTB, gfn2, gfnff or gxtb.
  --task TASK          Choose energy (default), gradient, optimize, cell-optimize, frequencies or md.
  --batch              Evaluate all periodic frames with MACE, PET-OAM-L or Orb OMat (energy only).
  --device DEVICE      Use auto (default), cpu or gpu. GPU requires an ML potential.
  --threads N          CPU threads from 1 to 64. Defaults to the available count up to 8. Omit for MACE, PET-OAM-L and polymer-ff.
  --charge N           Set the molecular charge (default 0).
  --uhf N              Unpaired electrons. Defaults to the lowest spin for the electron count, or zero for MACE and PET-OAM-L.
  --steps N            Maximum optimization steps (default 300) or MD steps (default 100).
  --convergence LEVEL  With --task optimize, use normal (default) or tight convergence.
  --optimizer METHOD   PET-OAM-L fixed-cell optimize only. Use auto, anc (ANC-RFO throughout), fixed30 or adaptive (ANC-RFO to L-BFGS), or lbfgs from the start.
  --temperature K      MD target temperature in kelvin (default 300).
  --temperature-schedule STEP:K,... Linear MD ramps and holds, e.g. 0:300,200:500,400:500,600:300. Replaces --temperature. The last step sets --steps.
  --timestep-fs FS     MD time step in femtoseconds (default 0.5 for polymer-ff, 1 otherwise).
  --save-every N       Keep every Nth MD step plus both endpoints. Defaults to the smallest interval that fits Studio.
  --seed N             Unsigned 64-bit MD random seed (default 42).
  --out PATH           Write retained frames as extended XYZ to a new file. Existing files are preserved.
```

## reshiki --cli crystal-search

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli crystal-search
    (--formula FORMULA [--formula-units N,...] | --elements A,B[,C] [--max-atoms N])
    [--model MODEL] [--also-model MODEL] [--device auto|cpu|gpu] [--workers N]
    [--population N] [--max-relaxations-per-size N] [--steps N] [--seed N]
    [--random-only | --explore] [--space-groups]
    [--grow-to N [--restack]] [--budget N] [--live] --out DIR

Install Orb-v3 OMat, MACE-MP-0b3 or PET-OAM-L. The search relaxes periodic
cells and ranks converged candidates by predicted energy per atom within each
composition. Each exact composition and atom count gets its own budget.
Failed proposals and relaxations count toward that budget.

The population size and remaining attempts limit how many workers can run at
once. By default PET Metal fits up to 8 independent optimizers into a
128-atom batch based on the largest cell. Each search in a two-model
campaign selects its own default. Pass --workers 1 to run serially.

For a fixed formula, choose the number of formula units per cell.
  reshiki --cli crystal-search --formula Si --formula-units 2,4,8 --out si

In larger cells, --restack uses part of the first generation to try new
stacking arrangements. It keeps independent starts and the same budget.
  reshiki --cli crystal-search --formula AuPdO2 --grow-to 16 --explore --restack --out au-pd-o2

The native Rust engine reshiki-pet uses the local pet-oam-l-v0.1.1.ckpt file.
Run reshiki --cli download-model pet-oam-l to install it from Hugging Face
(about 772 MB) or set RESHIKI_PET_MODEL to its local path. Auto selects
Metal on Apple Silicon and CPU elsewhere. Set RESHIKI_PET_DEVICE to cpu or
metal (mps is an alias). An explicit --device cpu or --device gpu takes
precedence. PET GPU calculations require Apple Silicon.
PET can reuse exactly repeated sites in a periodic cell. Set
RESHIKI_PET_SITE_REUSE=0 for a full-cell run. Single-frame energy and
gradient results include network_sites, the number of centers evaluated.
The PET CLI heap defaults to half the available memory, bounded to 2-8 GiB.
RESHIKI_AGENT_HEAP_MB overrides it. Metal buffers have a separate device limit.

With --also-model, install both selected models. Each search gets the full
attempt budget. The secondary search uses Orb on CPU, MACE on Metal or PET
on auto. Only primary-model energies enter the combined ranking and hull.
  reshiki --cli crystal-search --formula AuPdO2 --model mace-mp-0b3 --also-model orb-v3-conservative-20-omat --out paired

For a binary system, vary the ratio of two elements up to the atom limit.
With a limit of 4, the default budget allows 14 × 48 = 672 relaxation attempts.
  reshiki --cli crystal-search --elements Na,Cl --max-atoms 4 --out na-cl

For a ternary system, the sweep also includes all three binary pairs.
With a limit of 4, the default budget allows 34 × 48 = 1632 relaxation attempts.
  reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 --out li-al-o

The sampled convex hull is an MLIP estimate based on the phases found in this
run. Missing phases and model errors can change which structures appear stable.

Read the JSON summary on stdout or open result.json. Each search writes
attempts.jsonl and extended XYZ files. With --also-model, find the two reports
and optional live views under primary/ and secondary/. The top-level
refinements.jsonl tracks secondary candidates through the final relaxation.

Options:
  --formula FORMULA            Search one composition, e.g. Si or NaCl. Limit each cell to 256 atoms.
  --formula-units N,...        With --formula, try up to 16 distinct positive counts per cell (default 1).
  --elements A,B[,C]           Search two or three elements including pure phases, e.g. Na,Cl or Li,Al,O.
  --max-atoms N                Set the atom limit per cell to 2–12 for binary or 3–12 for ternary (default 4).
  --model MODEL                Use orb-v3-conservative-20-omat (default), mace-mp-0b3 (Apple Silicon Metal) or pet-oam-l (native Rust).
  --also-model MODEL           Search independently with a different model and relax its retained candidates again with --model.
  --device DEVICE              Choose auto (default), cpu or gpu for the primary model. MACE requires Metal.
  --workers N                  Use 1 to 8 parallel relaxation workers. PET Metal defaults to a shared batch sized for the largest cell. Other backends default to 1.
  --population N               Population size from 2 to 256 (default 12).
  --max-relaxations-per-size N Attempt 1 to 10000 relaxations per exact composition and atom count (default 48).
  --steps N                    Maximum steps per relaxation from 1 to 2000 (default 300).
  --seed N                     Unsigned 64-bit random seed (default 42).
  --grow-to N                  Double the smallest cell per composition up to N atoms (maximum 256) and inherit structures. Enables --explore.
  --restack                    With --grow-to, try half-turns and translations of a repeat or join compatible smaller cells.
  --budget N                   Adaptively share N attempts across cells after one initial population each. The per-size cap still applies.
  --live                       Write live.html for each search to watch and replay its rankings.
  --space-groups               Sample space groups for some starting structures. Enables --explore. Relaxation is unconstrained.
  --explore                    Mix in more lattice families and choose structurally diverse parents.
  --random-only                Generate fresh random candidates throughout the search. Disable evolution.
  --out DIR                    Write results to a new directory (required).
```

## reshiki --cli calc

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli calc [--task energy|gradient|hessian|orbitals] [--method gfn2|gfnff|gxtb]
    [--charge N] [--uhf N] [--conventions axtb|xtb-6.8]
    [--alpb NAME | --gbsa NAME] [--solvent-correction gfn2]
    [--etemp K] [--accuracy X] [--max-iter N] [--scf-retry K[:N]]... [--threads N]
    [--thermo-temperature K] [--gradient] [--wbo]
    [--cube DIR [--orbitals LIST] [--spacing BOHR] [--esp]] [--localize ibo] FILE.xyz

Options:
  --task TASK                  Calculate energy (default), gradient, hessian or orbitals.
  --method METHOD              Use gfn2 (default), gfnff or gxtb.
  --energy                     Accepted for compatibility. Energy is always included.
  --gradient                   Include the Cartesian energy gradient.
  --wbo                        Include Mayer–Wiberg bond orders.
  --cube DIR                   With --task orbitals, write each chosen orbital as a Gaussian cube in DIR.
  --orbitals LIST              Orbitals for --cube: HOMO, LUMO, HOMO-1, LUMO+2 or MO numbers, comma-separated. None by default with --esp.
  --spacing BOHR               Cube grid spacing, 0.05 to 1 bohr. Defaults to 0.25, coarser for large orbital boxes.
  --esp                        With --cube, also write density.cube (bohr^-3) and esp.cube (hartree/e) on one grid. ESP is exact where density >= 0.0005 and everywhere for spacing above 0.3 bohr. Not for gfnff.
  --localize METHOD            With --task orbitals, ibo adds IBO-style localized orbitals and each occupied MO's share of them.
  --charge N                   Set the molecular charge (default 0).
  --uhf N                      Set unpaired electrons (default from valence count).
  --conventions MODE           Use axtb (default) or xtb-6.8 conventions.
  --alpb NAME                  Use the ALPB solvent model.
  --gbsa NAME                  Use the GBSA solvent model.
  --solvent-correction METHOD  Use gfn2 for g-xTB solvent calculations.
  --etemp K                    Set the electronic temperature in kelvin.
  --thermo-temperature K       Thermochemistry temperature in kelvin (default 298.15)
  --accuracy X                 Set a positive SCF accuracy multiplier (default 1).
  --max-iter N                 Set the SCF iteration limit (default 250).
  --scf-retry K[:N]            Retry at K kelvin (optional N iterations). No rung may go below an explicitly given --etemp.
  --threads N                  Use 1 to 64 worker threads (default 1; --esp cubes default to every CPU).

--localize ibo adds an "ibos" object. Its orbitals are the IBO-style localized
orbitals (lone pairs, bonds, π systems) with atom populations and AO coefficients.
Each mo_weights row splits one occupied MO over them: weights sum to 1 over the
MO's own spin, and mo is its row in orbitals (0-based), as the MO diagram numbers it.
Virtual MOs, the LUMO and above, have no weights.

Use calculate for the compact calculation summary.
See docs/xtb-worker.md (Command line)
```

## reshiki --cli ts

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli ts [--reactant R.xyz] [--product P.xyz] [--form I-J]... [--break I-J]...
    [--method gfn2|gxtb|orbmol-v2] [--device auto|cpu|gpu] [--refine gxtb (--ts TS.xyz | --from DIR)]
    [--etemp K] [--max-iter N] [--scf-retry K[:N]]...
    [--charge N] [--uhf N] [--alpb NAME | --gbsa NAME] [--images N] [--workers N] [--remap-hydrogens]
    [--keep-endpoints] [--out-dir DIR] [--json FILE]

Search using GFN2-xTB (default) or g-xTB with axtb conventions, in the gas
phase or in implicit solvent (--alpb or --gbsa). Both models accept
water, methanol, DMSO, chloroform, toluene, acetone, acetonitrile, THF, hexane.
g-xTB adds the GFN2-xTB solvation energy, as in the app.
g-xTB is closer to DFT energies; slower for large molecules. Requires the xtb feature.
For --method orbmol-v2 install the full FP32 weights. Requires mlip or xtb.
OrbMol uses no solvent or SCF settings and does not produce orbital data.
Supply two atom-mapped XYZ files or one XYZ file with the bond changes.
Each structure must have 2 to 682 atoms. With two files, atom order
defines the map. --remap-hydrogens requires two files and keeps heavy atoms
mapped by order.
For --refine gxtb, supply --ts with endpoint inputs, or --from a verified
GFN2-xTB output directory. All refinement checks and endpoints use g-xTB.
After an SCF failure the worker retries at 1000 K and then at 3000 K,
with at least 1000 iterations. --scf-retry replaces these settings.
Unverified g-xTB candidates never report a barrier. Output files must be new.

Options:
  --method METHOD              Use GFN2-xTB (default), g-xTB or OrbMol-v2 FP32 for the entire search and verification.
  --device DEVICE              OrbMol-v2 only. Select auto (default), cpu or gpu.
  --refine gxtb                Refine a TS with a g-xTB Hessian, saddle search, relaxed endpoints and IRC.
  --ts TS.xyz                  Start --refine from this TS and the usual endpoint or bond-change inputs.
  --from DIR                   Read a verified GFN2-xTB --out-dir; without report.json, use XYZ geometry seeds only.
  --reactant R.xyz             Read the reactant from the first XYZ frame in angstroms.
  --product P.xyz              Read the product from the first XYZ frame in angstroms.
  --form I-J                   Form a bond from reactant to product (1-based atom numbers, repeatable).
  --break I-J                  Break a bond from reactant to product (1-based atom numbers, repeatable).
  --charge N                   Set the molecular charge (default 0).
  --uhf N                      Set unpaired electrons (default from valence count).
  --alpb NAME                  Run every step in this ALPB solvent, as the app's Level block does.
  --gbsa NAME                  Run every step in this GBSA solvent. Use only one solvent model.
  --etemp K                    Set the initial electronic temperature in kelvin.
  --max-iter N                 Set the initial SCF iteration limit. Uses the method default when omitted.
  --scf-retry K[:N]            Set a retry at K kelvin with optional N iterations (repeatable). K must be at least an explicit --etemp. Replaces the automatic retries.
  --images N                   Use 5 to 24 NEB images including endpoints (default 15).
  --workers N                  Use 1 to 8 workers. OrbMol-v2 defaults to 1 model copy. xTB defaults to at most 4, available CPUs and interior images.
  --remap-hydrogens            Reassign product hydrogens by least motion and list changed heavy-atom neighbors.
  --keep-endpoints             Skip relaxation of the search endpoints.
  --out-dir DIR                Write endpoint, TS, path and IRC XYZ files, an ORCA Hessian and report.json. Save available geometries on failure.
  --json FILE                  Write a JSON report.

Exit 0 requires a converged saddle, one frequency below -50 cm-1 in both
checks, and IRC branches whose relaxed ends match both endpoints. Progress
and the hydrogen mapping review go to stderr.

Examples:
  reshiki --cli ts --reactant hcn.xyz --product hnc.xyz --out-dir results
  reshiki --cli ts --reactant hcn.xyz --form 1-3 --break 1-2 --json ts.json
  reshiki --cli ts --method orbmol-v2 --reactant hcn.xyz --product hnc.xyz
  reshiki --cli ts --method gxtb --reactant hcn.xyz --product hnc.xyz
  reshiki --cli ts --alpb water --reactant complex.xyz --form 1-6 --break 1-2 --charge -1
  reshiki --cli ts --refine gxtb --from results --out-dir refined

Drawing mode (requires xTB)

Usage: reshiki --cli ts --rsk SCHEME.rsk [--arrow ID] (-o OUT.rsk | --force)
    [--accept-proposed] [--pin A:B]... [--keep-stereo-change] [--keep-full]
    [--method gfn2|gxtb|gfnff] [--solvent NAME|gas] [--unit kcal/mol|kJ/mol|eV]

Run one arrow as the desktop Calculate card does. The drawing's saved method
and solvent are used, with GFN2-xTB in the gas phase as the initial level.
Resting-state schemes require the desktop app. Warnings go to stderr.

Options:
  --rsk SCHEME.rsk             Run a drawing.
  --arrow ID                   Select an arrow ID.
  -o OUT.rsk                   Save to this file.
  --force                      Replace an existing output. Without -o, save in place.
  --accept-proposed            Accept an ambiguous proposed map or a drawn transition-state endpoint.
  --pin A:B                    Pin drawing atom IDs.
  --keep-stereo-change         Allow stereo changes.
  --keep-full                  Save full results.
  --method METHOD              Override the method.
  --solvent NAME               Override the solvent.
  --unit UNIT                  Choose the energy unit.

Exit 0 for a verified transition state or discovered route, 1 for a calculation
failure, unverified candidate or endpoint-only result, and 2 for usage or
review errors. The drawing is saved only when there is a result to store.

Reaction-path movie

Usage: reshiki --cli ts --from DIR|FILE.rsk --animate FILE.mp4 [--result N]
    [--orbital NAME]... [--localized NAME]... [--iso VALUE]
    [--size WIDTHxHEIGHT] [--camera W,X,Y,Z|fit-reacting-atoms] [--background white]
    [--fps N] [--duration SECONDS] [--ts-hold SECONDS] [--posters DIR]

Show the structure or up to four synchronized orbital panels in argument order.
The profile shows kcal/mol relative to the optimized reactant. Use path-orbitals
to find orbital names and localized ranks. Output files must be new.

Options:
  --from PATH                  Read a ts --out-dir with report.json and irc-path.json, or a full .rsk save.
  --animate FILE.mp4           Create a new H.264 video of the reaction path.
  --result N                   Pick the zero-based calculation index in a drawing with several paths.
  --orbital NAME               Show a TS level such as HOMO-1 or a canonical track name. Repeat for more panels.
  --localized NAME             Show a localized track by label or one-based rank. Repeat for more panels.
  --iso VALUE                  Use the same isovalue for all panels (default 0.05).
  --size WIDTHxHEIGHT          Use even pixel dimensions (default 1920x1080, up to 3840x2160).
  --camera VIEW                Use a W,X,Y,Z quaternion or fit-reacting-atoms (default).
  --background white           Use white paper. H.264 has no transparent background.
  --fps N                      Set the frame rate from 1 to 60 (default 30).
  --duration SECONDS           Set the total running time, including the pause (default 6, maximum 60).
  --ts-hold SECONDS            Hold the saddle for this long (default 0.6).
  --posters DIR                Save R.png, TS.png and P.png beside each other in this directory.
```

## reshiki --cli scheme

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli scheme INPUT.rsk -o OUT.rsk [--arrows IDS] [--force]
    [--energies-only] [--accept-proposed] [--free-energy] [--images N] [--threads N]
    [--method gfn2|gxtb|gfnff] [--solvent NAME|gas] [--unit kcal/mol|kJ/mol|eV]

Calculate consecutive reaction steps with xTB. Each shared species is computed once.
Write the updated drawing to -o and one JSON summary to stdout. Progress goes to stderr.
A missing barrier leaves a gap with a reason. A partial result exits 1 and keeps the
available energies. Use --energies-only to skip all barrier searches.

Options:
  -o OUT.rsk                   Write the drawing with the calculated results and profile.
  --force                      Replace an existing destination.
  --arrows IDS                 Use comma-separated arrow IDs. Defaults to every reaction arrow.
  --energies-only              Compute endpoint energies without searching for barriers.
  --accept-proposed            Accept proposed atom maps and endpoints marked as transition states.
  --free-energy                Include thermal corrections and Gibbs free energies.
  --images N                   Set the number of points for each barrier search.
  --threads N                  Use 1 to 64 worker threads. Defaults to one.
  --method METHOD              Override the drawing's method.
  --solvent NAME               Use an ALPB solvent or the gas phase.
  --unit UNIT                  Choose the energy unit for the profile and JSON.

Example:
  reshiki --cli scheme chain.rsk -o profile.rsk --energies-only
```

## reshiki --cli path-orbitals

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli path-orbitals --from DIR|FILE.rsk [--result N] [--place-arrows OUT.rsk]
    [--json FILE] [--svg FILE] [--png FILE] [--diagram energy|symmetry|wh] [--light] [--coefficients]

Compute canonical and localized orbitals along a saved reaction path,
as the app's Path tab does, at the path's own level: its method, solvent and
charge. Rerun ts for another level. The bonds that form and break are the ts
--form and --break pairs, or the endpoints' bond changes.
Without --diagram, a path with mirror symmetry through its forming bonds shows
the wh correlation diagram, and any other path the energy view.
A summary goes to stdout and progress to stderr. Output files must be new.

Options:
  --from PATH                  Read a saved path from a drawing or irc-path.json from a ts --out-dir.
  --result N                   Select a zero-based calculation index in a drawing with several paths.
  --place-arrows OUT.rsk       Save a new drawing with editable electron-flow arrows on the reactants. Requires .rsk input.
  --json FILE                  Write frames, tracks, crossings, labels, verdict and localized orbitals.
  --svg FILE                   Write the figure the Path tab exports for the view, as Place in drawing adds it.
  --png FILE                   Write a PNG of the same orbital diagram as --svg.
  --diagram VIEW               Show energy, symmetry (S/A labels) or wh (the correlation diagram).
  --light                      Promote one electron from HOMO to LUMO in the wh verdict and figure.
  --coefficients               Add each frame's basis and the phase-aligned MO and IBO coefficients to --json.

Examples:
  reshiki --cli ts --reactant diene.xyz --form 1-6 --form 4-5 --out-dir da
  reshiki --cli path-orbitals --from da --json orbitals.json --svg wh.svg --png wh.png
  reshiki --cli path-orbitals --from da --diagram energy --svg energy.svg
  reshiki --cli path-orbitals --from search.rsk --place-arrows mechanism.rsk
```

## reshiki --cli pieces

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli pieces (check FILE...
                           | render FILE [--to svg|png] [-o OUTPUT|-] [--dark] [--force])

check validates lab equipment piece files (.reshiki-piece). It checks the
format, limits, references between shapes, joints, parts and parameters,
and whether each joint sits on the rim of its opening. It prints one JSON line,
{"pieces": [{"file", "ok", "id", "revision", "hash"} or
{"file", "ok": false, "error"}]}, and exits 1 when any file fails. The
hash is the piece's content identity.

render validates one piece and draws it alone in the default line style.
  --to FORMAT    Choose svg (default) or png.
  -o OUTPUT      Write to OUTPUT. Omit -o or use -o - for stdout.
                 PNG output to a terminal is refused.
  --dark         Use dark canvas colors.
  --force        Replace OUTPUT if it exists.
```

## reshiki --cli info

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli info

Prints ReShiki's versions, the limits it enforces and the input and output
formats as one JSON line.

grants and files describe the file tools of reshiki --mcp; the command line
uses neither.
```

## reshiki --cli tools

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli tools

Prints one JSON line with the experimental notice, the data-not-instructions
rule, the guide URL and every operation tool reshiki --mcp serves, including
its title, description, inputSchema and hints. The catalog is versioned by
api.operation_api. Run `reshiki --cli help --json` for the commands as JSON.
```

## reshiki --cli schema

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli schema NAME

Use proposal for the standard Proposal schema that compose reads. Use
mechanism to include electron arrows, atom marks and brackets in a sketch.
Both print a single JSON line that you can save as a schema file.
The MCP compose tool fills in explanation and replace_ids. Its schema
tool returns the sketch fields for the names sketch and mechanism.
```

## reshiki --cli skill

```text
Experimental: ReShiki's agent tools, schemas and results may change between releases.
Usage: reshiki --cli skill -o FOLDER [--name NAME] [--executable PATH]
                           [--force] [--receipt]

Writes an Agent Skill that teaches AI agents to use ReShiki: the folder
FOLDER/NAME with SKILL.md, references/cli.md, references/mcp-tools.md,
references/limits-and-errors.md, references/setup.md,
assets/proposal-schema.json and assets/examples/esterification.json.
Review the files before you install the skill. Nothing is sent over the
network.

Options:
  -o FOLDER          The folder that holds skills, such as ~/.claude/skills,
                     .claude/skills, ~/.agents/skills or .agents/skills. It
                     must exist; it is never created.
  --name NAME        The skill's name and folder name (default reshiki):
                     1 to 64 lowercase letters, digits and hyphens, with no
                     leading, trailing or double hyphen. It must not contain
                     claude or anthropic.
  --executable PATH  The absolute path of the ReShiki executable that the
                     recipes and setup snippets run (default: this
                     executable, as the system reports its path).
  --force            Replace the generated files if FOLDER/NAME exists; other
                     files in it are kept. A symbolic link in place of
                     FOLDER/NAME or one of its generated folders is refused.
  --receipt          Print one JSON line to stdout after writing:
                     {"skill": {"path", "name", "files"}, "api": {…}}.

Without --force, an existing FOLDER/NAME is an error and nothing is
written. A failure part-way leaves the files already written. Without
--receipt, stdout stays empty.
```

## reshiki --cli help

Prints the [overview](#overview).

