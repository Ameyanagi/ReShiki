# Style toolbar and editable typography

Implemented and desktop-tested on 2026-09-20. The workflow and remaining limitations are described below.

## Editing workflow

- The persistent Style row offers searchable installed font families, point size, bold/italic/underline, chemical-formula formatting, subscript/superscript, a paragraph alignment menu and a color button. The color button opens a popover over the canvas with the theme palette (Ink and eight hues in a Strong and a Tint row, drawn on the canvas color), the last eight custom colors, and a Color box that accepts `#1F4E79`, `#17B`, `31, 78, 121`, `rgb(31 78 121)` or `oklch(0.42 0.09 250)`. For a custom color it names the closest palette color with a **Use** button and warns when the color has less than 3:1 contrast on the canvas. Escape or a click outside closes it.
- Choose Text and click the canvas to start typing. Click an existing label with Text, or double-click it with Select, to edit it in place. Select part of its text to format that range; with no text range selected, formatting applies to the whole draft. Done, Cmd/Ctrl+Enter, or a click outside the canvas editor applies the draft as one document Undo step. Escape cancels it. Undo/Redo inside the editor tracks text and formatting without changing the document history.
- New standalone neutral formulas such as `C2H2`, `C2H5OH` and `Ca(OH)2` automatically format their numbers as subscripts. Ordinary captions such as `Figure 2` stay plain. Existing captions keep their chosen format; select **CH₂** in the Style row to format them manually. An explicit formula or script choice overrides automatic detection for that editing session. Text captions do not contribute atoms to molecular properties. [Examples](changes/shortcut-help.md#automatic-formula-text).
- Selecting a label reveals the text editor at the top of the inspector. Switching inspector tabs also resets the scroll position so controls do not remain hidden below an unrelated panel's previous scroll offset.
- **Ω** in the Style row (also **Insert symbol…** in the command palette) opens the symbol picker: arrows, math, Greek, charges, conditions and marks, with up to 11 recent symbols at the top (saved in `appearance.json`). A click inserts at the text cursor and keeps the picker open; Escape or a click outside closes it and returns focus to the draft. With no draft open, the symbol starts one: at the end of the single selected caption, or as a new caption at the center of the view; the picker then closes so it does not hide the caption. Running **Insert symbol…** from the palette keeps an open draft and its cursor. While a caption is edited, a typed shortcut such as `->`, `<=>`, `+-`, `\alpha` or `e^-` becomes its symbol on its last character; one Undo restores the typed characters. Japanese keyboards can use `¥alpha` or `￥alpha` for `\alpha`; all three produce α. Yen amounts such as `¥500` and unknown commands such as `¥unknown` remain literal. Undo restores the original prefix. The table and shortcuts are in `crates/model/src/symbols.rs`. Atom labels do not expand shortcuts.
- Cmd/Ctrl+B, I and U format the selected text while the editor has focus. Font size, custom color and wrap width apply with Enter. Paragraph controls include left/center/right/justified alignment, line spacing and wrapping width in points.
- Selected atom labels accept font, size, emphasis and color. Their hydrogen counts, isotope and charge scripts remain derived from chemical data. A contracted abbreviation has its own visible label style: formatting it leaves the internal atom and bond styles intact, and expansion reveals those internal styles.
- The palette has an explicit **Color** scope: **All selected** (default), **Text**, or **Bonds**. All selected recolors selected atom labels, bonds, captions, arrows, graphics and attached number/stereo labels in one Undo step. Text limits the change to labels; Bonds limits it to bond strokes. Selected text ranges retain range-only formatting. The popover's **Apply to** menu sets the scope, and typed colors use it too.
- Click the middle of a bond to select it and both end atoms; Shift-click adds to the selection. Cmd/Ctrl+A selects the drawing, including its bonds. The selection summary includes the number of selected bonds.
- A mixed-color selection shows an empty color chip and no current swatch until a color is chosen. New resets the scope to All selected and restores the JACS defaults.
- Native format version 3 introduced text defaults and UTF-8 style ranges (retained in version 4); version 1/2 documents still open with default Arial typography. Editing, copying, cleanup, recovery and Undo/Redo retain supported styles.

The canvas, selection bounds, SVG, PDF and PNG share the rich-text layout. Chemistry cleanup preserves presentation fields by stable atom IDs. The CDXML exporter receives font measurements from the Rust renderer to position baseline anchors and centered/right-aligned captions.

## Compound labels

To refer to the same compound in several figures, give it a label separate from its name. Right-click a molecule or its linked caption and choose **Compound labels…**, or find **Compound labels** in the command palette.

1. Choose **All molecules** to start a sheet, **Selection** to work on selected molecules or **Existing labels** to leave unlabeled molecules alone.
2. For a new series, set **Start at** to the first number. Apply labels in reading order. Repeated structures share a label. If phenol, aniline and phenol appear in that order and numbering starts at 3, the captions read **3**, **4**, **3**.
3. Select one molecule and enter **3a** as the compound number. In **Custom caption**, place `{number}` wherever the shared value belongs. Use one of the three presets or select part of your own text and choose **Insert number**. Check **Preview**, then choose **Apply labels**. The shortcut is **⌘Return** on macOS and **Ctrl+Enter** on Windows and Linux. Drag the caption to place it.
4. For another figure, keep the numbered drawing open. In the new drawing choose the source tab under **Use labels from**, then set the starting number for new compounds. **Last series** continues the most recent series in this session. The source stays unchanged.

![The first and third structures share the label 3a. Only the first carries a yield.](images/compound-labels/parent-wide.png)

### One number, different captions

Each occurrence can have its own wording. In this scheme, all four drawings of phenol refer to the same compound.

| Custom caption                 | With 3a                | After changing the shared number to 7b |
| ------------------------------ | ---------------------- | -------------------------------------- |
| `{number} (81%)`               | 3a (81%)               | 7b (81%)                               |
| `{number}`                     | 3a                     | 7b                                     |
| `({number})`                   | (3a)                   | (7b)                                   |
| `{number} (R=Me)`              | 3a (R=Me)              | 7b (R=Me)                              |
| `Product {number} (81%, R=Me)` | Product 3a (81%, R=Me) | Product 7b (81%, R=Me)                 |

![Four occurrences of phenol share 3a with different surrounding text.](images/compound-labels/examples-wide.png)

Right-click any shared caption, choose **Compound labels…**, and change the compound number to **7b**. All four references in this drawing update. Yields, R groups and literal text stay with their own occurrence. To carry the new number into another drawing, apply the updated series there.

![The four phenol references now show 7b.](images/compound-labels/renumbered-wide.png)

To edit a linked caption, double-click it or select it and choose **Edit compound caption…** in **Properties**. The dialog shows the shared number separately from this caption’s wording. **Apply labels** commits both together. **Cancel** keeps the previous caption.

A label stays centered under its molecule when you change the font size. A fill or border leaves room for its padding below a name or formula. If the label would overlap a neighboring caption, ReShiki tries to wrap it at a space, keeping a parenthesized note together when it fits.

Use **Wrap width** in **Properties** to set a specific width, or drag the caption to place it yourself. A manually positioned label keeps its center when you change the font size.

![The longer caption is still linked to 7b and Properties shows the updated text.](images/compound-labels/reopened-wide.png)

Matching uses a whole connected molecule and takes account of charge, isotope, bond order, donor direction and assigned stereochemistry. Names, reaction mapping and page positions do not identify a compound. Reference molecules take part. Illustrations are skipped. If two coordination isomers differ only in their arrangement on the page, or a structure cannot be matched, use **This occurrence only** and give it a manual label. That caption reserves its number without providing a rule for other drawings.

To rename a shared number in this drawing, open **Compound labels…** on any linked occurrence and edit the number. For example, changing **3a** to **7b** also changes **3a (81%)** to **7b (81%)**. The **This drawing** source is available when numbering other files.

Reapply the series after structural edits to check the new identities. Each application is one undoable edit. A conflict leaves the drawing unchanged. Saved ReShiki drawings keep the number and the text on each side of it. Use the dialog for shared edits. Typing over a caption directly fixes its visible text. For a numeric label such as **(3a), 82%**, the number still transfers separately. If a caption includes other text, open **Compound labels** to separate it before sharing. The original **Number compound** and **Renumber** actions still number individual occurrences.

### Number compounds in files

On desktop, open the drawing with your reference labels. Choose **Number compounds in files…** from the command palette. You can also open **Compound labels…** and choose **Number files…**.

1. Under **Use labels from**, choose **This drawing** to reuse the labels in the active drawing. You can also choose another numbered tab or **Last series**. To start fresh, choose **New series** and enter a starting number.
2. Drop drawings, Office files or folders into the dialog. **Add files…** and **Add folders…** open the system picker. The list includes subfolders and processes files in path order. Save edits to your input drawings first. Only the reference comes from an open tab.
3. By default, only molecules with existing labels participate. Turn on **Also label molecules without a number** to include new structures. Custom captions keep the text around the number. For example, **Product 1 (81%)** and **1 (R=Me)** become **Product 3a (81%)** and **3a (R=Me)** when the reference drawing assigns **3a**. Manual labels stay fixed. A label reserved in a later file is already taken when numbering the first one.
4. Choose **Preview changes**. Review the changes and skipped files. For long captions, the preview shows an excerpt around the number. The saved copy keeps the entire caption. A conflict blocks saving. Choose **Back to files** to remove a conflicting input, or correct its labels in the editor and preview again.
5. Choose **Choose folder…**, then **Save copies**. **Open folder** shows the new numbered copies. The originals and your open tabs stay unchanged. Only changed files are copied. After a successful save, **Last series** includes the new assignments.

![Preview of three drawings, including a number exchange and an unchanged reference](images/compound-file-numbering/preview-compact.png)

The desktop batch accepts `.rsk`, `.reshiki` and `.moruno` drawings as well as [Office files](#number-figures-in-office-files). Folder scans skip links and previous numbered output folders. To reuse a numbered folder, add it directly. Select at most 8,192 entries, 64 MiB per drawing and 256 MiB in total. If an input changes on disk after preview, preview it again before saving.

### Number figures in Office files

Use **Number compounds in files… → Add Office files…** on Mac, Windows or Linux. Choose a Word document (`.docx`), PowerPoint presentation (`.pptx`) or Excel workbook (`.xlsx`). You can mix them with other files and folders. Save any open Office edits first.

![Choose Office files or drop a folder](images/compound-office-numbering/empty-compact.png)

ReShiki reads the saved file directly. It looks for editable ReShiki objects, such as those made by copying from Windows ReShiki and pasting into Word. You can number those on a Mac without installing Word or activating an object. It also recognizes a PNG or SVG that still carries its original ReShiki drawing. [Keep the drawing editable when exporting](figure-export.md#keep-the-drawing-editable-inside-a-picture) and check the saved Office file with **Preview changes**. Even **Picture from File** in Word for Mac can remove drawing data from PNG and SVG files. The preview lists pictures left unchanged when it cannot verify the drawing. Keep the original ReShiki file. Text in paragraphs, slide titles and cells stays unchanged.

For a drawing inserted with the **ReShiki Word add-in**, select the saved `.docx` the same way. ReShiki updates the inline picture and attaches a new editable revision to its content control. Previous revisions stay in the copy. The updated copy uses the fonts available on this computer. This works with unmodified pictures in the document body. If Word has cropped, rotated or recolored the picture, restore it first. If a pasted copy shares the same image or control identifier, insert it as a separate drawing before trying again. In Excel and PowerPoint, use the add-in to edit shapes created by the add-in. The file tool handles ReShiki objects and editable pictures in those applications.

The Word picture must match the preview stored by the add-in. If the picture also contains a drawing, ReShiki compares it with the native record. A conflict stops numbering for that file.

Some Word pictures contain only pixels. **Preview changes** lists the affected drawings by file and drawing number. ReShiki uses the native records for these drawings. If both previews are out of date in the same way, ReShiki cannot tell from the pictures alone. Check the numbered copy before sharing it.

![Preview identifies Drawing 2 as using the native Word record and shows its new number](images/compound-word-controls/native-record-compact.png)

Choose **Preview changes**. ReShiki visits the Word body before headers, footers, footnotes and endnotes. It follows slide and worksheet order. Within a part, the file's object order determines which drawing comes first. A reused object or picture counts once. If several slides share the same editable picture, all of its placements get the same edit. A number described as **linked** has kept its visible text and joined the shared series. If ethanol is **3a** in the reference drawing, an ethanol caption such as **Product 2 (81%)** becomes **Product 3a (81%)**. The yield stays local to that figure.

![Word document with two editable drawings](images/compound-office-numbering/preview-wide.png)

Choose a destination and use **Save copies**. Open the copy to check the result. The editable drawing and its previews are updated together. Existing frames keep their position and dimensions, so a wider label can make the drawing appear smaller inside the frame. Object previews use the background and resolution from **Settings → Copy & export**. Editable pictures keep their own backgrounds and dimensions. Some legacy previews use white paper.

If no figures are found, check whether the document still contains editable drawings. ReShiki leaves a picture alone if its visible contents no longer match its drawing data. ReShiki skips ordinary images, linked files and other editors' objects. It also skips signed, encrypted, macro-enabled or ambiguous packages. If a Word control cannot be matched to its drawing and preview, the entire file is skipped. Review skipped files before saving. Each Office file may be up to 128 MiB, with a 64 MiB limit per internal part and a 256 MiB limit on expanded content. Word add-in history is limited to 256 revisions across the document, including revisions already saved.

## Computer-use verification

Used a separate QA app so existing drawings in older ReShiki windows remained open. Through actual desktop controls:

1. Entered `Pd/C, H2` and `EtOH · 25 °C` on separate lines and placed the label.
2. Enabled formula formatting; `H2` acquired a subscript.
3. Selected only `Pd/C` in the editor; applied bold and blue. The remainder stayed black and regular.
4. Saved, restarted the QA app and reopened the native document. Both the text and its formatting survived.
5. Searched for Helvetica in the font field, applied 8 pt, moved the label, centered the paragraph and used Cmd+I on only the second line.
6. Opened the exported CDXML in an external drawing application and saved it there. The resulting fixture is retained under `tests/fixtures/`; its style runs exposed reserved-color and baseline-origin issues which now have regression tests.
7. Exported the final centered Helvetica label through ReShiki's native Save dialog. Opened and magnified it in an external drawing application: blue bold `Pd/C`, subscript `2`, centered lines and italic second line were all visible.

Local screenshots and native files are under ignored `artifacts/style-qa-20260920/`. The label accompanies an example molecule for visual testing; its caption is not a proposed reaction for that molecule.

Validation: **51 Rust tests, 15 Python tests**, formatting and Clippy with warnings denied. Tests cover UTF-8 boundaries, repeated-character insertion/deletion/replacement, partial styling, Undo/Redo, formula scripts, paragraph wrapping, native compatibility, colored PNG pixels, SVG/PDF, chemistry-preserving atom typography, CDXML text-only documents and measured caption placement.

Development and standalone bundles were rebuilt. The standalone bundle's signature and chemistry check passed; its bundled worker also cleaned the saved rich-text document and exported styled CDXML from `/tmp`, independently of the checkout's worker.

## Remaining limits

- The canvas editor displays fonts, bold/italic and colors with a caret. Formula scripts, mixed sizes, underline, paragraph alignment and explicit wrapping are shown in a separate Appearance preview; the caret editor is not fully WYSIWYG for those properties. The optional inspector editor remains plain text.
- Formula formatting is a heuristic for common formulas. Use explicit superscript for ambiguous charge notation such as the `3+` in `Fe3+`.
- The symbol picker inserts special characters, and standalone captions can turn while keeping editable text. List and tab-stop editing, font outlines and shadows, and separate document-wide font defaults remain unavailable.
- CDXML preserves supported style runs, common paragraph properties and the turn of standalone captions. Font availability and paragraph metrics can differ between applications. ReShiki places multiple top-level ChemDraw pages in rows, in page order, as editable groups on one drawing and shows a notice about the changed pagination.
- Automatic color by element and a spectrum/wheel picker remain unavailable. Existing filled graphics receive the chosen color in All selected; use their separate stroke/fill controls to change only one.

Interchange follows the published CDX/CDXML descriptions of [style runs](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/Style.htm), [color indexes](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/ColorTable.htm), [text properties](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/Text.htm) and [font face flags](https://bobhanson.github.io/IUPAC-FAIRSpec/cdx_sdk/DataType/CDXString.htm), checked against the installed application's output.

## Selection-color verification

Desktop checks on 2026-09-20 used a separate QA window: Select All plus blue colored an entire molecule; Bonds plus red left the labels blue; Text plus teal left the bonds red; Undo/Redo preserved each step. The saved drawing retains the separate colors. Regression tests cover selection scope, shared-atom boundaries, arrows, filled graphics, attached indicators, text-range formatting and atomic Undo/Redo. Strict Clippy checks retain the runtime restrictions against unsafe code and unchecked unwrap/panic paths.

## Japanese text

The interface uses the platform's sans-serif: Helvetica Neue on macOS, Segoe UI on Windows and Noto Sans (else DejaVu Sans) on Linux. Japanese and other CJK characters in the interface come from the system's sans-serif CJK font for that script, such as Hiragino Sans on a Japanese Mac. Drawing styles retain their selected family and JACS/ACS defaults. When a glyph is absent from that font, shared layout resolves a sans-serif fallback and uses its actual advances for positioning and wrapping; canvas, SVG, PDF and PNG receive the same resolved text runs. This avoids half-width measurements for full-width Japanese characters.

## Missing fonts

Drawing styles default to Arial. Where Arial is not installed, such as the browser and most Linux systems and containers, ReShiki loads its bundled Liberation Sans faces (regular, bold, italic and bold italic) under the name Arial. Liberation Sans has Arial's character widths, so labels are measured and placed as on macOS and Windows, even with no fonts installed. Outside the browser they also answer to Helvetica when no Helvetica is installed, since Helvetica has the same widths. An installed Arial always takes precedence, and the bundled faces are then not loaded. Source and license: [licenses/liberation-fonts](../licenses/liberation-fonts/NOTICE).

The symbol picker's ⁺ ⁻ ↺ ↻ ⇄ ⇌ ⇒ ∝ ⊕ ⊖ ✓ ✗ ⟶ are not in Liberation Sans. Every build bundles them in a small DejaVu Sans subset, ReShiki Symbols, which is used only when no installed font has the glyph, as in the browser. It never appears in font lists. Source and license: [licenses/dejavu-fonts](../licenses/dejavu-fonts/NOTICE).

SVG files draw text as outlines by default, so other programs show the same glyphs as the PNG: the app's **Export → SVG**, the agent tools (`export`, `file_save` and `render`), `reshiki --cli` and the Python package. **Keep text editable** in **Export → Picture**, `svg_text: "live"`, `--svg-text live` and `text="live"` keep `<text>` elements. **SVG for Office** and every SVG that ReShiki puts on the clipboard always outline it.

## Canvas editing verification

Canvas drafts are separate from the document until applied. File and tool commands finish the draft first, recovery snapshots include it, and cancellation keeps unrelated edits. A changed/deleted label or switched document rejects a stale draft. Background assistant proposals wait until text editing finishes; text and assistant changes retain separate Undo steps.

Regression checks cover click-to-type, Unicode ranges and font highlighting, draft Undo/Redo, cancellation, recovery, grouped-label deletion, independent and conflicting edits, and double-click versus drag behavior. Desktop checks in the isolated `artifacts/inline-text-qa/` window exercised double-click editing, multiline typing, Japanese-label bold/color changes, Escape cancellation, atomic Undo, formula preview, Cmd+Enter after toolbar use, and native Save. The editor stays within the viewport; applying pans just enough to reveal the finished label without changing zoom. Native Japanese IME composition has not been separately verified.
