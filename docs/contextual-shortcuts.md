# Shortcuts and editable examples

## Find a shortcut

Open **Help** at the bottom of the tool strip, or press **F1**,
**Cmd/Ctrl+Shift+/** (Cmd+? on macOS) or **?** away from atoms and bonds (over
one, **?** opens its properties). These entry points open **Commands & keys**
with the **Keys** filter selected. The list follows the active workspace. Search by action,
description or key: **wedge**, **boc**, **⇧R** and **shift r** all work, and
synonyms such as **stereo** find their keys. **r** and **R** are different keys.

- With keyboard drawing on and Select or Lasso active, rows for that mode rank
  first among equal matches; classic empty-canvas keys carry an **F8 off** note.
- An empty search lists shortcuts in their usual order.
- **Cmd/Ctrl+/** stays **Fit drawing**.

Each row shows its action and scope, with its keycap on the right. **Up/Down** (or Page Up/Page Down) move the selection, a click selects a shortcut row, and **Escape** closes the palette. The selected row's description appears in the bottom strip. A row that is also a [command](#run-a-command), such as **Select all** or **Fit drawing**, can run with **Enter** or its **Run** button. After clicking a row, typing and **Enter** still go to the search. When the command cannot run now, the reason appears beside its description. Other rows are reference only; selecting one preserves the drawing.

When an example exists, the same bottom strip shows **Before** and **After** drawings side by side. They use a small fixture, separate from your drawing, and ReShiki's own drawing code applies the same edit as the key. Atom keys and most bond keys use a chain; ring-fusion keys use a benzene bond, so **a** shows benzene becoming naphthalene. The target atom or bond is highlighted in the before drawing.

## 3D Studio

In full ReShiki, the cube in the header switches between a drawing and 3D Studio.
In **2D drawing mode**, you can edit a linked model in Studio. Use **Show all
tools** to start a new one. In ReShiki Lite, open the saved drawing in full
ReShiki to use Studio.
To edit a molecule from the drawing, select it and press **Cmd/Ctrl+K**.
Search for **studio** and choose **Edit selection in 3D Studio** to open a
linked tab, or **New blank Studio** to start from scratch. **3D optimize…**
(**Force-field 3D model (MMFF94s)…** with xTB) opens a projection preview.

In a Studio tab, **F1** or **Cmd/Ctrl+Shift+/** opens the Studio shortcut list.
Press **Cmd/Ctrl+K** to search Studio commands such as **Measure**, **Copy XYZ**
and **Send to 2D**. Drawing tools and chemical name insertion belong to drawing tabs.

| Keys                                  | Studio action                                                                                             |
| ------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| **v**                                 | Rotate / Select                                                                                           |
| **s**                                 | Box select                                                                                                |
| **l**                                 | Lasso select                                                                                              |
| **Esc**                               | Cancel an active move or paste, dismiss an overlay or clear the selection, then return to Rotate / Select |
| **Cmd/Ctrl+A**                        | Select all atoms                                                                                          |
| **Cmd/Ctrl+C** / **Cmd/Ctrl+V**       | Copy or paste atoms within Studio, including their internal bonds and constraints                         |
| **Delete** or **Backspace**           | Delete selected atoms                                                                                     |
| **Cmd/Ctrl+/**                        | Fit the structure in the viewport                                                                         |
| **Cmd/Ctrl+Z** / **Cmd/Ctrl+Shift+Z** | Undo / redo                                                                                               |
| **Cmd/Ctrl+S** / **Cmd/Ctrl+Shift+S** | Save structure / Save structure as…                                                                       |

Studio saves the working structure, display settings and input setup in
**.rsk3d**. Apply the previewed frame first to save its coordinates. Export a
trajectory separately to keep all its frames. Calculated results and the link
to a drawing are session-only.

## Run a command

Choose the search icon in the header, or press **Cmd/Ctrl+K**, **Cmd/Ctrl+Shift+P**
or **:** to open the **command palette**, also over an atom or bond. Shortcuts with Cmd/Ctrl work from text fields; **:** types a colon there. Dialogs
keep their own keyboard input. Type part of a command and press **Enter** or
click a command row to run it and close the palette. Search opens the **All**
command filter; Help opens **Keys** in the same palette. Each row
shows its category and shortcut, so the palette also teaches the keys, and the
selected row's description appears below the list.

| Key                         | Action                                  |
| --------------------------- | --------------------------------------- |
| **Up** / **Down**           | Move one row                            |
| **Page Up** / **Page Down** | Move a screenful                        |
| **Home** / **End**          | First or last result                    |
| **Tab** / **Shift+Tab**     | Show only the next or previous category |
| **F6** / **Shift+F6**       | Move between search and enabled actions |
| **Enter**                   | Run the selected command                |
| **Escape**                  | Close                                   |

The chips under the search field are **All · Insert · Edit · View · File · Keys**. Click a chip, or press **Tab** / **Shift+Tab** to cycle through them. The query stays when switching between commands and keys. **Insert** includes drawing tools; **Edit** includes atom, bond, selection and analysis commands. Empty categories stay available.

Press **F6** to move from search to **Run** when available, then **About**,
**Examples**, and back to search. **Shift+F6** moves in reverse. **Enter** or
**Space** activates a focused button; **Esc** closes the palette from any control.

In a drawing tab, the palette is centered over the drawing, with one result list and a bottom strip for the selected description and any preview. The target hint names the pointed target or counts the selected objects. Keyboard navigation scrolls to keep the highlighted row visible; a new query or filter returns the list to the top. **About** and editable shortcut **Examples** remain available in the footer.

Command and shortcut searches use the same ranking rules. Each word you type may start any word of a command's name, keywords or shortcut, in any order (**ben to** finds **Benzene tool**). A word that matches nothing more directly may be the initials of the name's words (**bt**), letters in order (**bnz**), or, in five or more letters, carry one typo (**benzne**). An exact name ranks first; stored template keywords of two or more letters, such as **Phe**, rank the same way. Then come names whose words all start with what you typed, then keyword and description matches. It lists:

- **Insert**: rings (cyclopropane to cyclooctane, benzene, chairs, cyclopentadiene, Haworth rings), the template library, the import examples, every abbreviation preset (OMe, Boc, Ph, Ts, TBS…, also found by name such as **methoxy** or **tosyl**) and every element (by symbol or name, such as **bromine**).
- **Bond** and **Atom** edits: every bond style (single, double, triple, wedges, wavy, bold, dashed, dative, hydrogen bond…), double-bond line position, bond direction and depth, charge, radicals and the contextual atom keys (extend chain, carbonyl, tert-butyl, Cp ligand…).
- **Edit**, **Analyze**, **File**, **View** and **Tool** commands from the menus, toolbar and panels: undo, flips, rotation, alignment, clean up, 3D optimization, **Predict NMR**, formula and properties, naming, reaction roles and mapping, save, export formats, copy formats, zoom, guides, themes, journal styles, every inspector panel and every drawing tool, including a tool for each ring preset (**Benzene tool**, **Cyclopentadiene tool**, **Chair A/B tool**, **Haworth 5/6 tool**) that chooses the Ring tool with that preset.

Commands act on the **selection**; with nothing selected, on the atom or bond under the pointer (or the keyboard-drawing hotspot). **double bond** makes the selected bonds double; with no bond, it chooses the double-bond tool. **benzene** attaches a ring to the selected atom or fuses it to the selected bond the same way the **a** key does, and otherwise adds it at the center of the view and selects it. Every edit is one Undo step. Commands whose name or shortcut key matches rank above those matched only by keyword or description. While something is selected, the matching commands that act on it come first. A command that needs a target it does not have stays listed, greyed and below the commands that can run in its group, with the reason under the list. With an empty search, recently run commands come first; commands for the current target rank higher. Before any command has run, a **Start here** group leads instead: **Import structure or name**, **Benzene**, **Open…**, **Clean up**, **Molecular formula and properties**, **Predict NMR**, **Export panel** and **Help & shortcuts**, with the rest under **More commands**. Recent commands that cannot run come after those that can.

A template command places once and returns to Select, including when placement
is refused. It keeps the Templates tool's **Keep placing** preference unchanged.

Some commands take a value after their word. Any prefix of two or more
letters works for the word, as in **rot 30**, **zo 150**, **ch -1** or
**bond len 14**.

| Type                                                                               | Value                                             |
| ---------------------------------------------------------------------------------- | ------------------------------------------------- |
| **rotate 30**, **rotate ccw 30**                                                   | Degrees                                           |
| **tilt up 20** (also **down**, **left**, **right**), **tilt x -15**, **tilt y 15** | Degrees, as the Tilt X/Y fields take them         |
| **scale 150**                                                                      | Percent, relative and uniform, as the Scale field |
| **zoom 150**                                                                       | Percent                                           |
| **charge -1**                                                                      | Charge                                            |
| **element Pd**                                                                     | Element symbol                                    |
| **font size 12**                                                                   | 4–144 pt                                          |
| **bond length 14**                                                                 | Length for new bonds                              |
| **ring 7**, **chain 5**                                                            | Rings of 3–8 atoms, chains of 1–512 atoms         |

- The row with the value ranks first, and the chemical-name row is not
  offered. A row that cannot run yet is greyed with the reason, and a value out
  of range is greyed with the allowed range.
- Tilt turns a molecule shown as a 3D model, as the Tilt X/Y fields do. Scale
  follows the Scale field, which asks you to switch such a molecule to 2D
  first. Flipping a selection shown only as 3D models is greyed too; for one
  whole model, scale and flip offer **Show as 2D drawing** right below.
- Each command is one Undo step.

In a drawing tab, when nothing matches well, the palette offers to insert the text as a chemical
name (**ibuprofen**) or, if it is valid SMILES, as SMILES (**c1ccccc1O**).

Vim-style commands rank first when typed exactly:

| Command                                  | Action                                                          |
| ---------------------------------------- | --------------------------------------------------------------- |
| :w                                       | Save                                                            |
| :sav / :saveas                           | Save as, suggesting the active document's name                  |
| :w _name_ / :sav _name_ / :saveas _name_ | Save as, suggesting _name_.rsk or _name_.rsk3d for Studio       |
| :q                                       | Close the tab, asking to save changes                           |
| :q!                                      | Close the tab without saving                                    |
| :wq / :x                                 | Save, then close the tab                                        |
| :qa                                      | Close the window, asking about each unsaved tab                 |
| :e                                       | Open a file chosen in the dialog                                |
| :e _name_ / :edit _name_                 | Open _name_.rsk next to the current saved drawing, if it exists |
| :tabnew / :new / :enew                   | New drawing                                                     |
| :tabn / :tabp                            | Next / previous tab                                             |
| :u / :red                                | Undo / redo                                                     |
| :noh                                     | Clear highlight colors from the selection                       |

In a drawing tab, a file name that already has a native extension (**.rsk**, **.reshiki** or
**.moruno**) keeps it. A named **:e** that cannot find its file shows a status
message and keeps the current drawing open. Named **:e** is available only in drawing tabs.

## Editable examples

In Help, choose **Open shortcut examples**. This opens **one editable drawing** in a tab named **Shortcut examples** in the current window. If an unchanged examples tab is already open, it comes to the front. **Save** asks for a location for your own copy. It contains nine sections of labeled structures made with the same operations as the keyboard shortcuts.

[Download the shortcut examples (.rsk)](../assets/examples/shortcut-examples.rsk). This is a single document, not a template collection. Open it with **Open**, or double-click the downloaded file. The gallery uses the normal unbounded canvas, without print pages or a page-navigation panel.

1. Scroll vertically or sideways to pan. **Cmd/Ctrl+scroll** zooms at the pointer; +/− and **Fit** also work.
2. Double-click a structure to select its molecule. Its caption stays separate. Shift-double-click an atom, bond or ring to toggle its whole molecule in the selection.
3. **Cmd/Ctrl+C**, switch to your drawing, then **Cmd/Ctrl+V**.
4. Edit the pasted atoms and bonds normally. **Save as** keeps your own copy of the reference.

The sections cover common groups; elements, variables and charges; atom growth; ring attachment; bond styles and double-line placement; ring fusion; ligands and typed labels; drawing tools; and selection transforms. The structures are editable molecular objects, not embedded pictures. Group and template definitions are the current implementation and may be extended or revised in future releases.

<a class="manual-shot" aria-label="The Shortcut examples tab shows 01 Common groups with twelve editable structures and their shortcut keys. Open full-size screenshot." href="../website/public/manual/shortcut-examples.webp"><img src="../website/public/manual/shortcut-examples.webp" alt="The Shortcut examples tab shows 01 Common groups with twelve editable structures and their shortcut keys." width="2560" height="1704" loading="lazy" /></a>

[View all nine example sections and the drawing gestures](changes/shortcut-help.md).

The canvas fills the drawing area. The **Sun/Moon** button in the bottom status bar switches canvas brightness. Rulers reserve the top and left gutters when enabled. Drawing tools use the standard pointer by default. Turn on **View → Crosshair** to show a precision cursor and alignment guides on the paper. **View → Page setup…** is optional and is intended for printing and multipage PDF export.

## How to read the keys

Lowercase and uppercase are different: **m** inserts Me at an atom; **M**
means **Shift+m** and inserts MgBr. In Select/Lasso, mouse and keyboard drawing
work together by default. Actual mouse motion or a click chooses an atom,
bond, or empty-position hotspot; keyboard navigation and editing keep their
new target while the pointer stays still. **F8** toggles this behavior for every
tab in the window. Other drawing tools suspend it and retain their usual shortcuts.

An atom's visible label is part of its target, including the hydrogen count,
isotope and charge. Hovering the `₂` in NH₂ targets that nitrogen. **g**, **?**
and **/** refresh the target's property fields just as clicking to select it does.

Text fields keep ordinary typing, and Cmd/Ctrl shortcuts never type their letter into a field. Enter applies a field and leaves it, so **Cmd/Ctrl+Z** then undoes the drawing; while a field is still focused, Undo and Redo do nothing. **Cmd** means Command on macOS; **Ctrl** is the corresponding modifier on Windows and Linux. **Alt** is Option on macOS. Uppercase letters in modified shortcuts, such as **Cmd/Ctrl+C**, do not imply Shift unless it is written explicitly.

## Mouse and keyboard drawing by default

In Select/Lasso, keyboard drawing works without requiring F8. A single selected
atom or bond's two selected endpoints provide a visible initial target;
otherwise the nearest visible atom or bond to the view centre is used, with
the marker and target text hidden. Blank drawings initially target the view
centre, also hidden. The first actual pointer motion over the canvas, canvas
click, or arrow or drawing key reveals the hotspot. A drawing key uses that
initial target immediately. Move the pointer or click to transfer the hotspot
to an atom, bond, or empty position. After a keyboard step, a stationary pointer
does not steal its new target.

| Key                           | Result with keyboard drawing on                                              |
| ----------------------------- | ---------------------------------------------------------------------------- |
| Arrow                         | Navigate atom → bond → atom in the chosen direction                          |
| Shift+arrow                   | Navigate atom → atom or bond → bond, skipping the other kind                 |
| 0 at an atom                  | Turn at a chain end or extend from a secondary or tertiary carbon            |
| 1 at an atom                  | Extend the zigzag and advance to the new carbon                              |
| Comma (,) at an atom          | Add a carbon branch and keep the original atom active                        |
| v                             | Attach/fuse a three-member ring, or seed one at an empty hotspot             |
| l                             | Enter Cl at an atom or empty hotspot; place the double line left at a bond   |
| Enter at an atom              | Edit its label, including after a ring selected several atoms                |
| [ / ]                         | Mark an atom / connect the active atom to the marked atom with a single bond |
| }                             | Coordinate the marked donor atom to the active metal (dative bond)           |
| F8 / Keyboard drawing control | Turn keyboard drawing off in every tab; classic arrow nudging returns        |
| F8 when off                   | Turn it back on and return to Select                                         |
| Escape                        | Cancel an active edit, or clear the selection and return to Select/Move      |

The existing atom and bond tables below apply to the hotspot. On empty canvas,
an atom letter creates the first atom. **0**, **1** and **comma** each start a
C–C bond. **0** and **1** move to the new carbon. **Comma** keeps the first
carbon active. **3 / 6 / 7** starts phenyl / a six-member / a five-member ring.
On a new blank drawing, **n → 1 → 1** makes an N–C–C chain without F8.
Ring attachment keeps its attachment hotspot. Use arrows to choose a bond
before changing its order or fusing a ring. Navigation does not edit the drawing.

With hotspot drawing on, contextual chemistry takes priority: **v** draws a
three-member ring, and **l** enters Cl at an atom or empty hotspot (or positions
the double line at a bond). Choose **Select** or **Lasso** with the tool buttons;
**Escape** first cancels an active operation, such as editing a label or
placing a bond. Otherwise it clears the selection and returns to **Select/Move**
in one step. It leaves keyboard drawing on or off as you chose.

**Enter** uses the hotspot while keyboard drawing is on: an atom opens its
label draft, while a bond or empty position opens Properties. It does not
contract a multi-atom selection. Turn keyboard drawing off with F8 to use
classic Enter for **Abbreviate selection**, or to edit the label of a fully
selected existing abbreviation.

### Draw a ring with the keyboard

Start on a blank drawing with **Keyboard** or **Keys** on (**F8**). Keep the
pointer still. Use **0** to turn in the same direction as the last bend and
**1** to alternate turns. Both keys move to the new carbon.

If the active carbon already bonds to two or three other carbons, **0**
draws one single bond at **1.75×** the current length. Try it on a
cyclohexane vertex to leave room for a substituent. Undo and press **1**
at the same vertex for a standard-length bond. This changes only the 2D
spacing. The next **1** uses the regular length in either case.

- For [**cyclohexane**](images/keyboard-ring-growth/keyboard-cyclohexane.png), type `000000`.
- For an [**open heptane chain**](images/keyboard-ring-growth/keyboard-heptane.png), type `111111`.
- For [**18-crown-6**](images/keyboard-ring-growth/keyboard-18-crown-6.png), type `0o11` six times.
  The second key is lowercase **o**. It changes the new carbon to oxygen.
  The two **1** keys continue the chain.

[Download 18-crown-6 (.rsk)](images/keyboard-ring-growth/keyboard-18-crown-6.rsk)
or [open the editable bond comparison (.rsk)](images/keyboard-ring-growth/bond-length-examples.rsk).
In the [comparison figure](images/keyboard-ring-growth/bond-length-examples.png),
teal marks the bond added by **1**, **0** or **comma**.

When the next bond reaches the atom where you started, it closes the ring.
An element key such as **o** keeps that starting point. Adding a branch,
moving the hotspot away or pressing **Escape** ends the sequence. **Undo** and
**Redo** restore the sequence, hotspot and any marked atom.

To choose the endpoints yourself, press **[** at one atom, navigate to the
other and press **]**. Rejected connections leave the drawing unchanged.
For a branch, press **comma** (`,`) at the atom that should stay active.
Comma replaces the old **0** branch shortcut even when keyboard drawing is
off. In that mode, hover over an atom to grow a chain. Automatic closure
requires keyboard drawing to be on. Over a bond, **0** still fuses a chair.

To insert the editable template, press **:** on a blank canvas, type `18` and
press **Enter** on **18-Crown-6**. For other sizes, search for `12-crown-4`
or `15-crown-5`.

### Switch keyboard drawing on or off

F8 applies to the whole window: open, new and reopened tabs all follow it, and
it survives tool changes. Each drawing keeps its own target and mark. To choose
how ReShiki starts, use **Settings → Drawing → Keyboard drawing at startup**,
which is on by default. Changing it does not switch the tabs that are open.

Other drawing tools suspend the hotspot and clear a pending mark. Returning
to Select/Lasso resumes it automatically unless it is off. Without a selected
atom or bond, the resumed target stays hidden until pointer motion, a canvas
click, or an arrow or drawing key, including after applying a text label.
Text fields, label drafts, and dialogs retain their typing and caret keys.
Cmd/Ctrl and Alt keep their modified commands, and **Shift+3–8** still chooses
ring tools. Escape preserves the on/off preference.

With keyboard drawing off, classic contextual keys use hover or selection,
and arrows nudge the selection by 1 / 10 drawing units. After finishing a bond,
press **Escape** to deselect its endpoint. Point to empty canvas to use
**v / l** as Select/Lasso tool aliases. Over an atom or bond, the same keys
still perform their chemical actions.

ChemDraw remains the reference for contextual chemistry, rather than an exact
compatibility promise. The [ChemDraw 21 manual](https://chem.beloit.edu/classes/programs/ChemDraw_21_manual.pdf)
describes contextual arrow navigation with selection tools and assigns **F8**
to **View → Reduce** (zoom out). ReShiki's window-wide F8 toggle, default hotspot
lifecycle, empty-canvas seeding, branch focus, and **[ / ]** connection commands
follow the ReShiki contract above.

See [3D optimization and keyboard drawing](3d-keyboard-drawing.md) for reviewer
steps, force-field choices, pins, rotation, and retained depth appearance.

## Two quick ring gestures

- Choose **Benzene** in Rings (or, with keyboard drawing off, press **j** over empty canvas). A normal click places alternating bonds. Hold **Cmd** on Mac or **Ctrl** on Windows/Linux while clicking or dragging to place the circle form. This modifier also works with regular rings and cyclopentadiene; it leaves chairs and Haworth projections unchanged.
- With Select, click inside an existing aromatic ring (or select all its atoms), move the pointer off its atoms and bonds, then press lowercase **a** to toggle circle / alternating bonds. Over an atom or bond, **a** attaches a ring even if the previous ring was automatically selected. The modifier shortcut **Cmd/Ctrl+Alt+K** remains available. The display change preserves molecular identity.

## Add an element with a bond

Choose an element in **Atoms**, then drag from an existing atom to add it with a single bond. A click still replaces the existing atom. Dragging to another existing atom connects the two without relabeling either; an existing bond keeps its order. Normal bond length and angle constraints apply. Hold **Option/Alt** while dragging for free placement. Each committed edit is one Undo step.

## At an atom

| Key                       | Result                                                      |
| ------------------------- | ----------------------------------------------------------- |
| c / n / o / s / p / f / h | C / N / O / S / P / F / H                                   |
| b / C / B / i / L / S     | Br / Cl / B / I / Li / Si                                   |
| l / w / q                 | Additional aliases for Cl / N / O                           |
| d                         | Deuterium                                                   |
| + / −                     | Increase / decrease formal charge                           |
| r / x                     | Variable R / X label                                        |
| m / e / y / P             | Me / Et / Boc / Ph                                          |
| A / E / F / H             | Ac / CO₂Me / CF₃ / Cbz                                      |
| N / O / Q                 | NO₂ / OMe / Fmoc                                            |
| M / Z                     | MgBr / N₃                                                   |
| j / J                     | Add Cp / arene with a multi-center attachment               |
| 0 / 1                     | Turn or add a longer bond / extend the zigzag               |
| Comma (,)                 | Add a branch and keep the original atom active              |
| 2                         | Add carbonyl: a terminal acetyl group or an internal ketone |
| 4 / 5                     | Grow through a wedge / hashed wedge                         |
| 8 / 9                     | Add =CH₂ / dimethyl                                         |
| z / K / k                 | Alkyne / tert-butyl / sulfonyl                              |
| 3 or a                    | Attach phenyl                                               |
| 6 / 7 / v / u             | Attach a 6 / 5 / 3 / 4 member ring                          |
| Enter or =                | Edit atom label                                             |
| g / ?                     | Select target / open its properties                         |

With nothing selected, **Delete** or **Backspace** removes the atom or bond under
the pointer, or at a visible keyboard drawing hotspot (a hidden automatic
starting point is ignored until shown). Over a heteroatom, the first
press changes it to carbon and the second deletes it. Clicking a bond selects
that bond: Delete, the Properties **Delete bond** button and the context
menu's **Delete** remove only the bond, keeping both endpoint atoms. Selecting
atoms with Shift-click or a selection region still deletes those atoms.

Group keys replace endpoints and isolated atoms. At other atoms with an implicit
H to spare, they add a single bond and the group in one Undo step, using the same
placement as **1** followed by the group key. Non-endpoints without a free H and
atoms inside a group refuse the edit.

Defined groups keep their underlying atoms and bonds, so molecular properties include their composition. Variable R/X labels do not define a complete molecular formula.

**j** adds a Cp ring and **J** adds an arene. Both shortcuts leave the ring atoms neutral and preserve the metal’s formal charge. The metal stays active so you can add another ligand. The initial ligand uses a 60° perspective tilt with tapered front edges and the metal contact behind the ring. Its X/Y/Z coordinates are retained, so the 3D Tilt tool can rotate it further and update the thick/tapered perspective edges. Crossing clearance is recalculated from depth as you drag or tilt the ligand; the contact can pass in front of the far ring edge and ellipse.

Older drawings can contain Cp rings with a hidden −1 charge. **Atoms → Show charge** changes the visibility of that charge without changing its value. Native documents retain the 3D model. Tested Cp/arene ligands also copy as editable CDX, including aromatic ellipses, perspective edges, hidden ligand charges and multi-center targets. Other unsupported appearances are converted only in the external copy, or use a reported picture fallback; see the [compatibility table](clipboard.md#changes-made-for-an-external-copy).

**9** adds two methyl groups directly to an atom with available valence. At
aniline's NH₂, it gives N,N-dimethylaniline; at toluene's terminal carbon, it
gives cumene. A heteroatom without room for two methyl bonds reports an error
without changing the drawing. A crowded carbon retains its isopropyl attachment
behavior, and **K** retains a tert-butyl carbon center.

Saturated ring keys **6 / 7 / u / v** share the target atom when its valence
allows two new ring bonds. For example, **6** at aniline's nitrogen makes
N-phenylpiperidine. If sharing would exceed the target's valence, a ring may
instead connect through a single bond using the existing attachment checks.
In particular, **3 / a** at a neutral aniline nitrogen attach phenyl, and
**2** attaches acetyl; they do not intentionally create an overvalent nitrogen.
Explicitly entered hydrogen counts and stereochemistry retain their existing
editing constraints.

For a terminal carbonyl made with **2**, the new carbon continues the normal
chain direction and oxygen occupies the other side. The hotspot moves to that
new carbon so another growth key continues the chain. At an internal carbon,
**2** adds only oxygen and keeps the hotspot on the existing carbon.

With keyboard drawing off and multiple atoms selected, **Enter** opens
**Abbreviate selection** so you can name the fragment. A fully selected existing
abbreviation opens its label draft instead. With keyboard drawing on, Enter
uses the active hotspot as described above.

## At a bond

| Key                      | Result                                        |
| ------------------------ | --------------------------------------------- |
| 1 / 2 / 3                | Single / double / triple                      |
| 2 again on a double bond | Cycle second-line placement                   |
| l / c / r                | Place the double line left / centered / right |
| b / B                    | Bold / bold double                            |
| w / h or W               | Wedge / hashed wedge                          |
| d / D / H / y            | Dashed / partial double / hashed / wavy       |
| f                        | Bring the bond forward at a crossing          |
| v / 4 / 5 / 6 / 7 / 8    | Fuse a 3 / 4 / 5 / 6 / 7 / 8 member ring      |
| a / z                    | Fuse benzene / diene                          |
| 9 / 0                    | Fuse the two chair orientations               |
| g / ?                    | Select target / open its properties           |

Acyclic triple-bond edits straighten the adjacent branches. Bond appearance and placement edits keep chemical assignments when the chosen style permits it. Each edit is one Undo step.

## On empty canvas: choose a tool

These classic tool-selection mappings apply when keyboard drawing is off or
another drawing tool is active. In the default Select/Lasso behavior, supported
atom and growth/ring keys instead seed a drawing at the empty hotspot as
explained above; in particular, **v / l** retain their contextual chemistry.
Keys without a contextual chemistry action, such as **X / t / T / G**, still
choose their drawing tools with keyboard drawing on. To use the complete
classic empty-canvas table, turn keyboard drawing off, clear the selection,
and move to empty canvas.

| Key            | Tool or action                                                      |
| -------------- | ------------------------------------------------------------------- |
| Space or v / l | Select / lasso                                                      |
| 1 or x or b    | Single bond                                                         |
| 2 / 3 / 4      | Double / triple / quadruple bond                                    |
| X              | Straight chain                                                      |
| Shift+3–8      | Select a saturated 3–8-membered ring tool                           |
| r              | Ring tool, retaining its last size                                  |
| R              | Toggle saturated/aromatic ring drawing, retaining member count      |
| j / J          | Benzene / cyclopentadiene                                           |
| a or e / t / T | Reaction arrow / text / brackets                                    |
| E / G          | Circled plus / p orbital                                            |
| Element key    | Select its atom tool when there is no contextual edit               |
| Escape         | Cancel the current operation, or deselect and return to Select/Move |

With keyboard drawing off, or with the hotspot on empty canvas, **R** can also convert a selected complete 3–8 member ring. This changes its bonds; it is different from changing an aromatic ring's circle representation. Benzene starts with alternating bonds.

**Shift+3–8** selects the corresponding saturated ring size without editing the
drawing or its selection. The unshifted digit shortcuts retain their atom,
bond and tool actions. Ring palette hover hints show one tool-selection key.

## Files, clipboard and help

| Keys                      | Action                                                                                                                    |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| ? / F1 / Cmd/Ctrl+Shift+/ | Searchable shortcut finder and editable examples                                                                          |
| ⌘K / Ctrl+K / :           | Open the command palette                                                                                                  |
| Cmd/Ctrl+,                | Settings. Esc or Cmd/Ctrl+, closes them.                                                                                  |
| Cmd/Ctrl+N / O / S        | New / open, each in a new tab / save                                                                                      |
| Cmd/Ctrl+Shift+S          | Save as…                                                                                                                  |
| Cmd/Ctrl+W                | Close tab                                                                                                                 |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab                                                                                                       |
| Cmd/Ctrl+1–8 / 9          | Tab 1–8 / last tab                                                                                                        |
| Cmd/Ctrl+P                | Print                                                                                                                     |
| Cmd/Ctrl+I                | Import                                                                                                                    |
| Cmd/Ctrl+Shift+E          | Open Export                                                                                                               |
| Cmd/Ctrl+R                | [Run current setup](https://reshiki.com/guide/calculations/) on the selected molecule in builds with a calculation engine |
| Cmd/Ctrl+C / X / V        | Copy / cut / paste editable selection                                                                                     |
| Cmd/Ctrl+Shift+C          | Copy as an image                                                                                                          |
| Cmd/Ctrl+D                | Copy CDXML text                                                                                                           |
| Cmd/Ctrl+Alt+C / O        | Copy chemical text (SMILES, or ChemDoodle JSON for one reaction) / MOL text                                               |
| Cmd/Ctrl+Alt+P            | Paste                                                                                                                     |
| Cmd/Ctrl+Z / Shift+Z      | Undo / redo; Windows also supports Ctrl+Y                                                                                 |
| Cmd/Ctrl+Enter            | Finish editing a label or caption                                                                                         |

In the browser editor, **Cmd** is Command on a Mac as in the desktop app, and
the other keys are the same, except three that browsers keep for their own
windows and tabs: **New** is **Alt+N**, **Close tab** is **Alt+W** and
**Next / previous tab** are **Alt+]** / **Alt+[**; on a Mac they use Control:
**⌃N**, **⌃W** and **⌃]** / **⌃[**. Menus, tooltips and Help show these keys.
Control-click on a Mac opens the context menu, as a right-click does.

**Cmd/Ctrl+C** copies the drawing for ReShiki, ChemDraw, Office and image apps.
To paste a structure into a text field such as SciFinder's, select it and use
**Cmd/Ctrl+Alt+C**. With one clear reaction arrow, that shortcut copies bounded
ChemDoodle reaction JSON; without an arrow, it copies molecular SMILES.

## Atom label editor

| Keys           | Action                                                 |
| -------------- | ------------------------------------------------------ |
| Cmd/Ctrl+-     | Turn subscript on or off for the selected characters   |
| Cmd/Ctrl++ / = | Turn superscript on or off for the selected characters |
| Cmd/Ctrl+T     | Plain: remove the formatting                           |
| Enter / Escape | Apply / cancel                                         |

With nothing selected, these keys format the whole label. Chemical abbreviations and group labels cannot be formatted.

## Selection and drawing constraints

| Keys or gesture                            | Action                                                                                         |
| ------------------------------------------ | ---------------------------------------------------------------------------------------------- |
| Cmd/Ctrl+A / Shift+A                       | Select all / invert selection                                                                  |
| Cmd/Ctrl+G / Shift+G                       | Group / ungroup                                                                                |
| Cmd/Ctrl+Shift+D                           | Open the force-field 3D preview (MMFF94, MMFF94s or UFF)                                       |
| Cmd/Ctrl+Shift+Right                       | Add a reaction arrow and a copy of the selected molecule to its right                          |
| Space with Select active                   | Select the whole most recently edited molecule                                                 |
| Cmd/Ctrl+J                                 | Join two fragments, merge three or more atoms, or connect selected donors to a metal           |
| Cmd/Ctrl+Shift+K                           | Clean up the selected structures, or every structure                                           |
| Cmd/Ctrl+Shift+X                           | Clean up the selected reaction, or every reaction                                              |
| Cmd/Ctrl+L / E                             | Toggle fixed bond length / fixed angles                                                        |
| Option/Alt-drag                            | Temporarily draw or move freely, without bond constraints or smart guides                      |
| Drag an object                             | Snap its edges, center and gaps to other objects on screen (smart guides)                      |
| Cmd/Ctrl-drag                              | Drag a copy, leaving the original in place; the copy snaps to guides too                       |
| Shift-drag                                 | Move horizontally or vertically only; guides snap along that axis                              |
| Cmd/Ctrl+Shift-drag                        | Drag a copy along one axis, snapping along it                                                  |
| Cmd/Ctrl+Alt+K                             | Toggle a selected aromatic ring's circle / alternating bonds; Windows also supports Alt+K      |
| Cmd/Ctrl+[ / ]                             | Send crossing bonds behind / bring forward                                                     |
| Cmd/Ctrl+/                                 | Fit drawing                                                                                    |
| Cmd/Ctrl+;                                 | Toggle rulers                                                                                  |
| Cmd/Ctrl+Alt+X                             | Toggle crosshair                                                                               |
| Delete or Backspace                        | Delete the selection, or the hovered atom/bond; [heteroatoms first become carbon](#at-an-atom) |
| Arrow / Shift+arrow (keyboard drawing off) | Nudge 1 / 10 drawing units; nudges never snap                                                  |
| Double-click an atom                       | Select its molecule                                                                            |
| Shift-double-click an atom, bond or ring   | Toggle its whole molecule or group in the selection                                            |
| Shift-click                                | Toggle one object or group                                                                     |
| Shift-drag from blank space                | Toggle each item inside the box or lasso                                                       |
| Option/Alt-drag from blank space           | Remove the enclosed items from the selection                                                   |
| Side handle / corner handle                | Resize one axis / resize proportionally                                                        |

**Cmd/Ctrl+Shift+Right** completes partial atom/bond selections to whole molecules, preserves selected groups and their captions, and selects the product copy. Each press creates a new forward arrow with explicit reactant/product assignments in one Undo step. Repeating the shortcut extends the scheme from the new product. Select molecular objects without existing arrows; make room on the right if another molecule, caption, arrow or foreground graphic occupies the destination. Background graphics remain in place and do not block the shortcut.

**Space** switches other drawing tools to Select as before. Press it again with Select active to recall the most recent molecular edit, even after deselecting or selecting another object. If one edit changed several molecules, Space selects all of those molecules; selection alone and caption edits do not change this memory. Undo and Redo restore the corresponding edit context. Newly opened drawings have no remembered edit until a molecule is changed. With no remembered molecule, the current selection stays intact. Space is idempotent while Select remains active. Text fields and open text drafts retain their typing and caret shortcuts; neither new shortcut modifies the drawing from those contexts.

## Arrange and transform a selection

| Keys                     | Action                               |
| ------------------------ | ------------------------------------ |
| Alt+Up / Down            | Rotate −15° / +15°                   |
| Alt+Left / Right         | Rotate −1° / +1°                     |
| Shift+Alt+Up / Down      | 3D tilt around X by −12° / +12°      |
| Shift+Alt+Left / Right   | 3D tilt around Y by +12° / −12°      |
| Cmd/Ctrl+Shift+V / H     | Flip horizontal / vertical           |
| Cmd/Ctrl+Shift+Alt+L / R | Align left / right edges             |
| Cmd/Ctrl+Shift+Alt+T / B | Align top / bottom edges             |
| Cmd/Ctrl+Shift+Alt+C     | Align center (same X)                |
| Cmd/Ctrl+Shift+Alt+M     | Align middle (same Y)                |
| Cmd/Ctrl+Shift+Alt+H / V | Distribute horizontally / vertically |

Tilt changes the drawing projection, not chemical stereochemistry. Aromatic circles and inner curves follow their owning atoms. Select a whole molecule or group to transform it together.
