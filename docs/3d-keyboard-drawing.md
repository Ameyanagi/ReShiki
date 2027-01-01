# 3D optimization and keyboard drawing

Open **3D model ▾** above the canvas. **Force-field 3D model (MMFF94s)…** (**Cmd/Ctrl+Shift+D**) generates a conformer and lets you adjust its projection before applying it. Builds without xTB call this **3D optimize…**. For [calculations](https://reshiki.com/guide/calculations/), choose **Optimize with GFN2-xTB**, **Opt + freq** or **Calculation settings…**.

Select and Lasso combine mouse and keyboard
drawing by default: a visible hotspot is the target for contextual letters,
digits, and arrow navigation. **v** draws a three-member ring, and **l** enters
Cl at an atom or empty hotspot. Choose Select/Lasso with the tool buttons;
**Escape** cancels the current operation or returns to Select. **F8** switches
the current tab between hotspot drawing and classic contextual controls.
With an atom as the target, the context row shows **Mark** with its key **[**;
once an atom is marked, it also shows **Connect** (**]**) and **Coordinate**
(**}**). Commands that do not fit in the context row are in its **⋯** menu,
starting with the last ones.

## Show a molecule as a 3D model

Select one molecule. For a first model, choose **3D** or **Both** in
**Properties → Structure**. Once the molecule has a model, **2D**, **3D**
and **Both** stay at the top of **Properties** while you scroll. These
buttons also work in [2D drawing mode](settings.md), where you can switch
between saved views. Choose **Show all tools** to build a new model in
full ReShiki.

You can also right-click the molecule and choose **Show as**, or find
**Show as 3D model** in the command palette.

- **2D** shows the drawing using the [selected layout](#2d-layout).
- **3D** shows the model in its place. Change the default ball and stick
  style in **Properties → 3D model controls…**.
- **Both** places the model one bond length to the right of the drawing.
  If something is in the way, ReShiki finds space below the drawing.

Choose **Settings → Calculations → 3D model method** to set how the first
switch to **3D** or **Both** builds a model. **Auto** starts with ETKDG and
MMFF94s, then tries UFF if MMFF94s lacks parameters. Choose **UFF** to start
with UFF directly. Desktop builds with xTB also offer **GFN-FF**,
**GFN2-xTB**, **g-xTB** and **MLIP** for refinement. MLIP uses the default
compatible conservative potential. If none is available, ReShiki uses
GFN2-xTB or g-xTB. The model stores the force field. Its notes record any
refinement and UFF type approximations. Explicit calculations and the
force-field preview keep their own settings.

Generation runs in the background. ReShiki discards a result if the drawing
changes while it runs. Later switches reuse the stored model, even after you
change the default. Each switch is one Undo step. When a model
first appears (2D → 3D or 2D → Both), a 0.75 s morph moves the atoms from the
drawing into 3D while the hydrogens grow out of their atoms. It only redraws
the canvas and never delays input; ReShiki has no reduced-motion setting yet.

A radical is built from its closed-shell parent: each radical centre gets one
hydrogen per unpaired electron for the conformer search (a propyl radical
starts as propane), and the model leaves those hydrogens out again; a radical
on a metal or noble gas stays as drawn. The status
bar says so and names the parent, for example "C1 is a radical: start built
from propane, added H removed". The drawing keeps its radicals. When a model
cannot be built, the message names the atom, for example "Can't build a
starting 3D structure for Ce (cerium). The force field gives cerium with 3
bonds the wrong shape.", that atom flashes and keeps a ring until the drawing
changes, and **Properties → Structure** repeats the message with **Open a 3D
file…** to use geometry from a file instead.

In desktop builds with xTB, **Auto** can refine a starting geometry when
the force field alone is unreliable. Examples include a molecule MMFF can't
type (O₂, CO, UF₆), a metal complex built with relaxed checks, a radical, a
saved UFF model being regenerated, and the shapes UFF gets wrong. For those
(CeF₃, ThCl₄, XeF₄), ReShiki builds a rough start with the centre's ligands
spread out in 3D instead of refusing. After a small nudge, the start is
optimized with g-xTB when the molecule has a lanthanide, an actinide or an
element past radon, and with GFN2-xTB otherwise. The status bar and the
Structure section show the step and time, and **Cancel** (or Esc) stops it. The
result note says what was done, for example "Refined with g-xTB · 14 steps,
1.2 s (start: Th ligands spread out)". If refinement fails or would change the
drawn stereochemistry, a force-field model is kept with that note; a rough start
is refused with the reason instead. A Calculate run that needs the model waits
for this step, shows its progress, and lists the same notes with its result.
Builds without xTB keep the force-field model and the refusal.

The model links to the molecule by atom ID and keeps the original 2D layout. In **3D**, selecting the model selects the molecule and the hidden 2D atoms cannot be picked. In **Both**, click the model to select its view separately. Drag the frame edge to move the view, or drag a corner to resize it. **Delete** hides the selected view. Its linked molecule and calculation results remain in the drawing.

A chemical edit to an ordinary molecule (element, charge, bonds or stereo)
keeps its arranged model and marks it **Structure changed · Update model**.
The message appears above the selected model and in **Properties → Structure**;
choose **Update model** to generate a conformer for the edited structure. For a calculation you can rerun, **Outdated** offers **Recalculate (rebuilds the 3D model)** instead.
Moving atoms in the 2D drawing or changing their appearance does not mark the
model as changed. ReShiki never replaces its conformer automatically.

**Update model** works in the background and keeps the model's view rotation,
frame position and size, display choice and appearance settings. **Escape**
cancels generation; cancellation, failure or a result overtaken by another
edit keeps the previous model. A successful update is one Undo step, so Undo
restores the preceding conformer and its changed-structure message.

Splitting or joining structures keeps each arranged model and its surviving
atom links. **Update model** replaces every model linked to the updated molecule
with one model, keeping the selected model's view settings and combining their
saved **Original drawing** layouts. Updating or regenerating requires one
connected source structure. If a split leaves the source disconnected,
generation reports that limit and keeps the previous model.

The model sits in a square frame that holds it in any rotation, so the frame and
its handles stay put while the model turns. On the canvas, a model
that is not selected moves like any object. Once its molecule is selected:

- **drag inside the frame** to rotate it like a trackball (0.01 radian per
  pixel about the screen axes);
- **Shift-drag** to roll it about the view axis;
- **double-click** to reset the view to the opening principal-axes view;
- drag **within 8 px of the frame edge**, or with Alt or Cmd/Ctrl, to move or
  copy it as usual;
- drag a **corner handle** to resize the frame, which scales the model about
  the opposite corner and leaves the 2D drawing as it is. Edge handles are
  hidden for a selection of shown models, and a selection mixing a shown model
  with other objects has no resize handles.

Each rotation, reset and resize is one Undo step, and the canvas preview is the
committed result.

The **3D tilt** tool, its X/Y step commands (right-click → **3D tilt**, the
Alt+Shift+arrow keys and the command palette) and the **Tilt X / Tilt Y**
transform fields under **Properties → Transform → More** turn the selected 3D model, with
the same rotation as dragging inside the frame: vertical movement turns it
about X and horizontal movement about Y, at the tilt's 0.5° per pixel, and
Shift snaps to 15°. Its 2D drawing, hidden or shown beside the model, stays
as it is. In **Both**, select the 2D drawing to tilt that drawing separately.

The selection box's rotation handle, **Rotate 180°**, the Alt/Option+arrow
rotate steps and the **Rotate** transform field roll a model shown only in 3D
about the view axis, clockwise as they turn a drawing, and its frame stays in
place; the other selected objects turn as before, in the same Undo step, and
the preview is the committed result. Editing never changes the hidden 2D
drawing of such a molecule: Flip, which would make the model the other
enantiomer, Scale/W/H, Clean up, 3D optimize, reference align/stretch and Join
say **Switch to 2D** instead, a mixed selection flips just its other objects,
and rings, joins and fused templates never attach to the hidden atoms.

### 2D layout

While a model is shown, **Properties → Structure → 2D layout** chooses what the
**2D** buttons return to. **Original drawing** (the default) restores the
layout you drew. **From the 3D view** flattens the model as it is turned now
into the 2D drawing, like 3D optimize's projection: atoms keep their IDs and
drawn stereo, the drawing keeps its bond-length scale and centre, and far bonds
are lighter through **Automatic depth**. The right-click **Show as** menu and
the command palette also offer **2D from the 3D view** directly. Each flatten is
one Undo step that also switches the molecule to 2D; the model is kept, and
shown in 3D again it is back in the same frame, at the same place and size.

When the source chemistry has changed, **From the 3D view** is unavailable and
shows **Update the model first**. **Original drawing** remains available.

The choice belongs to each model and is saved with it. A flattened model also
keeps the layout you drew (positions, depth, stored stereo and depth
appearance), so **Original drawing**, or **Show as → 2D drawing**, brings it
back, also after saving and reopening. Choosing **Original drawing** brings it
back at once, in the same Undo step, so while that choice shows, the 2D atoms
(and the 2D half of **Both**) are always the layout you drew. Choosing the display that is already
shown changes nothing.

While the model is shown, **Properties → 3D model controls…** sets how it looks:

- **Style:** **Ball & stick** (the default), **Stick** (thick bonds mitered
  at the atoms: neighbouring sticks share one border, a free end is rounded,
  and only the outer edge of the tubes is outlined; an atom with no shown
  bonds is a disc), **Wireframe** (thin lines in the atom colours; an atom with no
  shown bonds is a dot) or **Space-filling** (balls at van der Waals radii).
- **Look:** **Flat · journal** (thin dark outlines; on a dark canvas a soft
  light rim) or **Glossy · slides**
  (brighter highlights, no outlines).
- **Hydrogens:** **All**, **Polar** (only those on N, O and S) or **None**.
  A molecule made only of hydrogens always shows them.
- **Atom labels:** **None** (the default), **Heteroatoms** (elements other than
  carbon and hydrogen) or **All**. Labels follow the visible atoms, so hidden
  hydrogens do not acquire labels.
- **Depth fade** mixes farther atoms toward the background, and
  **Perspective** sets how strongly nearer atoms are enlarged.
- **Background:** **None** or **Soft card**, a rounded card behind the model:
  light grey on a light canvas, the background lightened a little on a dark
  one.
- **Reset view** turns the model back to its opening view.
- **Regenerate conformer** generates a fresh conformer without a chemistry
  edit, keeping the view, frame and appearance settings. Like **Update model**,
  it runs in the background, can be cancelled with **Escape**, and commits one
  Undo step only when it succeeds.

The model's colours follow the drawing's colour theme and canvas: each
element uses the theme's element swatch (Publication, which has none, uses
Presentation's), so a dark canvas gets the theme's dark tones, and a user
theme's swatches apply too. Where the theme greys hydrogen like carbon
(Presentation, Pastel), hydrogen is a light grey that stays lighter than
carbon; Jmol keeps its white hydrogen. An element without a swatch keeps the
prototype's grey.

Each change is one Undo step; dragging a slider is one step when you release
it. The canvas draws the model with the same renderer as PNG export, so the
shading looks the same at any zoom.

Crystal and periodic structures with a cell (CIF, PDB, POSCAR/CONTCAR and
extended XYZ) open as a 2D drawing in their unit cell; **Show as 3D** turns
them into a model in the cell. A structure without a cell, such as a plain
XYZ molecule, opens as a 3D model. See
[Crystal structures](crystal-structures.md).

Models newly read from crystal or XYZ files keep their file-derived geometry,
including XYZ models without a cell or site labels. They do not show
**Structure changed**, **Update model** or **Regenerate conformer**. Their labels
and other appearance settings remain available. A crystal keeps its unit cell
and copies when only an atom’s element or charge changes; other chemical edits
can remove its cell and model. See
[Editing a crystal](crystal-structures.md#editing-a-crystal).

Older saved `.rsk` drawings can lack both a chemistry fingerprint and import
provenance. ReShiki uses their current chemistry as a baseline and permits
**Update model** and **Regenerate conformer**, unless a unit cell or file atom
sites identify imported geometry. A plain XYZ model saved without those markers
is indistinguishable from a generated model. Regeneration can replace its
original coordinates, but happens only as an explicit action that can be undone.
Reopen the original XYZ file to retain its import provenance.

On a plain XYZ import, editing ordinary bonds among the imported atoms preserves the model and coordinates. Drawing a wedge or hash, or attaching an outside atom, removes the model. A calculation on an imported model includes disconnected fragments in the same model. See [importing frames](https://reshiki.com/guide/calculation-files/#open-a-file-with-several-frames) and [exporting GLB or STL](figure-export.md#export-a-3d-model).

## Preview an optimized molecule

The preview opens the right **Properties** panel. Force-field, pin, view, and
depth controls scroll there; **Apply** and **Cancel** remain at its bottom.
The canvas toolbar stays one row, with a **3D preview →** link that reopens the
controls if the panel is hidden or showing another tab.

1. Select an atom, a bond, or the whole molecule, then press **Cmd+Shift+D** on
   macOS or **Ctrl+Shift+D** on Windows/Linux to open the force-field preview.
   A partial selection still includes its entire connected molecule. With no
   selection, the drawing must contain exactly one molecular component.
2. **Chemistry checks** chooses **Strict** (the default) or **Relaxed**.
   Strict validates valences and drawn chemistry as before. When Strict
   refuses a molecule that Relaxed accepts, such as a metal complex or a crown
   ether bonded to K⁺, the preview opens with the Strict error and waits;
   **Generate 3D** stays unavailable until you choose **Relaxed**. Relaxed
   mode skips valence checks with partial sanitization, takes bond counts as
   drawn, adds no hydrogens beyond those the drawing implies, treats **Dative**
   bonds as coordination bonds, and admits metals, radicals, quadruple bonds
   and 1.5 partial bonds. Molecules with metals use UFF; the MMFF buttons are
   unavailable. A metal complex starts from the drawn coordinates, lifted
   slightly out of the plane, instead of a random embedding. Drawn
   stereochemistry is still enforced when the drawing passes the ordinary
   chemistry preparation; otherwise it is listed as not enforced.
   The panel shows **Relaxed: chemistry not validated**, the force field, each
   skipped check and each solver approximation, for example the UFF atom type
   and its ideal geometry for each metal, a neighbor count that differs from
   that geometry, or contacts to K⁺ that UFF treats as short bonds. UFF matches
   RDKit 2026.03.6; like RDKit, its square-planar angle term can bend trans
   ligands (cisplatin), and the panel says so. Switching modes discards the
   conformer and pins and generates again. In **Relaxed** mode with **UFF**,
   **Metal geometry (UFF)** lets you choose **Auto**, **Tetrahedral** or
   **Octahedral** per Fe, Ti, Mo or Re center before applying (for Re,
   **Tetrahedral** uses Re +7 and **Octahedral** uses Re +5). When the same
   metal appears more than once, selecting an atom in the preview marks its
   row with **•**. These choices change only UFF parameters for the current
   preview without adding ligands, saving a preference, or editing the drawing
   on Cancel, and each change restarts the preview and clears pins. Haptic and
   multi-center bonds, query atoms and hydrogen-bond interactions remain
   unsupported.
3. Wait for the initial conformer. Three mutually exclusive buttons choose
   **MMFF94**, **MMFF94s**, or **UFF**; the selected button is checked and the
   default is **MMFF94s**. If generation fails,
   choose another field to regenerate, or use **Generate 3D** to retry the current
   field. When MMFF has no parameters for the molecule (O₂, CO, any metal),
   generation tries UFF, selects it on success and shows the note "UFF used: …".
   If a UFF atom type is missing, ReShiki tries a type compatible with
   the drawn bonds and lists the approximation. It keeps your drawing and
   stereo assignments intact. Relaxing or evaluating never changes the
   chosen field. ReShiki refuses to
   build shapes UFF gets wrong: a lanthanide or actinide drawn with three or
   four bonds (CeF₃, ThCl₄) and any noble-gas compound (XeF₂), with a message
   that names the atom.
4. Use **Start relaxation** to enable live local relaxation. Drag an unpinned atom to move
   it while the rest of the molecule relaxes around the target. Dragging retains
   that atom's current displayed depth. **Stop relaxation** stops calculation and keeps the
   preview. You can move targets while stopped, then press **Start relaxation** to relax
   from the latest target. A converged live session shows **Live relaxation
   ready** and waits for another edit.
5. **Shift-click** atoms to add or remove them from the selection, then choose
   **Pin selected**. Pins hold exact physical XYZ positions during relaxation.
   Use **Unpin** before dragging a pinned atom, or **Clear pins** to
   release them all. A partial selection made before opening the preview is
   pinned at its newly generated positions; selecting the whole molecule starts
   with no pins.
6. Rotate with the **3D tilt** tool by dragging an atom or inside a ring, or use
   the preview controls **↶**, **↷**, **Tilt up**, **Tilt down**, and **Roll**.
   Switch back to Select for atom dragging and Shift-click selection. Rotation
   changes the viewing projection while retaining physical pins and energy.
   **Show original** lets you compare the untouched drawing.
7. Choose **Apply** to validate and commit the displayed projection as one Undo
   step. **Cmd/Ctrl+Z** restores the original drawing; Redo restores the applied
   result. **Cancel** discards the entire preview. Escape cancels an active atom
   drag first; with no active canvas gesture, it also cancels the preview.

The committed document stays unchanged until Apply completes. Ordinary graph
edits are paused during a preview. Pan and zoom remain available; switching
tabs pauses that tab's calculation. Apply rejects invalid coordinates, extreme
bond stretching, atom overlaps, and inversion or degeneration of specified
tetrahedral or double-bond stereochemistry.

For a neutral pyramidal amine, draw all three neighbors of nitrogen,
including any N–H bond, and use a wedge or hashed wedge to specify the
orientation. ReShiki checks that the generated and optimized coordinates
preserve that pyramid. This check says nothing about how quickly the
nitrogen inverts in a real molecule.

## Force fields and calculation scope

The backend uses the **Rust COSMolKit 0.6.6** implementations of ETKDGv3,
MMFF94, MMFF94s, and UFF, with its exact source revision pinned by Cargo.
The installed application is one executable and requires no Python or RDKit
runtime. The independent development comparison uses RDKit **2026.03.6**;
the embedded parameter sources originate from RDKit **2026.03.1**. The source
and distribution details are in [Rust 3D geometry distribution](geometry-backend.md).

Generation uses a bounded, seeded conformer ensemble, minimizes the valid
candidates with the chosen field, and selects their lowest energy result.
When a drawing retains valid, genuinely three-dimensional coordinates, those
coordinates are optimized first. Flat drawings, including tilted planes, and
coordinates that conflict with the specified chemistry use conformer generation.
Fullerene cages such as C₆₀ use a short initial trial and a distance-geometry
fallback without flat-geometry assumptions when that trial fails. This changes
the starting geometry; the chosen MMFF/UFF force field and stereo validation
still apply to the resulting molecule. Closed carbon cages must also stay
inside the supported near-convex geometry envelope; a folded or strongly
nonconvex cage produces a diagnostic instead of being applied. C₆₀ has a full
regression fixture; this does not establish support for every larger fullerene.
An unsuccessful ensemble dominated by planarity rejections may use that
alternate initialization for other strained structures too. If embedding times
out, ReShiki may retry with a single conformer. This reduces sampling rather
than changing the chosen force field. Retries remain bounded. The preview
identifies existing 3D geometry, cage or alternate starting geometry, and
single-conformer recovery.
Subsequent dragging performs bounded local minimization. Held drags use short
requests. Unchanged constraints allow longer continuous runs, targeting about
200 ms between updates when the molecule permits it. An unchanged set of
targets and pins pauses after 1,000 requested iterations or 160 requested
iterations without meaningful energy improvement. Moving a target or changing
pins resumes live calculation on the editable preview, and **Start**
deliberately retries. **Stop**
keeps calculation stopped until Start. This searches nearby
conformations rather than guaranteeing a global minimum. The displayed energy
is in kcal/mol; compare it within the same molecule and force field.
After switching fields in a stopped preview, press **Start** to recalculate.

The supported calculation domain is one connected covalent component. Available
memory determines admission of **128–640 original atoms**, with at most four
times as many original bonds and **4,096 all-atom coordinates**, including
temporary hydrogens. Unknown memory observations retain the 512-atom / 2,048-bond
envelope. Larger structures remain editable. See the
[calculation resource policy](chemistry-resource-policy.md) for independent
safety ceilings and time limits. Supported elements are
**H, B, C, N, O, F, Si, P, S, Cl, As, Se, Br, and I**, with valid valence and
available parameters for the selected field. Formal charges are limited to
−8…+8. Single, double, triple, and aromatic bonds, ordinary tetrahedral stereo,
and alkene stereo are supported. Query or variable atoms, radicals,
coordination and multi-centre attachments, hydrogen-bond contacts, partial and
quadruple bonds, and enhanced or non-tetrahedral stereo are rejected.

Calculation-only hydrogens are added on a detached graph and retained through
relaxation. Original atoms keep their IDs and order. These temporary hydrogens
are not inserted into the drawing by Apply. The resulting projection keeps the
editable document objects and specified chemical stereo; unspecified centres
do not acquire new document stereo assignments.

## Automatic depth, frozen gray, and original ink

**Automatic depth** is initially enabled in the preview. Rear atom labels,
bonds, and ring fills fade toward the canvas background as the projection
rotates; black ink appears gray on a light canvas. Base colors remain editable.
Depth appearance changes paint, independently of force-field calculation and
chemical bond styles.

Turning **Automatic depth** off freezes the current fade. It keeps the XYZ
projection and visible colors; further rotation does not recalculate the fade.
**Clear depth** removes the fade and restores the base colors while
keeping the current projection. Re-enable Automatic depth to make the fade
follow depth again. These preview changes are committed only by Apply.

After Apply, Select/Lasso offers **Enhance depth**, **Freeze depth**, and
**Clear depth** when applicable. Their **⋯** menu labels are **Enhance depth
appearance**, **Freeze depth appearance**, and **Clear depth appearance**.
They operate on complete selected molecular components, or all components
when nothing is selected. **Original ink** / **Use original ink for selection**
lets selected atoms and their connecting bonds use their base ink within an
otherwise faded molecule. Native documents retain the editable depth
appearance; figure and clipboard output use the visible paint.

The [Rear opacity control](rear-opacity.md) (ReShiki 0.12.0 and later)
separately makes rear ink lighter or transparent from
**Properties → 3D appearance**. Its default 100% preserves opaque paint.
**Clear depth** also restores rear opacity to 100% while retaining XYZ.

## Draw with mouse and keyboard

Keyboard drawing is **on by default** in Select and Lasso, including new blank
drawings. No F8 activation is needed. An initial single selected atom or bond's
two endpoints provide a visible target; otherwise the nearest visible atom or
bond to the view centre is used, with the marker and target text hidden. A blank
drawing initially targets the view centre, also hidden. The first actual pointer
motion over the canvas, canvas click, or arrow or drawing key reveals the hotspot.
When you select a caption, the crosshair stays hidden over its text. The
point stays active, and the crosshair returns as you move away.
A drawing key uses the initial target immediately, so keyboard-only startup
keeps the same placement.

Actual mouse motion or a canvas click transfers the hotspot to the pointed
atom, bond, or empty position. Arrow navigation and keyboard edits then retain
that hotspot until the pointer moves or is clicked again. A stationary pointer
does not pull the hotspot back to an older hover target. Moving to empty canvas
also provides a position where a shortcut can start another structure.

Wheel panning and Cmd/Ctrl-scroll zooming retarget a pointer-owned hotspot at
the drawing point now under the pointer, using the new zoom's picking radius.
Once arrow navigation or an edit owns the hotspot, scrolling keeps that chosen
target; only actual pointer motion or a canvas click transfers it back. Wheel
and subsequent pointer-motion events also retain their physical canvas positions
when delivered together, so the latest camera determines the hover point.

The [atom shortcuts](contextual-shortcuts.md#at-an-atom)
and [bond shortcuts](contextual-shortcuts.md#at-a-bond) apply at the hotspot.
On empty canvas, an atom letter creates the first atom. **0**, **1** and **comma**
each start a C–C bond. **3 / 6 / 7** starts phenyl / a six-member / a
five-member ring. **v** attaches or fuses a three-member ring, or seeds one on
empty canvas. **l** enters Cl at an atom or empty hotspot; at a bond it places
the double line on the left. These contextual commands take priority over
the classic **v / l** Select/Lasso aliases. Use the tool buttons to choose
Select or Lasso, or Escape to cancel/return to Select.

For example, on a new blank drawing, **n → 1 → 1** creates an N–C–C chain with
the final carbon active. Arrows navigate atom → bond → atom; **Shift+arrows**
skip the other target kind, moving atom → atom or bond → bond. Navigation does
not edit the drawing.

At a chain end, **0** continues the turn and **1** extends the zigzag. Both move
to the new carbon. At a carbon with two or three carbon neighbors, **0**
adds a single bond at 1.75× the drawing length. **1** keeps the regular
length. If the next bond reaches the start of the keyboard sequence,
it [closes the ring](contextual-shortcuts.md#draw-a-ring-with-the-keyboard).
Press **comma** (`,`) to add a branch and keep its origin active. Ring attachment
keeps the attachment hotspot. **Enter** opens the active atom's label draft,
even after a ring operation selected several atoms.
At a bond or empty hotspot, Enter opens Properties. To name a selected fragment
with **Abbreviate selection**, turn keyboard drawing off with F8 first; classic
Enter edits an existing selected abbreviation or contracts a multi-atom
selection. With hotspot drawing on, the active atom takes priority over the
selection.

For a coordination contact, mark a donor N/O/S/P with **[**, navigate to a transition metal and use **Coordinate** or press **}**. This adds a directed dative contact without moving atoms; **]** keeps its ordinary covalent checks. See [coordination contacts](fragment-joining.md#coordination-contacts-in-place) for scope and projection styling.

To close an open chain, navigate to one endpoint and press **[**, then navigate
to the other endpoint and press **]**. This adds a single bond and clears the
mark. Self-connections, duplicate bonds, and rejected valence changes leave the
drawing unchanged. Committed edits are Undo steps; Undo/Redo also restore the
hotspot and connection mark associated with the edit.

Press unmodified **F8** or turn off **Keyboard drawing** in the controls. This
applies to every tab in the window and restores classic pointer/selection contextual shortcuts and arrow
nudging: arrows move a selection by 1 drawing unit, or 10 with Shift. The choice
survives tool changes, and new and reopened tabs follow it. Each drawing keeps
its own target and mark. **Settings → Drawing → Keyboard drawing at startup**
sets how ReShiki starts, on by default. F8 or
the **Keyboard drawing** command turns it back on and returns to Select.
With keyboard drawing off, clear the selection and point to empty canvas to
use **v / l** for Select/Lasso. At a classic atom or bond target, their existing
chemical actions still apply.
**Escape** retains ordinary cancel/return-to-Select behavior and preserves the
on/off choice; it is not a persistent off command.

Other drawing tools suspend the hotspot and clear a pending connection mark.
Return to Select or Lasso to resume automatically, unless this tab was opted
out. Without a selected atom or bond, the resumed target stays hidden until
pointer motion, a canvas click, or an arrow or drawing key, including after
applying a text label. Text fields, atom-label drafts, and dialogs retain their
typing and caret keys; finish or cancel them before canvas shortcuts. Cmd/Ctrl and Alt retain
their usual modified commands. Lowercase and uppercase remain distinct, and
**Shift+3–8** still selects ring tools.

## Reviewer reproduction: keyboard targets and history

Use a new drawing for each empty-seeding case, with Select or Lasso active and
no draft or field focused. Do not press F8 to start. Once a keyboard step has
chosen the hotspot, leave the pointer still until testing a deliberate mouse
transfer. In navigation cases, choose the arrow pointing toward the next
visible target; Left, Right, Up, and Down prefer connected targets.

| Keys / gesture                  | Target/setup and short reproduction                                                                     | Expected result                                                                                                                                   |
| ------------------------------- | ------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| n; 1; 3 / 6 / 7                 | In separate new blank drawings, press the shown existing shortcut directly                              | Create N; a C–C bond with its new endpoint active; or the corresponding ring, without F8 or mouse placement                                       |
| Arrow / [ / ] / Enter           | On a blank drawing, try these before seeding                                                            | No graph or Undo entry is created; Enter opens Properties, while navigation and connection keys need a target                                     |
| Arrow                           | Seed **n → 1 → 1**, then press an arrow toward the previous atom twice                                  | Atom → intervening bond → atom; positions and connectivity do not change                                                                          |
| Shift+arrow                     | From the same chain, navigate first from an atom, then from a bond                                      | Atom → atom or bond → bond; the other kind is skipped without editing                                                                             |
| Mouse motion / click            | Move to or click an atom, a bond, then empty canvas                                                     | The hotspot transfers to that atom, bond, or drawing position                                                                                     |
| Stationary pointer              | Move onto one atom, use Shift+arrow to another, then type n without moving the pointer                  | The keyboard-chosen atom changes to N; the previous hover does not steal the target                                                               |
| Wheel after hover               | Hover an atom, then pan or Cmd/Ctrl-scroll without moving the pointer                                   | The hotspot and context row retarget the atom, bond or empty position now under the pointer                                                       |
| Wheel after navigation or edit  | Hover an atom, choose another with an arrow or edit it, then scroll with a still pointer                | The keyboard/edit-owned target stays chosen; scrolling does not transfer it back to hover                                                         |
| 0 / 1 / comma                   | Try each key at the end of a three-carbon chain                                                         | 0 continues the turn, 1 extends the zigzag and comma keeps the original carbon active                                                             |
| 000000 / 0o11 × 6               | On separate blank drawings, type six zeros or repeat 0o11 six times without moving the pointer          | Cyclohexane or 18-crown-6 closes at the starting atom. Undo opens the ring and Redo closes it again                                               |
| v / l                           | Try v at an atom, a bond, or an empty hotspot; try l at an atom or empty hotspot, then at a double bond | v attaches/fuses/seeds a three-member ring; l enters Cl or places the double line left; neither selects a tool while its chemistry action applies |
| Enter / Escape                  | Seed a ring with 3 and press Enter with its ring selection intact; press Escape                         | Only the active atom's label draft opens; Escape closes the draft and keyboard drawing remains on                                                 |
| F8; Enter                       | Select several uncontracted atoms, turn keyboard drawing off, then press Enter                          | Classic Abbreviate selection opens; a fully selected existing abbreviation instead opens its label draft                                          |
| [                               | At an open-chain endpoint, press [; repeat at a bond target                                             | Mark the atom without an edit; a bond target only shows the atom-target hint                                                                      |
| ]                               | After [, navigate to the other nonbonded endpoint with available valence and press ]                    | Add one single bond, keep the current atom active, and clear the mark; rejected connections do not edit the graph                                 |
| Cmd/Ctrl+Z; Cmd/Ctrl+Shift+Z    | Undo/Redo a connection, growth, or branch; Windows also accepts Ctrl+Y                                  | Restore the graph, hotspot, and mark for each committed edit; navigation and marking alone add no Undo entries                                    |
| F8 / Keyboard drawing control   | Turn keyboard drawing off, select an atom, and use Arrow / Shift+arrow                                  | Classic 1 / 10 unit nudging returns; tool changes, other tabs and new tabs keep it off                                                            |
| v / l with keyboard drawing off | Clear the selection and point to empty canvas, then press v or l                                        | Classic Select/Lasso tool aliases work; classic atom/bond contextual chemistry remains available at its targets                                   |
| F8                              | With keyboard drawing off, press F8 again in any tab                                                    | Return to Select and re-enable hotspot drawing in every tab                                                                                       |
| Another tool / Escape           | With keyboard drawing on, choose a bond or text tool, then press Escape                                 | The other tool suspends the hotspot; Escape returns to Select and resumes it without changing the on/off preference                               |
| Escape                          | Press Escape in Select once with keyboard drawing on, and once after F8 turned it off                   | Ordinary cancellation preserves each state; Escape does not toggle keyboard drawing                                                               |

For the optimizer review, select a whole molecule and press **Cmd/Ctrl+Shift+D**;
check each of the three force-field buttons, **Start/Stop**, Shift-selection
and **Pin selected**, Select ↔ 3D tilt, and **Automatic depth** off versus
**Clear depth paint**. Finish once with **Cancel** and once with **Apply →
Undo → Redo**. Expected behavior is described above; these are reproduction
steps, not additional platform-validation claims.

ChemDraw's contextual hotkeys informed this workflow. Its
[ChemDraw 21 manual](https://chem.beloit.edu/classes/programs/ChemDraw_21_manual.pdf)
documents arrow hotspot navigation with a selection tool and assigns **F8** to
**View → Reduce** (zoom out). ReShiki assigns F8 to the window-wide keyboard
drawing toggle. ChemDraw remains the reference for contextual chemistry; ReShiki's
default hotspot lifecycle, empty-canvas seeding, branch focus, and **[ / ]**
connection commands follow the contract above. This is not an exact ChemDraw
clone. Revvity's [ChemDraw tips and tricks guide](https://revvitysignals.com/sites/default/files/2024-05/rs-e-book-chemdraw-signals-chemdraw-tips-and-tricks-eBook.pdf)
provides further contextual shortcut examples.
