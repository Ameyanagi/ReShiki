# Settings

**Settings** gathers ReShiki's app-wide preferences on one page. They apply to
every drawing and save as you change them. The controls you already know, such
as **View → Smart guides** or **Background** on the **Export** tab, stay where
they are and change the same preference.

## Use it

1. Open **Settings** with **Cmd+,** on macOS or **Ctrl+,** on Windows and
   Linux. You can also click the gear button at the right of the toolbar, or
   run **Settings** from the command palette.
2. Choose a section on the left, or type in **Search settings** to list every
   setting whose name or description contains the words.
3. Change a setting. It saves at once. If it cannot be saved, its section says
   why.
4. To put a section back as ReShiki ships it, click **Restore defaults** at the
   bottom of the section. The status bar says, for example, **Copy & export
   restored to defaults**. The button is dimmed when the section already has
   its defaults.
5. Use the close button or press **Esc** to return to the drawing.

| Section        | Settings                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Appearance     | **Interface** (**Match canvas**, **Light**, **Dark**) and **Canvas for new drawings**, **Default drawing style** (a built-in or [saved style](drawing-styles.md#save-your-own-styles)) and **Default color theme**. Each drawing keeps its own canvas once made.                                                                                                                                                                                                        |
| Drawing        | **2D drawing mode**, **Keyboard drawing at startup**, **Smart guides**, **Arrange controls**, **Dative bonds** (Solid line or Arrow), **Drawing Style units** (pt, mm, cm), and separate **Ruler units** (mm, cm, in, pt).                                                                                                                                                                                                                                              |
| Copy & export  | The background of **Copied pictures** and **Exported files** with a **Preview** of each, **Your colors**, the **PNG resolution** of each (150, 300, 600 or 1200 dpi) with close-ups of the drawing, the **ChemDraw files → Format** that Export, Save as and Copy write first (CDXML or CDX; see [Use ReShiki drawings in an ELN](eln.md)), **Include editable drawing** and **Keep text editable in SVG files**. See [Exporting figures](figure-export.md#background). |
| Names & checks | **Chemical name typography**, **Molecular weight** (3 or 2 decimals), **IUPAC style notes in Check drawing** and **Write Ξ/ξ for unknown configuration**.                                                                                                                                                                                                                                                                                                               |
| Calculations   | **Energy unit** for relative energies and **3D model method** for new models shown as 3D or Both. On desktop, choose a downloaded OrbMol or Orb-v3 model or a local file, the **Compute device** and **Low-memory gradients**. **Orbitals, ESP & bond orders from xTB** adds an xTB calculation at the final geometry. Energies, forces, frequencies and barriers still come from the ML potential. [Calculation guide](https://reshiki.com/guide/calculations/).       |
| Assistant      | **Model**, **Reasoning** and **Edit mode** (**Review first** or **Apply automatically**). The model and reasoning lists fill in once the assistant connects.                                                                                                                                                                                                                                                                                                            |
| Updates        | **Check for updates automatically** and **Channel** (**Stable** or **Nightly**). Changing the channel checks for that channel's latest release.                                                                                                                                                                                                                                                                                                                         |

Under [**Drawing → Dative bonds**](images/coordination-layout/dative-bonds.png),
choose **Solid line** (the default) or
**Arrow** for new donor bonds and imported SMILES. To update the open drawing
too, click **Apply to drawing**. You can undo that edit. The setting leaves
charge labels, the direction of donation and individually styled contacts
such as dashed bonds unchanged. See [drawing a metal complex](bond-tools.md#draw-a-metal-complex-from-smiles).

For a simpler workspace, turn on **Drawing → 2D drawing mode** or run
**Use 2D drawing mode** from the command palette. This hides the tools for
starting a 3D model or prediction while you draw. Existing models, Studio tabs,
active calculations and saved results stay accessible. The Properties panel
requests molecular analysis when it can show the result. You can also request
molecular properties directly.

In drawings without models, the tilt tool, commands and shortcuts are hidden
or inactive. A tilt value you already typed stays available in **Transform**
until you finish the edit. Regular 2D rotation stays available.

Click **2D** in the toolbar or run **Show all tools** to restore the full
workspace. Switching modes leaves the drawing, its 3D coordinates and its
undo history intact. The full workspace remains the default.

Under **Calculations**, choose **Download** for a catalog model or **+ Add local .safetensors…** for a conservative OrbMol or Orb-v3 checkpoint. A completed download becomes the default. Use the star to change the default. **Remove** deletes downloaded weights after confirmation and leaves locally supplied files on disk. [Model downloads and privacy](privacy-policy.md#optional-name-lookup-and-model-downloads).

**Orb-v3 OMat** can screen neutral clusters, slabs and crystals. In 3D Studio the electron count sets the lowest allowed multiplicity. For neutral Au₁₃, 1,027 electrons give a doublet input. OMat has no spin input, so its energy cannot distinguish spin states or establish which is lowest. In the drawing calculation panel, choose OMat explicitly to use it for a doublet. The worker rejects ions and higher multiplicities for this checkpoint.

For isolated systems where charge or spin matters, choose **OrbMol-v2**. In Studio the shortcut to this model appears for an isolated ion or odd-electron structure when the weights are installed. Check metal clusters against an appropriate electronic-structure calculation before drawing conclusions. A model accepting an element does not establish its accuracy for that element.

To add a background color, click **+** under **Your colors**. Pick a palette
color, or type the color as `#1F4E79`, `31, 78, 121` or `oklch(0.42 0.09 250)`
and click **Add**. The new color becomes the **Custom** color, and copied
pictures use it. Click a saved color to do the same with it. ReShiki keeps the
eight newest colors. **Custom** is one color for copied pictures and exported
files, so when exported files use **Custom**, they change to the new color too.
On **White**, **Black** or **Custom**, black and white ink swap so a dark
drawing stays readable. Colored atoms and other colors stay as they are, and
**Canvas** keeps the drawing's own colors.

**Preview** shows the current drawing as **Copy** and **Export** write it, each
on its background, with a checkerboard where it is transparent. ReShiki makes
the previews in the background after each change to the drawing or to a
background. An empty drawing shows a sample structure instead.

**Restore defaults** changes only its own section. In **Copy & export** it sets
copied pictures to **Transparent** at 300 dpi and exported files to **Canvas**
at 1200 dpi, and turns **Include editable drawing** on and **Keep
text editable in SVG files** off. Your colors and the **Custom** color stay.
To reverse a preference change, select the previous setting again.

**Energy unit** changes relative energies in results, exports and new figures.
Changing it or restoring defaults leaves existing drawings alone. When linked
energy profiles use other units, **Linked energy profile units** lists the affected
drawings and the number of figures in each. Choose **Update linked figures**
to apply the unit to those figures. This marks each affected drawing edited.
Use **Undo** separately in each drawing. Unlinked figures and figures with
outdated sources keep their units.

Under **PNG resolution**, **Copied pictures** defaults to 300 dpi and
**Exported files** to 1200 dpi. Below them, a close-up of the current drawing at
each resolution shows the pixels the PNG will have, at the same size on screen,
with the whole drawing's pixel size underneath. The size in centimeters stays
the same at every setting. **Copy** and **Export** tags mark
the resolutions in use. The close-ups are made in the background after each
change to the drawing. An empty drawing shows a sample structure instead. See
[PNG resolution](figure-export.md#png-resolution).

## ReShiki Lite

[ReShiki Lite](development.md#build-reshiki-lite) is a separate desktop app
for 2D drawing, built from the same drawing and chemistry code as full
ReShiki. It opens with a short palette of drawing tools. If you pick another
tool through Search or a shortcut, its button appears while you use it. Lite
keeps its own settings and recovery drafts.

To draw a molecule from a name, open **Add**, type `ethanol` in the search
box and choose **Insert ethanol · from name**. For a preview, press **Ctrl+I**
(**Command+I** on Mac) and choose **Name**. [Name lookup](chemical-naming-rust.md#insert-a-structure-from-a-name)
works offline for names the local parser recognizes. Select a molecule and
open **Properties → Identity** for its name, formula and molecular weight,
also offline.

### Saved models and results

You can open a full ReShiki `.rsk` file in Lite. Existing 3D models and saved
results stay available, and you can switch a saved model between its 2D and 3D
views. Editing a separate drawing on the same page preserves those results
when you save. Changing the structure used in a calculation can make its
results out of date.

Lite can draw molecular orbitals from saved coefficients. In full ReShiki,
open **Orbitals** for the xTB result and choose **Appearance → Pin to model**
or place the orbitals you want on the canvas before saving. Previewing a
level alone doesn't save its shape. For a reaction path, turn on
**Keep full results in this file** and choose **Save all** if prompted.
**Make lighter** keeps orbitals placed on the drawing and can discard
intermediate steps and path orbital data.

### Continue in full ReShiki

Use full ReShiki to run xTB or MLIP, make or update a 3D model, edit in 3D
Studio, connect to GitHub or use the assistant. The **2D drawing mode** setting
above belongs to full ReShiki, and Lite has no switch to the full workspace.

1. Save the drawing as an `.rsk` file.
2. Search for **Open in Full ReShiki**. The command is also on the menu when
   you right-click a saved 3D model.

Full ReShiki opens the saved file and Lite keeps its tab open. If the drawing
has unsaved edits, Lite doesn't send it and offers **Save as…** instead. If
full ReShiki is not found, Lite links to the install guide. You can also open
the file from full ReShiki yourself.

### Command line and updates

`reshiki-lite --cli` runs the [command line](agent-cli.md) without a window.
Its `calculate` command and other work that needs xTB or MLIP require full
ReShiki. So do `--cli skill` and `--mcp`, which stop with an error because Lite
has no MCP server or agent connections.

Lite does not check for updates, download them or install them. To update,
choose **Download Lite** in About and find **ReShiki Lite downloads** in the
[latest stable release](https://github.com/Ameyanagi/ReShiki/releases/latest#reshiki-lite-downloads).
Download the archive for your computer, a ZIP on macOS and Windows or a `.tar.gz`
on Linux. Each system has arm64 and x64 archives. Quit Lite, extract the archive
and replace the app on macOS or the whole folder on Windows and Linux. Older
releases may only offer full ReShiki.

## Limits

- The browser editor has no **Assistant** or **Updates** section: it has no
  local assistant and updates with its page.
- While the color picker is open, **Esc** closes only the picker. Otherwise it
  closes the whole page, also while you search.
- **Write Ξ/ξ for unknown configuration** waits while a name is being made, as
  it does on the **Names** panel.
- **Include editable drawing** is the default for copies and
  exports. **Editable drawing** in **Copy image on** changes it for one copy,
  and **Include editable drawing** on the **Export** tab applies to exports
  and **Copy for Office**, including ⌘C or Ctrl+C while that tab is visible.
  Neither changes the default. Anyone with an editable picture can reopen
  the drawing. Embedded equipment may retain author names and licenses. See
  [Keep the drawing editable inside a picture](figure-export.md#keep-the-drawing-editable-inside-a-picture)
  for what it puts in pictures and who can read it.
- **Keep text editable in SVG files** applies to exported SVG files. SVG for
  Office and copied SVG always turn text into outlines.
- Settings changes nothing in a drawing that is already open, except where the
  preference itself does, such as **Interface**.

## Implementation notes

- The page is `src/app/settings_page.rs`. Each row sends the same message as
  its existing control, so saving and error reporting stay in one place. The
  color picker shares the swatches and color box of the style bar's color
  popover.
- The appearance preferences and the new background keys live in
  `appearance.json` in ReShiki's data folder: `copy_background`,
  `export_background` (`transparent`, `canvas`, `white`, `black` or `custom`),
  `custom_background` and `background_colors`. The PNG resolutions are
  `copy_dpi` and `export_dpi`, each 150, 300, 600 or 1200. A file from an older
  version loads with copies transparent at 300 dpi and exports on the canvas at
  1200 dpi. A file this version cannot read, such as one with another
  resolution, is kept as `appearance.json.bad` before a change replaces it.
- The drawing style's own PNG resolution stays 1200 dpi, so drawings and
  styles saved by any version still load. The app preference applies only when
  ReShiki writes a PNG.
- Assistant preferences stay in `assistant-preferences.json`, and update
  preferences in `update-preferences.json` and `update-channel.json`.
- **Restore defaults** sets the section's keys to the values a new
  `appearance.json` has, and leaves `custom_background` and
  `background_colors` alone. In **Assistant** it clears the model and the
  reasoning levels and selects **Review first**. The **Calculations** reset keeps downloaded models. In **Updates** it turns
  automatic checks on and chooses **Stable**, which checks that channel. It is
  disabled while an update is being saved or installed.
