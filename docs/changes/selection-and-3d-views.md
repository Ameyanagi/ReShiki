# Selection and independent 3D view comparisons

These matched captures compare baseline `66eb32a0a04a0226f9a25156b360cefa9596deef`
with the candidate changes based on that commit. Each pair uses the same native
fixture, pointer or key action, camera, drawing style and renderer settings.
The candidate was captured from the working tree before commit. Its source
patch identity and numeric results are recorded in the
[capture measurements](../images/pr-reviews/selection-and-3d-views/measurements.json).

The images come from ReShiki's application widget tree and renderer, with
synthetic documents in an isolated profile. Captures use
the debug build on macOS 27.0.1 arm64, Iced WGPU, light appearance, the fixture's
JACS Publication drawing style, a 1280 × 820 logical window and 2× output
(2560 × 1640 PNG). Both sides are cropped at identical window coordinates and
uniformly resized for these boards. Labels occupy separate margins. Selection
controls appear where they are the subject of the comparison.

## Matched results

![Baseline and candidate close-ups of focused Select and Lasso buttons. The candidate retains the upper edge of the focus outline in both palette columns.](../images/pr-reviews/selection-and-3d-views/toolbar-focus.png)

![After the same Backspace key, the baseline retains the hovered carbon and bond. The candidate removes the hovered carbon or bond without requiring a selection.](../images/pr-reviews/selection-and-3d-views/hover-delete.png)

![Deleting a picked C–C bond removes its two endpoint atoms in the baseline. The candidate retains all three atoms and removes only that bond.](../images/pr-reviews/selection-and-3d-views/selected-bond-delete.png)

![Dragging empty space inside an open pentane chain's selection box clears the baseline selection. The candidate moves all five carbons together.](../images/pr-reviews/selection-and-3d-views/open-chain-drag.png)

![Both display mode after identical model outline and corner drags. The candidate selects, moves and resizes only the 3D frame while the source drawing stays in place.](../images/pr-reviews/selection-and-3d-views/both-3d-view.png)

The baseline already preserves source atom positions during the corner resize.
The resize row shows the corrected model-only selection frame and resize
reference. The outline-drag row demonstrates the source movement defect.

## Reproduce

Open a fresh copy of the linked fixture for each action. Use Select, hide the
side panel, choose light appearance and set the listed zoom. Coordinates below
are drawing units. Drag distances are logical screen pixels.

| Case                     | Fixture and camera                                                                                                                      | Exact action                                                                                                                                                        |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Toolbar focus            | [Ethanol](../images/pr-reviews/selection-and-3d-views/fixtures/ethanol.rsk), 200%, camera centre (−42, 0)                               | Focus Select, then Lasso in a fresh view. Inspect the upper focus edge in each palette column. Renderer captures set widget focus to `tool-Select` or `tool-Lasso`. |
| Hover atom Delete        | [Ethanol](../images/pr-reviews/selection-and-3d-views/fixtures/ethanol.rsk), 300%, centre (−42, −8)                                     | With no selection, hover the left terminal carbon at (−84, 0), then press Backspace, labelled Delete on Mac.                                                        |
| Hover bond Delete        | Same ethanol and camera                                                                                                                 | With no selection, hover the midpoint of the left C–C bond at (−63, −12.125), then press Backspace.                                                                 |
| Picked bond Delete       | Same ethanol and camera                                                                                                                 | Click the left C–C bond at (−63, −12.125), then press Backspace.                                                                                                    |
| Empty selection box drag | [Open pentane](../images/pr-reviews/selection-and-3d-views/fixtures/open-pentane.rsk), 200%, centre (25, 0)                             | Select all five carbons. Press empty space at (0, 0), then drag 120 px right and 50 px down and release. This point hits no atom, bond or ring.                     |
| Both model move          | [Ethanol with stored 3D view](../images/pr-reviews/selection-and-3d-views/fixtures/ethanol-both.rsk), 160%, centre (81.144409, −12.125) | Click the centre of the 3D model. Drag its right selection outline from window (872.231, 463) by (+110, +45) px.                                                    |
| Both model scale         | Same 3D fixture and camera, reopened                                                                                                    | Click the centre of the 3D model. Drag its lower-right handle from window (872.231, 581.356) by (+50, +40) px.                                                      |

Both builds load the same stored ethanol model with illustrative coordinates
and explicit hydrogens. Numeric measurements accompany
the drawing comparisons so unchanged chemistry and source coordinates can be
checked separately from appearance.

The capture driver dispatches pointer events and Backspace through the
application widgets and keyboard shortcut routing. Separate macOS desktop
checks exercised bond deletion, open-chain dragging, and moving and resizing
the independently selected 3D view.

## Release caption

**Delete hovered or picked bonds precisely, move open-chain
selections from their empty space, and position a 3D view independently of its
linked drawing. Palette focus outlines remain fully visible.**
