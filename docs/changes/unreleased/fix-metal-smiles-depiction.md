---
section: Fixes
issues: [1848, 1850, 1854, 1855, 1856, 1857, 1858]
credit: [@czsy4096]
---

- Save [custom drawing styles](drawing-styles.md#save-your-own-styles)
  as [reusable presets](images/metal-smiles-depiction/saved-styles.png).
  You can rename or delete them in the style editor.
- **F8** turns [keyboard drawing](contextual-shortcuts.md)
  [on](images/metal-smiles-depiction/keyboard-on.png) or
  [off](images/metal-smiles-depiction/keyboard-off.png) for every tab in
  the window. Choose the startup default in **Settings → Drawing**.
- With [objects selected](images/metal-smiles-depiction/selection.png),
  **Esc** [clears the selection](images/metal-smiles-depiction/cleared.png)
  and returns to **Select/Move**.
- [SMILES import and Automatic cleanup](bond-tools.md) leave more space for
  bonds around metal labels and spread bulky ligands in catalysts such as
  Pd(PPh₃)₄ and the Grubbs complexes. Disconnected fragments stay separate.
  Try the [example SMILES](images/metal-smiles-depiction/inputs.tsv) or
  compare the drawings below.

  | Example            | Before                                                                                    | Now                                                                                             |
  | ------------------ | ----------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
  | Pd(PPh₃)₄          | [Overlapping phenyl rings](images/metal-smiles-depiction/palladium-phosphines-before.png) | [Four separate phosphine ligands](images/metal-smiles-depiction/palladium-phosphines-after.png) |
  | Grubbs II          | [Crowded ruthenium center](images/metal-smiles-depiction/grubbs-ii-before.png)            | [Both Ru–Cl bonds visible](images/metal-smiles-depiction/grubbs-ii-after.png)                   |
  | Sc crown ether     | [Chlorides overlapping Sc](images/metal-smiles-depiction/scandium-crown-before.png)       | [Chlorides above and below Sc](images/metal-smiles-depiction/scandium-crown-after.png)          |
  | Cd macrocycle      | [Crowded donor labels](images/metal-smiles-depiction/cadmium-macrocycle-before.png)       | [Separate N and S contacts](images/metal-smiles-depiction/cadmium-macrocycle-after.png)         |
  | Disodium succinate | [Touching charge labels](images/metal-smiles-depiction/disodium-succinate-before.png)     | [Two distinct sodium ions](images/metal-smiles-depiction/disodium-succinate-after.png)          |

- Substituted Cp rings, coordinated C=C bonds, allyl anions and arenes can show
  one line to each centroid while keeping the individual donor bonds.
  Compare the allylpalladium dimer [before](images/metal-smiles-depiction/allylpalladium-before.png)
  and [with centroid lines](images/metal-smiles-depiction/allylpalladium-after.png).
  Titanocene dichloride [previously showed balanced charges](images/metal-smiles-depiction/titanocene-before.png)
  and now [hides them by default](images/metal-smiles-depiction/titanocene-after.png).
  **Show charge labels** restores them.
- Bridged Cp* dimers, metal carbonyl clusters and iron–sulfur cubanes use
  the contacts in the SMILES to place their ligands. Both terminal and
  bridging CO ligands show the C and O labels.

  | Example      | Before                                                                                        | Now                                                                                                 |
  | ------------ | --------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
  | Cp*₂Ru₂H₄    | [Overlapping rings and hydrides](images/metal-smiles-depiction/ruthenium-hydrides-before.png) | [Four visible hydride bridges](images/metal-smiles-depiction/ruthenium-hydrides-after.png)          |
  | Co₂(CO)₈     | [Unlabeled carbon atoms](images/metal-smiles-depiction/cobalt-carbonyl-before.png)            | [Two bridging and six terminal CO ligands](images/metal-smiles-depiction/cobalt-carbonyl-after.png) |
  | Fe₄S₄ cubane | [Charges overlapping bonds](images/metal-smiles-depiction/iron-sulfur-before.png)             | [Separated iron and sulfur labels](images/metal-smiles-depiction/iron-sulfur-after.png)             |

- ReShiki `.rsk` files and stereochemical SMILES keep complete numbered square-planar,
  trigonal-bipyramidal and octahedral configurations. In the cis palladium example,
  the chlorides were [opposite each other](images/metal-smiles-depiction/cis-palladium-before.png)
  and now appear [side by side](images/metal-smiles-depiction/cis-palladium-after.png).
  ReShiki warns when CDXML or CDX omits an assignment and stops MOL, RXN
  or InChI export if it would lose the configuration.
- [3D Studio](crystal-structures.md) [remembers the Compute method](images/metal-smiles-depiction/xtb-method.png)
  in `.rsk3d` files. Changing just the method marks the document as edited.
- If you stay in the [Auto-map](reactions.md) panel as suggestions arrive,
  [**Apply maps** takes focus](images/metal-smiles-depiction/auto-map.png).
  Press **Enter** or **Return** to [apply the suggested maps](images/metal-smiles-depiction/mapped.png).
- The [Assistant](assistant.md) exposes its prompt, draft summary, warnings,
  **Insert** and **Discard** to assistive technology.
- The [CLI guide](agent-cli.md#input) explains when exported pictures include
  an editable drawing and how to omit it with `--no-editable-drawing`.
