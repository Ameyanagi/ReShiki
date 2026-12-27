---
section: Fixes
issues: []
---

- SMILES import and Automatic cleanup keep the chelate rings of Fe(acac)₃
  evenly spaced, with all six methyl groups pointing outwards. Cobalt complexes
  have more room for donor labels.

  | Complex                          | Before                                                                      | Now                                                                                            |
  | -------------------------------- | --------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
  | Fe(acac)₃                        | ![Chelate bonds overlap at Fe](images/coordination-layout/acac3-before.png) | ![Three matching rings with outward methyl groups](images/coordination-layout/acac3-after.png) |
  | Tris(ethylenediamine)cobalt(III) | [Overlapping chelates](images/coordination-layout/en3-before.png)           | [Three distinct rings](images/coordination-layout/en3-after.png)                               |
  | Hexaamminecobalt(III)            | [Crowded labels](images/coordination-layout/ammine-before.png)              | [Separated labels](images/coordination-layout/ammine-after.png)                                |
  | Ferrocene                        | [Ten separate arrows](images/coordination-layout/ferrocene-before.png)      | [Two centre lines](images/coordination-layout/ferrocene-after.png)                             |

- SMILES import hides balanced metal and donor charge labels in ferrocene
  and Fe(acac)₃. **Show charge labels** restores them. The formal charges
  and direction of donation stay in the drawing.
- New dative bonds use a solid line by default. Choose **Settings → Drawing →
  Dative bonds → Arrow** for arrows. **Apply to drawing** updates the current
  drawing in one undoable edit. Compare Fe(acac)₃ in the
  [earlier preview](images/coordination-layout/acac3-draft.png) and the
  [current arrow style](images/coordination-layout/acac3-arrows.png).
- Ferrocene shows [one solid line from Fe to the centroid of each ring](images/coordination-layout/cp-shown-erase.png).
  Both rings stay attached and the charge labels are hidden. You can
  [dash one line](images/coordination-layout/cp-shown-dash.png) or change its color.
  Each line represents five carbon-to-metal contacts.
