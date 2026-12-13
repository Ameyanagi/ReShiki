# Predicted NMR shifts

NMR prediction estimates ¹H and ¹³C chemical shifts for one molecule from
measured reference data. It runs on your computer, and each value links to its
atom in the drawing.

## Use it

1. Select an atom of the molecule. If the drawing holds only one molecule, you
   can leave the selection empty.
2. Open **Properties → Descriptors → Predict NMR…**. The results open in a floating palette at
   the right edge of the window.
3. Choose **¹H** or **¹³C**.
4. Click a row or a stick label to select its atom in the drawing, together
   with any hydrogens drawn on it.
5. Turn on **Show labels** to write the results on the drawing. The menu next
   to it offers **Atom numbers** (`#3`), **ppm** (`1.280 ppm`) or **Both**
   (`#3 · 1.280 ppm`).
6. Choose **Copy** or **Export…** to keep the shifts with the method, data
   version, conditions, limitations and data credit.

### Move or dock the palette

- Drag the title to move the palette. Drag the corner glyph (◢) to resize it.
- **Dock** moves the report into the inspector, under **Predict → NMR**.
  **Undock** returns it to the palette. Opening **Predict** on **NMR** also docks the report.
- In the floating palette, **−** collapses the results and **+** expands them.
- **×** closes the report and removes its labels from the drawing.
- Opening, moving or docking the report never changes the zoom or the view.
  You can keep drawing while it is open.

### Read the results

- A ¹H row such as `C #3 · 2H` is the group of hydrogens on atom 3. A ¹³C row
  such as `C #3` is one carbon.
- The **Predicted shifts** plot marks each predicted shift with a stick on a
  ppm axis that runs from high to low.
- **▸ Details** adds a line to each row, for example
  `Shell 4 · 17 references · SD 0.064 ppm`. **Shell** is how far around the
  atom the match reaches, **references** is the number of independent
  reference molecules, and **SD** is the spread of their values. SD is not an
  error bar.
- A **Broad match** note appears directly under a value when the shortest
  supported shell pools a wide spread of reference shifts. The value stays in
  the table, plot and labels; the note also appears in copied and exported data.
- Details also shows the method, data version, conditions, limitations and
  data credit. **Plot** beside **Show labels** toggles the plot. In the floating
  palette it adds **Reset position** and the **−** / **+** size buttons.
- The footer names the nucleus and the solvent, for example
  `¹H · grouped per atom · CDCl₃`.

### What the plot and labels show

- The plot marks chemical shifts only. Stick heights do not show intensity or
  integration.
- J couplings, multiplets and second-order effects are not predicted.
- Nearby sticks share one label. Clicking the label again selects its next
  atom.
- Labels move with their atoms. An atom inside a collapsed abbreviation is
  labeled at the abbreviation. **Show labels** is an on-screen overlay: its
  labels never appear in exports or the Undo history. To put labels in a
  file, write them from a script (see [Labels from scripts](#labels-from-scripts)).
- A soft teal halo marks a selected atom that has a prediction.

### When results update

- A chemical change clears the results and labels. Moving atoms, changing
  depth or drawing styles, and collapsing or expanding abbreviations keep them.
- To predict another molecule, select it and choose **Predict NMR…** again.
- Each document keeps its own report, palette position, docking and label
  format while it is open.

### From scripts

The same prediction runs without the app:

- Python: `reshiki.Molecule.from_smiles("CCOC(C)=O").predict_nmr("13C")`; see
  [Python package](python.md#predict-nmr).
- Command line:
  `reshiki --cli predict-nmr --smiles 'CCOC(C)=O' --nucleus 13C`; see
  [command line](agent-cli.md#predict-nmr).
- MCP: the `predict_nmr` tool; see [agent API](agent-api.md#tools).

Each returns the rows the palette lists, with the broad-match flag as data and
the method, data version, conditions, limitations and data credit that
**Export…** writes. The nucleus is required, and the drawing, or the atoms
named, must be exactly one molecule.

### Labels from scripts

Scripts can also write the shifts onto the drawing. The journal style is the
`value` format, the bare shift (`7.26`, `128.4`); journals usually state
"δ (ppm)" once in the figure caption. It is Python's default; the command line
and MCP name the format each time. The formats of the **Show labels** menu are
also offered: `numbers` (`#3`), `ppm` (`1.28 ppm`) or `both`
(`#3 · 1.28 ppm`). The ppm has the decimal places journals print, 2 for ¹H and
1 for ¹³C, when the nucleus is known (Python rows that name it, or the command
line's `--nucleus`); MCP rows do not carry it, so pass `decimals: 1` for ¹³C.
Any of them can ask for 0 to 4. The **Show labels** overlay keeps its three.

- Python: `molecule.with_labels(shifts)`; see
  [Python package](python.md#label-the-atoms).
- Command line:
  `reshiki --cli convert --smiles 'CCOC(C)=O' --nucleus 13C --labels value -o assigned.svg`;
  see [command line](agent-cli.md#nmr-labels).
- MCP: the `label_atoms` tool, with the `revision` that `predict_nmr`
  returned; see [agent API](agent-api.md#tools).

Unlike **Show labels**, which stays on screen, these labels are stored in the
drawing as atom numbers:

- They save in `.rsk` files from Python (`rsk()`) or MCP (`file_save`); the
  command line writes SVG, PNG, PDF, CDXML and CDX only. They appear in SVG,
  PNG and PDF, and go to ChemDraw (CDXML and CDX) as atom numbers. You can move, restyle or delete them in the
  app like any atom number.
- They use the drawing's atom-number style at 65% of the atom-label size, not
  the teal overlay.
- Each label is placed on its own: in the nearest free spot beside its atom,
  outward from its bonds first, clear of every bond line, atom label and other
  label, and nearer its own atom than any other. A bare value may sit between
  the bonds, inside a ring; a longer `ppm` or `both` label stays outside the
  molecule. Only when no such spot is within 1.5 bond lengths does a label
  move further out, joined to its atom by a thin leader line. Canvas, SVG, PNG
  and PDF place them the same way; ChemDraw places the atom numbers of CDXML
  and CDX itself, without leader lines. This placement is for atom numbers
  that are a decimal value (`7.26`) or end in ` ppm`; other numbers, such as
  `3`, `12a` or `#3`, keep their usual placement, and so does a value written
  with `decimals` 0, which reads as a whole number.
- An atom inside a collapsed abbreviation shows its label only
  when the abbreviation is expanded, and CDXML and CDX export asks you to
  expand it first, as for any atom number there.
- They replace the numbers of the listed atoms only. Each atom keeps its
  number style, and its label returns to automatic placement. Sites without
  a ppm get no label. Labelling ¹H after ¹³C replaces the labels on the atoms
  the ¹H rows list and keeps the others.
- They are plain text. Editing the structure later does not update or clear
  them; predict and label again to refresh them.
- If **Show labels** is on while a labelled drawing is open, both appear.

No caption or credit line is added to the figure. When you publish a labelled
figure, cite the prediction's `credit`, the nmrshiftdb2 attribution its
licence asks for.

## Limits

- Molecules up to 128 atoms of H, C, N, O, F, P, S, Cl, Br and I. Charged
  molecules, radicals, metals, multi-center attachments and labels for less
  common isotopes, such as ²H or ¹³C, are not supported.
- References are CDCl₃ measurements recorded at 273–323 K. They are pooled
  without temperature or concentration correction.
- Only hydrogens on carbon get a value. O–H, N–H and other exchangeable
  hydrogens do not.
- Several hydrogens on one atom are one group value, not separate peaks.
- E/Z, relative configuration and stereoisomers are not distinguished.
  Diastereotopic hydrogens get the same value.
- A row with too little reference data stays empty and says why. Even simple
  molecules can be partly covered: in the ¹H result for ethanol only the CH₃
  group gets a value.
- A broad short-shell match can pool different chemical environments. For
  example, the bundled data gives paracetamol and acetanilide's acetyl CH₃
  group a median of 1.501 ppm with a **Broad match** note (Shell 2, SD
  0.507 ppm). This is a reference-group estimate, not an acetyl-specific value.
- Results are estimates, not assignments or simulated spectra.

## Implementation notes

### Method

The offline method follows the nuclear-rooted spherical matching and
longest-sphere median fallback described in
[Ask Ernö (2016)](https://link.springer.com/article/10.1186/s13321-016-0134-6).
It uses an original, versioned ReShiki encoder (`reshiki-hose-v1`), rather than
the original self-learning assignment loop. No Java, MySQL, network request, API
key or runtime training is required. Its numbers come from the separately
licensed [measured nmrshiftdb2 subset](../data/nmr/README.md); the raw
unassigned spectra from the Ask Ernö paper are not used as assigned reference
data.

The request uses the complete connected graph of the selected molecule,
including atoms behind collapsed abbreviations. Expand an abbreviation to see an
internal site directly; the table keeps its original atom ID. With no
selection, the drawing must contain exactly one molecular component. The first
version supports neutral closed-shell ordinary-bond organic molecules.

For **¹H**, one row represents the attached proton group of a parent drawing
atom. Implicit, explicit attached and explicitly bonded hydrogens are counted
consistently. Each group is linked to its parent atom and any explicit H atom
IDs. Carbon-bound proton groups receive a reference-group median when
supported. Exchangeable O–H/N–H rows remain without a numerical shift. Multiple
attached H are an unresolved group median, not a claim that they form one peak.
The connectivity-only 2D encoder ignores E/Z and relative configurations; it
does not distinguish stereoisomers or assign individual diastereotopic hydrogen
shifts. Equivalent sites have the same environment and prediction, but remain
separate linked rows. For **¹³C**, each carbon receives one atom-linked row with
the same matching and limitations.

Matching starts at sphere radius 4 around the nucleus, falling back to radius 3
then 2. At least two independent molecule/connectivity groups must support an
entry. **Shell** reports the radius actually used; **references** counts
independent reference molecule groups. **SD** is the sample standard deviation
of their observed environment-group medians. It describes reference dispersion
and is not a calibrated error bar or confidence interval. The export also
includes the observed minimum and maximum.

A supported radius-2 match is marked **Broad match** when its SD is at least
0.5 ppm for ¹H or 5 ppm for ¹³C. These descriptive cutoffs flag 49 of 151 ¹H
radius-2 entries (32.5%) and 224 of 2,176 ¹³C entries (10.3%) in the bundled
index; all of those entries meet the two-molecule support requirement. The
radius-2 SD medians are 0.362 and 1.577 ppm, respectively. The cutoffs expose
broad fallback groups while leaving narrower radius-2 matches unmarked. They
do not change the chosen reference median or coverage, and an unmarked value
is not a claim of calibrated accuracy.

### Coverage and accuracy

Repeated spectra, symmetrical sites and stereoisomer records do not inflate
support: they contribute one median per molecular connectivity/environment.
Held-out experimental validation keeps duplicate molecules and stereoisomers on
the same side of the split. The measured coverage/error and preprocessing
counts are recorded in [validation.json](../data/nmr/validation.json). Coverage
is measured among accepted, assigned carbon/H-group targets with recorded
supported conditions; excluded chemistry and unknown-condition spectra are
counted separately in the audit. The held-out ¹H group-median MAE is 0.307 ppm
at 92.5% coverage; ¹³C MAE is 2.05 ppm at 60.2% coverage. These are errors among
supported accepted targets. Those measurements come from the same source
release, not an independent acquisition cohort; the metrics evaluate
parent-site group medians. The paper's published error is not claimed as
ReShiki's accuracy.

The conditions filter can leave familiar compounds partly unsupported.
Ethanol's bundled result supports its methyl group, while its CH₂ group lacks
sufficient qualified references and its exchangeable OH is unsupported. The
source ethanol CDCl₃ proton spectrum has unreported temperature and was
excluded. Ethyl acetate has three supported non-exchangeable H groups and four
supported carbon sites in this release.

### Panel and labels

The palette opens at the full window's right edge, also when the inspector is
shown. **Reset position** returns it there without changing the camera. Docking
restores the previous inspector tab when undocked. Plot sticks have equal
height. Labels do not assign individual protons of an unresolved group; the
table and footer name the nucleus and the group. Running prediction again clears
the previous labels. Results are per document, and a background result cannot
land in another document. Copied and exported text includes a prediction label,
atom IDs, the method, data version, conditions, limitations and attribution.
Predictions are not stored as experimental assignments or full simulated
spectra. See the
[floating-panel design and desktop review](changes/nmr-floating-mock-20261010.md).
