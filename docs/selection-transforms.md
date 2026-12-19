# Selection resize and rotation handles

With Select active, selected structures have a teal bounding box with four square corner handles and a circular rotation handle above the box. Double-click an atom to select its connected molecule, or use Cmd/Ctrl+A to select all objects and activate Select. A lone selected atom keeps its circle without a transform box.

Drag a corner to resize proportionally about the opposite corner. Crossing the opposite corner clamps to a small positive scale instead of reflecting the molecule. Drag the circular handle to rotate freely about the selection center; hold Shift to snap to 15° increments. Alt/Option does not change the drag, which is already free. While dragging, a readout beside the pointer shows the angle being applied (positive is clockwise, as in the numeric Rotate field) and the step keys: Shift for 15° steps, Alt/Option+Left/Right to rotate by 1°, and Alt/Option+Up/Down by 15°. Plain arrow keys still move the selection. The rotation box follows the live preview and returns to an axis-aligned bound on release. Escape or window focus loss cancels the drag. Completed drags create one Undo step, and clicking a handle without moving creates none.

To resize a single bond leading out of a tilted ring, select the bond and drag the corner nearest its free end. When the opposite corner coincides with the ring atom, that atom stays fixed in depth as well as on the page. The ring keeps its inner ellipse. To move an entire branch with the free end, use [Drag to stretch](reference-geometry.md#stretch-one-bond).

To move just the terminal atom on the page, click empty space to clear the selection, then drag that atom with Select. **Length** and **Angles** can snap the bond back to the drawing length and angle grid. Hold **Option/Alt** until you release the atom to move freely for that drag. This keeps the depth of both endpoints unchanged.

To rotate by an exact angle without opening the inspector, type it in the
**°** field after Rotate 180° at the right end of the Select context row and
press Enter. The field shares its draft with **Properties → Transform →
Rotate**, applies the same relative, clockwise-positive rotation as one Undo
step, and resets to 0 afterwards. Its tooltip, and the tooltip of the
selection summary, list the step-rotation keys. When the row is too narrow it
folds into **Arrange ▾**, which omits the field; use the inspector field then.

Double-click the rotation handle to focus **Properties → Transform → Rotate**,
or a corner to focus **Scale**. Double-click a side handle for **W**, or a top or
bottom handle for **H**. The panel opens and scrolls the field into view with
its value selected, ready to replace. Opening it leaves the drawing and Undo
history unchanged, and preserves any numeric drafts. Enter applies that field
using the existing numeric transform behavior. A second press that moves still
drags the handle. This shortcut follows the numeric-handle interaction checked
in ChemDraw 26 on macOS; it uses ReShiki's existing fields and transform rules.

Rotation uses the mean of the selected visible atom positions, plus one stable reference point for each selected caption, arrow or graphic. The keyboard, numeric Rotate field, menus and rotation handle use the same center. A turn followed by its inverse restores placement, and incremental turns agree with one turn by the total angle, within coordinate roundoff. The center can be offset from the middle of the selection box. Resizing and reflection keep their existing centers.

An upright caption contributes its insertion point, an arrow its endpoint midpoint, and a framed shape its frame center. Arcs use their parent ellipse center; lines and Bézier curves use their endpoint midpoint. Scientific symbols and orbitals use their placement anchor, and custom paths use their local control-coordinate bounds center. A lone caption stays in place when rotated. Hidden abbreviation atoms move with their visible anchor without adding weight to the center; derived ring-centroid markers add no weight. Changing font sizes or stroke widths does not move the rotation center.

The box includes atom labels. Transformations change selected coordinates, preserving whole-molecule connectivity and stereochemistry. JACS font sizes and line widths remain fixed; labels and annotations remain upright. When a typed width or height depends only on these fixed parts, such as the height of a single caption, a horizontal bond or a straight arrow, Apply keeps the drawing and the status bar says why, for example "Text keeps its size, so the height stays 12.40 pt". For a size below what the fixed text allows, Apply uses the closest size and the status bar says so, for example "Text keeps its size, so the closest height is 10.00 pt". Partial selections retain the existing boundary stereochemistry invalidation behavior. Selection decorations are canvas overlays and are not exported.

## Verification

Desktop checks used a separate app instance and recovery directory, leaving the user's live drawing untouched. Selected the startup aspirin molecule, resized it with the bottom-right corner and rotated it using the circular handle. Inspected the box and labels after each drag. Two Undo operations restored the original drawing, and two Redo operations restored both transforms. Structure checking retained 13 atoms, 13 bonds, formula `C9H8O4`, and the original canonical SMILES. Also verified that Shift+R turns aromatic ring mode on and off.

Automated checks cover handle hit routing, grab offsets at multiple zoom levels, proportional scaling, positive-scale clamping, 15° rotation snapping, cancellation on focus loss, unchanged unrelated objects, exact Undo/Redo snapshots and no-op history behavior. The RDKit integration check confirms that resizing and rotation preserve tetrahedral and alkene stereochemistry. All 39 Rust tests and 10 Python tests pass, together with formatting, Clippy and application signature verification.
