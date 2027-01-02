# Crystal structures

ReShiki can open a crystal in 3D Studio or place its unit cell in a 2D drawing.
The drawing shows the structure as a
[3D model](3d-keyboard-drawing.md#show-a-molecule-as-a-3d-model) with the same
styles, panel and **Show as** menu as any molecule shown in 3D.

## Open a structure

Drop a CIF on a **3D Studio** tab, use Studio’s **Import**, or choose
**File → Open**. Select a structure by block name, reported formula and
space group. Only blocks with a cell and fractional atom sites appear.
If the CIF omits symmetry operators, Studio shows only the listed atoms
and marks the group **Unverified** unless the file reports P1.

- **Open crystal** keeps the periodic unit cell.
- **Isolate molecule** follows bonds across cell boundaries and opens one
  complete molecule without periodicity. Studio picks the finite component
  with the most non-hydrogen atoms, taking the first in a tie. This leaves
  out separate counterions, solvent and other molecules. If the entire
  structure is an extended network, choose **Open crystal** instead.
- **Open both in 3D** creates two independent, unsaved Studio tabs.
  No calculation starts automatically.
- **Open in 2D** creates a drawing. Dropping one CIF onto an existing
  drawing inserts a single structure directly. For a multi-structure CIF,
  choose a block and **Insert in 2D** to add it to that drawing.

**Partial** marks fractional occupancy. The reported formula may differ
from the atoms actually imported after disorder selection. Check the
composition, connectivity, charge and spin before starting a calculation.

The drawing also accepts files through **Import → Choose file…**.

| File                         | Read                                                                                                 |
| ---------------------------- | ---------------------------------------------------------------------------------------------------- |
| `.cif`                       | Cell, fractional atom sites, symmetry operators, disorder groups, displacement parameters (Uᵢⱼ, Bᵢⱼ) |
| `.pdb`                       | `CRYST1` cell and `ATOM`/`HETATM` records of the first model, for small molecules and ligands        |
| `POSCAR`, `CONTCAR`, `.vasp` | VASP 5 lattice and scale factor, element and count lines, Direct or Cartesian positions              |
| `.xyz`                       | A molecule without a cell                                                                            |
| `.xyz`, `.extxyz` (extended) | `Lattice="…"` and the `species` and `pos` columns of `Properties`                                    |

A structure with a cell opens as a 2D drawing with depth, in a parallel
projection so the cell's edges stay parallel. The opening view is chosen so
the labels read well: of the views that show every axis and keep the origin
behind the box, it first keeps atom labels nearly as far apart as the best
view, then compares clearance from axis labels, bonds and box edges. The
one closest to the cell as crystallographers draw it wins (_b_ to the right,
_c_ up and _a_ toward you,
seen a little from above); otherwise a slight tilt off looking down _c_ or
down the body diagonal, as for a rhombohedral primitive cell. Rutile's Ti no
longer sits behind O. The drawing is at the theme’s molecular scale (1.54 Å per bond
length) or larger, so the shortest cell edge is at least 8 label heights and
a bond between two labels, as CO₂'s C=O, at least 2.4. If crystal labels
still overlap, an import note suggests **Look along** or **Show as 3D**.
All labels stay in the drawing.

A plain XYZ file without a cell opens as a 3D model. For small molecules
with explicit hydrogens, ReShiki can tilt the opening view to separate
the labels in 2D. This adjustment applies to molecules of up to 128 atoms
and skips coordination metals. A terminal H label can sit slightly farther
along a short projected bond to leave room for the line. The atom positions
and distances in the 3D model stay unchanged.

**Show as 3D** shows the model in that same view: drag inside the frame to turn
it, double-click to come back to the opening view, and use **Properties → 3D
model** for **Ball & stick**, **Stick**, **Wireframe** or **Space-filling**, plus
**Ellipsoids** when displacement parameters are present.
**Show as 2D** brings back the opening drawing. **From the 3D view**
flattens the model at its current angle. **Both** places the model beside
the drawing or below it if the space on the right is occupied.

New imports keep their file geometry, including plain XYZ models without
a cell or site labels. Models from these files do not show the
linked-molecule **Structure changed** message, **Update model** or
**Regenerate conformer**. **Atom labels → None / Heteroatoms / All** and the
other appearance controls remain available in **Properties → 3D model controls…**.

For plain XYZ models, you can add, remove or change ordinary bonds between imported atoms without losing the coordinates. A wedge, hash or connection to an outside atom removes the model. For a trajectory, [choose the frame to open](https://reshiki.com/guide/calculation-files/#open-a-file-with-several-frames).

## What you see

- **The unit cell** is a box in the canvas's ink: the three edges hidden behind
  the cell are dashed, a dot marks the origin, and _a_, _b_ and _c_ label the
  lattice vectors, each just past its axis's end in the widest gap between the
  box edges there. In 3D the box turns with the model, appears in every style
  and the model's frame always holds it. In Space-filling, balls hide front
  edges and the origin dot behind them; the origin's own atom keeps its dot,
  and axis labels stay on top. In 2D it follows the drawing's atoms
  wherever they are moved, and atom labels sit on a halo of paper so no edge
  runs through them. Both appear in PNG, SVG and PDF export.
- **The 2D drawing** shows atom labels and bond lines. Carbons with bonds are
  plain vertices, as in any skeletal drawing, except a linear carbon (its two
  bonds 165° or more apart, as in CO₂), which shows its C so O=C=O does not
  read as O=O. A bond behind another shows a gap where they cross, and a bond
  that leaves the cell is a short, light dashed stub, 40% of the bond.
- **Atoms sit on the box** where their fractional coordinates put them. The
  drawing keeps each atom once, inside the cell; in both 2D and 3D, an atom on
  a face, edge or corner at the origin's side is shown again,
  as a lighter copy, on the far face, edge or corner, so rock salt shows all 27
  ions and every corner of the box has its atom. A molecule goes by its centre
  and is copied whole. The copies default to 55% opacity, follow the drawing and
  cannot be edited separately, so chemistry, IDs, the formula and saving are
  unchanged; bonds between the cell's atoms and the copies are drawn in full.
- **Ion charges** are hidden in 2D, since the formula carries them; choose
  **Properties → Structure → Ion charges → Show** to label each ion, as Na⁺
  and Cl⁻. The choice is kept in the file.
- **Repeat** in **Properties → Structure** shows 1 to 4 cells along each of
  _a_, _b_ and _c_ in 2D, 3D and Both, one Undo step each. The model's own cell
  stays the editable drawing; the other cells are lighter copies that
  follow it, not separate atoms. Bonds between cells are drawn in full and the
  dashed stubs only leave the outside of the whole repeat; atoms on the near
  faces are copied onto the far faces of the whole repeat. The box holds every
  cell, thin light lines mark where cells meet on its outside, _a_, _b_ and _c_
  label the ends of the whole repeat, and Fit takes in all of it. The choice is
  kept in the file and shared by both halves of Both, including after display
  changes. **Copy opacity**, below Repeat, sets the opacity of boundary and
  repeat copies in both 2D and 3D; it defaults to 55% and is kept in the file.
  At 100% the copies are drawn as ordinary opaque balls.
  Repeat, Copy opacity and Look along are also in **3D model controls…**.
- **Look along** _a_, _b_, _c_ or [111] turns the 3D model to look straight
  down that direction. It turns the 2D drawing too, tilted a little (at most
  about 15°) where stacked atoms would hide each other, as rock salt's along
  _c_. An axis seen end-on has no label. Each repeat change lays out a visible
  2D drawing along whichever of the four keeps the labels of all the cells
  nearly as far apart as the best view, allowing a word space between labels
  on the same line and preferring a lattice axis, until you choose a direction
  explicitly; that choice stays selected and is kept in the file. A visible 3D
  model keeps its rotation when the repeat changes.
- **Molecular crystals** keep whole molecules. Each molecule is made whole
  across the cell boundary and kept once, where its centre lies in the cell, so
  atoms of a molecule on a corner or face stick out of the box.
- **Extended networks** such as NaCl, rutile or silicon, where bonds link an
  atom to its own copy in the next cell, keep each atom once inside the cell.
  A bond that leaves the whole shown box is drawn from its atom as a dashed
  half-bond toward the neighbouring cell.
- **Bonds** come from covalent radii (Cordero et al., 2008): two atoms are
  bonded when they are closer than their radii plus 0.45 Å, across the cell
  boundary too. In whole molecules, uncharged C, N, O and S take double or
  triple bonds until each has its usual valence, so CO₂ is O=C=O and urea has
  its C=O; a molecule where that does not work out exactly, as one whose file
  leaves out hydrogens, keeps single bonds, and so do extended networks.
  When you import coordinates into a drawing, the crystal reader skips
  metal–metal bonds in structures with oxygen, nitrogen, carbon, sulfur,
  phosphorus or a halogen.
  This avoids drawing a Ti–Ti bond at 2.96 Å in rutile. Importing coordinates
  directly in 3D Studio adds a local check for metallic contacts, described
  below.
- **Atoms** are explicit: no hydrogens are added, and a charge in a CIF type
  symbol (`Na1+`, `O2-`) or a PDB charge column stays on the atom.
- **Properties → Molecular properties** gives the formula and mass of the
  whole drawing and, when atoms are selected, their formula and mass as well.
  It says that chemical analysis is unavailable, since the bonds come from
  distances, not chemistry.

## ORTEP thermal ellipsoids

When a model has displacement parameters, choose **Properties → 3D model →
Ellipsoids**. The ellipsoids enclose **50%** probability by default; choose
**30 / 50 / 70 / 90%** to change their size. Anisotropic Uᵢⱼ values are
converted from the CIF cell basis to a Cartesian displacement covariance.
The principal axes give the orientation and their square-root eigenvalues,
scaled for the chosen probability, give the radii. Isotropic U values give
spheres at the same probability.

Each anisotropic non-hydrogen atom has principal-plane ellipse outlines,
with solid visible halves, and a darker octant facing the viewer bounded by
three arcs. The projected outline follows the exact ellipse under the current
rotation and perspective. **Flat** and **Glossy** retain their usual shading;
bonds are sticks between the ellipsoid surfaces. Hydrogens, atoms without
ADPs and atoms with non-positive-definite displacement tensors use small fixed
spheres. Their size does not depend on probability. SVG, PNG and PDF export
use the same drawing as the canvas.

For a crystal, **Molecule only → On** shows the whole molecule or molecules
containing the CIF's asymmetric-unit atoms, without the unit cell or packing.
Molecules already made whole across cell boundaries remain whole. This changes
only the 3D display: hidden atoms and bonds remain in the document, its formula
and its saved structure. Repeat settings do not add copies to this view.

With Molecule only on, **Include solvent** defaults to **On**. Set it to
**Off** to hide discrete molecules with **at most eight non-hydrogen atoms**
and **fewer non-hydrogen atoms than the largest selected discrete molecule**.
All equally large molecules remain. This size rule is a display convenience,
not chemical solvent recognition: small coformers, counterions or ligands can
also be hidden. Extended networks are retained and have no isolated whole
molecule to extract; their cell atoms remain visible without the box or
boundary half-bonds. For older saved crystals and formats without
asymmetric-unit provenance, Molecule only conservatively keeps all molecules.
Reopen the original CIF to recover the asymmetric-unit selection.

The style, probability and filter choices survive native save/reopen and
Undo. Drawings using these settings require document version **32**; drawings
with the default controls retain their previous version **30**, or **31** if
they have custom reaction-label gaps. Older drawings keep their display and
open with 50% probability, Molecule only off and Include solvent on.

## Coordination polyhedra

When a crystal is shown in **3D** or **Both**, choose **Properties → 3D model →
Polyhedra** (also in **3D model controls…**) to draw coordination polyhedra
around bonded centers:

- **Off** hides polyhedra and shows the ordinary 3D model.
- **With atoms** folds bonds around each selected center into translucent faces
  while keeping the atoms visible.
- **Only** draws opaque faces and hides the polyhedra’s center and corner atoms.
  Other atoms stay visible.

Polyhedra include bonded neighbors outside the unit cell and honor **Repeat**
and display copies. Under **Centers**, toggle any element present in the crystal
on or off, or choose **Default** to return to automatic selection (metals with
four or more neighbors). The first element toggle starts from those automatic
choices. Turning every element off keeps an explicit empty selection until you
toggle an element back on or choose **Default**.

Polyhedra affect only the 3D display: the 2D drawing, formula and saved atoms
and bonds remain unchanged. Each mode, center or **Default** change is one Undo
step and survives native save and reopen. Drawings using polyhedra settings
require document version **63**; drawings left at the defaults retain their
previous version.

## Editing a crystal

### In a 3D Studio tab

Right-click an atom or bond in a drawing, or a 3D frame, and choose
**Edit in 3D**. The linked tab opens the whole molecule. For a flat
drawing, Studio uses wedge and hash bonds and stored stereochemistry to
set the starting depths of atoms. It adds implicit and fixed-count hydrogens
to their parent atoms. Hydrogens already drawn as atoms keep their identities
and isotope labels. Check the approximate starting geometry before calculating.
In **Properties**, **Edit in 3D** stays below the tabs as you scroll.
When the molecule has a model, **2D**, **3D** and **Both** stay there too.

Choose **Edit in 3D** again to return to the same linked tab with its
constraints, calculations and Undo history intact. Picking an atom, a
bond or part of the molecule in the drawing selects the matching atoms
in Studio. If any are missing, Studio clears the selection. Opening a
3D frame or a whole molecule keeps your previous Studio selection.
A changed source opens separately so you can keep working on either version.
Studio starts in Select mode when you return through the drawing.
The header switch takes you between a drawing and its linked Studio tab.
If several Studio tabs link to the drawing, it prefers the last Studio tab
you used when that tab belongs to the drawing.
A standalone Studio document stays independent of tabs opened from
the drawing.

If you changed an element, added an atom or changed a bond in 2D,
Studio builds a new starting geometry from the current drawing.
Review the geometry and relax it before using it in a calculation.
The old model remains in the drawing until you apply the update.

To start from scratch, press **⌘K** on Mac or **Ctrl+K** elsewhere,
then choose **New blank Studio**. The tab opens on an empty black canvas.
Choose an element on the left, then click the canvas or use the placement
button to put it at the origin. **Starter structure…** and **Import…**
are in the top toolbar. The moon button at the bottom switches to a light
canvas.
Each saved Studio document has its own tab, save path and Undo history.
On desktop, reopening the same file takes you to its existing tab with
your edits intact. **File → Open** brings the document to the front.
If you switch tabs while Studio’s **Import** picker is open, the import
keeps your current tab in front. Importing coordinates or loading a preset
from a saved or linked Studio tab opens a new tab and leaves the original
document and its Undo history intact.

To place an element, open **Table** on the left or **Build → Element →
Periodic table…**. Choose a symbol, then click empty space to place it.
Click a hydrogen to substitute it, or hold Alt (Option on Mac) while clicking
another atom to replace it. All 118 elements are available for building.
Each calculation engine supports its own set of elements.

Choose **Update 2D model** to apply edits to the drawing. You can add,
remove or replace atoms and fragments in an ordinary linked molecule.
Existing atoms keep their drawing positions. The first update of a flat
molecule adds a 3D view beside it, linked to the same atoms. Undo in the
drawing reverses the update in one step. If you selected another molecule
while Studio was open, the drawing selects the updated molecule and
brings it into view.

When you send a molecule to a drawing, ReShiki saves its Studio atom
numbers in the `.rsk` file. **Edit in 3D** restores those numbers, including
hydrogens folded into 2D labels. Calculations keep their own frame order.
Older drawings without this mapping open in calculation order.

If you froze atoms or set a distance, angle or dihedral constraint, save
the **Studio file** as well. **Send to 2D** and **Update 2D model** keep
the coordinates in the drawing. Reopen the Studio file to continue with
the same frozen atoms and constraints. Studio shows a reminder next to
the transfer button and again in the drawing after a successful transfer.
When the first placement names a blank drawing, **Undo** also restores
its original title. **Redo** brings back the molecule and its title.

![Save reminder beside Update 2D model](images/studio-transfer-reminder/both-update.png)

If you change the model style, lighting or rotation in the drawing,
Studio keeps those choices when you send geometry back. Changing a
setting in Studio updates that setting in the drawing.

The drawing’s input-file dialog identifies new or edited Studio coordinates
as **3D Studio geometry** unless they match a saved xTB optimization or
conformer search result.
Changing only the view preserves the previous source. A force field saved
for regenerating the model does not identify how Studio obtained its coordinates.

If you undo the first update in the drawing, Studio shows **Send 2D copy**
while the linked model is missing. Redo in the drawing restores the link
if you have not sent a copy.

Studio inserts a separate model if the source chemistry, hydrogen
attachments, coordinates or cell have changed in the drawing. It also
preserves the original when the atom mapping is ambiguous, an isotope
changes, or a change to the atoms would affect a shared or abbreviated
structure. Editing atoms or bonds in file-derived geometry, periodic
structures or fixed multicenter models also produces a separate model. To update in place, each implicit hydrogen must remain
neutral and have exactly one single bond to a heavy atom.
If Studio detects a new conflict with a drawn stereocenter or a double
bond’s E/Z configuration, or cannot check the stereochemistry, it inserts
the edited geometry separately. Studio checks stereocenters and E/Z
configurations on ligands with fixed multicenter attachments. If a stereo
mark involves the attachment point or a site bonded directly to it,
Studio keeps the original and inserts a copy. The copy retains the edited
3D coordinates. Select **3D** to inspect them. The new projection leaves
the original sites unmarked. It can add wedge and hash bonds within a
newly copied group.
If you make a molecule with implicit hydrogens periodic, Studio inserts
a separate model with explicit hydrogen sites.

If you closed or replaced the source drawing, Studio sends the result to
a new drawing. A standalone Studio sends to the last drawing you used.
If that drawing is unavailable, it uses the nearest drawing tab or creates
one when none are open. Hover over **Send to 2D** to check the destination.

When atoms overlap in a molecule’s XY projection, **Send to 2D** tries
other viewing angles and can increase the drawing scale. The attached
3D model retains its original coordinates.

Opening a model keeps the drawing’s bonds even if you deleted the last one.
Studio expands a fixed multicenter bond into individual contacts, such as
the five iron–carbon contacts per ring in ferrocene. Coordinate updates
preserve the drawing’s centroid anchors. If you edit the bonds of such a
model, Studio inserts a separate copy with individual contacts.
**Auto-bond** replaces the entire bond network using distances, including
bond orders and periodic images. Use **Undo** to restore the previous bonds.
**+H** accounts for formal charge when filling common main-group valences.
In a crystal, hydrogen placement and replacement use the bond order and
direction of each bonded image, including bonds across cell boundaries.
Replacing a hydrogen with an atom or a fragment keeps it in that hydrogen’s
cell image.

To move a group together, select its atoms and open **Studio clipboard**
in **Build** or **Cell**. Pick **X**, **Y**, **Z** or, in a cell, **Normal**
(perpendicular to the a–b plane). Enter a positive **Step** in ångströms
and choose **− Move** or **+ Move**. With two or more atoms, enter an
**Angle** in degrees and choose **− Rotate** or **+ Rotate**. The default
is 15°. The axis passes through the center of the selected atoms.

Unfreeze or deselect frozen atoms before moving the group. Rotation
keeps a finite molecule together across cell faces and preserves its
bond images. Studio refuses a rotation if the selected bonds form an
extended periodic network.

**Invert stereocenter** rotates the two smallest movable branches as rigid
groups, preserving the handedness of other centers. If ring bonds or frozen
atoms leave fewer than two movable branches, the structure stays unchanged.
In a crystal, Studio follows the stored bond images of a finite molecule
across cell faces. Inversion is unavailable for extended periodic networks.

Drag the canvas to rotate the model. Scroll over an atom to zoom in or out
around it. Drag with the middle mouse button to pan. Use **Fit** to bring
the whole structure back into view.

With **Move**, drag an atom or a selection. Frozen atoms stay in place.
When you release the pointer, the view stays put and the inspector updates
the coordination. Studio keeps the same shading and bond outlines while
you rotate, move atoms, scrub through a trajectory or play a vibration.

Press **Escape** during a move to put the atoms back and keep any completed
calculation. Moving atoms stops an active calculation. Choosing another tool,
using **Fit**, saving, or switching tabs finishes the move. You can reverse
it with a single **Undo** in the original tab. Releasing the pointer in the
next tab leaves its structure and camera unchanged.

When placing an atom or group in empty space, hold **Alt** (**Option** on
Mac) and scroll to change the placement depth. Each Studio tab remembers
its own depth until you edit the structure.

Use the **+** and **−** controls in the inspector to open or close sections.

In **Measure & modify**, pick two, three or four atoms to edit a bond
length, angle or dihedral. Picking the same atoms in reverse order selects
the same coordinate. **Add scan** replaces a freeze on that coordinate.
Freezing it again replaces the scan. **Undo** restores the previous setting.

In the browser, **Clean** and **Local Preview** keep the cell and frozen
atoms fixed. You can cancel while they run. Use the desktop app for
**Relax**, MMFF94s, UFF or optimization with frozen distances, angles
or dihedrals.

Switching a crystal to **Molecule** brings each finite molecule together
across cell boundaries and keeps its bonds. If a bond network extends
through the crystal, Studio keeps the cell to avoid cutting that network.

Open **Build → Functional Group** and choose **Groups**, **Rings** or
**Ligands**. The open circle in a thumbnail marks the atom on your current
structure. The dashed line shows where the fragment joins it. A ligand
can have more than one contact. Hover over a tile to read its full name.

To try it, load **Benzene**, select a hydrogen and choose **−tBu**.
Use **Replace H** to add tert-butyl. **Undo** restores the hydrogen.
The gallery also includes ethyl, isopropyl, vinyl, ethynyl and acetyl.

![Studio group picker with the attachment point marked on each template](images/studio-fragment-gallery/groups.png)

Choose a functional group and move the pointer to preview its atoms and
bonds. Click an atom to attach, or click empty space to place a separate
group. Hovering over a repeated crystal atom shows the preview on that
copy. Clicking it edits the corresponding atom in the original cell.
The preview snaps into place near a selected atom’s suggested attachment
point. Hold **Alt** (**Option** on Mac) to place freely even over an
atom. **Alt + scroll** adjusts the depth relative to the selection or the
model center. The first group in an empty tab establishes the origin.

The element and fragment tools share attachment limits. Neutral nitrogen
and boron accept three single bonds. Set the charge to N⁺ or B⁻ to add a
fourth. Manual attachment allows higher valences for phosphorus and sulfur.
Click a terminal hydrogen to replace it on a saturated atom.

To replace a whole methyl group, choose **Functional Group** and pick
a different group or a ring. Click the carbon in a terminal CH₃, or select
it first and use **Replace CH₃**. The new group follows the same bond.
Clicking a single H instead keeps the carbon and replaces only that H.
Studio leaves a methyl group in place if it includes a frozen, constrained,
charged or isotope-labeled atom, or if any of its H atoms were drawn in 2D.

In close quarters, Studio tries rotating the incoming group about the
attachment bond to ease crowding. The preview shows the placement you
will get. Check the geometry before calculation, especially for adjacent
rings. Relaxation remains a separate step.

For example, select the terminal carbon of toluene in a drawing and use
**Edit in 3D**. Choose **−CF₃**, then **Replace CH₃** and **Update 2D model**.
The ring stays in place. To reverse the change in Studio, use **Undo** there
and update the drawing again. The drawing also has its own **Undo**.

**Copy a group from a molecule**

1. Open the molecule in Studio and choose **Build**. In **Rotate / Select**
   or **Measure**, click the atom that will stay behind. Shift-click the
   neighboring atom where the group starts.
2. Check the small structure beside **Copy group**. The open circle marks
   the attachment point. Choose **Swap** to take the other side of the bond.
   Copying leaves the original molecule unchanged.
3. In the same Studio tab or another one, select an ordinary terminal H
   or a terminal CH₃ carbon. Rotate the model to check the preview. If
   the group extends past the window, use **Fit** to bring the target and
   the entire group into view. Choose **Replace H** or **Replace CH₃**
   in the **Copied group** card.
4. Use **Update 2D model** to send a linked edit back to the drawing. You can
   reuse the group until you copy another, choose **Clear** or quit ReShiki.

For example, in ethanol, pick one H on the methyl carbon and then that
carbon. The copied group is –CH₂CH₂OH. Replacing the methyl group of
toluene with it gives 2-phenylethanol.

![Preview of a copied hydroxyethyl group replacing the methyl on toluene](images/studio-copy-group/preview.png)

Use a single bond outside a ring in a nonperiodic molecule. This lets you
copy a whole ring by selecting its connecting bond. A frozen or constrained
group cannot be copied. For a flat drawing with stereochemical marks on the
group, generate a 3D model first. Studio uses the copied 3D coordinates
to draw stereocenters and stops the transfer if their configuration is
ambiguous. Sites lifted from an unmarked drawing remain unmarked. Applying
a calculated conformer can resolve a site when at least three neighbors
came from the drawing and their new positions clearly define the center.
Moving or rotating a molecule as a whole keeps unmarked sites unmarked.
Returning to the input geometry restores the unassigned site.

The clipboard belongs to this ReShiki session and leaves your system
clipboard alone.

When an element change needs fewer bonds, Studio can remove ordinary
terminal hydrogens. It keeps drawn, isotope-labeled, charged and frozen
hydrogens. If the new element would still have too many bonds, Studio
leaves the structure unchanged.

For **η⁵-Cp** or **bpy**, click a metal to attach the ligand or empty space
to place it separately. The preview shows why a fragment cannot attach.
An empty-space click near an ineligible atom places the fragment separately.
Bound Cp uses five metal contacts as in the ferrocene preset. Bipyridine uses two
nitrogen-to-metal dative bonds. Attaching **PMe₃** through its phosphorus
to a metal in the same cell creates a solid [coordination bond](bond-tools.md#show-a-coordination-bond-as-a-solid-line).
For molecular files with single P–metal bonds, **Send to 2D** offers
**Use dative** when a neutral phosphine's hydrogen count could change.
These templates give starting geometries.
Attaching an element or fragment to a metal, including a metal ion, has
no fixed coordination cap. Automatic hydrogen completion skips metals.
When you attach a fragment to a metal, Studio checks for overlaps with
all existing atoms except the anchor metal, including across cell faces.
An overlap warning leaves the fragment in place. Use **Undo** to remove it.
Check the charge, spin and coordination before running a calculation.

Studio keeps aromatic, dative (including donor direction), quadruple and
partial bonds within a cell. The 3D view shows these as single sticks.
New partial bonds in a drawing have one solid line and one dashed line.
Updating an unchanged bond keeps its drawing style. Hydrogen interactions stay on the
linked drawing. Across cell boundaries a drawing can store only single, double
and triple bonds. Save a Studio file to retain other types across cells.
Local Preview uses approximate harmonic springs. By default, aromatic and
partial bonds have target lengths between single and double bonds, and
quadruple bonds use a shorter, stiffer spring than triple bonds. Some
element pairs use fixed target lengths regardless of order. For example,
Pt–Pt always uses a 2.775 Å target and the same spring stiffness.

Studio’s **Import** reads XYZ files up to 128 MiB. It checks the entire
trajectory before replacing the working structure. A trajectory can have
up to 1,000 frames, 10,000 atoms per frame and 1,000,000 atom rows in total.
Studio also accepts single XYZ structures up to 10,000 atoms. Above 2,000
atoms it loads the coordinates directly and infers bonds in Studio.
Supercells, slabs and interfaces use the same 10,000-atom frame size.
Keep the same atoms, isotopes and periodicity in each frame. Cell dimensions
can change. Use finite values for coordinates and cell vectors.

Step through the trajectory in **Compute**. Measurements follow the visible
frame. **Save** and **Send to 2D** use the working structure. Choose
**Apply this frame** (or **Apply this image** for NEB) to use the preview
for editing, or **Return to working structure** to leave it unchanged.
After aligning frames, apply the frame again to use the aligned coordinates.
Outside **Compute**, the energy badge appears only when the selected result
matches the working geometry. If it differs, **Analyze** and the working
structure section of **Input** let you apply the selected frame directly.
Descriptors use the working coordinates. **Minimum cone** starts from
those coordinates and previews a separate ligand conformation.

After a conformer search, select another row in **Compute** and choose
**Compare vs #1**. The overlay and RMSD follow the selected conformer as
you step through the rows. The table and overlay compare heavy atoms when
there are at least two, otherwise all atoms. The frame summary always
compares all atoms with conformer #1, so hydrogen positions can change its
RMSD even when the heavy atoms coincide. **Hide overlay** ends the comparison
and leaves the working structure and the reference in **Analyze** unchanged.

A star beside a rank marks a relaxation that reached the step limit before
converging. **Local Preview** uses approximate strain energies for the
weights. **Export multi-XYZ** preserves isotope labels and identifies the
RMSD reference, temperature, engine and convergence status for each conformer.

To keep the whole trajectory, use **Input → Export trajectory (.xyz)**.
The export includes available cell vectors, isotope labels, energies, forces,
time in femtoseconds and temperature in kelvin.

Single structures and trajectories both retain isotope labels such as
`D`, `T` and `13C`. The formula, Atoms table and Studio atom labels show
the isotopes. Studio uses the labelled masses for density and the
molecular center of mass. The [point group estimate](#check-the-point-group-of-a-cluster) also distinguishes isotopes.

In a repeated crystal, **All elements** and **Heteroatoms** prioritize the
original cell’s visible labels. Studio hides labels on repeated copies when
they would overlap another label. Zoom in or rotate to make room for more
labels. The atoms remain available for picking.

For a **Single** calculation, the toolbar and **Calculation Results** show
the engine's energy in eV. **Local Preview** reports a strain energy from its
simple force model. Compare energies only within the same calculation method
and settings. A dash means the engine supplied no energy.

Trajectory energies and forces must be finite when supplied. Studio shows
ΔE for a trajectory only when both the first frame and the selected frame
include an energy.
Gaps in the plot indicate missing measurements. For molecules, RMSD compares
the selected frame with the first after fitting rotation and translation.
For crystals, **RMS shift (PBC)** measures each atom’s shortest displacement
from its starting fractional position in the selected cell. This excludes
uniform cell deformation and does not accumulate motion across successive
frames.

**Analyze → Structure Overlay & RMSD** uses the same rule for crystals.
Choose a reference with a unit cell and the same atoms in the same order.
The ghost shows the nearest copy of each reference site. For molecules,
choose a reference without a unit cell to fit the two poses by rotation
and translation. Hiding hydrogens also hides their bonds in the ghost.

On desktop and in the browser, choose **Load file…** to compare a
structure without changing where **Save** writes. For a CIF, select the
block to compare. **Use crystal as reference** keeps the cell in Periodic
mode. **Use isolated molecule** extracts the largest finite molecule in
Molecule mode. If the atoms do not match, the previous reference stays
in place and you can choose another block. The comparison reference
stays in this tab. Keep its source file to reload it later.

**Export GIF** and **PNG sequence** in Analyze keep the same camera scale
throughout the animation. For vibrations, choose the mode and amplitude in
Compute first. Longer trajectories use 60 evenly spaced frames, including
both endpoints. Without a vibration or trajectory, the turntable rotates
around the vertical axis of the current view.

**Apply cell** keeps fractional positions, bond orders and the full
precision of cell parameters you leave untouched. Applying the unchanged
cell preserves the space group and running calculations. In Build,
editing one Cartesian coordinate preserves the full precision of the
other two. Replacing an element clears that atom’s isotope label. Editing
crystal sites, including their isotopes, can break symmetry. Studio labels
a modified bulk crystal P1 without redetermining its symmetry. Each
applied trajectory frame is compared with the starting structure. A slab
keeps its cut label as a record of how it was built. Reapplying the same
bond order, wrapping a cell whose atoms are already inside or adding
hydrogens to a saturated molecule keeps
Redo, results and running calculations intact.

Enter an interface gap of 1.2 to 6 Å and a solvent count of 1 to 64
molecules. For doping, vacancies and interstitials, use element symbols
such as **C** for carbon or **Ca** for calcium. For doping, choose a
different replacement element and a positive count no greater than the
number of available sites. Studio reports invalid values before changing
the structure.

For **Cleave (hkl) slab**, enter three integer Miller indices with at
least one nonzero value, 1 to 12 layers and 4 to 30 Å of vacuum.
On a bulk crystal, **Vacuum** adds space along c and cuts the bonds
across the faces you separate.

### Visualize buried volume

Open **Analyze → Molecular & Steric Descriptors → Buried Volume**.
Select an atom in the viewport to center the sphere. With several atoms
selected, the first pick sets the center. With no selection, Studio uses
the first metal atom or, if there is no metal, the first atom. Choose
**Pin selected atom** to keep that center while inspecting other atoms.
Clearing a measurement or deselecting atoms keeps a pinned center.
Choose **Unpin center** to follow the selection again. The Sterimol axis
has its own **Pin selected pair** and **Unpin axis** controls.

- Adjust the sphere radius from 2 to 6 Å with the slider or use **−** and
  **+** for 0.1 Å steps. The initial radius is 3.5 Å. **Include H** controls
  whether hydrogen contributes to the calculation, independently of the
  viewport’s hydrogen display.
- To inspect one ligand, start with the metal as the center. Choose
  **Pick ligand**, then click any atom of that ligand or enter its atom
  number. Studio follows the bonds up to the center and other metals.
  Click again to remove the group or click another ligand to add it.
  **Pick atom** lets you refine the set one atom at a time. **Done** or
  **Esc** ends picking and keeps the filter.
- **Include only** counts the picked sites. **Exclude** counts the other
  sites. Choose either before or after picking. Removing the last pick
  temporarily restores all surrounding atoms. The center and rule stay
  fixed until you finish picking. **Done** with no picks or **Reset**
  restores the previous center rule.
- The filter applies to all periodic images of a site. Turning off
  **Include H** hides H from the filter list and rings without forgetting
  the picks. **Add H** leaves newly added hydrogens unpicked. With
  **Include H** on, these new sites contribute in **Exclude** mode and
  are skipped in **Include only** mode.
- To reuse a selection, including one made with Smart Select, choose
  **Use selection**. A pinned center or an existing filter keeps its center.
  Otherwise, Studio uses the first pick if it is a metal, the only selected
  metal, or the single metal bonded to the selected ligand. If this changes
  the center, the button shows a note below it. For a bridging ligand, an ambiguous
  selection or an unbonded ligand, pin the intended center first. In a
  molecule without metals, the first selected atom remains the center.
- **Buried** is the percentage of the sphere occupied by neighboring atoms.
  **Free** is the remaining percentage. Studio uses van der Waals radii
  scaled by 1.17, excludes the center atom and includes nearby periodic
  images in a crystal. Overlaps count once. All three steric analyses use
  the same Bondi-based table. Elements missing from the table use 1.90 Å
  before scaling. Only buried volume applies the 1.17 multiplier.
- The map looks through the sphere. Dark blue indicates an empty path and
  yellow a fully occupied path. The four percentages measure the occupied
  volume within each quadrant. Paths near the rim are shorter, so averaging
  pixel colors does not give the volume percentage.
- Turn on **3D volume** to see the occupied region in amber inside the teal
  sphere. The near side tints atoms and bonds inside it. Parts sticking out
  toward you keep their original colors. Solid curves mark the near side
  and dashed curves mark the far side. **Match map** turns on the overlay
  and aligns the camera with the map. Orbit to inspect the shape from other
  angles. The quadrant labels stay fixed as you rotate. Use **Fit** to bring
  the sphere back into view.

While you drag the radius slider, the map and percentages update at each
step. The sphere and model stay at full detail as you rotate the view or
adjust the radius. These controls leave the structure and its Undo history
unchanged.

The map faces away from the average direction of nearby atoms. Changing the
center, filters, radius or hydrogen setting can change this direction. Choose
**Match map** again to align with the new map. The overlay is a viewing
aid on the Analyze tab and is omitted from the 2D drawing and exports.

### Measure the solid angle

Choose **Solid angle** beside **Buried volume** in the same panel.
Both views share the center, ligand or atom picks and **Include H**.
For one ligand, use the metal as center, choose **Pick ligand** and click
a site on that ligand. Choose **Include only**, then **Done**.

- **Ω** measures the directions blocked by the included atoms in steradians.
  **Blocked (%G)** is 100 × Ω / (4π). **Open** is the rest of the sphere.
  Overlapping shadows count once. Gaps between arms stay open.
- **Equiv. cone** gives the full opening angle of a circular cone with
  this same solid angle. It describes how much is covered. It does not
  give an enclosing cone or a Tolman estimate.
- The two equal-area disks show the front and back hemispheres. Amber marks
  blocked directions and blue marks open directions. **View front** or
  **View back** turns on **3D shadow** and aligns the camera. Orbit to
  inspect the near hemisphere. The 3.5 Å display sphere sets the size of
  the overlay only. Even an atom beyond it casts a shadow.
- Studio uses the current coordinates, unscaled Bondi-based radii and
  explicit hydrogens when **Include H** is on. It includes the donor and omits the
  center. For a periodic molecule it follows the bonds of the center’s
  finite complex across cell boundaries. Isolate a molecule first for an
  extended network. If the center is inside another atom’s van der Waals
  sphere, select a different center or exclude that atom.
- Studio integrates the exposed boundaries of the atom shadows on a unit
  sphere. Map resolution does not affect the numbers. Radius conventions
  vary between programs. Match them when comparing results with
  [Solid-G](https://xray.chem.wisc.edu/solid-g/) or
  [MORFEUS](https://digital-chemistry-laboratory.github.io/morfeus/solid_angle.html).

### Measure a phosphorus ligand’s cone angle

Open **Analyze → Molecular & Steric Descriptors → Tolman cone angle** in
a structure containing phosphorus. If there are several donors, select
one P atom or use **Pick ligand** in Buried Volume to isolate a phosphine.
Studio needs three separate substituents attached to P by single bonds.
Rings within one arm are fine. Linked arms and extended periodic networks
do not have three independent half-angles.

- **Current geometry** measures the working structure as drawn or imported.
  This is the default. To measure a computed result, apply its frame first.
- **Minimum cone** rotates the three substituents about the P–X bonds and
  searches single bonds within each arm. It keeps rings rigid and preserves
  bond lengths, bond angles and the M–P axis. The result shows the smallest
  angle sampled and the change from the current geometry. A rigid ligand
  gives the same angle in both modes.
- **Standard 2.28 Å** places a virtual metal on the M–P axis, 2.28 Å from
  phosphorus. **M–P** uses the metal position in your structure. Neither
  option moves any atom. For a free phosphine, Studio estimates the axis
  from the sum of the three unit bond vectors pointing away from P. For an
  import missing an M–P bond, select the metal and P together to set the axis.
- **3D cone** shows the angle on the molecule. The three amber spheres
  show one limiting atom per arm. More than one atom on the same arm
  can give the same angle. When half-angles differ by less than
  0.000007°, Studio uses the higher atom number for the marker and keeps
  the widest angle for the calculation. Each dot marks a point of tangency.
  **Side view** aligns the axis vertically and puts the
  first contact in the screen plane. The other contacts may overlap in
  projection. Orbit to see them separately.
- In both modes, for each arm Studio finds
  the widest tangent from the apex to any atom’s van der Waals sphere.
  It doubles the mean of the three half-angles, following
  [Tolman’s equation 2](https://doi.org/10.1021/cr60307a002).
  An asymmetric arm can project beyond that average cone.
- Each arm uses its full set of atoms, including explicit H, and unscaled
  Bondi-based radii. Ligand picks can choose the donor. The sphere radius affects
  only buried volume. **Include H** affects buried volume and solid angle.
  The Tolman estimate always includes explicit H. Add missing hydrogens
  before comparing ligands. The card shows how many H atoms were included,
  even when other atoms determine the angles.
- Newly placed PMe₃ groups use tetrahedral methyl hydrogens staggered about
  each P–C bond. Saved and imported coordinates stay as supplied. To compare
  an older structure, check the hydrogen positions as well as the M–P distance.

#### Inspect the minimum

When the search finds a smaller cone, **3D cone** shows the rotated
ligand and its contact atoms. Orbit, measure or use **Side view** to
inspect it. Selecting atoms or clearing the selection keeps the same P
and metal axis, even when another P is part of the measurement. To change
sites, choose **Current geometry** or hide **3D cone**, then select the new
P or metal–P pair. You can also change the **Pick ligand** filter.

Right-click and choose **Copy preview XYZ** to copy the visible coordinates
as text. Use **Ctrl+C** (**⌘C** on macOS) to copy the same pose for pasting
into another Studio tab. Clear the selection first to copy the whole model.
**Save**, **Send to 2D**, input export and the other descriptors continue
to use the working structure. The search leaves the Undo history intact.

The search compares combinations of all three P–X rotations, adjusts
internal torsions, then refines the angles on progressively finer grids.
It checks the selected ligand alone, including the phosphorus. To reject
overlap, a pair may approach to 85% of the sum of its van der Waals
radii. A pair already closer may not move closer still. This cutoff is a
Studio modeling choice. It does not scale the radii used for the cone
angle. The search excludes other ligands and the metal from this clash
check and supports up to 240 atoms across the three arms.

**Minimum cone** estimates a geometric minimum. It does not minimize
energy or guarantee a global minimum. Flexible ligands, differences in
coordinates and the choice of radii can all affect comparisons with
tabulated angles.

### Put the vacuum above a slab

1. Open a slab such as **Pt(111) + CO**. In **Cell → Surface Slab & Wrapping**,
   choose **Side view** to see the whole cell with the surface facing up.
   This rotates the camera only.
2. Choose **Align bottom**. The lowest atom centers sit on the bottom
   face. The slab and its adsorbates move together, leaving the available
   vacuum above them. The cell dimensions stay the same.
3. For a little room below the surface, enter a **Bottom gap** in ångströms
   and choose **Set gap**. **Center** divides the available space evenly.
   **Below** and **Above** measure from the outermost atom centers,
   including adsorbates, perpendicular to the plane of a and b.
4. To increase the cell height, enter **Extra vacuum** and choose
   **Add & center**. This adds the requested thickness to the existing gap.
   Choose **Align bottom** again to move all the extra space above the slab.

**Undo** restores the previous positions. Frozen atoms move with the
slab and stay frozen for subsequent calculations. If the slab crosses
the cell boundary, Studio rejoins its periodic images before positioning
it. **Wrap** can split the visible stack across the boundary again.
If positioning would split a bonded adsorbate across the two faces,
Studio keeps the coordinates unchanged. Use **Side view** to inspect the
gap and move the adsorbate closer to the surface before positioning.

Studio finds the exposed face from the widest gap between substrate layers.
Adsorption markers, automatic placement, interface stacking and layer
selection use the same gap. Layer selection includes all substrate species
in the layer, so selecting a layer of NaCl from either Na or Cl includes both ions.

Save a Studio document to remember which atoms you placed with the
adsorbate tool. Desktop **Save As** suggests a `.rsk3d` filename and
keeps the counts in formulas such as `C6H18LuO3P`. Studio also opens and
saves `.rsk3d.json`, the default for browser downloads. Both extensions
use the same JSON format. Studio saves the working structure, input
settings and active **Compute** method (separately from the input
generator’s method), along with the calculation task, tolerance preset,
force threshold, step count and temperature. Reopening restores the saved
Compute method without starting a calculation; if that method is
unavailable on this machine or build, Studio keeps it selected and
disables **Run** until you set it up or choose another method. Older
Studio files without a saved Compute method open with this machine’s
default and show a notice in **Compute**. Worker commands, device
preferences and local paths stay on this machine. Export a trajectory
separately to keep every frame.

When you switch between **Molecule** and **Periodic**, Studio remembers
the input program for each mode while the tab is open. For example, if
you choose ORCA for a molecule and QE for its unit cell, switching back
to **Molecule** restores ORCA. ASE / MLIP and extXYZ work in both modes
and stay selected. The file stores the active choice.

On desktop, **Save** checks whether the Studio file has changed on disk
since you opened or last saved it. If it has, Studio leaves both versions
intact. Choose **Save As** and a different name to keep your edits.

In a browser, **Save** updates a file opened with write access. With
another file open through the browser picker, **Save As** offers a download
to protect the other file. Downloads also work in browsers without write
access. Check that you have the downloaded copy before discarding changes.
The tab stays open and keeps its unsaved edits. If the page saves only
drawings, use **Save As** to keep a local Studio copy.

Smart Select, Auto-bond, placement and site markers
use this information even when one adsorbate has more atoms than the
surface cell. On metallic slabs, Smart Select and placement also recognize
exposed nonmetal groups such as adsorbed chlorine. A metal dopant or
supported metal cluster can still provide sites. Markers cover the
uppermost 0.7 Å of the substrate, so a high cluster can put the terrace
below the marker layer. On slabs without metals, Studio relies on its
saved adsorbate labels.

A molecule can straddle a cell boundary. Studio follows its bonds across
cell faces. If a path reaches another periodic copy of the same atom,
the group forms an extended network. A silicon layer stacked on copper,
for example, remains part of the substrate.

**Show sites** checks whether the selected molecule fits at each marker
on slabs of up to 260 atoms. Use **Select** to click a free marker and
place the molecule. Other tools keep their usual behavior over markers.
Automatic placement and the markers share
bridge and hollow sites, including fourfold hollows on square surfaces.
Studio measures neighbor distances around each surface atom, so a
closely spaced island does not hide sites on a more widely spaced island.
For skewed cells, Studio searches an equivalent reduced lattice and
displays the sites in the original cell.
Enter a finite height and tilt for placement. The preview and the placed molecule use the
same limits of 0.8 to 5 Å and −75° to 75°. Placement stops if a
periodic copy of the molecule would fall within Auto-bond range.
Change the tilt or bake a larger supercell to separate the copies.
With markers enabled, the status bar explains why a template does not
fit. Correcting the inputs restores the markers.

**Bake supercell** copies atoms, frozen atom flags and bonds into the
enlarged cell. Internal
coordinate freezes and scans still refer to the original atoms only.
Use **Update 2D model** to return the result to the drawing.

Studio supports bond image offsets from −3 to +3 along each lattice axis.
If a bond exceeds that range, Studio stops **Save**, **Save As**, **Send to 2D**
and **Update 2D model** before changing the file or drawing. Choose **Cell → Wrap**
and retry. Studio keeps unwrapped bonds when opening older Studio files or
recovering a draft so you can wrap them before saving.

For **Cell + ions**, Local Preview keeps frozen atoms at fixed fractional
coordinates. For slabs, both Local Preview and native cell relaxation
hold the third lattice vector fixed, even if it tilts toward the surface.
Studio recognizes slabs created by cleaving or adding vacuum along the
third vector while a gap of at least 3 Å remains. Reducing the gap below
3 Å restores bulk relaxation. For other cells it looks for a gap of at
least 5.5 Å in a cell at least 10 Å high. Both measurements include gaps
across the boundary.

For slab cell relaxation, external workers receive `slab_cell_opt: true`
in the `reshiki.mlip.v1` request. They must keep the first two vectors
in their original plane and the third vector fixed. Studio rejects
frames that violate either condition.

Local Preview divides the in-plane strain response by the slab area.
This keeps its 0.05 N/m stopping threshold independent of vacuum height.
The native optimizer's 0.1 GPa stress threshold and the **Cell pressure**
readout use the full cell volume, including vacuum. Compare these values
only between cells with the same vacuum thickness.

**Auto-bond** checks the periodic copies of each neighboring pair and
each atom's own copies, including in crystals larger than 400 atoms.
Studio skips bonds between two metal sites that each have at least two
nearby anion contacts, counting periodic copies. One contact suffices
for an alkali metal or an oppositely charged pair. Auto-bond skips pairs
involving potassium or caesium altogether. Explicit charges keep the
chloride termination of KCl or CsCl in the substrate even without drawn
bonds. Local coordination lets a metal cluster retain its bonds on an
oxide support.

Studio excludes neutral atoms in molecular groups such as water or CO
from the anion count. It identifies water by two distinct hydrogen
neighbors on oxygen and excludes both oxygens of an O–O–H adsorbate.
A lone O–H bond in a hydroxide such as Mg(OH)₂ or an O–O bond in a
peroxide salt still lets oxygen count toward metal coordination.
Carbonate, carboxylate and nitrate oxygens also count, even in files
without charge labels. Studio reserves C≡O for short terminal CO units.
The two C–O bonds in the CO₂ solvent template remain double bonds.

Coordinate files such as POSCAR and extXYZ lack Studio's adsorbate
labels. On ionic slabs, Studio uses molecular bonds to recognize exposed
neutral groups such as water and ammonia. Smart Select includes their
hydrogens, and placement and site markers stay on the underlying surface.
Lattice oxygen, hydroxide, carbonate and nitrate remain part of the slab.

On neutral group 8–11 metal surfaces, several metal atoms can bind one
ligand, such as chlorine, sulfur, oxygen or OH. Studio checks each
element separately. If all its nonmolecular contacts are neutral and
more than 0.45 Å outside the metal layers, those contacts do not count
toward ionic coordination. Oxygen in a peroxide still counts.

Studio checks the upper terrace within a lateral radius of 3 Å, so a
distant cluster does not hide molecules from Smart Select. At a step,
an upper terrace within that radius can hide a ligand on the lower one.
For the lower face, Studio compares the ligand with the bottom of the
whole multilayer slab. For a single metal layer, Studio only uses the
upper face so oxygen enclosing it on both sides can still form an oxide.
Check inferred bonds on polar oxide monolayers, at defects and on
densely covered surfaces. Coordinates alone can leave the distinction
between lattice oxygen and an adsorbate ambiguous.

When importing periodic coordinates from extXYZ or POSCAR, Studio restores
missing metal–metal contacts even if solvent fills the vacuum gap. It
keeps the reader's molecular bond orders, with one exception for terminal
CO when the reader falls back to single bonds. Studio uses the Auto-bond
distance rule for that pair, assigning a triple bond below 1.17 Å and a
double bond from 1.17 Å to just under 1.24 Å. Reopening a Studio file or a
drawing keeps saved bonds.
Bridge and hollow sites can bond to several periodic copies of one atom.
Inserting an interstitial preserves edited bonds between existing atoms.

### Build a nanoparticle

Open **3D Studio → Cell → Nanoparticles**. You can start from an empty
tab or keep a surface open while you build a separate cluster.

1. Choose **Icosahedron**, then **Au**. Set **Shells** to **1**. The
   readout should show **13 atoms**. The central atom is separate from the
   count of shells.
2. Choose **Create in new tab**. The new tab contains Au₁₃. Your original
   structure is unchanged.
3. For Au₅₅, return to **Cell** in the new tab, change **Shells** to **2**
   and create a second particle. Each tab keeps its own builder inputs.

![A one-shell Au₁₃ icosahedron alongside the shape and material controls](images/studio-nanoparticles/au13-ico.png)

To choose another element, open **Periodic table…** in **Nanoparticles**.
Select any of the 118 elements, or type its symbol in **Element**. The
choice applies to the next particle. The atom placement tool and the
current structure stay unchanged. Press **Escape** to cancel the picker.

![Nanoparticle element picker with tungsten selected](images/studio-nanoparticles/table-w15-bcc-compact.png)

**Nearest (Å)** is the shortest distance between atom centers. The six
shortcuts select an element and reset its example distance. If you type
your own distance, changing the element keeps it until you choose a
shortcut. The hollow cage remembers its settings separately.

For example, choose **BCC cut**, pick **W** and set **Radius (Å)** to
**3.3**. At the suggested **2.74 Å** spacing you get a 15-atom tungsten
cluster. The diameter spans the outer atom centers, with no atomic radii
added.

These are starting geometries. **Covalent estimate** means the distance
comes from twice the element's covalent radius. Check it for your material
and phase before interpreting the structure. Calculation methods support
different sets of elements.

For the additional metal examples, the builder estimates spacing from
the cell dimensions and rounds it to 0.01 Å.

- FCC uses the cell edge divided by √2 for [Al](https://www.webelements.com/aluminium/crystal_structure.html),
  [Ni](https://www.webelements.com/nickel/crystal_structure.html),
  [Rh](https://www.webelements.com/rhodium/crystal_structure.html)
  and [Ir](https://www.webelements.com/iridium/crystal_structure.html).
- BCC uses √3 times half the cell edge for [Mo](https://www.webelements.com/molybdenum/crystal_structure.html)
  and [W](https://www.webelements.com/tungsten/crystal_structure.html).
- Ideal HCP uses the basal cell edge for [Mg](https://www.webelements.com/magnesium/crystal_structure.html),
  [Ti](https://www.webelements.com/titanium/crystal_structure.html),
  [Ru](https://www.webelements.com/ruthenium/crystal_structure.html)
  and [Lu](https://www.webelements.com/lutetium/crystal_structure.html).

| Shape             | Example inputs           | Atoms |
| ----------------- | ------------------------ | ----: |
| FCC cut           | Pt, 2.775 Å, radius 6 Å  |    55 |
| BCC cut           | Fe, 2.48 Å, radius 3.3 Å |    15 |
| HCP cut           | Mg, 3.21 Å, radius 5 Å   |    19 |
| Cuboctahedron     | Au, 2.88 Å, 1 shell      |    13 |
| Trunc. octahedron | Pt, 2.775 Å, 1 edge step |    38 |
| Icosahedron       | Au, 2.88 Å, 2 shells     |    55 |
| Hollow cage       | C, 1.42 Å                |    60 |

The first three shapes cut a sphere around a lattice atom. As you increase
the radius, sites at the same distance enter together. HCP uses the ideal
layer spacing. Cuboctahedra and truncated octahedra are filled FCC clusters.
For a truncated octahedron, an edge step is one neighbor interval along a
facet edge. In a Mackay icosahedron, the surface edge steps are about 5.15%
longer than the radial steps.

**Hollow cage** makes a regular truncated icosahedron. It has its own
element and spacing fields so you can try C₆₀ without losing your metal
preset. Carbon starts with 60 single and 30 double bonds. Other particles
start without assigned bonds.

![The hollow cage built with carbon and shown with its 90 bonds](images/studio-nanoparticles/c60-cage.png)

The builder makes ideal starting geometries with no periodic cell. It
checks the size against the 10,000-atom Studio limit before creating a tab.
Check the charge, spin and [calculation method](#choosing-a-model-in-3d-studio)
before relaxing a cluster. The material and shape alone do not establish
which structure is most stable.

### Copy a structure onto a surface

1. In the source Studio tab, open **Build → Studio clipboard**.
   Choose **Copy whole** with no atoms selected, or select the atoms
   you want and choose **Copy selection**. You can close this tab.
2. In the target Studio tab, open a slab with vacuum. Choose **Paste**
   in **Build** or **Cell**. The button shows the number of copied atoms.
3. Pick **Top**, **Bridge** or **Hollow**. Studio previews a free site.
   To pin a particular site, click one of the free markers. Choose the
   site type again to release the pin. Slabs above 260 atoms use
   automatic placement without markers.
4. Set **Height** from the site to the lowest atom center. Change
   **Tilt** to lean the structure and **Azimuth** to turn it around
   the surface normal. Use **Fit** to inspect the whole preview.
5. Choose **Apply** to place the group or **Cancel** to discard the preview.
   When editing a field, press **Escape** once to leave the field and again
   to cancel the preview. The pasted atoms stay selected. Use **Normal**
   with **+ Move** to lift them away from the surface. Each change has
   its own Undo step.

While placing an element or a functional group on one atom, look below
**Build Fragment** for **Studio clipboard**. Switch to **Move** to bring
the group controls to the top.

If you start with **Pt(111) + CO**, select the adsorbate and delete it
to make a clean terrace. Studio drops CO from the starter name. A custom
title or a name loaded from a file is preserved.

![Lu₁₃ above a hollow site on Pt(111) after a 30° turn](images/studio-cluster-placement/lu13-turned.png)

If the group comes within bonding range of a periodic copy, Studio
shows the pair, distance and cutoff. Try changing the azimuth or use
**Bake supercell** to increase the lateral separation. For example, on
this 4 × 4 Pt(111) terrace a 30° turn separates the neighboring Lu₁₃
clusters enough to place them. Height changes the gap to the substrate.

You can also use **Ctrl+C** and **Ctrl+V** (**⌘C** and **⌘V** on Mac)
with the Studio canvas active. In **Compute**, copying uses the displayed
calculation frame. In a molecular tab, pasting puts the copy beside the
existing atoms. For a bulk crystal, create a slab with vacuum first.

The Studio clipboard keeps the copied atoms, internal bonds and constraints
that lie entirely within the selection. It leaves cut bonds open and adds
no bonds to the surface. For a network extending through the cell, select
a finite piece or use **Extract shell**. Use **Copy group** instead when
you want to replace a terminal H or CH₃ through a particular bond.

**Wrap** keeps bonded fragments together across cell boundaries. If
separate adsorbate fragments would shift into different cells, Studio
skips the wrap. This also applies to fragments pasted separately. Move
them inside the cell first.

### Check the point group of a cluster

Open a molecule without a periodic cell. In **3D Studio → Build**, look at
**Structure Actions**. The **Symmetrize** button shows the estimated point
group of the current coordinates. You can read it without changing any atoms.

For example, an ideal Au₁₃ icosahedron and a C₆₀ cage both have **Ih**
symmetry. A cuboctahedral Pt₅₅ cluster has **Oh** symmetry. Rotating the
coordinates keeps the result. A relaxed structure can have lower symmetry.

Choose **Symmetrize** to average matching positions. ReShiki distinguishes
isotopes of the same element and leaves frozen atoms in place, so the final
geometry can have less symmetry than the initial estimate. With frozen
atoms, repeating the fit may adjust the other atoms again.

![An ideal Au₁₃ icosahedron with Ih symmetry in the Build panel](images/studio-cluster-symmetry/au13-ico-after.png)

### Choosing a model in 3D Studio

In **Compute → ML Potential**, open the model list to check which
engines are available for the current structure. Studio remembers
separate choices for molecules and periodic cells in each tab.

- **OrbMol-v2** works with isolated molecules. **Orb-v3 OMat** also
  accepts cells. These models run in the desktop app with locally
  installed weights. Choose **Get** beside a missing set of weights to
  download it. Choose **Auto**, **Prefer GPU** or **CPU** for native ML
  calculations. OMat needs a neutral structure. The native Orb models
  accept atomic numbers through 117. Element coverage alone does not
  establish accuracy for a particular material.
- **GFN2-xTB** accepts elements through Rn (86). **GFN-FF** accepts
  elements through Lr (103) and requires a singlet. **g-xTB** accepts
  elements through Lr (103), including open-shell doublets and charged
  molecules, and is opt-in under **Compute → xTB** (GFN2-xTB remains the
  default). Studio uses the electron count of the current structure to check
  multiplicity requirements.
- **MACE-MP-0b3 · Metal** runs on Apple Silicon.
  [Install the converted weights](mace-metal.md) for single points,
  atomic relaxation, cell relaxation and fixed-cell molecular dynamics.
- **PET-OAM-L** runs locally in Rust. Open a neutral periodic cell,
  [download the checkpoint](crystal-campaigns.md#install-pet-oam-l-for-studio-and-the-cli)
  with **Get · 772 MB** and select **PET-OAM-L**. Choose **Single**, **Opt**,
  **Cell** or **MD**. Studio keeps one model loaded through the calculation.
  **Auto** uses Metal on Apple Silicon and CPU elsewhere. Choose **CPU** to
  run with Accelerate on macOS or faer on other systems.
  **Settings → Calculations → ML potentials · Models → PET-OAM-L →
  Disable in Studio** keeps the weights and results. Use **Enable** in the
  model picker to resume without downloading again.
- **UMA-S-1p1**, the external **MACE-MP-0b3** option and **SevenNet-MF** need a separate
  worker that supports the `reshiki.mlip.v1` protocol and the selected
  model. If the worker is missing, choose **Set up**. This puts the
  cursor in the command field. Enter the command
  with its arguments, quoting the executable path if it contains
  spaces. **Check path** checks whether Studio can find an executable.
  The worker loads the model when you run a calculation. Each worker
  keeps its own command until you close the tab.
- **Local Preview** uses approximate springs and short-range interactions.
  Choose it explicitly for a quick geometry preview. Studio starts with
  this option when no compatible native model is installed.

### Run molecular dynamics in 3D Studio

For bulk silicon, choose **Silicon diamond** from **Starter structure**.
The conventional cell contains eight atoms. The translucent copies in the
viewport repeat those atoms' motion. To let more atoms move independently,
open **Cell → Supercell Builder**, set **na**, **nb** and **nc** to 3, then
choose **Bake supercell**. Check for **216 atoms** in the MD settings.
For a second run, start again from the eight-atom cell and use 4 × 4 × 4
to get 512 atoms. Compare the property you want to measure after equilibration.
The [bulk silicon CLI example](cli-calculations.md#choose-a-cell-size-for-bulk-silicon)
creates both sizes from the same lattice parameter.

1. Open a molecule or a periodic structure in the desktop app. Check the
   geometry and any frozen atoms before starting. Relax a strained input with
   **Compute → Opt** first and choose **Apply this frame** to use that geometry.
2. In **Compute**, choose **ML Potential** and an installed model. Use OrbMol-v2
   for molecules. For a neutral periodic cell, try Orb-v3 OMat, PET-OAM-L
   or MACE-MP-0b3 on Apple Silicon.
   For a molecule, a build with xTB also offers **xTB**. Choose **MD**.
3. Enter **Steps** and **T (K)**. Native MD starts at 1,000 steps and 300 K.
   At 1 fs per step this spans 1 ps. Changing the optimizer's 40-step limit
   leaves the MD duration alone. Check the atom count, duration and snapshot
   count, then choose **Run**. Local Preview cannot run NVT dynamics.
4. Watch the live structure, current step, rate and estimated time remaining.
   The moving preview uses simpler shading. Full shading returns when it stops.
   The temperature fluctuates around the thermostat target and can vary
   substantially in a small molecule. **Cancel** discards the unfinished run
   and keeps the working structure and any previous result.
5. After completion, move the frame slider to inspect the trajectory. Use
   **Apply this frame** to keep a selected geometry. Use **Input → Export
   trajectory (.xyz)** to save all retained frames, including `time_fs` and
   `temperature_k`. Reopen the file with **Import** to inspect it later.

For a polymer example, open **Starter structure** and choose **PE · Polyethylene**,
**PP · Isotactic** or **PET · Polyester**. In **Compute**, select one of
the following engines.

- **Force Field** on a periodic structure uses [Polymer FF](polymer-force-field.md), an experimental CPU model with fixed connectivity and explicit hydrogen atoms.
- **ML Potential → MACE-MP-0b3 · Metal** uses the [converted weights](mace-metal.md) on Apple Silicon. The external worker entry remains available.
- **ML Potential → Orb-v3 OMat** uses the weights installed in Settings.

Choose **MD**, then **Heat & cool**. This fills in **Step (fs)** with
0.5 and sets a 2,400-step schedule. Check the 1.2 ps duration before running.
The example holds at 300 K, heats to 500 K, holds, cools and holds at 300 K.
Edit the comma-separated **Schedule** to change the cycle. Each pair gives
the step and kelvin target, starting at step 0. Equal targets give a hold.
**Clear schedule** returns to the previous fixed temperature and step count.
Check **Step (fs)** separately when changing structures.

The chart shows measured temperature and the target as a thin line.
Compare **RMS shift (PBC)** at the hot and cold stages. A scheduled XYZ
export includes the step and target temperature. For per-frame measurements
of orientation and packing, see the [polymer tutorial](cli-calculations.md#heat-and-cool-pe-pp-and-pet).
These small periodic examples illustrate a temperature cycle. They cannot
establish a melting point or a crystalline fraction.

The native engines use a Langevin thermostat at fixed volume with a default
1 fs time step, friction of 0.01 fs⁻¹ and random seed 42. The upper limit is
1,000,000 steps per run. Studio integrates every step and adjusts the save
interval to fit 1,000 frames and 1,000,000 atom rows. It keeps the starting
and final frames. For example, 1,000 steps on a small molecule give 501
frames at 2 fs intervals. A final interval can be shorter. The live preview
updates independently of the save interval. Reported integration speed
excludes model loading and the initial force calculation.

**How many steps should I run?** At 1 fs per step, 40 steps cover only
0.04 ps. Use a 1 ps trial to check the input and estimate runtime. For a
longer silicon trial, enter 10,000 steps for 10 ps. Inspect temperature and
potential energy per atom over successive time windows. Allow for the initial
transient before averaging. Extend the run if the averages still drift or if
the property of interest changes too slowly to sample. Repeat with a larger
cell and different initial velocities. Neither duration guarantees convergence.

For a different time step, seed or output interval, follow the
[command-line MD tutorial](cli-calculations.md#run-molecular-dynamics).
A saved XYZ trajectory contains snapshots and cannot resume the exact
velocity and random-number state of the integrator.

### Exporting a calculation

Long input files show 100 lines at a time. Use **Previous** and **Next**
to review the other pages. Copy and Save include the entire file.

Use **Input → Preview & Export → Save bundle** when a calculation
produces several files. The browser downloads a ZIP archive. On desktop,
choose a new folder for
each run. If a file would be replaced, Studio names it and leaves
the folder untouched. For VASP, an existing `POSCAR` or a numbered
endpoint such as `06_POSCAR` also blocks the export, even if the new
path ends at `08_POSCAR`. You can save beside a `POTCAR` you supply.

For Gaussian, ORCA and GAMESS, leave **Charge** and **Multiplicity**
blank for **Auto**. Studio sums the current formal charges and suggests
a singlet for an even electron count or a doublet for an odd count.
Check the spin state before running the calculation. If you enter a
charge, Auto uses that charge to suggest the multiplicity. Explicit
values survive edits, Undo and Redo. Clear a field to restore Auto.
Studio documents restore saved overrides. Importing new coordinates or
loading a preset starts with Auto. Undoing a replacement also restores
the previous input format, charge and multiplicity.
These overrides apply only to molecular input exports. Calculations
started in **Compute** use the structure's formal charges.

VASP and Quantum ESPRESSO (QE) inputs keep frozen atom flags. Studio blocks
optimizations and dynamics exports that would lose internal coordinate
freezes or scans. For charged cells, QE input includes `tot_charge` and
Studio warns about the compensating background. Studio blocks VASP
export when formal charges sum to a nonzero value because it cannot
determine the electron count without POTCAR data. Check the charges on
imported structures before exporting.

To export a path, capture a reactant and product in **Compute → NEB / TS**.
Use **Load product…** on desktop or in the browser to read a product
from a separate structure file. This keeps the working molecule and its
save destination intact. **Save** remembers the NEB task and leaves out
the endpoints. Keep a separate copy of each structure to reopen the path.
Choose **VASP** or **QE** in **Input** and select **NEB path**.
Check the atom order and use the same cell and net charge at both ends.
Studio keeps a hop from fractional x = 0.25 to 1.25, even though the two
positions coincide when wrapped into one cell. A single-structure export
still wraps fractional positions.

- **VASP** writes an endpoint template. For seven images, put
  `00_POSCAR` in `00/POSCAR` and `06_POSCAR` in `06/POSCAR`. Prepare
  the five intermediate structures in `01` through `05`. Keep `INCAR`
  and `KPOINTS` in the parent folder. Supply a matching `POTCAR` in the
  displayed element order. Check the [VASP path setup](https://vasp.at/wiki/Nudged_elastic_bands)
  and use a build that supports the [VTST climbing-image settings](https://vtstools.readthedocs.io/en/latest/neb.html).
  The shared `MAGMOM` line uses the captured reactant. To change it,
  set the moments in **Single structure** and recapture the reactant.
- **QE** uses the chosen fractional or Cartesian coordinates for each
  supplied image. Studio blocks export if an endpoint has initial
  magnetic moments that it cannot write. Supply the named pseudopotentials
  in `./pseudo` and use [neb.x](https://www.quantum-espresso.org/Doc/INPUT_NEB.html)
  with `-inp` and the saved filename.

Both formats use the selected k-point spacing and sample the vacuum
direction of a slab with one k-point.

To make a launch script, open **Input → Batch Project & Remote HPC**.
Choose your scheduler and check the target above **Copy submit.sh**.
With an empty queue, a QE path uses `neb.x -inp` with the saved path
filename. A single structure uses `pw.x`. Adding a structure or individual
images to the queue switches the script to separate jobs. Choose **Clear**
in the queue to target the captured path again.

For Gaussian, ORCA and GAMESS, set **Charge** and **Multiplicity** before
choosing **+ Current**, **+ Frames** or **+ Images**. Each job keeps those
values. A blank field stays on **Auto** for that structure. The current
method, basis and resource settings apply to the whole batch. Select a job
to load its structure and electronic state. To change a queued job, remove
it and add the revised version.

On desktop, choose **Export project…** to save the queued jobs. Studio
checks every input and destination first. If a numbered job folder or
`submit_batch.sh` already exists, choose another folder. Saving the Studio
document does not save the queue.

Save the inputs and supply the pseudopotentials on the machine that will
run the calculation. Studio disables direct SSH submission for VASP and QE
because the exported files omit these potentials. If an input is invalid,
fix the reported error before copying a new script. The previous clipboard
contents stay in place.

In the browser you can copy the script. Exporting a batch project, submitting
via SSH and polling the queue require the desktop app.

For supported molecular inputs, **Submit via SSH** stays disabled in that
tab until the scheduler responds or the request fails. **Poll queue** keeps
the last submission response visible. Closing a tab does not cancel remote
work. If the tab closes before the response arrives, check the status bar
for the first line of the response.

Both formats require an explicit unit cell for **Cell + ions**. For a
relaxation, VASP uses the force limit in eV/Å. Studio converts that
limit to Ry/bohr for QE, which checks individual force components and
also requires energy convergence.

For **Cell + ions**, align the slab with the XY plane and the vacuum
axis with Z. Studio keeps that axis fixed using
[VASP lattice constraints](https://vasp.at/wiki/LATTICE_CONSTRAINTS)
or QE's `cell_dofree = '2Dxy'`. Use VASP 6.5.0 or newer to avoid a
known problem with lattice constraints. For tilted slabs, use a fixed
cell or reorient the structure before exporting a cell relaxation.

Gaussian and ORCA molecular optimizations require each frozen or scanned
coordinate to lie within one periodic image. Move the atoms together
before exporting a coordinate that crosses a cell face. With frozen
atoms, internal freezes or scans, **Opt + freq** exports an optimization
and the preview explains why the frequency calculation was omitted.

The MD inputs use the step count and temperature from **Compute** and a
1 fs time step. The [VASP Langevin thermostat](https://www.vasp.at/wiki/LANGEVIN_GAMMA)
uses a friction coefficient of 10 ps⁻¹ for every species. The
[QE input](https://www.quantum-espresso.org/Doc/INPUT_PW.html) uses stochastic
velocity rescaling with a 100 fs time constant. Review the generated input
and supply the pseudopotentials for your system before running either code.

### In the 2D drawing

Changing an in-cell atom’s element or formal charge keeps the unit cell,
repeat, ion-charge visibility and imported model. The lighter copies show the
new element and the formula updates: replacing one Na⁺ with K⁺ in rock salt
gives `Cl4KNa3`. The edit is one Undo step and saving retains the lattice.
The atom remains explicit; no missing hydrogens are inferred.

The file’s site labels and displacement parameters remain import provenance.
A substituted K may therefore still have the source label `Na1`; this is not a
new crystallographic refinement. Imported bonds and boundary crossings remain
as read, without recomputing distances or covalent radii for the new element.

Presentation edits, such as colour, depth and dashed lines, keep the cell.
Other chemical or stereo edits, including adding or removing connected atoms
or changing bond orders or stereochemical wedge/hash sources, remove the
imported model and its cell. The status line
says **Unit cell removed by the edit · Undo restores it**. Surviving bonds
retain their distance-derived origin, so Properties continues to count the
atoms shown and explains that chemical analysis is unavailable. A connected
extension belongs to the same unvalidated component; separate ordinary
molecules retain their usual analysis. The provenance survives native
save/reopen and copying a fragment with those bonds. Editing an existing
bond does not establish a chemical assignment. Deleting the inferred bonds
and drawing fresh ones removes their individual source markers. A compound
edit made while the live cell is still present can conservatively retain
unvalidated crystal context on new in-cell bonds too; redraw them in a
separate edit after the cell is removed to use ordinary chemical bonds.

**Recalculate** reports that analysis was skipped instead of claiming the
graph passed valence checks. Molecular identifiers and MOL export require a
chemically assigned graph. CDXML/CDX can export the unvalidated drawing with
a notice that the lattice and distance-bond provenance are omitted; use native
ReShiki or PNG/SVG/PDF figure export to retain the crystal drawing.

## What is kept

A saved `.rsk` file keeps only what the structure needs: the lattice vectors,
each atom's element, position and charge, the bonds, the bonds that leave the
cell, and from the file each atom's label and displacement parameters. ADPs are
kept as U in Å² (B values are divided by 8π²), anisotropic U as CIF writes
them. CIF sites also retain a flag identifying asymmetric-unit atoms for
the Molecule only display filter. Import notes, including omitted
alternative sites and overlapping atoms, stay in **Properties → Molecular
properties** and survive saving and reopening. CIF disorder counts refer to
alternative site records before symmetry expansion; PDB alternate-location
counts refer to atom records. Overlap counts refer to atoms after expansion
and wrapping. These notes describe the import, not a continuing chemistry
error. Older readers can open the file but may discard these optional notes.
Everything else in the file —
bibliography, reflections, other data blocks, other XYZ properties or PDB
records — is read past and not kept, so a saved drawing stays small.

Studio keeps the order of a bond when its endpoints move between cells.
Double and triple bonds that cross a unit-cell boundary require document
version 60 so older editors cannot silently turn them into single bonds.
Single boundary bonds still use the original file representation.

Saved drawings use document version 30 or later, which retains distance-derived
bond provenance even after the cell is removed. Atom labels on a model, and plain XYZ models
without a unit cell or site records, require version 33 or later.
ReShiki 0.13.0 and earlier
cannot open these files; their newer-version message asks for an update.
Version 29 crystals still open and acquire provenance from their live cells.
A version 29 drawing whose cell was already removed has no source marker to
recover; reopen the original crystal file to restore its context.

Older saved models can also lack a chemistry fingerprint and import provenance.
Unless they still have a unit cell or file atom sites, ReShiki uses their current
chemistry as a baseline and permits **Update model** and **Regenerate conformer**.
A plain XYZ model saved without these markers is indistinguishable from a
generated model. Regeneration can replace its original coordinates, but requires
an explicit action that can be undone. Reopen the original XYZ file to preserve
its import provenance.

## Limits

- **CIF:** imports without a chooser, including batch insertion into a
  drawing, use the first data block with a cell. Atoms come from
  `_atom_site_fract_x/y/z`; Cartesian `_atom_site_Cartn_*` sites are not read.
  Symmetry comes only from `_space_group_symop_operation_xyz` or
  `_symmetry_equiv_pos_as_xyz`; a file that lists none shows its listed atoms
  and says so, unless its space group is P1. Of disordered sites, atoms without
  a disorder group and those in group 0 are kept. Each disorder assembly keeps
  the group with the highest occupancy when every site within each group has
  the same known occupancy and no other group ties it. If occupancies are mixed,
  missing or tied, its lowest group number is kept. The import note names the
  kept and omitted groups and their occupancies when known. Atoms with an
  occupancy of 0 and dummy atoms
  (`_atom_site_calc_flag dum`) are skipped. Atoms closer than 0.25 Å to one
  already kept, such as the copies of an atom on a symmetry element, are the
  same site.
- **PDB:** symmetry copies (`REMARK 290`, `SMTRY`) are not generated, so the
  file shows the atoms it lists. Of alternate locations, the first of each
  residue is kept. A
  `CRYST1` of 1 × 1 × 1 Å, as NMR files write, means no cell. `ANISOU` records
  are not read; the B factor is kept as U.
- **POSCAR:** VASP 4 files without an element line are refused. A single
  negative scale factor is the cell volume, and three factors scale x, y and
  z.
- **Extended XYZ:** `pbc="F F F"` makes a molecule without a cell.
  `pbc="T T T"` requires a valid lattice. A supplied lattice must contain
  nine finite numbers. Partly periodic structures are refused.
- A cell thinner than 0.5 Å across a face, a CIF with more than 192 distinct
  symmetry operators, or one whose sites times operators exceed 40,000, is
  refused.
- A cell so thin or skewed that a bond reaches a copy more than three cells
  away is refused with a request for a reduced (Niggli) cell.
- The drawing importer accepts up to 2,000 atoms per cell. Whole proteins, CIF
  export and space-group analysis are out of scope. To edit lattice
  parameters, open the crystal in Studio and use **Apply cell**.
- If anything in the file fails validation, nothing is opened, and the message
  names the line where it can.

In Studio, use **Poly** to toggle coordination polyhedra. The control
appears for periodic structures with up to 260 atoms when Studio finds
a suitable coordination environment.

## Implementation notes

`crates/io/src/crystal.rs` and its modules read each format into atoms at
Cartesian positions and an optional lattice, wrap periodic atoms into the cell
and build the drawing (`crystal/build.rs`). Bonds are found between every pair
of atoms and their lattice copies within reach. The boundary rule walks each
connected group, giving each atom a cell offset; if a bond reaches an atom at a
different offset than the walk gave it, the group is periodic (a network) and
its atoms stay wrapped, with each bond to another cell recorded as a
`models3d::Crossing` (atom, partner, cell offset). Otherwise the group is a
molecule: it is unwrapped by those offsets and moved by whole cells so its
centre is inside.

The model (`crates/model/src/models3d.rs`) stores the lattice in
`Model3d::cell` (`models3d::crystal::Cell`) and the file's labels and ADPs in
`Model3d::sites`; a model read from a file may hold several whole molecules.
Model positions are Cartesian ångström with the cell's origin at (0, 0, 0), so
a copy in another cell is the position plus whole lattice vectors, which later
repeats and ghost copies use. Both views use `shown_sites` and `site_bonds`
for the same display-only copies and bonds. In 3D the scene draws the hidden
cell edges and inner cell lines before the model, the front edges, origin and
labels after it, and the half-bonds leaving the whole repeat in depth order
with the atoms and copies. In Space-filling, `cell_occlusion` splits front
edges and hides the origin against every shown ball's drawn disc and front
surface; the origin's own atom is exempt only for its dot. Labels
are ordinary text primitives, so the canvas and exports turn them light on a
dark canvas as they do atom labels.

In 2D, `models3d::flat_cells` fits a parallel projection from the model's
positions to the 2D atoms (least squares where the atoms span space, else the
model's view at the scale the atoms show) and draws the same box through it:
hidden edges and stubs before the bonds, front edges and the origin after
them, and the axis labels after the atom labels, which get a paper halo.
`models3d::drawn` drops the charges of a crystal whose `Model3d::charges` is
off, only for painting. `models3d::flat_scale` sets the 2D scale. The opening
view (`crystal_rotation`) scores every tilt of three view families by
`separation`, measured in label heights: label boxes against each other (with
a word space horizontally and room for a bond between two), and labels against
box edges, other atoms' bonds and stubs. Labels are compared with a left-to-right
sweep that stops once two are too far apart across to matter, so a 4 × 4 × 4
repeat is still checked; beyond 20,000 labels only the box is. The lighter
copies' labels sit on a paper halo over the box's edges, as the drawing's own
labels do. Bond orders come from `crystal/build.rs`.

Test fixtures in `tests/fixtures/crystal/` are hand-written from published cell
parameters: NaCl (Fm-3m), dry ice CO₂ (Pa-3), urea (PDB), rutile TiO₂
(POSCAR), water (XYZ) and silicon (extended XYZ). The CO₂ displacement
parameters are illustrative.
