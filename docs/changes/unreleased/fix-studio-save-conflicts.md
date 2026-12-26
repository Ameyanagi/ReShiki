---
section: Fixes
issues: []
---

- Desktop 3D Studio warns when another program has changed the open file. **Save** leaves the other version intact and keeps your edits open. Use **Save As** to keep both versions.
- Studio command search explains why **Delete** and **Paste** are unavailable on a read-only frame.
- Switching between calculation results reuses previously measured file sizes. The inspector also reuses geometry comparisons and playback availability while their inputs are unchanged.
- When an import finishes during an atom drag, Undo restores the moved molecule first. A second Undo reverses the move.
- Formula titles on linked Studio tabs follow atom and isotope edits. Custom names and saved filenames stay unchanged.
- Large drawing selections need fewer repeated searches to show Join, Arrange and depth controls.
- Switching between **Molecule** and **Periodic** remembers your input program for each mode. Undoing a coordinate import restores the previous camera view and atom table coordinates.
- Scrolling the Icons panel reuses search results. Commands and Keys skip repeated checks when drawing their lists.
- Switching Studio tabs clears focus in the inspector and discards queued Cell edits from the previous tab, including **Bake supercell**.
- Undo and Redo preserve pinned Sterimol axes and buried-volume centers when the same atoms remain in place in the atom list.
- The atom table reuses search results between redraws. Selecting a molecule from several of its atoms visits each connected component once.
- Studio exports vibrations at the selected amplitude and keeps the camera scale fixed across GIF and PNG frames. Turntables rotate around the vertical axis of the current view.
- Orbiting a reference overlay reuses its geometry. Hiding hydrogens also hides their reference bonds.
- The GitHub file picker reuses the sorted tree when you scroll or move the selection.
- Recovery checks for empty drafts during discovery. Desktop discard verifies the exact file contents, including Studio edits, without loading a second copy of the drawing.
