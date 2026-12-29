# Document drawing styles

Click the combined preset and color theme button in the status bar, such as **JACS · Publication**, to open both selectors. Under **Drawing style**, choose a journal preset or one of [your saved styles](#save-your-own-styles) to apply its dimensions. Choose **Manage styles…** below the lists, or **Properties → Edit drawing style…**, to open the detailed editor.

Under **Settings → Appearance**, **Default drawing style** and **Default color theme** each start at **Remember last used**. The first blank drawing uses **JACS / ACS** and **Publication**. After you apply a style or theme, new drawings use that choice even after a restart. Opening a drawing, switching tabs, and using Undo or Redo leave the remembered choices alone.

To always start with a particular style or theme, choose it in the corresponding dropdown or import it there. The drawing style dropdown also lists your saved styles. For example, you can fix the drawing style at **Nature** while continuing to remember the last color theme. **Restore defaults** returns both settings to **Remember last used** and keeps imported styles and themes.

Choose **JACS / ACS**, **ACS Document 1996**, **Nature**, **RSC**, **Angewandte**, or **SYNLETT / SYNTHESIS**. Each journal choice follows publisher instructions or an official download and has a **Publisher instructions ↗** link in the panel. See [journal settings and publisher sources](journal-drawing-presets.md).

Direct journal selection applies the preset immediately, scales existing geometry with its bond length, and updates matching fonts and strokes in one Undo step. **Manage styles…** opens the editor with the current settings; customized settings display as **Custom** in the selector.

The editor keeps the current draft’s dimensions so you can edit and export a reusable style. The panel previews a sample structure while the document stays unchanged. The bottom **Save** icon applies the draft to the drawing in one Undo step; **‹ Properties** leaves it unapplied. The fixed footer keeps **Import**, **Export**, and **Save** icons visible while settings scroll.

## Settings

The main controls set the label font, label size, nominal bond length, and line width. **Advanced stroke settings** exposes bold/wedge width, label margin, hash spacing, multiple-bond spacing as a percentage of nominal bond length, and crossing clearance. Physical dimensions are independent of screen zoom. [PNG file export](figure-export.md) uses up to 1200 dpi, reducing resolution for large drawings while retaining physical size.

**Crossing clearance** is the extra white space around a front stroke where a rear bond or aromatic ring curve passes behind it, on top of both strokes' half-widths. It applies to single and multiple bonds, wedges and ring circles or curves, and follows the existing **In front** / **Behind** order and 3D depth. All built-in presets use 0.8 pt. You can set the clearance as low as 0 pt for dense 3D or projected structures. Very small values still leave room for round line ends, hash bars and wavy bonds. A shallow crossing interrupts the rear bond over a longer stretch than the clearance itself. **Label margin** is separate and sets only the space between atom labels and bonds. The sample preview includes a crossing so you can judge the gap before saving.

Native documents, `.reshiki-style` files and ReShiki CDXML keep the saved clearance. Files without a stored value open with 1.1 pt. This includes binary ChemDraw CDX and CDS, which have no crossing-clearance property.

When the label margin would leave a wedge, hash or bold bond shorter than twice the bold width, such as Ru–Cl in a metal complex, ReShiki reduces the margin for that bond to a hairline gap at the label ink if this gives a longer bond at least as long as the bold width, so it still reads as a wedge or hash.

**Center chain double bonds** draws automatic double bonds outside rings with two strokes centered on the bond axis. It is off by default: substituted chain doubles then offset toward an attached ring or, when no attached ring selects a side, the side with more substituent bonds, including unlabeled terminal =CH₂. Equal counts use the stored bond direction as described in [bond tools](bond-tools.md); terminal heteroatom doubles such as C=O remain centered. Apply changes the setting in the document in one Undo step. Ring double bonds and individually chosen double-bond placements retain their own placement rules. Native documents and `.reshiki-style` files retain this setting; ChemDraw exchange does not map it to a document setting.

**Dimension units** chooses points (`pt`), millimetres (`mm`), or centimetres (`cm`) for the editor's six physical fields: bond length, line width, bold width, label margin, hash spacing, and crossing clearance. A bare number uses the unit shown beside the field. An explicit suffix overrides it: `0.5 cm`, `5mm`, and `14.173228346456693 pt` describe the same bond length. Use a decimal point, with no grouping separators; scientific notation and spaces before the suffix are accepted. Label size always uses points (a bare number or `pt` suffix), and bond spacing remains a percentage. Other tools retain their labeled units.

The preferred unit is remembered across editor sessions and application restarts. Changing it reformats the draft without resizing or dirtying the drawing, changing a preset, or adding an Undo step. Stored styles and drawings continue to use points; old files retain their physical size. The editor preserves exact values while switching units rather than repeatedly converting rounded display text.

Typing updates only the sample preview when the complete draft is valid. Enter validates and formats the current field; it does not apply the draft to the drawing. Moving focus leaves typed text intact. Unfinished entries such as `1e`, `5.`, or `5 m`, unsupported units, and invalid ranges prevent Save and Export. Finish an invalid dimension before changing its displayed unit. Escape or **‹ Properties** discards the draft; a chosen unit preference remains. Drafts in other tabs adopt the preference when revisited, except an unfinished dimension keeps its original unit labels and text until corrected and committed with Enter.

Atom labels without individual font overrides inherit the document style. **Update matching text and strokes** also updates existing captions, atom font overrides, arrows, and graphics whose settings match the old style. Different font families, sizes, and line widths remain unchanged. Colors, bold/italic formatting, and chemical connectivity are retained.

**Scale layout with bond length** is off by default. With it off, existing positions stay fixed and the new bond length is used for subsequent drawing. With it on, object geometry scales around the drawing center by the ratio of new to old nominal bond length. This includes molecular coordinates, annotation positions, arrow paths, and graphic geometry. Paper dimensions and margins stay fixed; explicit text sizes and line widths follow the separate matching-settings option. This is a proportional layout change, not molecular cleanup.

## Save your own styles

1. Open **Manage styles…**. It starts from the current drawing's style.
2. Change any settings, then type a name in **Style name**. Built-in names such as **Nature** are reserved.
3. Click **Save as new style**.

The style then appears after the built-in presets in the status bar chooser, in the list at the top of the drawing style panel, and under **Settings → Appearance → Default drawing style**.

To change a saved style, choose it in the panel, edit it, and click **Replace saved style**. To rename it, type the new name and click **Rename**. **Delete** removes the style you chose, and is available while the name field shows its name. These buttons leave the drawing and its Undo history alone, and drawings that use the style keep their own copy. If you delete the default style, new drawings use the last style you applied.

Each style is a `.reshiki-style` file in the `styles` folder of ReShiki's data folder. Deleted styles move to `styles/.deleted`. You can add a style by copying its file into the folder and restarting ReShiki. If two files have the same style name, the list adds the file name to one of them; rename it in the panel to give it a name of its own. A copied file never replaces your default style, even if it has the same name. While the default's own file is missing or cannot be read, new drawings use the last style you applied. A file that ReShiki cannot read stays there unchanged.

Styles you imported in earlier versions move from `appearance.json` to this folder at the first start, with their names and your default. If a style cannot be moved, it stays usable in `appearance.json` and ReShiki tries again at the next start. Earlier versions do not read the `styles` folder.

## Reuse a style

The footer **Export** icon saves the panel settings as a `.reshiki-style` file without changing the drawing. The **Import** icon opens a saved style into the preview; the **Save** icon still applies it to the drawing. A style file contains settings only, not molecules or page contents. Native style files are validated before use and limited to 64 KB. **Import** also accepts ChemDraw `.cds`, `.cdx` and `.cdxml` files up to 16 MB, including older journal stationery. It extracts the document label font and bond dimensions; artwork, page layout, colors and separate caption settings are not imported.

[Journal settings and publisher sources](journal-drawing-presets.md) explain the publisher-based choices and compare their actual drawings in ReShiki and ChemDraw. Complete stationery documents combining page layouts, objects, and styles are not imported by this panel. To open supported artwork from binary `.cds` stationery, use **File → Open** or drop the file on the canvas. Multiple top-level drawing spaces are placed in rows, in page order; original paper settings are not retained.

## Persistence and exchange

Native document format 14 and later store drawing settings. Supported older documents open with the historical JACS / ACS settings. Saving a clearance other than 1.1 pt uses native format 35 or later, readable by ReShiki 0.15.0 and later when the drawing's other features are supported. Cleanup, aromatic display changes, copy selection, recovery, and Undo/Redo retain the document style. Assistant previews use the current style.

SVG, PDF, and PNG use the same styled scene as the canvas. Supported CDXML/CDX document-level fonts and bond dimensions are written and read in physical units. Import preserves the declared physical size instead of normalizing every molecule to 14.4 pt bonds. A style's descriptive name is native metadata; editable exchange may call it **Imported style**. Pasting into an existing document uses the destination's bond style while retaining supported explicit object overrides.

Imported documents can therefore be larger than before when their source declared larger bonds. That reflects their actual publication size. Journal recommendations may cover additional requirements beyond these supported drawing settings.

## Verification

Regression checks cover native save/reopen, style-file validation, physical editable exchange, chemical identity, aromatic circle ownership, cleanup, explicit overrides, optional scaling, invalid-input rejection, stale drafts, default resets, and a single Apply/Undo/Redo transaction.

The interface was rendered offscreen at 1280 × 820 and 1040 × 680. Pointer events verified that Apply remains visible and clickable at both sizes. Snapshots are under the ignored `artifacts/document-style-qa/` directory. These checks do not replace a full native desktop acceptance pass.

## Canvas colors and interface appearance

The combined status bar button opens separate **Drawing style** and **Color theme** lists. Choosing a color theme keeps journal dimensions unchanged. The Sun/Moon button beside it in the bottom status bar shows the current canvas mode; click it to switch between white and black paper. The brightness you choose is remembered for new drawings and the next launch. Opening a saved drawing keeps that drawing’s canvas brightness, and Undo/Redo changes only the drawing. These controls are also available in **Page setup…**. They do not change bond dimensions, font sizes, or bold formatting.

The color theme offers:

- **Publication**: neutral black labels on light paper, white labels on dark paper.
- **Presentation**: vivid Jmol hues with 50% OKLCH lightness and 200% of Jmol chroma on light paper; 70% lightness and 100% chroma on dark paper. RGB gamut mapping and contrast checks keep the final colors usable. Carbon, hydrogen, and bonds stay neutral unless individually recolored.
- **Pastel**: a softer, lighter version of the same Jmol hues, with label contrast maintained on light paper and gentle tints on dark paper. Carbon, hydrogen, and bonds stay neutral.
- **Jmol**: the [Jmol CPK palette](https://jmol.sourceforge.net/jscolors/), using the published [element color table](https://jmol.sourceforge.net/jscolors/jmol_constants.js) for H through Mt. Later elements retain neutral colors. Canvas labels adjust brightness only when necessary for a 5:1 target against the paper, including white hydrogen and yellow sulfur on light canvases.
- **VESTA**: the element colours of [VESTA](https://jp-minerals.org/vesta/) (K. Momma and F. Izumi), from pymatgen's [ElementColorSchemes.yaml](https://github.com/materialsproject/pymatgen/blob/master/src/pymatgen/vis/ElementColorSchemes.yaml) (MIT), for H through Mt; later elements retain neutral colors. Canvas labels adjust brightness for contrast in the same way as Jmol.

Presentation and Pastel derive their light and dark palettes from the same Jmol table, covering H through Mt. Their tiles include the corresponding neutral carbon and hydrogen shades; canvas labels keep those two elements black or white. Elements beyond the source table retain neutral colors. Selecting a theme replaces atom color overrides, including pasted atom colors, while preserving typography and geometry. You can assign individual colors afterward; choosing a theme again resets them. New atoms automatically follow the theme. Ink and palette colors follow the canvas brightness, custom colors stay exact on both canvases, and raster pictures keep their original pixels. The color button and **Color** box show the colors as they appear on the canvas.

The periodic table and quick atom buttons use colored tile backgrounds with regular-weight, high-contrast symbols. Jmol tiles derive their backgrounds from its published element colors; canvas label brightness adjustments do not change those tile hues. A thicker outline identifies the selected element.

Color theme edits are saved with the document and participate in Undo/Redo. Canvas brightness stays out of Undo history. File exports (PNG, SVG, PDF and ChemDraw) and printing include the canvas background and visible colors. Copies always have a transparent background: Copy Image retains the visible ink in PDF/PNG/SVG, and editable ChemDraw copies retain those object colors without adding a page rectangle. Pasting between ReShiki drawings adds no background either; Ink and palette colors take on the receiving canvas.

**Settings → Appearance → Interface** controls only the surrounding interface: **Match canvas**, **Light**, or **Dark**. The preference is remembered between launches and never changes the drawing, document history, clipboard, or exports. There is no separate dark drawing preset.

### Palette colors

Swatch colors come from the theme's palette: eight named hues (Red, Orange,
Amber, Green, Teal, Blue, Indigo, Purple) plus **Ink**, which is black on the
light canvas and white on the dark one.

- The **Strong** row colors bonds, text and strokes; the **Tint** row colors
  fills and ring interiors.
- Built-in swatches share the same OKLCH lightness across a row on a given
  canvas. In **Manage themes…**, click one swatch to give just that slot a
  custom color. Objects painted with that swatch follow it.
- **Edit hues…** moves a whole hue in 10° steps. Choose a column, then a chip,
  or press ← and →. Moving a hue regenerates its Strong and Tint swatches
  for both canvases, including any custom colors on that hue. The other hues
  keep their overrides. The drawing previews the change. **Create theme** or
  **Update theme** saves it for this drawing and for new drawings. Choose
  **Cancel** or click outside the panel to discard the preview.
- Ring tints keep white bonds at 5:1 contrast on the dark canvas. Automatic
  element labels adjust their lightness to 5:1 against the paper and every
  ring fill behind them. Explicit atom colors are kept.
- Structures, arrows, text and shapes on a filled shape take the ink of the
  canvas that suits the fill: black on a light card even on the dark canvas,
  white on a dark card on the light one. The topmost fill under an object's
  middle decides. Palette tints follow the canvas, so this mostly concerns
  custom and Ink fills.

### Custom colors

To recolor the selection, open **Color** on the style bar and choose a swatch.
For a single object, right-click it and choose the first color command. A click
on a preset applies it immediately. For an exact color, compare the old and new
colors in the picker, then choose **Apply** to change the drawing. **Cancel**
leaves the artwork unchanged.

When **Color** shows **Mixed or no color**, the picker starts with a recent
color or the theme's blue. **Apply** gives every item in the chosen scope
that color. Choose **Cancel** to keep the mix.

![The bond picker shows separate chroma and hue sliders with lightness locked to 50%](images/color-studio/bond-picker.png)

- Right-click a nitrogen label and choose **Edit atom color…** to change that
  label alone. Choose **Edit element color in theme…** to change every nitrogen
  label that follows the theme. **Use theme color** removes a local override.
  When several commands apply, open **Color options** for the rest, including
  editing just one bond inside a selection.
- Choose **Shape strokes** or **Shape fills** to change just one part of a shape.
  **Remove fill** leaves the shape transparent. **Swap line and fill** exchanges
  the two colors of each filled shape.
- **Color picker…** opens in **OKLCH** with **L** (perceptual lightness)
  locked to the active theme. **Theme L** uses the **Strong** row for bonds
  and labels and the **Tint** row for fills and highlights. For example, in
  Presentation a black bond starts at **Theme L 50%** on the light canvas
  and **70%** on the dark canvas. Opening the picker leaves the bond unchanged.
- Drag **C** (chroma) to move from gray to a more vivid color. Drag **H** (hue)
  to move around the color wheel. Both sliders keep **L** steady. Use the
  locked color plane to change both at once. Click the padlock to choose a
  different lightness. The light and dark canvases have independent locks.
  Hatching marks colors outside sRGB. The picker reduces chroma to fit.
- To use an exact color, enter a hex value, switch to **RGB** or pick a saved
  color. **Theme L** takes effect when you next edit **C**, **H** or the
  locked color plane. Custom object colors keep the same RGB values on both
  canvases.
- The color button beside a hex field in Properties opens the same picker.
  Choose **Saved**, **Document** or **Recent** to reuse a color, or use the
  eyedropper to sample the drawing. Sampling a palette color for a bond or
  shape keeps its theme link. Editing it turns it into an exact color.

[See the atom's right-click menu](images/color-studio/right-click.png) or
[the line and fill controls for a shape](images/color-studio/shape-fill.png).

**Recent** holds the last eight custom colors used in the drawing. To reuse a
color in other drawings, choose **Save swatch…** in the picker or **+** in
**Saved**, type a name and press Enter. A saved swatch keeps the exact color
you see, even if you change themes. Choose **…** beside a saved swatch or
right-click it to edit, rename or remove it. Earlier artwork keeps its colors.

**Document** lists explicit colors in this drawing. A linked swatch and a fixed
color remain separate even if they currently look identical. The count beside
each color shows how many objects use it. Choose **…** and **Edit … uses** to
replace that paint throughout the drawing in one undo step. Choosing a preset
keeps the objects linked to the new swatch. Applying an exact color makes them
independent of the theme. Choose **Edit in theme…** to change the definition
of a swatch itself.

![The Document palette counts uses of each linked swatch and exact color on a dark canvas](images/color-studio/document-colors.png)

Colors imported or pasted from ChemDraw keep their source appearance. Black
imported or pasted onto the light canvas becomes Ink.

Drawings from earlier versions turn their old swatch colors into the matching
palette colors and keep every other color as it appeared. Earlier versions
showed custom colors lightness-flipped on the dark canvas, so an older
dark-canvas drawing stores the flipped colors once when it is opened, pasted or
restored.

### Colors in copies and exports

- Copy and paste between ReShiki drawings keeps palette colors and Ink, so
  pasted objects follow the receiving drawing's theme, canvas and hues.
- Exports, the clipboard and CDX/CDXML write colors as they appear. Copies
  leave the area outside the drawing transparent; a colored ring interior is
  part of the drawing.
- ChemDraw drops fills hidden inside contracted abbreviations, so CDX/CDXML
  export and editable copies expand abbreviations that contain filled rings.
  Other abbreviations stay contracted, and the ReShiki drawing is unchanged.

## Highlight parts of a structure

Select atoms or bonds, open the style bar's **Color** menu, and choose **Apply to → Highlights**. Choose a **Tint** color to place a persistent halo behind atom labels and a wide rounded underlay behind selected bonds. A bond is included when both of its atoms are selected. Use the crossed-out swatch, **Clear highlights**, to remove the selected highlights. Ordinary text and bond colors remain separately editable; highlighting does not change chemical identity or bond order.

Highlights stay with the atoms and bonds when moving, resizing, copying or deleting them, and Apply/Clear each form one Undo step. Coloring a contracted abbreviation paints its visible label and any unhighlighted internal atoms and bonds. Its font, size, emphasis and text color are separate from the internal atom styles, which reappear when the label is expanded. Existing internal colors are retained, including a differently colored anchor; expanding the label reveals them. Replacing a highlighted label with another chemical preset carries its label color to the new fragment. When atoms or bonds are joined, the destination keeps its highlight, or inherits the source highlight if it had none.

Palette highlights follow the drawing's theme and canvas; custom and imported highlight colors stay exact, including black. Automatic label and bond ink adjusts for the highlight background, while manual foreground colors retain their precedence. Choosing another theme keeps the highlights and follows the existing rule of resetting manual atom ink.

Native files and ReShiki clipboard data retain editable highlights. SVG, PDF, PNG, image copies and print output use the same halo geometry; surrounding clipboard pixels remain transparent. CDXML/CDX store native atom, bond and contracted-label highlight colors independently of foreground ink. An abbreviation with only an internal anchor highlight may be expanded in an exported copy to avoid adding highlight colors to other members; the source drawing stays contracted. New saves use document format **30**. Older drawings still open; ReShiki 0.13.0 and earlier reject these newer files explicitly instead of silently removing unsupported content.

## Share styles and themes

The drawing-style panel’s **Export** icon menu offers **ReShiki style** (`.reshiki-style`) or **ChemDraw CDS** (`.cds`). Both contain label fonts and bond dimensions, without canvas theme colors, artwork or page layout. ReShiki style files preserve all supported settings exactly; CDS dimensions use ChemDraw's binary precision. Load either through the **Import** icon.

### Edit a theme and use it for new drawings

1. Open the combined preset and theme button in the status bar and choose
   **Manage themes…**. Start with a built-in theme, a saved theme, or an import.
2. Click an element in the preview table. Edit its label or its periodic-table
   tile. You can also select a Strong or Tint swatch or either orbital phase.
3. Choose the light or dark canvas. A light edit suggests a matching color
   at the theme's dark lightness for that row. If the result would make white
   ink hard to read, the editor darkens the suggested Tint to keep 5:1 contrast.
   Edit the dark color to keep it independent, or choose **Match dark to light**
   to link it again. **Revert Light** or **Revert Dark** restores the color
   you started editing. **Reset** restores the selected color from the base.
4. Choose **Create theme** to save a copy of a built-in preset, or **Update
   theme** to save changes to the selected custom theme. This applies the
   theme to the current drawing and sets it as the default for new drawings.
   Choose **Settings → Appearance → Default color theme** to change the default.

Theme files store the two colors. If a manually chosen dark color exactly
matches the automatic suggestion, it can follow the light color again when
you reopen the theme.

![Editing nitrogen in Presentation shows the light and dark previews side by side](images/color-studio/element-theme.png)

In the [dark canvas example](images/color-studio/dark-theme.png), the nitrogen
color was edited separately with **Theme L** locked to 70%.

To reuse a color, pick a swatch under **Use a color** in the theme editor.
**Document** takes the color as it appears on the drawing's canvas. **Saved**
and **Recent** use your stored colors. Only sources with colors appear.
The swatch changes the draft only.

While editing a draft, **Undo** and **Redo** step through the draft's changes.
You can undo **Discard** while the editor is open. If you return to the drawing
without saving, **Manage themes…** can reopen the draft until you quit ReShiki.
If you save another version of the same theme, restoring the older draft
keeps your edits in a separate copy. Choose **Create theme** to save both
versions. The copy starts a new undo history.

Saving keeps local object colors. After saving, **Undo** reverses the change to
the drawing. It leaves the library and the new-drawing preference as saved.
Other drawings keep their embedded copies even if a library theme changes or
is deleted.

**Generate palette** builds a starting palette from a reference such as Jmol,
VESTA or a saved theme. Adjust lightness and chroma separately for each canvas.
The editor keeps colors that you edited individually. **Import** previews a
`.reshiki-theme` file. **Export** writes both palettes without changing the
drawing, its journal style or the library.

Themes accept exact sRGB byte triplets or OKLCH values. RGB is the portable output format; OKLCH is the authoring model used for hue-preserving tone changes and sRGB gamut mapping. Presentation and Pastel use separate lightness/chroma settings, with lower chroma for Pastel. Tile surfaces and regular-weight symbols use separate roles, so a pale tile does not imply pale text. Automatic labels target 5:1, with 4.5:1 as the minimum when custom backgrounds constrain the solution. Focus and selection outlines target 3.2:1. These thresholds are tested on the final RGB values, not inferred from OKLCH lightness.

Explicit colors remain exact. Properties reports atom labels that fall below 4.5:1 against the paper or associated ring fills; this check does not cover arbitrary overlapping artwork. Transparent copies retain visible ink, so readability on an unknown slide background cannot be guaranteed. Preview using the intended light or dark canvas before copying.

See the [theme library contribution guide](https://github.com/Ameyanagi/ReShiki/tree/main/presets/themes) for the file format, validation command and GitHub contribution process. The color-role approach draws on [Radix's role scales](https://www.radix-ui.com/colors/docs/palette-composition/understanding-the-scale) and [Material Color Utilities](https://github.com/material-foundation/material-color-utilities). Generation uses [OKLab/OKLCH](https://bottosson.github.io/posts/oklab/) and contrast validation uses [WCAG relative luminance](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) as an engineering baseline.
