# Resizing a bond on a tilted ring

The inner ellipse stays in place when the bond at the top of the left Cp*
ring is shortened. These are ReShiki PNG exports of the two drawings saved
after the same drag, rendered with the same 680 × 480 px limit.

| Before                                                                                                   | After                                                                                                      |
| -------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| ![The left Cp* ring contains a small circle after shortening the bond](../images/bond-resize/before.png) | ![The shortened bond leaves the original tilted ellipse in the left ring](../images/bond-resize/after.png) |

## Desktop reproduction

The [editable Rh dimer](../../tests/fixtures/cp-bond-resize.rsk) reconstructs
the layout in the report. The original drawing was unavailable. The check used
macOS 27.0.1 on arm64, ReShiki 0.18.0-nightly.20261217.50031643973.1 and a
separate debug build from the working tree at `d3dcaec40` with this fix.

1. Open the drawing at its saved zoom (192%). With Select, click the bond
   pointing up and right from the top of the left ring (atoms 8 and 9).
2. Drag the upper-right square down and left along the bond. Save the result.
3. Undo and drag the same square up and right from its original position.
   Save that result separately. Reopen both drawings.

| Bond length on paper | Original build, depth of atom 8 | Patched build, depth of atom 8 |
| -------------------- | ------------------------------: | -----------------------------: |
| 13.80 pt, initial    |                        −10.2055 |                       −10.2055 |
| 2.22 pt, shortened   |                         −1.6408 |                       −10.2055 |
| 20.77 pt, extended   |                        −15.3593 |                       −10.2055 |

The old resize scaled depth about zero. In either direction, atom 8 left
the ring plane even though its page position stayed fixed. Both edits
produced the same small circle. Scaling depth about the fixed endpoint
moves only atom 9. In both saved results, the SVG paths of both ring
interiors match the original paths exactly.

Repeating both drags in the optimized Apple Silicon build based on
`91ea91a7e` produced the same two saved drawings byte for byte. Undo
followed by Save restored the initial file byte for byte as well.

The [model test](../../crates/model/src/aromatic/projection_tests.rs) checks
both endpoint orders and the projected ellipse. The [canvas test](../../src/canvas/selection/tests.rs)
uses the upper-right grip and compares the preview with the committed edit.
On the original build, [Drag to stretch](../reference-geometry.md#stretch-one-bond)
also kept the ellipse intact when shortening the bond to 3.06 pt with the
ring end fixed.

## Moving the atom directly

With no selection, dragging the terminal atom itself changes its page
position and leaves both endpoint depths alone. On the patched desktop
build, dragging it inward and outward with **Length** and **Angles** on
gave the same 14.40 pt bond at −75° in both cases. With both off, the same
two drags gave 6.55 pt and 20.77 pt. All four exports retained both ring
ellipses. Undo and Save restored the original file byte for byte.

The [canvas input test](../../src/canvas/tests.rs) named
`bonded_move_release_uses_constraints_and_live_option_override` checks the
temporary Option/Alt override on release. The desktop comparison used the
two toggles.
