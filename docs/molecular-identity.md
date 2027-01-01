# Molecular identity

**Properties → Identity** puts the name, formula, molecular weight and chemical
identifiers together. Click a value to copy it. **Descriptors** keeps the other
calculated properties in a collapsed card.

## Use it

1. Select the atoms or bonds to analyze. With nothing selected, Identity uses
   the whole drawing. Double-click an atom to select its complete molecule.
2. Open **Properties → Identity**. Click **Formula**, **Mol. Wt.**, **SMILES**,
   **InChI**, **InChIKey**, or the elemental-analysis value to copy it. Hover to
   see a long value in full. Copying keeps the drawing and selection unchanged.
3. Click **Generate** to generate a name for one complete supported molecule or
   charge-balanced salt. When a curated common name is available, it appears
   above the systematic name. Click either name to copy it.
4. Choose **Add name below** to place the displayed name with the existing
   molecule link. Undo removes that placement.
5. Open **Name options** to type a custom name or return to the automatic name.
   A custom name stays visible when the chemistry changes, with a warning.
6. Open **Descriptors** for exact mass, cLogP, TPSA, hydrogen-bond counts, rings,
   unpaired electrons, molecular classes, **Predict NMR…**, and **Recalculate**.
   The existing property pins and caption decimal-place choices stay available.

## Isotope envelope

Right-click a molecule and choose **Isotope envelope**, or press `:`
and search for **mass spec**. A drawing with one molecule needs no
selection. If there are several, click an atom or bond in one of them. The intact view uses that entire molecule, including
any explicit isotope labels and formal charges.

With **As drawn**, the horizontal axis is mass in Da. The tallest peak is 100% and can be
heavier than the exact mass shown above the plot. Hover over a peak to
read its mass and relative intensity. **Copy peaks** copies the two columns
as tab-separated text. The preview shows up to 12 of the strongest peaks,
grouping isotopes of equal nominal mass at their abundance-weighted mean.

In the **Peak** column, **M** marks the base peak (100%) of the displayed
envelope. The other labels count nominal mass units from that peak.
For pentachlorobiphenyl, **M−2** is at 323.883389 Da and **M** is at
325.880485 Da. A gap in the spectrum leaves a gap in the numbering.

Keep the panel open while using **MS Scissors** to compare the intact
molecule with the fragments. Both views use **Label peaks ≥**. Changing it
affects only the annotations, so the plotted peaks and copied data stay the same.

### Preview an ion

Open **As drawn** next to **Ion / adduct** in the MS Scissors bar or the
Isotope envelope panel. Choose **[M+H]⁺**, **[M+NH₄]⁺**, **[M+Na]⁺**,
**[M+K]⁺** or **[M−H]⁻**. These [common MS ions](https://support.waters.com/KB_Chem/Other/WKB67428_What_are_common_adducts_in_ESI_Mass_Spectrometry)
use a neutral molecule or fragment as M. The ion choice applies to the
intact molecule and the fragments in this tab. The drawing stays unchanged.

The original exact mass remains visible. The plot, copied peak list and
inserted results use **m/z** for the selected ion. ReShiki adjusts the
element counts and electron mass for the ion and recalculates the isotope
abundances. For example, potassium adds its own isotope peaks. The preview
does not predict whether an ion will form.

The upper-right label on each spectrum and table identifies its adduct.
In an adduct such as **[M+NH₄]⁺**, M represents the starting molecule or
fragment. Each ion's peak table uses its own 100% peak as the reference.

For **[M−H]⁻** the molecule or fragment must have an unlabelled hydrogen.
Explicit isotope labels stay in place. Use **As drawn** for a structure
that already has a net charge. If one fragment cannot form the selected
composition, choose another ion or insert the valid fragments individually.

![Pentachlorobiphenyl and its two radical fragments with ammonium adducts.](images/ms-scissors/ammonium.png)

### Insert results below a molecule

Choose **Table**, **Spectrum** or **Both** and click **Insert below**.
The table includes every displayed peak, even when the label cutoff hides
its value on the plot. A new figure starts below the molecule and any
captions in the way. Drag the selection to move it.

After a cut, use **Source** to choose the intact molecule or a numbered
fragment. You can also insert all fragments together. Each gets its own
group, and one Undo removes the entire insertion. With nothing selected,
**Properties → Last cut** offers the same fragment results after **Done**.

An inserted result is an editable snapshot. It saves and exports with
the drawing and keeps its original values when you edit the molecule.
Insert a new result to reflect a changed structure.

![An inserted ammonium spectrum and table. Both carry the adduct label. The 100% peak is M and the two lighter peaks are M−2 and M−1.](images/ms-scissors/inserted-ammonium.png)

## MS Scissors

Choose the scissors icon above the bond tools in the left toolbar. Drag a
red dotted line across one or more bonds. The previews stay just below
the whole molecule as you adjust the cut. A card can move to clear a
handle or make room for more fragments. Match each fragment to its card
by color and number. Hover over the structure or card to highlight the pair.

- Drag either endpoint to adjust a cut. Click a bond for a short cut.
- **Shift-drag** adds another line. A plain drag starts over.
- Click blank paper or press **Delete** to clear all lines. The Undo and
  Redo shortcuts step through cuts while the tool is active. Finish with
  **Done** or **Esc** before using the Edit menu to change the drawing.
- **Done** or **Esc** returns to Select. The preview lines disappear.
  **Isotope envelope** retains the last cut for this tab until you
  clear it, change the structure or close the drawing. Only results you
  explicitly insert appear in saved drawings and exports.

Each card shows the formula, radical count, exact mass in Da and isotope
envelope. Hover over the mass for six decimal places. The horizontal axis
shows mass in Da by default and m/z when you choose an ion. The tallest peak in each fragment is 100%.
**Label peaks ≥** starts at **50%**. Changing it affects only the labels.
If two labels would overlap, the stronger peak gets priority. Hover over
any stick for its mass and relative abundance.

The calculation uses [homolytic cleavage](https://goldbook.iupac.org/terms/view/H02851).
Each end keeps one electron per broken bond pair and its original hydrogen
count. Cutting a single bond in a ring can leave one connected diradical.
The counts use one Kekulé form for aromatic circles. Formal charges and
explicit isotope labels carry through to the fragment. Charged fragments
include the electron mass correction, and the readout remains in Da.

The preview groups isotopes of equal nominal mass at their
abundance-weighted mean mass. It shows up to 12 peaks and approximates
very broad envelopes. The cards describe the cuts you draw. They cannot
predict which fragments an instrument will produce or their relative yields.

## Limits

- A metal bonded through a ring centre can fall outside the ring's bond
  graph. The intact and fragment previews flag these contacts so you
  don't get a mass for only part of the complex.
- In **Properties → Identity**, a partial selection shows its formula and
  identifiers with recalculated implicit hydrogens at cut bonds. Generate a
  name or place a name only after selecting a complete supported molecule.
- Attachment points and crystals retain their composition notices. Identity
  does not present ordinary molecular identifiers for those scopes.
- Unavailable identifiers cannot be copied. Clipboard access can be refused;
  the status reports success only after the clipboard confirms the write.
- Names are generated on request. A changed drawing or selection cannot reuse
  a generated name for another molecule. Existing custom names and linked
  property captions keep their current file representation.

## Implementation notes

The card reads the revision-, file-epoch-, and atom-scoped Properties analysis.
Local naming uses the existing bounded name generator and identity validation.
The original caption, alias-caption and linked-property actions handle
placement. Clipboard text is frozen when requested and published through the
existing native transport or the browser clipboard promise; completion belongs
to its originating tab. This change adds no document fields or file version.
