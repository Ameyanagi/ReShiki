# Clipboard

**Cmd/Ctrl+C** normally requires a selection. While **Export** is visible it runs **Copy for Word & PowerPoint** with the panel’s background and editable drawing choices. With nothing selected, that copies the full drawing. The panel shows the scope and setting, and the status bar reports the scope and whether the pictures actually carry an editable drawing.

For figures you plan to share, choose **Export → Publication copy**. It copies the selection or, if empty, the whole drawing as pictures only. It leaves out the private ReShiki drawing, ChemDraw data and molecular text even on desktop. Review the visible content yourself and include any required credits separately. Editable pictures can retain equipment author and license information.

On desktop, **Cmd/Ctrl+C** copies the drawing for ReShiki, ChemDraw, Office and image apps. It offers editable drawing data and image alternatives. On Linux it also puts the selection's SMILES on the clipboard as plain text, the same text **Copy SMILES** gives, so a plain-text box gets the SMILES while LibreOffice, browsers and ReShiki still paste the drawing or picture. A reaction, or a selection without molecules, gets no text. Windows and macOS Copy has no plain text, because Excel and PowerPoint would paste the text instead of the drawing ([why](clipboard-compatibility.md#why-copy-has-no-text-on-windows-and-macos)). **Cmd/Ctrl+X** cuts only after the clipboard write succeeds. **Cmd/Ctrl+V** inserts supported drawing data as one undoable edit. The private ReShiki representation retains the full supported document model, including groups and custom presentation fields.

Use **Ctrl+Shift+C** / **Cmd+Shift+C**, or **Copy as image** in the command palette, for a picture of the selection. With nothing selected, it copies the whole drawing. On desktop this supplies PDF, PNG and SVG, plus EMF on Windows. The [browser](#in-the-browser) offers PNG and, where supported, SVG. The PNG uses the copy resolution, 300 dpi unless you change it in [Settings → Copy & export](figure-export.md#png-resolution). Every SVG that ReShiki puts on the clipboard draws its text as outlines, so an app that pastes the SVG shows the labels as drawn even without ReShiki's fonts. On Windows, large raster previews use a lower resolution to fit clipboard and picture limits, with a notice showing the actual DPI. Resolution metadata preserves the physical size; editable drawing data and vector formats keep their precision. A raster-only drawing representation also carries explicit publication-size bounds for compatible drawing applications. Other apps get a picture without editable atoms or bonds. While **Include editable drawing** is on in **Settings → Copy & export**, the PNG, SVG, PDF and Windows EMF also carry the ReShiki drawing, so a picture copied back out of an app that keeps the picture unchanged restores the editable drawing; see [Keep the drawing editable inside a picture](figure-export.md#keep-the-drawing-editable-inside-a-picture). Within the 2 MB compressed limit, desktop Copy Image also supplies a separate ReShiki drawing even with embedding off. Browser Copy Image needs embedding on to restore an editable drawing. View aids such as grid, rulers and crosshair are excluded.

Opening, importing, copying and pasting an existing drawing preserve its authored
layout. Paste places the incoming objects with one common translation; it does
not standardize unequal bonds, rotate molecules, fit arrows or reposition linked
captions. Background label updates and **Recalculate** also leave geometry in
place. Chemical and drawing edits still update their linked objects, and explicit
**Clean Up** remains available.

Pictures use the canvas colors with a transparent background by default. Choose another background in **Settings → Copy & export**, or for one copy with **Copy image on** in the right-click menu. Its **Editable drawing** row also puts the drawing in, or leaves it out of, that one copy. See [Background](figure-export.md#background).

[Clipboard compatibility](clipboard-compatibility.md) lists what each app receives on Windows, macOS, Linux and in the browser, and the exact clipboard formats. For example, on Windows use Copy Image for new Outlook and other web-based apps.

## What Paste uses

**Cmd/Ctrl+V** tries the available formats in this order:

1. ReShiki drawing data.
2. ChemDraw CDX, then CDXML.
3. MOL, then SMILES offered as chemical formats.
4. An Office selection containing the original figures, then an Office SVG or EMF with a drawing.
5. A PDF or SVG that carries a ReShiki drawing. These come before a PNG that another app may have redrawn.
6. On macOS, a local file copied from Finder.
7. Plain text that imports as chemistry, including MOL, SMILES, reaction SMILES, InChI, RXN, CDXML or ReShiki clipboard JSON.
8. PNG, TIFF, JPEG and WebP pictures. A PNG carrying a drawing restores its editable objects.

On Windows, drawings embedded in Office objects are tried first. If a format fails,
Paste tries the next one. After an editable drawing fails, it skips SMILES,
reaction SMILES, InChI and names that would generate new coordinates. It still
tries alternate drawing formats, MOL with supplied coordinates, and pictures;
picture fallback reports that the editable drawing could not be imported. A
clipboard containing only chemical text can still generate a structure normally.
PDF and SVG pictures without a ReShiki drawing need conversion to PNG. If every
available format fails, Paste explains the problem. For a drawing from a newer
version, the message asks you to update ReShiki. **Import → Paste picture** prefers
pictures even when editable formats are present, and always inserts a picture,
even from a PNG that carries a drawing.

## Copy chemical text

To paste a structure into a text field such as SciFinder's, select it and use **Cmd/Ctrl+Alt+C**. With no selected reaction arrow, this copies molecular SMILES. With one clear reaction arrow and complete participants, it copies bounded ChemDoodle reaction JSON. Explicit reaction roles take precedence; an unassigned forward arrow can supply roles from the molecules' positions for this copy only. Ambiguous or unsupported chemistry leaves the previous clipboard intact and reports the reason. See [reaction selection rules](reactions.md#copy-a-drawn-reaction) and the [SciFinder handoff](scifinder-handoff.md).

**Cmd/Ctrl+Alt+O** copies MOL text. Both text shortcuts require a selection. Select the complete molecule to avoid exporting only a fragment.

The command palette's **Copy SMILES**, **Copy CDXML** and **Copy MOL** rows copy the selection, or the whole drawing when nothing is selected. Their keyboard shortcuts still require a selection.

## Copy as

Right-click and choose **Copy as…** to choose one format: **PNG**, **SVG**, **PDF**, **3D model (GLB)**, **STL**, **MOL**, **SMILES**, **SMARTS**, **InChI**, **Name**, **CDXML**, **CDX**, **RXN · V3000**, **Reaction SMILES**, or **ChemDoodle JSON · reaction**. The submenu says **selected objects** when there is a selection and **whole drawing** otherwise. For pictures and chemical formats it uses the same selection rules as ordinary Copy, retaining required abbreviation and attachment members. Use **Select molecule** to pick the rest of a partially selected molecule.

On desktop, select one stored 3D model or its molecule and choose **Copy as… → 3D model (GLB)** or **STL**. Paste the copied file into a folder in the system file manager. GLB uses the current model style, orientation and hydrogen visibility. STL uses the longest dimension set under **Export**, which defaults to 100 mm. In the browser, save a file from **Export**. [3D model export](figure-export.md#export-a-3d-model)

![The Copy as menu for the same selected caffeine model before and after GLB and STL were added.](images/3d-model-export/copy-as-glb-stl.png)

**Name** requires one complete connected molecule and generates its name locally, accepting it only when parsing the name reconstructs the same structure. It copies unchanged plain text alongside HTML with italic descriptors and superscript element locants, and RTF in the desktop app. **Copy name** in the Chemical names inspector uses the same rich text formats. **Copy formatted name** puts Unicode formatting directly into the text. Text fields can use the plain name, while rich text editors can retain its typography.

PNG, SVG and PDF copy the visible figure without the canvas background. Molecular formats copy chemical data, not captions or figure layout. Select a molecule within a reaction for MOL, SMILES or InChI. RXN and reaction SMILES require one complete, explicitly defined reaction with reactants and products; a drawn arrow alone does not assign roles. The submenu explains unavailable formats. CDXML and CDX use the strict drawing exporters and do not silently substitute a picture when a feature cannot be represented.

A text-label refusal names the first label and counts any others. It suggests
ordinary **Cmd/Ctrl+C** as an editable-copy alternative and native `.rsk` to keep
the complete drawing. Ordinary Copy can still use its documented picture
fallback when editable exchange is unavailable. Inner ring curves have their
own refusal. Long status messages show a visible **…** beside the text; hover
over the message or that cue to read the full explanation.

Conversion finishes before the clipboard changes. If conversion fails, or the drawing or selection changes before it is ready, the previous clipboard stays intact. Format warnings appear in the copy receipt. Switching tabs keeps the request with its source drawing; closing that tab before preparation completes discards it. No drawing, selection or Undo history is changed by Copy as.

**ChemDoodle JSON · reaction** prepares plain text for a compatible sketcher's explicit JSON import, using the [published ChemDoodle JSON schema](https://web.chemdoodle.com/docs/chemdoodle-json-format). It preserves reactant/product membership through the arrow's atom-ID references, molecular connectivity, coordinates, charge, isotopes and attached hydrogen counts. Separate explicit H atoms remain separate. It currently requires one forward reaction, one connected molecule per participant and coefficients of one. Valid aromatic molecules use Kekulé single/double bonds with preserved attached hydrogen counts. Agents, atom maps, stereo (including stereo inferred from geometry), radicals, special bonds, attachment atoms and collapsed abbreviations are rejected before the clipboard changes. Captions and drawing styles are omitted with a visible receipt notice. The copied text does not contact CAS or submit a search; see the [manual SciFinder handoff](scifinder-handoff.md).

Text formats also provide ordinary clipboard text. On platforms without native clipboard support, **SVG text** copies the SVG markup; PNG, PDF and CDX remain unavailable and can be exported as files instead. **Copy as** remains an explicit choice of format. The chemical-text, MOL and CDXML shortcuts use the same conversion and warning handling, and require a selection.

Tracked in [#110](https://github.com/Ameyanagi/ReShiki/issues/110). Clipboard recipients choose which offered representation they accept; a successful copy does not establish that another application imported it correctly.

## Edit a SMARTS query

In **Import → SMARTS**, paste `[#6;R](=[#8])` and choose **Insert**.
The carbon label includes the ring test `R`. Select that atom, press **Enter**
and change its label to `[#6;!R]` to require a carbon outside a ring.
Select the bond to see its SMARTS constraint in the inspector. An omitted
bond allows either a single or an aromatic bond. Choose **Single** to
require a single bond.

![The edited SMARTS query with !R on the carbonyl carbon](images/smarts/non-ring-carbonyl.png)

Choose **Copy as SMARTS** in the command palette or **Copy as… → SMARTS**
in the context menu. A selection copies just that part of the query. Clear
the selection to copy the whole drawing. Save as `.rsk` to keep the editable
query. To write a `.smarts` file, choose **Export → Structure → SMARTS**.
Reopen the file with **Open**. See the
[supported expressions and CLI examples](agent-cli.md#smarts-queries).

## Office and macOS

On Windows, normal Copy with editable pictures enabled can supply an editable Office object with the copied drawing and a cached preview. Double-click opens ReShiki; **Ctrl+S** updates the open Office document. Copy Image supplies a static figure whose SVG text, as on every platform, is converted to outlines to preserve label placement. SVG file export, the agent tools, `reshiki --cli` and the Python package also outline text by default; **Keep text editable** in **Export → Picture**, `svg_text: "live"`, `--svg-text live` and `text="live"` keep it as text ([Text in SVG files](figure-export.md#text-in-svg-files), [Missing fonts](typography.md#missing-fonts)). [Office editing steps](https://reshiki.com/guide/windows/#copy-editable-drawings-or-pictures).

Windows desktop Office supports ReShiki OLE objects. Copy the object back into ReShiki to recover its native drawing; Paste picture explicitly reads its preview. Normal Copy also offers a standard bitmap, so new Outlook, Teams and browser-based apps paste a picture; Word, PowerPoint and Excel still choose the editable object. It omits standalone PNG and SVG, which Office would prefer over the object, and keeps the metafile presentation that Office requires. Copy Image gives a static picture in every application.

Normal Paste also reads supported ChemDraw CDX stored inside a Windows Office
object. In PowerPoint, select the whole embedded object on the slide, copy it,
then paste into ReShiki to recover editable atoms and bonds. Embedded drawings
are tried before the other clipboard formats. If embedded data cannot be read,
Paste tries the remaining formats, including pictures. **Import → Paste picture**
chooses the preview. [Validation and review checklist](changes/windows-chemdraw-paste-2026-10-05.md).

Clipboard PNG, PDF and SVG figures have transparent backgrounds unless you choose another one in **Settings → Copy & export**. Clipboard SVG from **Copy**, **Copy Image** and **Copy as → SVG** draws text as outlines on macOS, Linux, Windows and in the browser, and keeps the figure's physical size in points. They retain the visible ink: black bonds and labels from a light canvas, white bonds and labels from a dark canvas. The Windows editable object's EMF+ dual preview keeps bonds and outlined text as vectors. Imported pictures retain their own pixels and transparency. Open an older embedded ReShiki object and press Ctrl+S to refresh its preview, then save the Office document.

Dark editable ChemDraw copies use white bonds and labels without a background rectangle. Pasting between ReShiki drawings adds no page background; Ink and palette colors follow the receiving drawing's canvas and theme, and custom colors stay exact. **Settings → Appearance → Interface** affects only the app controls; it never changes clipboard output.

### Edit a figure from Word or PowerPoint on a Mac

1. Leave **Put the editable drawing in pictures** on in **Settings → Copy & export**. Copy the drawing from ReShiki and paste it into the document or slide.
2. To revise it, select the entire picture in Office and press **Cmd+C**. Switch to ReShiki and press **Cmd+V**. Select an atom to check that the drawing came back.
3. Edit the drawing, copy it again and replace the picture in Office.

This works when Office retains the drawing inside the picture. We verified one figure in both Word and PowerPoint, immediately and after saving and reopening the file. Keep the original `.rsk` too. Compressing or converting a picture can remove its drawing. **Paste picture** explicitly inserts the preview.

ReShiki can restore several figures from one Office selection. On a Mac, the reader restored all three copies of a figure at their positions on a PowerPoint slide, even after the deck was saved and reopened. When Office supplies no positions, ReShiki lays the figures side by side. One Undo removes the batch. On macOS, Paste also reads multiple clipboard items. The status message reports any items it skipped.

Mac Office uses picture replacement for this workflow. For compound numbers in Windows objects, Word add-in drawings or editable PNG and SVG pictures, [select the saved Office file in ReShiki](typography.md#number-figures-in-office-files). See also [Keep the drawing editable inside a picture](figure-export.md#keep-the-drawing-editable-inside-a-picture).

Editable external exchange uses the supported binary CDX/CDXML subset. It covers tested molecules, formal charges, isotopes, tetrahedral and double-bond stereo, bond/label colors, styled text, supported arrows, graphics, embedded raster pictures and nested groups. Some scientific symbols and orbitals become editable vector paths rather than retaining their original preset type. If the receiving editor asks which document settings to use, preserving the copied settings retains the source appearance.

MOL text copied from a chat or web page imports even when the copy drops leading spaces from its lines. A structurally valid drawing can be pasted even if chemical validation fails; its atoms, bonds and supplied charges are preserved, with a review notice and no molecular properties.

### Copy a figure back from LibreOffice Impress on Linux

Select the pictures on the slide, press **Ctrl+C**, then press **Ctrl+V** in ReShiki.
When Impress keeps the original figures in its drawing format, ReShiki restores
each editable drawing once, at its position relative to the others. A plain
picture in the same selection stays a picture. One Undo removes the batch.

Impress can keep a complete original behind a cropped picture. ReShiki uses
the selection's preview when a frame is cropped, mirrored or rotated, or
when the selection includes a shape it can't restore. Choose **Import → Paste
picture** to request the preview yourself.

Copying a picture back from Keynote, Pages or Google Slides remains unverified.
Keep the original `.rsk` for editing.

## Editable ligand copying

Use ordinary **Cmd/Ctrl+C** and **Cmd/Ctrl+V** in both directions. Cp and arene examples retain editable ring atoms, aromatic bond orders, perspective edges and multicenter attachment targets. The **j** shortcut adds a neutral Cp ring. If a drawing already has a hidden −1 charge on a Cp ring, CDX preserves it as an invisible charge symbol attached to the atom. Metal charges remain as entered. Returning these drawings to ReShiki reconstructs one aromatic ellipse per ring, without extra C/H labels or a duplicate curve.

The shortcut gallery is supplied as editable CDX on the clipboard even when its high-resolution PNG would be too large. Keep the `.rsk` original for complete projection depth and ReShiki-specific editing metadata.

When you open or paste a ChemDraw drawing, ReShiki keeps `R`, numbered labels such as `R1`, `X`, `Q`, `M` and `MH` as editable text on the original bonds. A warning explains that the query meaning is lost and molecular properties are unavailable. Save as `.rsk` to keep the labels. A query nickname with a conflicting element, charge, isotope, hydrogen count or radical still stops the import.

NO2/N3 group definitions retain their formal charges through the tested return copy. [Before/after captures and return-paste verification](changes/shortcut-help.md#editable-cp-and-arene-round-trips).

Styled metal contacts are also retained when chemical normalization would otherwise turn their single bonds into coordinate bonds with incompatible wedge styles. That import keeps the supplied drawing, reports that coordination assignments need review, and withholds molecular properties.

### Changes made for an external copy

| Feature                                                                 | Editable CDX clipboard behavior                                                                           |
| ----------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| Cp/arene perspective, aromatic ellipse and attachment targets           | Preserved in the tested desktop round trip.                                                               |
| Hidden ±1 charge on an aromatic carbon without other marks              | Retained as an invisible attached symbol.                                                                 |
| Numbered square-planar, trigonal-bipyramidal and octahedral assignments | The native drawing keeps the assignment. External CDX omits it and reports a warning.                     |
| Hidden charges on a metal and its dative donors without other marks     | Retained as invisible attached symbols, including in ferrocene and Fe(acac)₃.                             |
| Other unsupported hidden charge labels                                  | Shown in the external copy with their original charge values.                                             |
| R/X and other variable text                                             | Kept as an uninterpreted atom label; variable/query semantics are omitted.                                |
| ChemDraw 26 groups with numbered attachment points, such as SiMe₃       | Pasted or opened as editable structures; each numbered attachment point becomes an ordinary bond.         |
| Partial inner-ring curves                                               | Omitted; the underlying bond orders remain.                                                               |
| Perspective emphasis outside supported aromatic/Haworth cases           | Copied as plain bonds when no assigned stereocenter is affected.                                          |
| Compact groups with multicenter attachment points                       | May expand into their editable constituent atoms in the receiving editor.                                 |
| Retained 3D tilt coordinates and ReShiki-specific presentation metadata | Preserved by native `.rsk` and the private clipboard representation; not guaranteed through external CDX. |

Copy reports any applied simplifications. File export stays strict. Unsupported content beyond these conversions uses the explicitly reported picture fallback. These limits do not change the source drawing.

Ring interiors copy as ChemDraw native `ColoredMolecularArea` objects linked to
their ring bonds. The fill stays attached when atoms move, and imported fills
retain their visible RGB colors. Clipboard images still have transparent space
outside the drawing. Older ReShiki-owned filled curves remain readable when
their ownership metadata survives.

## In the browser

The browser editor uses the page's clipboard, which holds only text, HTML,
PNG and, in Chrome and Edge, SVG.

| Command                    | Clipboard contents                                                                                                                                                                    |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Cmd/Ctrl+C**             | A PNG picture of the selection, the same picture as HTML for Word, Google Docs and mail, and SMILES as text when the selection has molecules. Editable data follows the setting.      |
| **Cmd/Ctrl+Shift+C**       | The picture, with editable data if enabled and small enough.                                                                                                                          |
| **Copy as → PNG**          | The PNG.                                                                                                                                                                              |
| **Copy as → SVG**          | The SVG, and its source as text. Its text is drawn as outlines, as in the desktop app.                                                                                                |
| **Cmd/Ctrl+V**             | The first that works: a ReShiki drawing, text that imports as chemistry (SMILES, MOL, CDXML, InChI and the others above), a PNG or SVG with a ReShiki drawing, or a PNG as a picture. |
| **Import → Paste picture** | The raster picture.                                                                                                                                                                   |

When editable pictures are on, browser Copy also includes a drawing in public HTML. It omits custom theme attribution, recent colors, page setup and model import notes, but keeps equipment definitions with their credits. Other apps can read that HTML. With embedding off, normal browser Copy and Copy Image have no ReShiki drawing.

**Cmd/Ctrl+X** with editable pictures off keeps the editable selection in this browser page. Paste in the same page, including another drawing tab there, before reloading or copying again. Only a temporary identifier travels with the HTML picture. ReShiki reads it back before removing the selection. If the browser blocks that check or strips the identifier, Cut leaves the selection in place. The clipboard may already contain the picture. **Paste picture** still inserts a picture.

Browsers cannot put PDF or CDX on the clipboard, or read ChemDraw's or
Office's own formats. Use **Export** for PDF and CDX, and copy CDXML text from
ChemDraw (**Edit → Copy As → CDXML Text**) for an editable structure.

The status bar says when a copy or paste worked, or why the browser refused
it, for example when the site may not use the clipboard or the page is not on
https. A page that embeds the editor in its own iframe must allow
`clipboard-read` and `clipboard-write`.

Text fields, such as the font box, Help search, the Import boxes, captions and property fields, copy, cut and paste plain text through the system clipboard with **Cmd/Ctrl+C**, **X** and **V**, as on the desktop. Pasting into a field uses the browser's own paste, so it needs no clipboard-read permission or asynchronous clipboard prompt. The clipboard text goes directly to the focused field, including Japanese and other composed text.

## Boundaries

- Picture paste creates one embedded object and one Undo step. Native ReShiki Copy/Paste preserves a picture’s frame, orientation and transparency. For copies within the size limit, desktop Copy Image also supplies the native drawing. Normal Paste in ReShiki restores the editable drawing and **Paste picture** inserts the image. PNG paste honors resolution metadata. [Picture controls and limits](pictures.md).
- External editable exchange retains pictures as separate objects alongside chemistry, with physical bounds, rotation, transparency and groups. Reflections are stored in the picture pixels without resampling. Embedded vector/OLE-only pictures remain unsupported. [Formats and limits](pictures.md).
- Binary exchange shares the documented CDXML restrictions. Query/reaction predicates, unsupported objects and polymer semantics are not supported; enhanced stereo groups travel as `EnhancedStereoType`/`EnhancedStereoGroupNum`. External text metrics can differ. Binary paragraph line spacing is rounded to whole points; native documents and image exports retain their own precision.
- If external editable export is unavailable, Copy still provides the native ReShiki drawing, available images and a sized raster CDX picture, with a visible notice. Other drawing editors receive the picture; ReShiki recovers the editable original. Image representations that fail to render are also reported.
- The binary codec accepts up to 16 MB. Native integration limits all representations to 64 MB combined. Windows raster previews are bounded to 16 million pixels and 8192 pixels per side, so decoded Office previews and Copy Image bitmaps fit the 64 MB limit. An editable Copy leaves out its bitmap when the bitmap would not fit. macOS keeps the copy resolution, with a raster limit of 80 million pixels. Drawings with large embedded pictures or other encoded representations can still exceed the combined clipboard limit; file export remains available. The drawing inside each clipboard PNG, SVG, PDF and Windows EMF counts toward this limit, so a drawing larger than 2 MB compressed is left out of the pictures, with a notice; desktop Copy still carries it for ReShiki. With editable pictures enabled, browser Copy can still carry it in public HTML.
- Linux supports native drawings, explicit chemical formats, images and text through X11 or the focused Wayland window's standard clipboard connection. Keep ReShiki focused until Copy finishes; loss of focus or an unconfirmed write leaves a Cut's source intact. Wayland clipboard data remains available while ReShiki owns the selection; persistence after exit depends on the desktop clipboard manager. X11 uses a persistent owner process until another copy replaces it. Windows Copy Image supplies CF_DIB alongside PNG, PDF and SVG. ReShiki's own OLE objects are read as native documents; supported ChemDraw CDX can also be read from a foreign object's bounded root `CONTENTS` stream. Foreign objects are not activated, and other embedded formats remain unsupported. See the [Windows guide](windows.md).
- CDX files open like CDXML, and **Export → Structure** writes them, as does **Save as…** in the desktop app; see [Use ReShiki drawings in an ELN](eln.md). Browsers cannot put CDX on the clipboard.

Internal condensed labels such as CCl₂, CF₂ and NMe retain formula typography.
When the receiving editor returns an explicit chemical group definition with
ordered connections on one attachment atom, ReShiki preserves that definition
and both outside bonds. Plain named dummy labels remain uninterpreted text;
formatting alone does not assign chemistry.

## Verification

Native desktop tests copied a 13-atom, 13-bond aspirin drawing with red bonds and teal labels into another drawing editor, then copied it back into ReShiki. The returned binary data retained the molecular identity, counts and colors. A separate image paste retained the publication dimensions instead of expanding to the PNG's pixel dimensions. The standalone worker was launched outside the checkout.

A seven-atom, six-bond aromatic drawing that fails chemical validation was also copied into ReShiki, back into the source editor, and returned through the native clipboard as editable objects. Both binary captures are regression fixtures. Variable labels now copy as editable uninterpreted atom text; query semantics are not assigned.

A ChemDraw 26 test copied a caffeine drawing with two filled rings into ChemDraw, moved a ring atom, and copied it back. Both fills remained bond-linked native areas with the same visible colors, with no loose curves or pictures. The ChemDraw-created ring and return clipboard captures are regression fixtures in `tests/fixtures/ring-fills/`.

Automated tests cover independent native clipboard data, supported exchange fixtures, Unicode font runs, large property lengths, truncation, duplicate identifiers, invalid base64, query rejection, stale asynchronous completion and failed Cut. The raster wrapper is checked for image-only contents, unchanged PNG bytes and physical bounds. Local desktop artifacts are under `artifacts/clipboard-qa-20260920/` and are ignored by Git. These examples establish the tested subset, not universal external-document compatibility.

The macOS adapter maps the portable `chemical/x-cdxml` representation to
ChemDraw's `com.revvity.cdxml`, `com.perkinelmer.cdxml` and
`com.cambridgesoft.cdxml` types, retaining the exact UTF-8 text fallback.
[`NSPasteboardItem` requires a UTI](<https://developer.apple.com/documentation/appkit/nspasteboarditem/setdata(_:fortype:)>),
so a MIME string containing `/` cannot be passed directly. These aliases are
declared by ChemDraw 26's bundle metadata. Unique-pasteboard regressions check
the exact native types and bytes for picture and chemical format packets,
including ChemDoodle reaction text, and unchanged prior contents after invalid,
conflicting or oversized writes. The available Copy as options are listed above.
The 64 MB combined limit includes the expanded native aliases.

Linux transport tests additionally cover multi-format selection publication, a 2 MiB X11 incremental image transfer, replacement and one-shot owners, rejected oversized transfer headers, stalled recipients, and atomic rejection of invalid writes. These are isolated Xvfb and process/pipe checks; they do not establish native GUI or compositor-specific Wayland compatibility. [Transport design and test commands](../native/linux/README.md).
