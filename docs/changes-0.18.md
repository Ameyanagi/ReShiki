# ReShiki 0.18.0

Run calculations from a drawing, compare molecular orbitals side by side and follow a reaction from reactants to products. ReShiki includes xTB on macOS, Windows and Linux. You can also calculate energies and optimize structures locally with OrbMol or Orb-v3.

[Release downloads](https://github.com/Ameyanagi/ReShiki/releases/tag/v0.18.0) · [Previous release](changes-0.17.1.md) · [Release validation](changes/release-0.18.0-validation.md)

## File compatibility

ReShiki opens drawings from 0.17.1 and saves each drawing at the lowest version its features require. Check the table before sharing a file with someone using an older release. New drawings use a crossing clearance of 0.8 pt by default.

| Document version | Examples of features that require it                                                                                                   | Earliest release that opens it |
| ---------------- | -------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------ |
| 30               | Drawings with the legacy 1.1 pt crossing clearance and no newer features                                                               | 0.13.1                         |
| 31–34            | Custom arrow-label gaps, thermal ellipsoids, 3D model metadata and two-sided residues                                                  | 0.14.0                         |
| 35–37            | Arrow interior nodes, 0.8 pt or custom crossing clearance, enhanced stereo groups and additional radical states                        | 0.15.0                         |
| 38–39            | Linked property captions, name lines and typed molecule names                                                                          | 0.16.0                         |
| 40               | Editable cycles, panels, callouts, tables, TLC plates, equipment, new graphic effects, compound numbers and per-caption decimal places | 0.17.0                         |
| 41               | Editable compression-tube routes with circular bends                                                                                   | 0.17.1                         |
| 42               | Stored calculation results and placed IR spectra                                                                                       | 0.18.0                         |
| 43–46            | Energy profiles, scheme links, elementary steps and pinned atom maps                                                                   | 0.18.0                         |
| 47               | Profile references, cube surfaces, UV–Vis plots, path animations and mechanism-arrow atom pairs                                        | 0.18.0                         |
| 48–51            | Forming-distance scans, calculation levels, orbital energy axes and independent endpoints                                              | 0.18.0                         |
| 52–55            | Orbital axis breaks, aligned columns, grouped levels and frontier layouts                                                              | 0.18.0                         |
| 56–57            | Calculated electrostatic potential and placed localized orbitals                                                                       | 0.18.0                         |
| 58–59            | Encounter complexes and separated-reactant references for two-reactant, two-product searches                                           | 0.18.0                         |

Sample cylinders, bellows valves, the pilot adapter and braided metal hose require 0.17.1 even in version 40 drawings.

## Highlights

- **Run a calculation.** Select a molecule and open **Predict → Calculations**. Switch between **Setup** and **Results** without losing your selection.
- **Compare orbitals.** Choose **Place HOMO + LUMO** to put two labeled views in the drawing. Add more without replacing earlier views.
- **Compare charge distributions.** Map electrostatic potential onto a molecular surface and keep one color scale across molecules.
- **Animate vibrations.** Select a peak in the IR spectrum to see which atoms move. Place the spectrum in the drawing or export it.
- **Follow a reaction.** Select a reaction arrow, review the mapped atoms and inspect the transition state. Place a linked energy profile and export synchronized orbital animations.
- **Try a machine learning potential.** Use OrbMol or Orb-v3 for energies and forces. Add an xTB single point for electronic properties.
- **Share 3D models.** Export a rotatable GLB for a presentation or an STL sized in millimeters for printing.

## Machine learning potentials

- Open **Settings → Calculations** to download model weights or choose a local file. The catalog includes OrbMol-v2 and Orb-v3. [PR #1715](https://github.com/Ameyanagi/ReShiki/pull/1715) · [PR #1718](https://github.com/Ameyanagi/ReShiki/pull/1718)
- For electronic properties, run xTB at the final geometry. The result retains the ML energy and identifies the source of the orbitals and bond orders. OrbMol-v2 also supports IR intensities from its charge model. [PR #1720](https://github.com/Ameyanagi/ReShiki/pull/1720) · [PR #1721](https://github.com/Ameyanagi/ReShiki/pull/1721)
- Automatic device selection checks GPU availability. Apple Silicon can use Metal and Windows can use the GPU through wgpu. [PR #1722](https://github.com/Ameyanagi/ReShiki/pull/1722) · [PR #1725](https://github.com/Ameyanagi/ReShiki/pull/1725) · [PR #1726](https://github.com/Ameyanagi/ReShiki/pull/1726)

## Calculation setup and results

- In **Predict → Calculations**, **Run** starts a GFN2-xTB energy or geometry optimization on the selected molecule (up to 500 atoms), with charge and unpaired electrons taken from the drawing, an optional ALPB solvent, and atoms held fixed on request. It makes the 3D model with MMFF first when needed, shows the step, energy change and time while the model moves, and Cancel or Esc applies nothing. An optimized geometry is applied to the 3D model as one Undo step; if the stereo check finds a changed stereocentre or double bond, the card asks first. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The reaction card and **Calculate scheme** have **Level** and **Solvent** menus above Calculate: GFN2-xTB, g-xTB, GFN-FF or ML potential, and an ALPB solvent; the single-molecule Setup has the same menus above **Run**. The reaction review sheet names the chosen level and shows the menus only when that level cannot run the task. Reaction energies, barrier searches, schemes and **Orbitals along the path** now run in solvent. The Calculate button names the level, for example **Calculate reaction energy · g-xTB · water**. A method that cannot do the task is named with the reason, and Calculate stays off while it is chosen. [PR #1551](https://github.com/Ameyanagi/ReShiki/pull/1551)
- The level belongs to the drawing and is saved with the file; choosing it changes no other drawing, and new drawings start at GFN2-xTB in the gas phase. Choosing a level is no Undo step. Running a reaction again at another level keeps the earlier reaction energy: the card shows the energy at the chosen level, and **Also** links the others. [PR #1551](https://github.com/Ameyanagi/ReShiki/pull/1551)
- **Results** opens in the inspector. Choose **Edit setup** to change the settings or move results to the bottom of the window. **Summary** shows the energy and HOMO–LUMO gap. Use **Copy table** or **Export TSV…** to keep the numbers. In **Steps**, select a point to preview its geometry. **Use this geometry** applies it in one Undo step after the stereo check. **Log** records settings and SCF iterations. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Each result shows "Saved in file" and a "Keep full results in this file (+size)" toggle. Saving a document whose calculation results take more than 5 MB asks once, with "Make lighter" to drop the kept optimization steps and gradients. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- **Setup** offers GFN2-xTB, g-xTB 2.0.1 and GFN-FF. GFN-FF has no solvent, orbitals or open shells; g-xTB in a solvent adds the GFN2-xTB solvation energy, and the card says so. Advanced sets the SCF accuracy, electronic temperature and maximum iterations, "xtb 6.8 compatible" conventions, threads and Normal or Tight convergence. The method, solvent, conventions and SCF settings are saved with the result, and Recalculate uses them. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- **Summary** also shows the dipole, orbital levels and bond orders of 0.1 or more. **Show charges (on screen only)** previews partial charges. **Place partial charges** adds them to the drawing. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Open **Predict → Calculations** or search for **Calculate…**. Press **⌘R** on Mac or **Ctrl+R** on Windows and Linux to run the current settings on the selected molecule. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Failed calculations show an error card in the results palette: SCF not converged with "Retry at 1000 K", an element the method has no parameters for (with the atom), too many atoms, and a stopped calculation with "Run again" and "Copy details". GFN2-xTB lanthanide compounds whose valence spin cannot match their full electron count are refused with a message that suggests g-xTB or GFN-FF. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- **Predict → Calculations** has a Conformers task. ETKDG makes up to 300 starting structures, minimized with MMFF94s (or MMFF94, UFF, GFN-FF or GFN2-xTB); Butina clustering on symmetry-aware heavy-atom RMSD (fine / normal / coarse) picks representatives within an energy window, and GFN2-xTB (or the chosen xTB method) optimizes and ranks up to 20 of them (lowest 1 or 3 per cluster, up to 60). The card shows live progress with Cancel, which keeps the conformers already re-ranked. The lowest conformer is applied to the 3D model as one Undo step after the stereo check. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The results palette's Conformers tab lists the kept conformers with ΔE, the start's ΔE, Boltzmann population at 298 K, RMSD to the lowest, cluster size and a stereo check. Clicking a row shows that conformer on the 3D model, "All conformers" overlays the others faintly behind it, "Use this conformer" applies it as one Undo step, and Export XYZ… / Export SDF… write the ensemble with energies. At most 32 conformers are saved, as compact frames. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Windows x64 and ARM64 builds can run GFN2-xTB, g-xTB and GFN-FF from the desktop or CLI, including from an unsigned portable ZIP or installation. Python users can install the matching worker with `pip install "reshiki[xtb]"`. [PR #1495](https://github.com/Ameyanagi/ReShiki/pull/1495)
- In builds with xTB, 3D models the force field can't be trusted for (O₂, CO, UF₆, metal complexes, radicals) are refined with GFN2-xTB or g-xTB while the model is built, with progress and Cancel. Shapes the force field gets wrong, such as ThCl₄ and XeF₄, now get a rough start refined with xTB instead of a refusal. [PR #1482](https://github.com/Ameyanagi/ReShiki/pull/1482)
- The calculation panel keeps the 3D model's notes (UFF used, radical parent, refinement) with its result, and says why a 3D model could not be built when a calculation can't start. [PR #1482](https://github.com/Ameyanagi/ReShiki/pull/1482)
- A failed xTB run shows only its own failure: the last successful run stays
  collapsed, greyed and timestamped, without Copy. When a lowered Max SCF
  iterations caused the failure, Reset to 250 and retry fixes it in one click. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The xTB card and results palette show only the selected molecule's own
  result, and new 3D models are placed clear of reaction arrows, plus signs and
  other species. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- An outdated 3D model is greyed with an "Outdated" badge on the canvas, the
  open status counts outdated results, the Export panel says when a 3D model
  does not match the drawing, and one Recalculate (rebuilds the 3D model) button
  replaces Update model when the molecule has an xTB result. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- xTB results lead with one line that says how the run ended, with which
  method, medium and charge/spin, followed by the energy, gap and dipole.
  Copy methods text writes a methods paragraph with the BibTeX keys of
  ReShiki's xtb.bib; engine version and SCF details move to the Log. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Partial charges shown on screen sit beside the atoms and say they are on
  screen only. **Place partial charges** writes them as atom labels that export
  with the figure, keeps other atom labels, and is one Undo step. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Undo and Redo of an xTB calculation say what they undid and which 3D model
  the molecule returns to, and the results tabs no longer jump between tabs. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Above the canvas, **3D model ▾** offers **Optimize with GFN2-xTB**, **Opt + freq**, **Force-field 3D model (MMFF94s)…** and **Calculation settings…**. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The command palette finds xTB calculations by what they give: geometry,
  minimize, energy, frequencies, IR, HOMO, LUMO, orbitals, conformers, quantum
  or DFT. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- **Predict** reopens on the page you last used, so it no longer starts an NMR
  prediction while you work with xTB, and NMR messages stay off the xTB card.
  Each xTB method says what it is for, and **Run** stays at the foot of the
  inspector while **Advanced** is open. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- With nothing or several molecules selected, the xTB card says which and asks
  you to click one; the hint clears once you do. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)

## Orbitals and electrostatic potential

- Calculate the electrostatic potential, adjust its scale and save the surface with the drawing. [PR #1699](https://github.com/Ameyanagi/ReShiki/pull/1699) · [PR #1701](https://github.com/Ameyanagi/ReShiki/pull/1701) · [PR #1723](https://github.com/Ameyanagi/ReShiki/pull/1723) · [PR #1724](https://github.com/Ameyanagi/ReShiki/pull/1724)
- Orbitals tab: place any number of orbitals, canonical or localized, as captioned panels under the molecule. A list row's tick box shows whether that orbital is on the canvas: ticking adds it as a panel and clearing removes it, each one Undo step, and **Place HOMO + LUMO** adds the frontier pair without replacing earlier panels. A new panel scrolls into view, keeping the zoom when it fits. When a reopened xTB result no longer holds an orbital's coefficients, its tick, **Place HOMO + LUMO** and **Place MO diagram** (also under **Add**) recompute them first: the tick shows at once, the status line says the orbitals are computing, and the panels follow as one Undo step (a waiting MO diagram as another); clearing the tick before then cancels it. An orbital ticked while others compute waits for its own request instead of failing theirs. The highlight of the previewed row includes its tick box. Panels wrap four to a row, save and reopen with their coefficient rows, and a selected model's Properties can remove one, clear them, or **Open in Orbitals**. [PR #1724](https://github.com/Ameyanagi/ReShiki/pull/1724)
- Choosing a level or localized orbital only previews it: an orbital pinned on the model stays until **Replace on model** or **Remove**. **Pin to model** replaces the former Place orbital and sits under **Appearance**. [PR #1724](https://github.com/Ameyanagi/ReShiki/pull/1724)
- Summary shows Energy, Gap and Dipole in one aligned block, then its notes, then **Surfaces** with **Place ESP surface**; once placed, its isovalue, color scale, smooth color bar and **Place as panel** fold under **ESP controls**. The color scale is **Auto** (each surface's own range, read-only) or **Fixed** (± a typed kcal/mol, or 25 / 50 / 75); Saved pictures that cannot be rebuilt keep their original scale. Fixed sets every redrawable computed ESP surface in the drawing and its placed ESP panels (captioned **ESP**), and any placed later, as one Undo step, so Undo and Redo keep the legends and the controls in agreement; choosing **Fixed** again changes nothing, and a half-typed range stays with its own drawing. [PR #1724](https://github.com/Ameyanagi/ReShiki/pull/1724)
- Vibrations keeps the IR spectrum's commands right under the plot, above the 3D box, and the plot marks the playing mode with an accent line and its wavenumber. The inspector's Path tab offers **Place energy profile** under its header, except for a failed NEB search. [PR #1724](https://github.com/Ameyanagi/ReShiki/pull/1724)
- Placing an MO diagram, spectrum or energy profile from the inspector's results shows **← Back to results** atop its Properties, returning to the result tab it came from. [PR #1724](https://github.com/Ameyanagi/ReShiki/pull/1724)

  | View                    | Before                                                                                                               | After                                                                                                                                                                                |
  | ----------------------- | -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
  | Results summary         | ![Ethanol results stacked above setup before](images/inspector-calculations-ux/summary-before.jpg)                   | ![Clean aligned Summary with GFN2-xTB, C1 subscript, and Surfaces below](images/inspector-calculations-ux/summary-after.jpg)                                                         |
  | Multi-MO panels         | ![Single orbital placement before](images/inspector-calculations-ux/multi-mo-before.jpg)                             | ![Additive multi-MO panels with independent HOMO-1 preview](images/inspector-calculations-ux/multi-mo-after.jpg)                                                                     |
  | Fixed ESP scale         | —                                                                                                                    | ![Fixed ESP scale at plus-minus 50 kcal/mol synced across inline surface and standalone panel](images/inspector-calculations-ux/esp-fixed-after.jpg)                                 |
  | Vibrations & IR         | ![Vibrations panel before with separate controls](images/inspector-calculations-ux/vibrations-before.jpg)            | ![Vibrations with IR spectrum heading, auto-extended 300 cm-1 range, 1-click Place arrows view, and compact pinned transport](images/inspector-calculations-ux/vibrations-after.jpg) |
  | Reaction recovery       | ![Reaction setup and results mixed before](images/inspector-calculations-ux/reaction-before.jpg)                     | ![Separated-species reaction energy with failed-barrier recovery and Place endpoint energies](images/inspector-calculations-ux/reaction-after.jpg)                                   |
  | Converged IRC           | —                                                                                                                    | ![Complete 124-frame IRC curve and thumbnails fitting above the pinned transport at 320 pt](images/inspector-calculations-ux/irc-after.jpg)                                          |
  | 260 pt narrow inspector | ![Clipped method picker and crowded narrow inspector before](images/inspector-calculations-ux/narrow-260-before.jpg) | ![Whole-tab paging chevrons and unbroken units at 260 pt dark mode](images/inspector-calculations-ux/narrow-260-after.jpg)                                                           |

- The xTB **Orbitals** tab has a **Canonical | Localized** switch. **Localized**
  lists the IBO-style localized orbitals grouped as lone pairs, π bonds and
  σ bonds. Click one to show its isosurface, or point at it to ring its atoms on
  the drawing. **Pin to model** keeps it on the model. [PR #1702](https://github.com/Ameyanagi/ReShiki/pull/1702)
- Each occupied canonical level shows its makeup inline, for example
  "63% n O4 + 17% σ C3–H8 + 16% σ C2–C3", with a coloured bar. [PR #1702](https://github.com/Ameyanagi/ReShiki/pull/1702)
- A drawing with a placed localized orbital keeps every occupied orbital row of
  its calculation, so the orbital is rebuilt when the file opens. [PR #1702](https://github.com/Ameyanagi/ReShiki/pull/1702)
- New molecular orbital diagrams align nearby levels at their measured energies, with a tighter scale, closer labels, and a smaller gap marker. Select an older diagram and choose **Restyle** to apply the new layout. [#1683](https://github.com/Ameyanagi/ReShiki/issues/1683) · [PR #1687](https://github.com/Ameyanagi/ReShiki/pull/1687)
- Choose **Grouped** in the MO diagram inspector to arrange nearby levels side by side while keeping their measured energies. [#1683](https://github.com/Ameyanagi/ReShiki/issues/1683) · [PR #1690](https://github.com/Ameyanagi/ReShiki/pull/1690)
- Choose **Frontier labels** to keep an aligned MO diagram and label only the HOMO and LUMO. Select the diagram to inspect every level in Properties. [#1683](https://github.com/Ameyanagi/ReShiki/issues/1683) · [PR #1691](https://github.com/Ameyanagi/ReShiki/pull/1691)
- Keep wide molecular orbital diagrams readable with marked axis breaks across large empty energy intervals. [#1604](https://github.com/Ameyanagi/ReShiki/issues/1604) · [PR #1638](https://github.com/Ameyanagi/ReShiki/pull/1638)
- SVG exports of a placed MO diagram, with live or outlined text, group each
  level (its bar, electron arrows, label and leader) in
  `<g class="mo-level">` over a click box that paints nothing. The group
  carries `data-column`, `data-index` (the orbital's zero-based index in its
  spin column, as `<reshiki-viewer orbital="n">` and the scene API take it),
  `data-label` ("HOMO", "α LUMO"), `data-energy-ev`, `data-occupation`,
  `data-degenerate` for a member of a degenerate set and, for open shells,
  `data-spin`. Each group is focusable and named for screen readers
  ("HOMO, −10.95 eV"). A web page can show the clicked level's orbital in the
  viewer. Click boxes of close levels never overlap. The rest of the SVG is
  unchanged, and PDF, PNG and EMF exports look the same. [#1684](https://github.com/Ameyanagi/ReShiki/issues/1684) · [PR #1688](https://github.com/Ameyanagi/ReShiki/pull/1688)
- On the canvas, old diagrams using the Legacy layout have a slightly narrower
  click band (±0.425 em instead of ±0.55 em). [#1684](https://github.com/Ameyanagi/ReShiki/issues/1684) · [PR #1688](https://github.com/Ameyanagi/ReShiki/pull/1688)
- **Place MO diagram** (Orbitals tab or ⌘K) adds the molecule's orbital energy diagram to the drawing as one object:
  - an eV axis and the levels from HOMO−2 to LUMO+2, with degenerate levels side by side;
  - electrons on the occupied levels, the HOMO and LUMO named, and the gap marked;
  - α and β columns for open shells;
  - small orbital pictures beside the levels you choose (HOMO and LUMO at first); click a level to add or remove one. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)

  It follows a new calculation of the same molecule in place, unless you unlink it. It saves, copies, prints and exports with the drawing.

- Saved orbital pictures now survive generic (Markush) expansion and Move & attach. Before, they could vanish where meshes cannot be rebuilt, such as the browser. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Dragging a molecule whose 3D model shows an orbital is smooth again, also with see-through orbitals: the surface is no longer recut and redrawn while it only moves. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Orbitals tab: **Place HOMO + LUMO** puts two small copies of the 3D model under it, captioned with their energies (for example `HOMO (−10.95 eV)`), in one Undo step; it saves, reopens and exports with the drawing. A degenerate level says which of the set it is and offers **Show partner**. The surface settings fold under **Appearance**, degenerate levels in the diagram keep room for their electron arrows, and **Setup** lists the available tasks. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The xTB results palette has an Orbitals tab: a level diagram (occupied levels with electron arrows, HOMO, LUMO and the gap marked, degenerate levels side by side, α and β columns for open shells) and the list around the gap. Choosing an orbital, with the list, the diagram, HOMO / LUMO or ↑ / ↓, shows its surface on the molecule's 3D model; Isovalue (with presets 0.02, 0.05, 0.10 a.u.), Look (Solid, Shaded, Outline, Mesh), Mesh lines and Opacity change it at once. **Pin to model** keeps the orbital in the drawing as one Undo step; it saves, prints and exports with the model. xTB orbitals are recomputed when shown, so files stay light. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Opening a Molden, Gaussian fchk, Gaussian log or ORCA output keeps the calculation's result with its molecule and opens it in the results palette; Molden and fchk orbitals appear in the Orbitals tab. A job cut off after its last result opens at that result's geometry. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Open ORCA `.gbw` files with a local ORCA installation to view and place HOMO and LUMO surfaces. Open `.cub` and `.cube` files to draw sampled surfaces, and map electrostatic potential onto a matching density surface. [PR #1527](https://github.com/Ameyanagi/ReShiki/pull/1527)
- Select several calculation files in one **Open** dialog. Matching cube fields share a 3D model. [PR #1527](https://github.com/Ameyanagi/ReShiki/pull/1527)
- `calc --esp` is about 19 times faster at the defaults (benzene in 6 s
  instead of 114 s on an 8-core Mac). The potential now runs on every CPU
  unless `--threads` caps it. It is exact around and inside the 0.0005
  bohr^-3 density surface and interpolated further out, and the JSON's
  `esp_cube.exact_density_min` records that. See [xTB worker](xtb-worker.md). [PR #1723](https://github.com/Ameyanagi/ReShiki/pull/1723)

## Vibrations and UV–Vis

- **Setup** offers **Opt + freq** (a tight final optimization, then
  frequencies) and Frequencies with GFN2-xTB, g-xTB or GFN-FF, for molecules
  of up to 200 atoms. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The xTB results palette gains a Vibrations tab: the modes with their IR
  intensities (imaginary modes first, in red), the selected mode animated on
  the 3D model with play/pause, amplitude, speed and displacement arrows that
  can be added to the drawing, a broadened IR spectrum (Lorentzian or
  Gaussian, FWHM and scale factor), **Export XYZ movie…**, and
  thermochemistry (ZPVE, H, S, G, Cp, point group) at any temperature and
  pressure with xtb's quasi-RRHO defaults. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- A result with an imaginary frequency says it is not a minimum and offers
  Push along mode and re-optimize; only a converged re-optimization replaces
  the structure. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Saved files keep frequencies, intensities, masses and thermochemistry; the
  normal modes are recomputed when the Vibrations tab opens. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The selected vibrational mode animates on the canvas. The right inspector also shows a 3D preview that you can rotate independently. [PR #1561](https://github.com/Ameyanagi/ReShiki/pull/1561)
- xTB **Vibrations** opens paused on the strongest IR band, or on an imaginary
  mode when there is one. The mode list shows wavenumber, IR intensity in
  km/mol and the motion (C=O stretch, O–H stretch, ring stretch, H–C–H bend,
  out-of-plane bend, torsion), sorted strongest first or by wavenumber.
  Clicking a peak selects its mode. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The bottom results panel keeps its height when you change tabs. On shorter windows it opens collapsed unless a run failed. Chart labels are easier to read in dark mode, and the
  Steps chart names its axes. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Exports from the results palette name the saved file, and its messages clear
  when you close the palette or switch documents. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The Vibrations tab's IR spectrum can be placed in the drawing as an
  editable vector figure (curve, axis, peak labels, grouped) beside the
  molecule, or exported on its own as SVG or PDF. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The placed and exported IR spectrum is now publication-style:
  transmittance with bands pointing down (or absorbance), 4000 → 400 cm⁻¹,
  a framed plot with inward ticks, journal fonts and line widths, one- or
  two-column size, and peak labels that avoid each other. Selecting the
  placed figure shows its settings in Properties; every change is one Undo
  step, each peak label can be switched off, and "Copy caption" copies a
  ready-made figure caption. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Import TD-DFT and TDA excited states, oscillator strengths, and orbital contributions from Gaussian and ORCA outputs. Match same-name orbital companions, broaden transitions into a UV–visible spectrum, and export excited-state inputs for both programs. [PR #1529](https://github.com/Ameyanagi/ReShiki/pull/1529)
- A TD-DFT result from Gaussian or ORCA shows a **UV-Vis** tab: the ε curve on the left axis and oscillator-strength sticks on the right, in nm or eV, with Gaussian or Lorentzian bands of adjustable width. Point at a stick for its state, click it for its orbital pairs. **Copy** puts the plot and its table on the clipboard; export SVG, PNG, PDF or CSV, or place the plot in the drawing, where it shows **Outdated** after a new calculation of the same molecule and **Update** (or **Update from file…** for a rerun's output) redraws it. [PR #1529](https://github.com/Ameyanagi/ReShiki/pull/1529)
- An ORCA output with the default orbital print (occupied levels and ten virtuals) now pairs its `.molden` companion when the printed levels match, and an output that prints none pairs by geometry with a note. When a companion does not match, the UV-Vis tab says what differed instead of asking for the file. ORCA outputs name range-separated and other common functionals such as CAM-B3LYP, ωB97X-D and LC-ωPBE. [PR #1529](https://github.com/Ameyanagi/ReShiki/pull/1529)
- The UV-Vis tab shows the chosen state's orbital pairs as from → to orbital pictures with weight bars, beside a small level diagram with an arrow per pair. Click a picture to see that orbital large on the 3D model without leaving the tab. Every state is in one list under the plot with its wavelength, energy, f and main pair; weak states are greyed, and the list and the plot choose the same state. [PR #1533](https://github.com/Ameyanagi/ReShiki/pull/1533)
- ORCA outputs with natural transition orbitals show each state's hole → electron pairs with their share of the state, first when no orbital pair reaches 70%. A state's `.sN.molden` file (from `orca_2mkl name.sN.nto name.sN.molden -molden -anyorbs`) next to the output adds their pictures, for open shells too; a file whose NTO weights or spin channels do not match that state's is refused with a note. Light saves keep the pairs and drop their pictures. **Export input file** has an **NTOs for every state** switch for ORCA excited-state jobs. [PR #1533](https://github.com/Ameyanagi/ReShiki/pull/1533)

## Reactions and energy profiles

- Review a proposed transition state and its endpoints before accepting the result. [PR #1656](https://github.com/Ameyanagi/ReShiki/pull/1656) · [PR #1660](https://github.com/Ameyanagi/ReShiki/pull/1660)
- Reaction energies and barriers from the drawn scheme: select a reaction arrow
  and **Predict → Calculations** shows one Reaction (xTB) card with the reaction energy (ΔE, or
  ΔG at 298.15 K) and Find transition state. Atoms are matched from the drawing's
  map or automatically; a review sheet opens only when the match is uncertain. A
  barrier is shown only for a converged saddle with one imaginary frequency whose
  IRC connects reactant and product; otherwise the card says why. Path, Animate
  and Export TS input… (Gaussian, ORCA, GAMESS) follow the result. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Single-structure transition-state searches (app and `reshiki --cli ts`) first
  fold a stretched starting conformer so the atoms of each forming bond are close,
  and report it. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- The "Which bonds change?" sheet draws every hydrogen that moves: a small H chip by the atom it leaves, with a curved arrow to the atom that gets it, on both sides. Mapped deuterium and tritium get D and T chips. A line under the pictures sums them up, for example "H moves: C2 → O3", "H moves: H₂ → C1 + O2" or "D moves: C2 → O3". The equivalent H of a CH₃ or CH₂ group, and the two H of H₂, share one chip and are never asked about. When a chemically different route moves the hydrogens about as little, their chips turn amber and Run waits: click the H chip, then the atom on the other side that gets it. That pins the transfer (green) and re-solves the rest. The same routes are listed as buttons under the pictures, so one click, or Tab and Enter, pins one. A chip that gives several H takes one pin per click, and each pin has its own × button to remove it. A rerun of the reaction keeps its pinned H, a run with pinned H stays current while the drawing still allows its route, and a heavy-atom pin that changes an H pin's partner removes that H pin with a note. Scheme steps open their sheet for the same choice. [PR #1524](https://github.com/Ameyanagi/ReShiki/pull/1524)
- The xTB **Which bonds change?** sheet shows both reaction sides large, with a
  numbered chip on each mapped atom. To fix a wrong automatic map, click a
  reactant atom, then the product atom it becomes. The rest is mapped again
  around that pin, and the bonds formed and broken update at once. Nothing is
  written until **Run**, which applies the map as one Undo step. Correcting a
  map takes 3 clicks instead of 8. [PR #1517](https://github.com/Ameyanagi/ReShiki/pull/1517)
- The sheet opens before the first barrier run of a single reaction. A rerun
  with a map already run from the sheet starts at once, until the file is
  reopened. A map you pinned in full skips it. Scheme steps still
  open it only when the map is uncertain or hydrogens move. [PR #1517](https://github.com/Ameyanagi/ReShiki/pull/1517)
- A single reaction whose map has no bond changes now opens the sheet. Pin a
  pair to set the reaction, as for a degenerate Cope rearrangement, or choose
  **Run energy only** for the reaction energy alone, as for an E/Z isomerization or two
  conformers. A rerun of that map runs the energy again without the sheet. [PR #1517](https://github.com/Ameyanagi/ReShiki/pull/1517)
- Reaction calculations now offer GFN2-xTB and g-xTB. Refine a verified GFN2-xTB
  transition state in g-xTB and compare the barriers and reaction paths on the
  same arrow. Each IRC checks endpoints relaxed with its saddle’s method.
  The CLI accepts `--method gxtb` and `--refine gxtb`, and records the method
  alongside the energies, frequencies and connectivity checks. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Transition-state search handles 2 → 2 reactions such as Cl⁻ + CH₃Br → CH₃Cl + Br⁻. It optimizes each species, then starts from an encounter complex of the two reactants, placed from the atom map, and adds that complex to the drawing as a 3D model in the same Undo step. A later run for the same bonds and level reuses it; a re-run at another level keeps it in the drawing until its own search replaces it. The card and placed profile give the barrier from the separated species at the saddle's level, with the barrier from the encounter complex as a note in the profile's unit. The separated reference is saved with the search, so it survives save and reopen. [#1585](https://github.com/Ameyanagi/ReShiki/issues/1585) · [PR #1628](https://github.com/Ameyanagi/ReShiki/pull/1628)
- `reshiki --cli ts --rsk` runs the same 2 → 2 search. It prints the reaction energy from the separated species and the barrier from the encounter complex, each labelled. When no encounter complex can be placed, as for a bridgehead substitution, it keeps the species energies and saves the drawing. [#1585](https://github.com/Ameyanagi/ReShiki/issues/1585) · [PR #1628](https://github.com/Ameyanagi/ReShiki/pull/1628)
- **Place energy profile** on a reaction result or in ⌘K adds an energy diagram below the scheme and its 3D models. The diagram shows the reaction energy, the verified transition state when available, and its IRC curve when the path connects the drawn endpoints. Compound labels follow the reaction card. [PR #1481](https://github.com/Ameyanagi/ReShiki/pull/1481)
- The diagram follows reruns, g-xTB refinement, and changes to the energy unit. Use **Unlink** to freeze the current figure. The Properties panel can put the 3D models beside their energy levels, in a row above, or hide them. [PR #1481](https://github.com/Ameyanagi/ReShiki/pull/1481)
- Energy profiles save with the drawing and export to PDF, SVG, and PNG. Copying the whole scheme keeps the diagram linked to the pasted reaction, and a diagram copied on its own pastes as an unlinked energy profile. [PR #1481](https://github.com/Ameyanagi/ReShiki/pull/1481)
- Select two or more consecutive reaction arrows and choose **Calculate scheme…**. Each step starts with reaction energy and barrier selected. Free energies at 298 K can be selected separately for the reaction and the barrier. Shared species use one optimized structure. [PR #1488](https://github.com/Ameyanagi/ReShiki/pull/1488)
- The calculation adds a missing small molecule or a second copy of a drawn species when one choice balances the step exactly. The sheet names the addition. If there is no unique match, it explains the imbalance and lets you continue. [PR #1488](https://github.com/Ameyanagi/ReShiki/pull/1488)
- The **Path** tab shows the energy change for each step and for the whole scheme. Retry a failed step individually or cancel and keep finished results. **Place energy profile** adds the linked figure to the drawing. Playback follows each intermediate and transition state. [PR #1488](https://github.com/Ameyanagi/ReShiki/pull/1488)
- Energy profile playback advances one state at a time when Reduce Motion is on in macOS or the browser. [PR #1488](https://github.com/Ameyanagi/ReShiki/pull/1488)
- **Calculate scheme** can find several elementary steps within one drawn arrow. It checks minima from the NEB band and follows unexpected IRC endpoints to search for missing connections. The Path tab shows each verified saddle and unresolved gap. Place the energy profile or an editable copy of the discovered scheme in the drawing. [PR #1492](https://github.com/Ameyanagi/ReShiki/pull/1492)

  ![Two verified saddles flank a newly discovered intermediate in a three-minimum test potential.](images/reaction-paths/discovered-minimum.png)

- xTB reaction profiles use a molecule marked or captioned **Resting state** as the energy zero when it matches the path’s atom inventory on its own or together with unused starting species. Choose **Set as zero** on a plotted state to change the reference. [PR #1523](https://github.com/Ameyanagi/ReShiki/pull/1523)
- Select a catalytic cycle and choose **Calculate (xTB)** to calculate its steps together and view the linked energy profile. [PR #1523](https://github.com/Ameyanagi/ReShiki/pull/1523)

## Reaction paths and animation

- Animate IRC plays in its own 3D box in the Path tab, beside the plots (or under them in a narrow panel). The drawn molecules and their 3D models no longer change while a path plays. Drag the box to turn it, scroll to zoom and double-click to reset; it opens as the drawing's model is turned and styled, and keeps its view per result for the session. Place animation copies the box's view; zoomed in, the placed object keeps its fit, so nothing paints past its frame. [PR #1549](https://github.com/Ameyanagi/ReShiki/pull/1549)
- The box, the frame slider and the readout start at the saddle, and Animate IRC plays from there. Play and the slider stay pinned below the Path tab in the inspector and the bottom dock, however far the plots scroll. [PR #1549](https://github.com/Ameyanagi/ReShiki/pull/1549)
- With the box focused, the arrow keys turn it, + and − zoom, and 0 or Esc resets. Screen readers announce the frame it shows. [PR #1549](https://github.com/Ameyanagi/ReShiki/pull/1549)
- Calculate follows an unexpected IRC end and labels intermediates that match a drawn structure. A rotamer of a drawn endpoint counts as reaching that endpoint. The Path tab and energy profile show verified steps and any gaps. Use Place to add the path to the drawing. [PR #1519](https://github.com/Ameyanagi/ReShiki/pull/1519)
- Calculate scheme reports how many requested barriers were found and why a barrier was skipped. Each single-arrow result shows and places its own path, even when the same drawing has a calculated scheme. [PR #1519](https://github.com/Ameyanagi/ReShiki/pull/1519)
- The Path tab's orbital section has a Canonical | Localized switch. Localized lists the IBO-style xTB orbitals whose atomic population changes by at least 0.1 e, largest first, each with a sparkline of that change along the shared path scrubber; smaller changes stay under Show more. Orbital names use the drawing's atom numbers, as the review and the canvas do; atoms without a unique map number on the drawn reactant, such as implicit hydrogens, show their calculation index marked with #, for example H#7, and a short note explains the mark whenever one is shown. Clicking an orbital, or a canonical line, shows it on the 3D path animation at once when the file keeps its orbital coefficients, with reactant, TS and product pictures. Fractional-occupation and endpoint-check warnings appear in the panel with the scrubber's frame numbers. [PR #1528](https://github.com/Ameyanagi/ReShiki/pull/1528)
- Place curly arrows draws the candidate electron-flow arrows from the orbital tracks on the drawn reactant as ordinary editable arrows, in one undo step. An arrow that forms a new bond ends between the two atoms it joins, such as C1 and C6 in a Claisen rearrangement, and follows both atoms: its head stays at their midpoint and its curve turns with them and keeps any curve edit, such as Flip bend, Straighten, an added node or a dragged handle, and merging the two atoms detaches it in place. Native files with such an arrow need this version or later; exported formats keep the curve and show the usual attachment notice. Arrows are curved for electron pairs and fishhooks for single α or β electrons. The arrows go on the reactant of the path's own reaction step. When the search started from the product, they reach that reactant through the reaction's atom map; without a map, or for a path that does not start at the reactant, nothing is placed and the status says why. An arrow whose atoms are not drawn, such as an implicit hydrogen, is skipped and named in the status. The arrows are inferences from xTB orbitals, not a verified mechanism. [PR #1528](https://github.com/Ameyanagi/ReShiki/pull/1528)
- If computing localized orbitals for an older path fails, the Localized view shows the error next to Compute. [PR #1528](https://github.com/Ameyanagi/ReShiki/pull/1528)
- In the 320 pt inspector, a long result title gets its own line below Dock bottom and Close, so it no longer runs into them. [PR #1528](https://github.com/Ameyanagi/ReShiki/pull/1528)
- xTB paths now track IBO-style localized orbitals and rank them by the largest change in each orbital’s atomic population (e). The calculation uses fourth-power Pipek–Mezey localization on Löwdin populations of the xTB valence basis, the minimal-basis limit of Knizia’s IAO/IBO construction. These populations are specific to xTB and cannot be compared directly with DFT IBO populations. If a third orbital qualifies on the same atom pair, as can occur with a polarized lone pair or a triple bond, the group keeps its original localized orientation for that frame. Light saves keep orbital names, populations and the frames where their character changes. Full saves also keep the localized coefficients. [PR #1528](https://github.com/Ameyanagi/ReShiki/pull/1528)
- xTB reaction paths calculate valence orbital energies and occupations after the barrier becomes available. Levels can be followed by energy or orbital overlap. The analysis identifies possible avoided crossings and ranks orbitals by their energy change and participation at atoms whose bonds change. Full saves include orbital coefficients, and light saves keep the sampled geometries for recomputation. [PR #1526](https://github.com/Ameyanagi/ReShiki/pull/1526)
- Orbital tracks now carry bond or atom character at both endpoints and at the saddle. Near-degenerate orbitals use a continuous subspace basis, and encounters identify both tracks even when a level jumps several ranks between samples. [PR #1526](https://github.com/Ameyanagi/ReShiki/pull/1526)
- The Path tab shows an orbital correlation diagram under the energy profile. It plots every valence level from reactant to product, with solid lines in energy order, dashed lines that follow orbital character, the HOMO–LUMO gap and circled avoided crossings. It follows the frame scrubber. Scroll to zoom, drag to pan, or use Frontier for HOMO−4 to LUMO+4. [PR #1526](https://github.com/Ameyanagi/ReShiki/pull/1526)
- Clicking a line describes its orbital, for example "π C1=C2 → σ C1–C6 · occupied · moves 1.6 eV · 71% on reacting atoms". Pin to compare keeps a second line highlighted. [PR #1526](https://github.com/Ameyanagi/ReShiki/pull/1526)
- Place in drawing adds the diagram as editable lines and text linked to its path. It shows Outdated after the molecule changes. The diagram also exports as SVG or PNG. [PR #1526](https://github.com/Ameyanagi/ReShiki/pull/1526)
- The selected orbital appears on the 3D path animation, using the nearest computed sample with consistent phase, and as small pictures at the reactant, TS and product. Surfaces are built in the background; while the path moves, the animation uses the lighter surface. [PR #1526](https://github.com/Ameyanagi/ReShiki/pull/1526)
- **Orbitals along the path** runs for 2 → 2 reactions such as Cl⁻ + CH₃Br → CH₃Cl + Br⁻. The rigid path starts with the reactants 3.6 Å apart at the forming bond and ends with the products 3.6 Å apart at the breaking bond, and it keeps a mirror plane of the reaction when it finds one, so the orbitals carry symmetry labels. Each new bond must join the two reactants, and each broken bond the two products. The scan is saved on both products, in the same document version as a 2 → 1 scan. [#1585](https://github.com/Ameyanagi/ReShiki/issues/1585) · [PR #1714](https://github.com/Ameyanagi/ReShiki/pull/1714)
- The Path tab's orbital diagram has a third view for a transition-state path,
  **WH**: the Woodward–Hoffmann correlation diagram drawn from the real path.
  Reactant frontier levels on the left join the product levels their orbitals
  become, colored by mirror symmetry, with electrons on the filled ones. It
  states the verdict, symmetry-allowed or forbidden, circles the forbidden
  crossing and switches to one HOMO-to-LUMO promotion with **Light**. Where the
  path loses its symmetry at the saddle it says so and offers **Orbitals along
  the path** instead. Place in drawing, SVG and PNG draw the same diagram. [PR #1559](https://github.com/Ameyanagi/ReShiki/pull/1559)
- The Path tab's canonical orbital diagram has an **Energy | Symmetry** switch
  for a transition-state path. Symmetry colors each orbital by the mirror plane
  of the saddle that exchanges the forming bonds (S blue, A red; four colors for
  two planes), measured at every sampled frame of the path in the background.
  Lines fade to grey where an orbital no longer follows the plane, and a note
  says on how many frames the symmetry holds. A filled orbital that trades
  places with an empty one of another symmetry is circled. A path with no such
  plane, or one the drawing has outdated, keeps Energy and says why. Place in
  drawing, SVG and PNG follow the shown view. [PR #1547](https://github.com/Ameyanagi/ReShiki/pull/1547)
- The reaction review has a second action beside Run: **Orbitals along the
  path**. One click follows a mapped reaction from its reactants to its product
  with GFN2-xTB and opens the Path tab. Its orbital correlation diagram colors
  each orbital by mirror symmetry (S blue, A red; four colors for two mirrors)
  and states the Woodward–Hoffmann verdict, with the forbidden crossing circled
  or the smallest gap marked. A reaction that forms no bond, or is not mapped
  yet, says why it waits. [PR #1538](https://github.com/Ameyanagi/ReShiki/pull/1538)
- **Ground state | Light (HOMO→LUMO)** redraws the occupations and the verdict
  for one qualitative HOMO-to-LUMO promotion. [PR #1538](https://github.com/Ameyanagi/ReShiki/pull/1538)
- An arrow with both this path and a transition-state search opens on the newest
  current one; a switch under the result tabs shows the other. [PR #1538](https://github.com/Ameyanagi/ReShiki/pull/1538)
- Help › Examples opens a [2+2] ethylene dimerization and a [4+2] Diels–Alder
  reaction at their review, one click from the path. The colored diagram and
  its verdict place in the drawing and export as SVG or PNG. [PR #1538](https://github.com/Ameyanagi/ReShiki/pull/1538)
- Added a Woodward–Hoffmann scan engine and mapped ethylene [2+2] and Diels–Alder [4+2] example drawings. The engine takes two reactants, samples 30 geometries, labels canonical orbitals by the mirror planes retained along the approach and reports frontier crossings or the smallest gap. The qualitative HOMO-to-LUMO promotion gives the opposite selection rule in each example. Both configurations consider orbitals with appreciable participation along the forming bonds. Projected product endpoints carry their maximum atomic displacement and a symmetrized label. [PR #1538](https://github.com/Ameyanagi/ReShiki/pull/1538)
- For a forming-distance scan, light saves retain the distance axis, orbital tracks and mirror labels. [PR #1538](https://github.com/Ameyanagi/ReShiki/pull/1538)
- Place a reaction path as its own animation object: **Place path animation** in the Path tab adds it below the drawing, linked to the path. Play and scrub it from the small bar on the object, drag the model to turn it without moving the drawing, and pick its orbital by clicking a line in the orbital diagram. Properties set repeat, speed, turning while playing, style, background and the still frame (TS‡ by default) that print, PDF, SVG, copy and CDXML show. The object keeps its frames in the file, so it plays after any save; it shows Outdated, and stops, after the molecule changes. Orbitals need a save with full results. [PR #1535](https://github.com/Ameyanagi/ReShiki/pull/1535)
- [Export a placed reaction path](images/path-animation-export/dialog.png) or a six-second turn of its transition state as an animated 3D model or GIF. On macOS and Windows systems with an H.264 encoder, video can include the [selected orbital](images/path-animation-export/orbital.png) and a [frame-by-frame energy readout](images/path-animation-export/transition-state.png). The dialog estimates the extra time for orbitals. Transparent GIFs draw orbital lobes opaque to keep them visible. [PR #1539](https://github.com/Ameyanagi/ReShiki/pull/1539)
- Select orbital tracks in the Path tab and export synchronized animations with [labelled panels](images/path-animation-export/multi-mp4.png), or save one numbered file per orbital. Combined MP4 and [GIF](images/path-animation-export/multi-gif.png) panels fit the chosen frame size. Animated GLB places the 3D models side by side. [PR #1550](https://github.com/Ameyanagi/ReShiki/pull/1550)
- Export a placed reaction path as an [H.264 MP4](images/path-animation-export/linux-claisen.png) on Linux when FFmpeg has an H.264 encoder. After installing FFmpeg, reopen the export dialog to use it. [PR #1548](https://github.com/Ameyanagi/ReShiki/pull/1548)

## Chemical files and scripts

- Install the matching Python worker with `pip install "reshiki[xtb]"`. [PR #1487](https://github.com/Ameyanagi/ReShiki/pull/1487)
- File → Open reads Gaussian logs and fchk files, ORCA outputs, Molden files,
  and Gaussian, ORCA and GAMESS inputs: the last geometry of the last job that
  ended normally opens as a 3D model, and the status bar names the job and how
  it ended. Calculated results are read but not shown yet. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Opening an XYZ file with several frames says how many frames it has; the
  first is shown. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Opening a multi-frame XYZ file (a trajectory, an xtb or CREST conformer file) or an SD file of 3D conformers of one molecule asks which frame to open: First, Last, Lowest energy, or any frame picked in the list with its energy and ΔE. "Keep all frames as an ensemble" also keeps up to 32 of the lowest frames with the molecule, shown in the results palette's Conformers tab. XYZ comments that are only a number with at least four decimals (CREST) are read as the frame's energy in hartree, and ReShiki's own conformer exports (XYZ and SDF) reopen with their energies, charge and spin. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- **Export → Calculation input…** (Gaussian / ORCA / GAMESS) offers preset lists for Method (B3LYP-D3(BJ), ωB97X-D, PBE0-D3(BJ), M06-2X, CAM-B3LYP, r2SCAN-3c, B97-3c, HF, MP2, DLPNO-CCSD(T)), Basis (def2, Pople and Dunning sets) and Solvent (SMD or CPCM with 12 common solvents). You can still type anything. Each program gets its own spelling; GAMESS now writes 6-31+G(d,p), 6-311+G(d,p) and the cc-pV*Z sets natively. [PR #1508](https://github.com/Ameyanagi/ReShiki/pull/1508)
- **Heavy-atom basis** lists the eligible elements in the molecule. Gaussian and ORCA can use a separate basis and effective core potential for those elements, with program-specific presets or a typed `Basis / ECP` pair. Templates remember the selection. [PR #1520](https://github.com/Ameyanagi/ReShiki/pull/1520)
- Calculation input offers program-specific templates and groups additional tasks under More tasks. Program changes ask you to choose compatible settings. [PR #1537](https://github.com/Ameyanagi/ReShiki/pull/1537)
- Export standalone frequencies, SCF stability, NMR shieldings, and population analysis inputs. [PR #1537](https://github.com/Ameyanagi/ReShiki/pull/1537)
- Export optimization, frequencies, and a refined electronic energy as one Gaussian or ORCA input. The CLI also accepts the refinement method and basis. [PR #1537](https://github.com/Ameyanagi/ReShiki/pull/1537)
- Transition-state inputs use tight convergence. Gaussian TS and QST inputs keep their search mode when Extra keywords add optimization options. ORCA IRC uses an explicitly supplied Hessian or starts at the selected level of theory. [PR #1537](https://github.com/Ameyanagi/ReShiki/pull/1537)
- Export input file names where the coordinates come from, such as "xTB
  conformer 1 of 4 · GFN2-xTB", lets you pick another conformer or the
  optimized or start geometry, and writes the source into the file's title
  line. A geometry calculated as a triplet keeps its multiplicity. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Switching the input file to GAMESS picks the nearest built-in basis set with
  a note, ORCA and GAMESS inputs get their own default file names, and the
  dialog stays open after Save so several programs take one trip. The command
  line and agent tools use the same defaults. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- `reshiki --cli export-input` writes transition-state path inputs: `--reactant`
  and `--product` for Gaussian QST2/QST3 and ORCA NEB-TS, and `--hessian` reads
  an ORCA `.hess` file (such as the one `reshiki --cli ts` writes) so ORCA OptTS
  inputs start from that Hessian with `InHess Read` and IRC inputs use
  `InitHess read` with `Hess_Filename`. See
  [Agent CLI](agent-cli.md). [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Agents can change atoms, bonds and text in place with `edit: "set"` (one item or up to 200 at once). Object IDs stay the same, and the whole change is one Undo step. [PR #1516](https://github.com/Ameyanagi/ReShiki/pull/1516)
- `calc --task orbitals --cube DIR --esp` writes `density.cube` (bohr^-3) and
  `esp.cube` (hartree/e) on one grid, with the potential calculated directly at
  every node. The JSON line gains `density_cube` and `esp_cube`. See
  [xTB worker](xtb-worker.md). [PR #1704](https://github.com/Ameyanagi/ReShiki/pull/1704)
- `reshiki --cli conformers` runs the app's conformer search (ETKDG starts,
  MMFF94s minimization, clustering and xTB re-ranking) on a SMILES string or
  a drawn molecule and writes the ranked conformers as multi-frame XYZ, with
  an optional JSON report. See [conformers](agent-cli.md#conformers). [#1682](https://github.com/Ameyanagi/ReShiki/issues/1682) · [PR #1686](https://github.com/Ameyanagi/ReShiki/pull/1686)
- `reshiki --cli calc --task orbitals --cube DIR` writes chosen orbitals (`--orbitals HOMO,LUMO+1,7`) as Gaussian cube files, sampled with the app's own orbital surfaces and readable by the app's cube import. [#1580](https://github.com/Ameyanagi/ReShiki/issues/1580) · [PR #1620](https://github.com/Ameyanagi/ReShiki/pull/1620)
- `reshiki --cli path-orbitals --from DIR` computes the orbitals along a `ts` path as the Path tab does, in the path's `--alpb` solvent (gas-phase orbitals on a g-xTB path, whose solvent enters only through the GFN2-xTB correction), and writes its tracks, crossings, S/A labels, Woodward–Hoffmann verdict and localized orbitals as JSON and its figure as SVG. `ts --out-dir` now also writes the `irc-path.json` it reads. [#1580](https://github.com/Ameyanagi/ReShiki/issues/1580) · [PR #1615](https://github.com/Ameyanagi/ReShiki/pull/1615)
- Add `reshiki --cli render-orbital` to draw one molecular orbital as SVG or PNG from a ReShiki calculation result or an XYZ structure. [#1580](https://github.com/Ameyanagi/ReShiki/issues/1580) · [PR #1627](https://github.com/Ameyanagi/ReShiki/pull/1627)
- `reshiki --cli ts --rsk SCHEME.rsk` calculates one reaction arrow and saves the search and its available path orbitals in a ReShiki drawing. Use `-o OUT.rsk` for a new file or `--force` to save in place. See [ts](agent-cli.md#ts). [PR #1681](https://github.com/Ameyanagi/ReShiki/pull/1681)
- `reshiki --cli ts --alpb NAME` runs a transition-state search or g-xTB refinement in implicit solvent, with the same solvents and settings as the app's calculation level. The report records the solvent, and `--refine gxtb --from` keeps it. See [ts](agent-cli.md#ts). [PR #1597](https://github.com/Ameyanagi/ReShiki/pull/1597)
- Transition-state search from the command line: `reshiki --cli ts` takes two
  atom-mapped XYZ endpoints (or one endpoint and the bonds that form and break),
  optimizes them with GFN2-xTB, runs IDPP interpolation, a climbing-image nudged
  elastic band and a P-RFO saddle refinement, checks for exactly one imaginary
  frequency and follows the IRC both ways to confirm the saddle connects reactant
  and product. It writes the TS, endpoints, path, IRC and an ORCA `.hess` file.
  See [Agent CLI](agent-cli.md). [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)

## Drawing and desktop

- Choose the ChemDraw format ReShiki writes in **Settings → Copy & export → ChemDraw files**: CDXML (the default) or CDX, which electronic lab notebooks usually need. The Export tab gains **CDX drawing** and lists the chosen format first, as does **Save as…**. See [Use ReShiki drawings in an ELN](eln.md). [PR #1430](https://github.com/Ameyanagi/ReShiki/pull/1430)
- Export molecular 3D models as rotatable color GLB files for presentations
  or as STL meshes sized in millimeters for 3D printing, using the current
  style, including Wireframe and thermal ellipsoids. Flat GLB models use
  matte colors and fine contours to keep atoms and bonds legible in slides.
  [Export instructions](figure-export.md#export-a-3d-model) and
  [style comparison](images/3d-model-export/style-comparison.png). [PR #1501](https://github.com/Ameyanagi/ReShiki/pull/1501)
- Right-click a selected 3D model or its molecule and choose **Copy as… →
  3D model (GLB)** or **STL** to copy a file. Paste it into a folder
  in the desktop file manager.
  STL uses the longest dimension set in Export. [PR #1503](https://github.com/Ameyanagi/ReShiki/pull/1503)
- The Equipment panel shows pieces as picture cards on two shelves,
  **Glassware** and **Gas line**, with category buttons instead of a menu.
  A piece with several sizes offers one row per option (**Volume**,
  **Joint**, **Outlet**) instead of a long list of combined sizes. See
  [Place lab equipment](graphics.md#place-lab-equipment). [PR #1689](https://github.com/Ameyanagi/ReShiki/pull/1689)
- Save selected objects as SVG, PNG or PDF, including the orbital pictures in a selected MO diagram. [#1590](https://github.com/Ameyanagi/ReShiki/issues/1590) · [PR #1648](https://github.com/Ameyanagi/ReShiki/pull/1648)
- New drawings and built-in styles use a tighter 0.8 pt bond-crossing clearance. Existing files keep their saved value or the original 1.1 pt clearance when no value was stored. [PR #1545](https://github.com/Ameyanagi/ReShiki/pull/1545)
- Give the Assistant one edit mode control in Settings and the composer, show Replace selection in its own Scope row, and keep connection testing available while signed out. Image exercises always wait for Apply and are available from the attachment menu on an open drawing. [PR #1567](https://github.com/Ameyanagi/ReShiki/pull/1567)
- Open Names with the selected structure’s result first, move source details into tooltips, and clarify the editable drawing and molecular weight settings. [PR #1567](https://github.com/Ameyanagi/ReShiki/pull/1567)
- Use bordered “Place” buttons for drawing actions in calculation docks and cube surface controls. Explain result storage in Details and expose the UV–vis chart axes on hover and to screen readers. Keep the storage controls compact so the full UV–vis chart fits at the default window size. [PR #1569](https://github.com/Ameyanagi/ReShiki/pull/1569)
- Use a consistent GLB and transparent background label, ask for the model’s size after choosing STL, and show a PNG resolution note only when the export uses a lower resolution. [PR #1569](https://github.com/Ameyanagi/ReShiki/pull/1569)
- Name calculation results and reaction participants from the drawing, and show only conditions that were left out of a reaction calculation. [PR #1571](https://github.com/Ameyanagi/ReShiki/pull/1571)
- Explain reaction path frames, transition orbitals and NMR reference matches in plain words. Report ¹H shifts to two decimals and ¹³C shifts to one decimal. [PR #1571](https://github.com/Ameyanagi/ReShiki/pull/1571)
- Save As opens the system file picker directly. Choose ReShiki, ChemDraw or MOL in the picker. [PR #1573](https://github.com/Ameyanagi/ReShiki/pull/1573)
- Save prompts keep their actions visible, and the first save of a ChemDraw drawing says when the drawing fits the format. Close Settings with its close button or Esc. [PR #1573](https://github.com/Ameyanagi/ReShiki/pull/1573)
- Name selected drawing objects and show the named drawing style in the footer. [PR #1566](https://github.com/Ameyanagi/ReShiki/pull/1566)
- Show the recorded operation in Undo and Redo, shorten the Open panel title, and simplify shortcut help and drawing palettes. [PR #1566](https://github.com/Ameyanagi/ReShiki/pull/1566)
- See file-open and export results above the status bar. Reveal a finished file or choose a different destination for an export that could not be written. [PR #1577](https://github.com/Ameyanagi/ReShiki/pull/1577)
- Element-symbol errors appear under the field, and chemistry progress names the active operation beside Cancel. [PR #1577](https://github.com/Ameyanagi/ReShiki/pull/1577)
- Reaction energy opens on a Reaction results tab with ΔE, available ΔG, and each species' calculation. A running path shows its current stage and Cancel, and retained energies are marked Previous run. [PR #1578](https://github.com/Ameyanagi/ReShiki/pull/1578)
- Retry an SCF failure with 500 iterations or, for a closed shell, with GFN-FF. Assistant progress stays in the conversation and Stop stays beside the composer. [PR #1578](https://github.com/Ameyanagi/ReShiki/pull/1578)
- Give panel actions consistent button styles and section toggles. Reserve red for final destructive actions, including discarding unsaved work and deleting saved export templates. Repeat an export from the Picture row, retry a failed Codex request in the chat, and open xTB Advanced settings directly. [PR #1565](https://github.com/Ameyanagi/ReShiki/pull/1565)
- If an Assistant request fails while you read earlier messages, Jump to error takes you to the error card. [PR #1565](https://github.com/Ameyanagi/ReShiki/pull/1565)
- Restore all recovered drawings from the canvas notice, review them individually, or dismiss the offer and keep the drafts. The restore confirmation stays visible during edits until dismissed or you switch tabs. The GitHub Open dialog gives signed-out users a compact choice between signing in and pasting a public link, and the sign-in dialog makes it clear how to replace an expired code. [PR #1574](https://github.com/Ameyanagi/ReShiki/pull/1574)
- Whole-molecule and mixed-object selections fold atom and bond controls into one Properties section. Partial bond selections open Bond appearance directly. Long identifiers and elemental analysis wrap in the inspector. NMR puts Plot beside Show labels and makes the method and solvent easier to find. [PR #1572](https://github.com/Ameyanagi/ReShiki/pull/1572)
- A selected figure panel shows its title and appearance before the contents' properties. The collapsed bottom results dock fits its title, tabs, and icon buttons on one line. [PR #1572](https://github.com/Ameyanagi/ReShiki/pull/1572)
- At narrow window widths, Properties and other inspector tabs overlay the drawing so the canvas keeps its width. Bottom calculation results sit below the canvas, leaving the tool rail and docked inspector at full height. Drawing tabs stay readable and the overflow menu shows all open drawings. Text formatting shares the context bar when text is active, and keyboard drawing keeps the next step visible. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- The compact inspector keeps bottom dock controls reachable and pans a newly covered selection into view. Esc clears a marked atom before canceling an xTB calculation. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- Bulk atom-label selections keep their font and size controls. When a click selects a group, the compact inspector reveals the part you clicked. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- The compact inspector waits for a single click near the right edge so a double-click can select the molecule without moving the drawing. A pending reveal leaves the drawing in place while a dialog is open. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- Selecting an arrow, shape, or caption near the right edge reveals the selected point when Properties opens. Double-click a caption to edit it in place. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- Touch presses, touch movement, and drawing switches cancel a pending Properties reveal. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- Placed spectra, orbital diagrams, and energy profiles fit in the drawing area beside compact Properties. [PR #1570](https://github.com/Ameyanagi/ReShiki/pull/1570)
- Bond drags and ring previews respond faster on large drawings, including pages with many captions. During an xTB geometry optimization, the canvas reuses the surrounding artwork as the molecule moves. [PR #1489](https://github.com/Ameyanagi/ReShiki/pull/1489)
- Creating a 3D model can generate and minimize conformers in parallel. Live force-field relaxation takes longer uninterrupted steps while pins and drag targets stay in place. Selecting the active force field keeps the current calculation running. [PR #1489](https://github.com/Ameyanagi/ReShiki/pull/1489)
- On macOS and Linux, geometry optimization can start the next xTB step as soon as the worker returns a gradient. Small xTB jobs also return sooner after the calculation finishes. [PR #1489](https://github.com/Ameyanagi/ReShiki/pull/1489)
- Dragging a placed MO level diagram, energy profile, IR spectrum or a separately moved 3D view is smooth again: the figure's drawing is reused and only shifted while you drag (an xTB MO diagram went from about 125 ms to 0.4 ms per move). [PR #1513](https://github.com/Ameyanagi/ReShiki/pull/1513)

## Guides and citations

- **Copy methods text** credits the model and calculation methods used. The [bibliography](references/xtb.md) includes an optional ReShiki citation.
- "How to cite" now covers the transition-state search on the command line and orbital surfaces, adds AutoNEB, the saddle merit function and the xtb program paper. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- A "How to cite" page for xTB calculations lists what to cite for each method and feature, and the frequencies page explains how the symmetry number treats isotope labels. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- New guide pages for xTB calculations: calculating and reading results, frequencies and IR spectra, conformer search, Gaussian/ORCA/GAMESS files and multi-frame imports, the command line, agent tools and licence. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- Guide pages for molecular orbitals (Orbitals tab, placed orbital figures, orbitals from Molden and fchk files), the transition-state search on the command line with its DFT exports, and a new "xTB from Python" page; opening a quantum-chemistry output now shows its results. The Doi & Koide marching-tetrahedra paper is in the BibTeX file, marked unverified. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)
- [References for xTB features](references/xtb.md) lists the papers behind every
  xTB method and algorithm, with BibTeX and what to cite for each feature. [PR #1476](https://github.com/Ameyanagi/ReShiki/pull/1476)

## Fixes

### Drawing, selection and rendering

- Fix subscript baseline rendering in SVG live-text exports. Previously, subscript text could appear at the same level as normal text when the exported SVG was viewed in browsers that mishandle the legacy `dominant-baseline="text-before-edge"` attribute. The baseline is now positioned explicitly using alphabetic-baseline metrics, which every major browser supports. [PR #1506](https://github.com/Ameyanagi/ReShiki/pull/1506)
- Molecular 3D-to-2D projections use the drawing style’s fixed bond length for 1.54 Å. Show as 2D drawing also chooses a tilt for supported metal clusters. After an xTB optimization, the calculation reports changes in hydride bridging alongside convergence. [PR #1493](https://github.com/Ameyanagi/ReShiki/pull/1493)

  [Previous drawing](images/metal-clusters/diruthenium-baseline.png) · [Updated g-xTB drawing](images/metal-clusters/diruthenium-gxtb.png) · [GFN2-xTB drawing](images/metal-clusters/diruthenium-gfn2.png).

  Native `.rsk` and figure exports retain the examples' appearance. Direct CDXML
  export currently rejects their non-stereochemical front-bond emphasis; the
  topology-only CDXML regression does not cover that appearance.

- xTB can optimize a drawn Cp/Cp* diruthenium tetrahydride directly. Selecting either metal or a ligand selects one calculation target. ReShiki builds the 3D starting geometry from its ring attachments and bridging hydrogens. [PR #1493](https://github.com/Ameyanagi/ReShiki/pull/1493)
- Shift + double-click on an atom, bond or ring of another molecule adds the whole molecule to the selection instead of toggling one atom in and out. A single Shift-click still toggles one item. [#1490](https://github.com/Ameyanagi/ReShiki/issues/1490) · [PR #1509](https://github.com/Ameyanagi/ReShiki/pull/1509)
- Mixed selections show a thin teal outline around each selected group, arrow or graphic. A single object or group uses its transform box. [Mixed before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/selection-outline-before.png) · [Mixed after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/selection-outline-after.png) · [Single before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/single-selection-before.png) · [Single after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/single-selection-after.png) · [IR](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/grouped-ir-selection.png) · [UV-Vis](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/grouped-uv-vis-selection.png) · [Energy profile](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/energy-profile-selection.png) [#1491](https://github.com/Ameyanagi/ReShiki/issues/1491) · [PR #1531](https://github.com/Ameyanagi/ReShiki/pull/1531)
- Click inside a framed IR or UV-Vis spectrum to select the figure. Drag from blank space inside an unselected spectrum to start a selection region. [#1491](https://github.com/Ameyanagi/ReShiki/issues/1491) · [PR #1531](https://github.com/Ameyanagi/ReShiki/pull/1531)
- The offset stroke of a double bond now clears atom labels independently, keeping it legible in rings and chains. [#1505](https://github.com/Ameyanagi/ReShiki/issues/1505) · [PR #1521](https://github.com/Ameyanagi/ReShiki/pull/1521)
- SMILES import and headless conversion now label pseudoasymmetric centres in chains of rings. If CIP ranking reaches its calculation limit, the drawing keeps its stereochemistry and the import reports a warning for omitted labels. [#1512](https://github.com/Ameyanagi/ReShiki/issues/1512) · [PR #1525](https://github.com/Ameyanagi/ReShiki/pull/1525)
- Document which bond styles the MCP apply tool accepts for each bond order and list the choices when it rejects a style. [#1593](https://github.com/Ameyanagi/ReShiki/issues/1593) · [PR #1613](https://github.com/Ameyanagi/ReShiki/pull/1613)
- Closed 3D cages with three bonds at each atom draw bonds on viewer-facing rings in full ink. Automatic double-bond insets stay beside their bond as it foreshortens. Left, Right, and Center settings control placement on rim bonds as well. Far-side bonds use thinner grey strokes with clearance around the full foreground stroke, including its ends. Substituted fullerenes, cages with explicit hydrogen atoms, and cages with aromatic-order bonds keep their usual rendering. [PR #1532](https://github.com/Ameyanagi/ReShiki/pull/1532)

  Saved view · Canvas [before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-canvas-before.png) and [after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-canvas-after.png) · PNG [before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-crossings-before.png) and [after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-crossings-after.png) · SVG [before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-before.svg) and [after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-after.svg)

  Rotated view · Canvas [before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-canvas-rotated-before.png) and [after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-canvas-rotated-after.png) · PNG [before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-crossings-rotated-before.png) and [after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-crossings-rotated-after.png) · SVG [before](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-rotated-before.svg) and [after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-rotated-after.svg)

  [Three Windows C60 views redrawn on the native canvas](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-windows-views-after.png)

  [Left, Right, and Center on a C60 rim bond](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-positions-after.png)

- The top two drawing tools keep their full focus outlines when the drawing selection changes. [PR #1500](https://github.com/Ameyanagi/ReShiki/pull/1500)
- Delete or Backspace can act on a hovered atom or bond. Deleting a picked bond keeps its endpoint atoms. [PR #1500](https://github.com/Ameyanagi/ReShiki/pull/1500)
- Drag from blank space inside a selection box to move an open chain or other selected drawing. [PR #1500](https://github.com/Ameyanagi/ReShiki/pull/1500)
- Select, move and resize the 3D view separately in **Both** mode while it stays linked to its 2D structure and calculation results. [PR #1500](https://github.com/Ameyanagi/ReShiki/pull/1500)
- Leave more space between printed formal charges and attached marks, including the lone pairs on halide ions. Use the standard clearance when a crowded atom has no room for the wider gap. [#1595](https://github.com/Ameyanagi/ReShiki/issues/1595) · [PR #1610](https://github.com/Ameyanagi/ReShiki/pull/1610)
- Name ozone and hydrazoic acid from their charge-separated structures using exact, locally verified retained names. [#1644](https://github.com/Ameyanagi/ReShiki/issues/1644) · [PR #1659](https://github.com/Ameyanagi/ReShiki/pull/1659)
- Keep `name --json` and `name --locants` machine-readable when naming fails. [#1644](https://github.com/Ameyanagi/ReShiki/issues/1644) · [PR #1659](https://github.com/Ameyanagi/ReShiki/pull/1659)
- Bonds in chains and rings now have rounded ends at crossings, in the drawing and exported figures. [#1649](https://github.com/Ameyanagi/ReShiki/issues/1649) · [PR #1669](https://github.com/Ameyanagi/ReShiki/pull/1669)
- Clicking to select a linked MO diagram keeps its orbital thumbnails visible and leaves the drawing unedited. [PR #1515](https://github.com/Ameyanagi/ReShiki/pull/1515)
- Draw a plain partial bond from a reconstructed sketch with one solid rail and one dashed rail. [#1592](https://github.com/Ameyanagi/ReShiki/issues/1592) · [PR #1612](https://github.com/Ameyanagi/ReShiki/pull/1612)
- Thin bonds and atom labels are easier to see when zoomed out on the Windows GPU canvas. [Before and after](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/windows-faint-rendering.png) · [Full window](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/windows-faint-rendering-window.png) [#1494](https://github.com/Ameyanagi/ReShiki/issues/1494) · [PR #1498](https://github.com/Ameyanagi/ReShiki/pull/1498)
- Drag the inspector’s left edge to resize it. xTB results open on the right. Use the labeled dock button in the upper-right corner of the results card to move it between the inspector and the bottom of the window, above the status bar. [Inspector widths](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/xtb-inspector-width.png) · [Bottom dock](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/xtb-window-footer.png) [#1494](https://github.com/Ameyanagi/ReShiki/issues/1494) · [PR #1498](https://github.com/Ameyanagi/ReShiki/pull/1498)
- Dragging arrows, captions, groups, and mixed selections across clear space in a busy drawing reuses the artwork between pointer moves. [PR #1543](https://github.com/Ameyanagi/ReShiki/pull/1543)
- Busy drawings reuse the surrounding artwork when you drag an arrow handle or a callout attached to a molecule, edit a path node, or pull artwork out of a group. [PR #1546](https://github.com/Ameyanagi/ReShiki/pull/1546)
- Dragging a source atom for a molecular orbital diagram or energy profile reuses unchanged plot artwork. Moving content inside a table cell keeps its clip and borders while reusing the rest of the drawing. [PR #1575](https://github.com/Ameyanagi/ReShiki/pull/1575)
- Dragging a member across a spectrum or orbital-correlation diagram, or moving a nearby atom, reuses the rest of the drawing. [PR #1558](https://github.com/Ameyanagi/ReShiki/pull/1558)
- Dragging a molecular orbital diagram or energy profile reuses its thumbnail images. Moving an independent molecule also keeps nearby 3D models and plots in place without redrawing them on every pointer move. [PR #1541](https://github.com/Ameyanagi/ReShiki/pull/1541)
- Moving a free selection reuses its preview and selection outline as the pointer moves through the drawing. [PR #1568](https://github.com/Ameyanagi/ReShiki/pull/1568)
- Reuse GPU geometry when panning an unchanged drawing. Composite antialiased layers within their bounds and [preserve visible artwork when nearby geometry is clipped](images/windows-gpu-rendering/clipped-mesh.png). [PR #1497](https://github.com/Ameyanagi/ReShiki/pull/1497)
- Drawing tools show the standard pointer by default. Turn on **View → Crosshair** for a precision cursor and alignment guides. On Windows its dark arms and white outline stay visible on both paper colors. [See the cursor with Crosshair off and on](images/windows-gpu-rendering/drawing-pointer.png). [PR #1497](https://github.com/Ameyanagi/ReShiki/pull/1497)
- [Dismiss context menus when clicking outside them](images/windows-gpu-rendering/inspector-click.png), including in the inspector and toolbars. [PR #1497](https://github.com/Ameyanagi/ReShiki/pull/1497)

### Reactions and structure calculations

- Small xTB calculations no longer reserve matrix-packing buffers proportional to an entire large CPU cache. The packaged calculation check keeps its 256 MiB memory limit, with calculation settings and results unchanged. [PR #1496](https://github.com/Ameyanagi/ReShiki/pull/1496)
- Calculate reads H₂ and its coefficient from a reaction arrow's conditions when hydrogen is the only missing element. Drawn and added H₂ map to the hydrogen sites in the products. Simple alkene and carbonyl hydrogenations report the reaction energy and explain that the barrier needs the catalyst in the drawing. A failed transition-state search still returns the requested endpoint reaction energy when both endpoint calculations converge. [PR #1518](https://github.com/Ameyanagi/ReShiki/pull/1518)
- xTB calculations on an opened file of several molecules (an ion pair, an encounter complex, or a saddle whose leaving group is not bonded) run on the whole 3D model instead of failing with "The 3D model holds more than this molecule". The charge from the drawing counts every molecule in the model. [#1586](https://github.com/Ameyanagi/ReShiki/issues/1586) · [PR #1621](https://github.com/Ameyanagi/ReShiki/pull/1621)
- Drawing, removing or changing a bond between the atoms of an opened XYZ keeps its 3D model and the file's coordinates instead of removing the model. A wedge or hash drawn on its bonds, or a bond to an atom outside it, still removes it, as before. [#1587](https://github.com/Ameyanagi/ReShiki/issues/1587) · [PR #1622](https://github.com/Ameyanagi/ReShiki/pull/1622)
- A finer transition-state retry adds six path points, up to 24. The reaction review also accepts up to 24 path points. [#1657](https://github.com/Ameyanagi/ReShiki/issues/1657) · [PR #1661](https://github.com/Ameyanagi/ReShiki/pull/1661)
- Placed profiles with only reaction endpoint energies default to a straight dashed connector, matching the reaction-card preview. The connector keeps any custom line pattern. [#1588](https://github.com/Ameyanagi/ReShiki/issues/1588) · [PR #1608](https://github.com/Ameyanagi/ReShiki/pull/1608)
- When a reaction search cannot verify a barrier, calculate the requested
  reaction energy from independently optimized reactants and products. Inspect
  the candidate path and its diagnostics from the reaction result.
  Older saved searches with unverified barriers open without ΔE. Recalculate
  to get the independently optimized reaction energy. [PR #1609](https://github.com/Ameyanagi/ReShiki/pull/1609)
- Placed energy profiles and xTB Scheme charts use a dotted connector when an IRC end differs from a separately optimized reactant or product. Placed profiles label the IRC end where space allows. SVG and PNG keep the dots. ChemDraw exports use dashes for those joins. [PR #1623](https://github.com/Ameyanagi/ReShiki/pull/1623)
- Automatic atom mapping recognises concerted reactions. A drawn Claisen, Cope, ene, Diels–Alder or aromatic, aza- or thia-Claisen now maps as the [3,3]/six-centre rearrangement instead of a forbidden [1,3] shift, so the xTB transition-state search starts from the right reaction (the drawn Claisen gave a 72.9 kcal/mol barrier before). When the mapper can't decide, the review sheet asks. [PR #1514](https://github.com/Ameyanagi/ReShiki/pull/1514)
- Stop a transition-state search before interpolation when endpoint relaxation makes the reactant and product the same structure. [#1645](https://github.com/Ameyanagi/ReShiki/issues/1645) · [PR #1653](https://github.com/Ameyanagi/ReShiki/pull/1653)
- Reaction and scheme review warn when a bracketed transition-state drawing is
  used as a reactant or product. Continue uses the usual calculation checks. [PR #1611](https://github.com/Ameyanagi/ReShiki/pull/1611)
- Stop before saddle refinement when a converged reaction path's highest interior image is lower than an adjacent endpoint. Submerged barriers can still be refined. ([Refs #1647](https://github.com/Ameyanagi/ReShiki/issues/1647)) [PR #1654](https://github.com/Ameyanagi/ReShiki/pull/1654)
- Transition-state searches reject unphysical refinement geometries before frequency analysis and report the failure before SCF retry details. Usable unverified saddles write `candidate.xyz` and `candidate.hess`, with `candidate-irc.xyz` when branches are available. The `ts.xyz`, `ts.hess`, and `irc.xyz` filenames are reserved for verified results, and unverified reports set `energies.ts` and `structures.ts` to null. [#1647](https://github.com/Ameyanagi/ReShiki/issues/1647) · [PR #1666](https://github.com/Ameyanagi/ReShiki/pull/1666)
- Withhold numeric barriers on failed transition-state searches. When a converged band fails saddle refinement, the CLI suggests a finer band if the image count can still increase. [#1646](https://github.com/Ameyanagi/ReShiki/issues/1646) · [PR #1658](https://github.com/Ameyanagi/ReShiki/pull/1658)
- Saved drawings now require a ReShiki version that can preserve independent reaction endpoint results, placed IR spectra and orbital path diagrams, and 3D frame settings. [PR #1635](https://github.com/Ameyanagi/ReShiki/pull/1635)
- Reactions imported with atom-map numbers from RXN, mapped SMILES, or ChemDraw now save in a format that older releases refuse to open, protecting the imported map pins. [PR #1635](https://github.com/Ameyanagi/ReShiki/pull/1635)
- When a 3D model can't be built, the message now names the atom and its element, for example "Can't build a starting 3D structure for Ce (cerium)", rings that atom on the canvas, and offers **Open a 3D file…** in Properties → Structure. Approximate models no longer end with an internal "(strict: …)" element list. [PR #1477](https://github.com/Ameyanagi/ReShiki/pull/1477)
- Radicals now get a 3D model built from their closed-shell parent (propane for a propyl radical) with MMFF94s, and the added hydrogens are left out of the model, instead of an approximate UFF model. [PR #1477](https://github.com/Ameyanagi/ReShiki/pull/1477)
- 3D models and force-field optimization no longer give up on two kinds of large nano-material fragment: highly symmetric ones, such as the graphene flake C96H24, which now generates in about 2 seconds instead of timing out, and large flexible ones, such as a 150-atom dendrimer, whose usual starting geometry always failed and which now start from random coordinates. [PR #1432](https://github.com/Ameyanagi/ReShiki/pull/1432)
- 3D models now build molecules MMFF94s cannot type, such as O₂, ozone and CO, with UFF instead of stopping, and say so in the status bar. [PR #1451](https://github.com/Ameyanagi/ReShiki/pull/1451)
- The 3D model view now shows radicals and six-coordinate compounds of elements such as uranium and cerium as approximate UFF models with a note, where it used to refuse them. UF₆ now comes out octahedral; before, two fluorines collapsed to 1.19 Å apart. Shapes UFF gets wrong (3- and 4-coordinate lanthanides and actinides such as CeF₃ or ThCl₄, and noble-gas compounds such as XeF₂) are refused with an explanation. [PR #1451](https://github.com/Ameyanagi/ReShiki/pull/1451)
- Transition-state searches retry failed SCFs at the selected xTB method. The `ts` CLI accepts SCF overrides and saves the available endpoints, NEB band and diagnostics if a search fails. [#1581](https://github.com/Ameyanagi/ReShiki/issues/1581) · [PR #1607](https://github.com/Ameyanagi/ReShiki/pull/1607)

### Orbitals and results

- Dragging a linked molecular orbital diagram into nearby artwork reuses the diagram's layout. [#1697](https://github.com/Ameyanagi/ReShiki/issues/1697) · [PR #1698](https://github.com/Ameyanagi/ReShiki/pull/1698)
- Placed MO diagrams draw orbital levels at their energies on the eV axis. Crowded levels stay distinct, and leader lines connect displaced labels to their levels. Reopened drawings, recovered drafts, and imported templates keep their original MO label sizes. [#1596](https://github.com/Ameyanagi/ReShiki/issues/1596) · [PR #1602](https://github.com/Ameyanagi/ReShiki/pull/1602)
- The Vibrations dock keeps its amplitude and speed sliders usable in narrower windows and beside docked Properties: the mode's box moves under the chart, and the spectrum controls under the playback controls, when the row has no room for them. [PR #1631](https://github.com/Ameyanagi/ReShiki/pull/1631)
- Placed molecular orbital diagrams keep their thumbnails and connectors visible when switching canvas themes or moving a diagram, including in exported figures. [#1542](https://github.com/Ameyanagi/ReShiki/issues/1542) · [PR #1544](https://github.com/Ameyanagi/ReShiki/pull/1544)
- Show the orbital for the current forming distance in placed Woodward–Hoffmann path animations and their GIF exports. [#1632](https://github.com/Ameyanagi/ReShiki/issues/1632) · [PR #1637](https://github.com/Ameyanagi/ReShiki/pull/1637)
- Restore a usable inspector width after widening a narrow window. [PR #1618](https://github.com/Ameyanagi/ReShiki/pull/1618)
- Show the newest path’s reaction energy when reopening results after a path search. [PR #1618](https://github.com/Ameyanagi/ReShiki/pull/1618)
- Clear the NMR status when switching to xTB. Assistant and Chemical names show their own page location, and the inspector divider leaves more room for the drawing. [PR #1564](https://github.com/Ameyanagi/ReShiki/pull/1564)
- Show Thermochemistry only when the result includes it. [PR #1564](https://github.com/Ameyanagi/ReShiki/pull/1564)
- Save large results directly when they cannot be made smaller. When they can, show both sizes and what the smaller results keep. [PR #1564](https://github.com/Ameyanagi/ReShiki/pull/1564)
- The ESP surface button appears directly under the xTB Summary tabs in the right inspector and bottom dock, with progress and Cancel beside it. [PR #1703](https://github.com/Ameyanagi/ReShiki/pull/1703)

### Files, controls and documentation

- CDX and CDXML files now mark each reaction the way ChemDraw does, so electronic lab notebooks, ChemDraw, RDKit and Indigo read them as reactions. Every arrow with a reaction gets a step that lists its reactants, products, plus signs, reagents and conditions, and atom maps. Reactions without roles set by hand use the roles Preview reaction shows. [PR #1430](https://github.com/Ameyanagi/ReShiki/pull/1430)
- Opening a CDX or CDXML file keeps its reaction steps as reaction roles, so a ChemDraw file saved again from ReShiki keeps its reactions. [PR #1430](https://github.com/Ameyanagi/ReShiki/pull/1430)
- The live-attach consent banner stays readable with any combination of light or dark interface and canvas themes. [PR #1555](https://github.com/Ameyanagi/ReShiki/pull/1555)
- Explain how to export QST2, QST3 and NEB-TS inputs from the reaction card after a transition-state search in the app. [#1591](https://github.com/Ameyanagi/ReShiki/issues/1591) · [PR #1614](https://github.com/Ameyanagi/ReShiki/pull/1614)
- On macOS, replacing a suggested filename in Save As or an export can include the format suffix without duplicating it. [#1589](https://github.com/Ameyanagi/ReShiki/issues/1589) · [PR #1626](https://github.com/Ameyanagi/ReShiki/pull/1626)
- Report reaction steps, species and balance checks from drawn schemes in MCP and CLI inspection. [#1601](https://github.com/Ameyanagi/ReShiki/issues/1601) · [PR #1639](https://github.com/Ameyanagi/ReShiki/pull/1639)
- Preserve ORCA blocks and keep simple Extra keywords visible to ORCA even after a block, global setting, or comment. [PR #1534](https://github.com/Ameyanagi/ReShiki/pull/1534)
- Status messages and hints show the shortcuts for your keyboard, such as Ctrl+Z on Windows and Linux or ⌘Z on macOS. The web editor follows the browser’s platform. [PR #1540](https://github.com/Ameyanagi/ReShiki/pull/1540)
- Keep other recovery notices visible when closing the confirmation for drawings that were restored. Return keyboard focus to the drawing when closing a recovery notice. [PR #1616](https://github.com/Ameyanagi/ReShiki/pull/1616)
- The Transform panel shows Tilt X and Tilt Y below More, with Apply at the bottom of the expanded controls. [#1650](https://github.com/Ameyanagi/ReShiki/issues/1650) · [PR #1668](https://github.com/Ameyanagi/ReShiki/pull/1668)
- Pasted text structures follow the drawing’s ink color on light and dark paper. [PR #1562](https://github.com/Ameyanagi/ReShiki/pull/1562)
- The arrow palette fits in short windows and groups reaction and electron-flow presets. Use Properties to change line and body styles. [PR #1562](https://github.com/Ameyanagi/ReShiki/pull/1562)
- Resize the desktop window down to 1024 × 640 on macOS and Linux. [PR #1562](https://github.com/Ameyanagi/ReShiki/pull/1562)
- Keep the input export buttons visible while the form scrolls. Switching to GAMESS substitutes a built-in basis when needed and shows the change under Basis. [PR #1563](https://github.com/Ameyanagi/ReShiki/pull/1563)
- Find settings with plural searches such as “units” and clear the search with one click. [PR #1563](https://github.com/Ameyanagi/ReShiki/pull/1563)
- Switching away from GAMESS restores the input basis chosen before the automatic replacement. Editing the basis in GAMESS keeps your new choice. [PR #1584](https://github.com/Ameyanagi/ReShiki/pull/1584)
- Improve light and dark contrast across controls, tabs, Settings and calculation plots, and make the naming controls easier to find in Properties. [PR #1560](https://github.com/Ameyanagi/ReShiki/pull/1560)

## Known limits

- A search can find a candidate without confirming that it connects the intended reactants and products. Inspect the imaginary mode and both endpoints before reporting a barrier.
- ML potentials require separate weights. Check that the model covers your elements and charge and spin states.
- Equipment and equipment libraries remain preview features.

## Build and verification

See the [release validation record](changes/release-0.18.0-validation.md) for build settings, checks and developer changes.
