---
section: Fixes
issues: [1848, 1850, 1854, 1855, 1856, 1857, 1858]
credit: [@czsy4096]
---

- [SMILES import and Automatic cleanup](bond-tools.md) leave more space for
  bonds around metal labels and spread bulky ligands in catalysts such as
  Pd(PPh₃)₄ and the Grubbs complexes. Disconnected fragments stay separate.
- Substituted Cp rings, coordinated C=C bonds, allyl anions and arenes can show
  one line to each centroid while keeping the individual donor bonds. Titanocene
  dichloride hides its balanced charges by default.
- Bridged Cp* dimers, metal carbonyl clusters and iron–sulfur cubanes use
  the contacts in the SMILES to place their ligands. Both terminal and
  bridging CO ligands show the C and O labels.
- Native drawings and stereochemical SMILES keep complete numbered square-planar,
  trigonal-bipyramidal and octahedral configurations. ReShiki warns when
  CDXML or CDX omits an assignment and stops MOL, RXN or InChI export if
  it would lose the configuration.
- Save, rename and delete [custom drawing styles](drawing-styles.md#save-your-own-styles).
  Saved styles appear alongside the built-in presets in the sidebar, status
  bar, command palette and default style settings.
- **F8** switches [keyboard drawing](contextual-shortcuts.md) for every tab
  in the window. Choose the startup default in **Settings → Drawing**.
  **Escape** clears the selection when returning to **Select/Move**.
- [3D Studio](crystal-structures.md) remembers the Compute method in
  `.rsk3d` files. Changing just the method marks the document as edited.
- When an [Auto-map](reactions.md) proposal arrives, **Return** activates
  **Apply maps** if you stayed in the review workflow.
- The [Assistant](assistant.md) exposes its prompt, draft summary, warnings,
  **Insert** and **Discard** to assistive technology.
- The [CLI guide](agent-cli.md#input) explains when exported pictures include
  an editable drawing and how to omit it with `--no-editable-drawing`.
