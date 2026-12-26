---
section: Fixes
issues: []
---

- Picking atoms in reverse now finds the same frozen bond, angle or dihedral. Adding a scan replaces the matching freeze. Keyboard and wheel adjustments finish each slider edit so **Undo** and **Relax after edit** work separately for each change.
- Studio compares CIF blocks with the current structure and keeps the previous overlay if a block is incompatible. In the browser, **Load file…** for overlays and **Load product…** for NEB leave **Save** pointed at the original Studio file. Long reference names wrap beside **Clear**. Both panels explain which structures **Save** excludes.
- Undoing the first Studio placement in a blank drawing also restores the drawing’s title.
- Studio reuses the geometry throughout a turntable export. The drawing editor reuses page overflow warnings and shared preview images, and skips unused orbital data when exporting a selection. Desktop print preparation checks the drawing in the background.
- New Studio tabs open on an empty black canvas. Choose an element on the left or use **Starter structure…** or **Import…** in the toolbar.
- Vibration playback reuses mode labels and plots in 2D and Studio. Moving the Vibrations panel between the bottom dock and the inspector keeps the same frame and camera. UV–Vis reuses the spectrum curve and orbital labels as you browse transitions.
- Studio keeps charge and multiplicity with each queued molecular job. **Export project…** checks the full batch before writing and preserves existing job folders and launch scripts.
- Studio prevents duplicate SSH submissions while a job or batch is being sent. Changing tabs clears focus from the remote submission controls. Checking the queue preserves the submission receipt.
- 3D Studio distinguishes a trajectory preview from the working structure. Measurements follow the preview, and applying a frame supports Undo and Redo.
- Studio saves and recovers the model style and lighting you choose. Each has its own Undo step. **Save As** suggests the current filename, and recovered copies suggest the original filename.
- Studio recovers calculation settings, lighting and model style even on an empty canvas. Undo and Redo keep each calculation program paired with its method when switching periodic mode.
- In supported browsers, **Import…** opens a native Studio document with the same Save and duplicate-file protections as **Open…**. Retrying while the file is loading leaves one writable tab.
- Studio documents keep calculation input settings. Replacing a structure clears results from the previous molecule, and Undo restores its charge and spin settings. This also works when loading a batch entry or rebuilding from a Z-matrix.
- Rebuilding a molecule from a Z-matrix keeps its custom name and suggested export filenames.
- A generated Z-matrix follows geometry edits and Undo. **Copy draft** keeps manually entered text separate. Switching calculation programs removes incompatible built-in keywords and restores the original basis after an automatic GAMESS substitution.
- **Edit in 3D** stays visible while you scroll through Properties. For a linked model, **2D**, **3D** and **Both** stay just below it and keep keyboard focus through Undo and Redo.
- Hovering over a selected 3D model reuses its frame and the last pointer hit.
- **Edit in 3D** follows a picked atom or bond into Studio and reveals hidden hydrogens in that selection. If a picked atom was deleted there, Studio clears the old selection before you can edit the wrong atom.
- The Properties panel reuses molecule and crystal information across rows while drawing the inspector.
- **Update 2D model** keeps the selected atom, bond or 3D frame when you add or remove atoms in Studio. It brings an offscreen selection back into view and preserves a visible close-up.
- **Edit in 3D** uses the stereochemistry marked in a drawing to place atoms and hydrogens. This avoids duplicate molecules when you send a drawing straight back. Studio still makes a separate copy if it detects a conflict or cannot confirm a match.
- If **Edit in 3D** cannot build a molecule, the status bar shows why. For a valence error, hover over the message to see what to check in the drawing.
- Small XYZ molecules open at an angle that helps separate hydrogen labels in 2D. Short bonds to hydrogen are easier to see and select without changing the molecule’s coordinates.
- **Edit in 3D** skips unrelated Studio tabs and reuses the chemistry it reads when checking a linked molecule. **Update 2D model** still checks the current drawing before applying edits.
- Selecting a 3D frame or switching to **Both** takes fewer passes over the drawing. ReShiki measures the frame without rebuilding the molecule, repeated crystal cells or orbital surfaces.
- **Copy** and **Edit in 3D** skip unnecessary checks on the rest of a large drawing when you select one molecule.
- Drawings with many independent 3D models open and update faster. The canvas checks visible models together and shares outdated-model warnings with Properties. Warnings shrink to fit their frames so they don’t cover neighboring 2D labels.
- Desktop autosave encodes Studio drafts in the background. If a draft cannot be opened, it stays in **Review** while readable drafts open in their own tabs.
- In Studio, drawing commands such as **Import SVG**, **Paste Picture** and drawing exports now tell you to switch to a drawing tab.
- The header switch returns to the linked drawing or Studio tab even after you visit another molecule.
- Undoing a deletion in 2D restores the link to the original Studio tab. A newly drawn molecule stays separate even if it looks identical.
- **Send to 2D** keeps crystal site labels when you save and reopen the drawing.
- **Cut** tells you when it removes calculation results and how to restore them with Undo.
- **Edit in 3D** returns to the linked Studio tab when the source still matches. After a 2D edit, Studio uses the current atoms, bonds and hydrogen counts. Undoing the first update in the drawing changes the transfer button to **Send 2D copy**.
- Gaussian and ORCA transition-state exports use the selected calculation settings. Switching programs keeps custom job settings when no matching preset exists. Long input previews support paging.
- Studio preserves linked drawing styles and identifies the drawing that will receive **Send to 2D**. The browser can import Studio structures and download calculation bundles as ZIP files.
- Studio reuses calculations while you drag coordinate sliders.
- Browser Save updates writable Studio files. If another tab has a file open through the browser picker, Save As offers a download to protect it. Downloads keep unsaved changes marked, and embedded drawing APIs reject Studio tabs to prevent blank saves.
- Save As checks whether another tab owns the destination. For large calculations, Return chooses **Save all**. **Save lighter copy** leaves the open results intact.
- **Repeat this result** uses the recorded setup. **Run current setup** uses your latest choices. Changing the energy unit leaves existing figures alone until you choose **Update linked figures**.
- Studio search and keyboard help show commands for the active workspace. Measurement, frame navigation and input export are available to keyboard and accessibility users.
- **Copy as** reuses format checks as you move through the menu. Copying and exporting a selection on large drawings avoids repeated searches through unrelated atoms.
- **Publication copy** copies pictures without embedded drawing data. The Export panel identifies whether copying includes a selection or the whole drawing.

![An empty black Studio canvas with the element tools on the left and import above](images/studio-release/start-after.png)

[Previous empty tab](images/studio-release/start-before.png) · [Studio keyboard commands](images/studio-release/keys.png)

![The second water frame shows the preview distance of 1.250 Å](images/studio-release/measure-after.png)

[Previous import showing one frame and a distance of 0.960 Å](images/studio-release/measure-before.png)

![The 2D, 3D and Both buttons remain visible while editing a model’s appearance](images/studio-release/display-after.png)

[Previously the display buttons scrolled out of view](images/studio-release/display-before.png)

![After Update 2D model, carbon 3 stays selected and both views are visible at 200% zoom](images/studio-release/return-after.png)

[Before the fix, the same update left both views offscreen](images/studio-release/return-before.png)

![Water with both O–H bonds visible after flattening the opening view](images/studio-release/xyz-water-after.png)

[Before the fix, water lost both bond lines](images/studio-release/xyz-water-before.png)

![Caffeine with distinct hydrogen labels on all three methyl groups](images/studio-release/xyz-caffeine-after.png)

[Before the fix, hydrogen labels overlapped in caffeine](images/studio-release/xyz-caffeine-before.png)
