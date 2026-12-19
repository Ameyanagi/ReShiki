---
section: Fixes
issues: []
---

- When you [resize a single bond](selection-transforms.md) from its free end, the opposite end stays fixed in depth as well as on the page. A tilted aromatic ring at that end keeps its inner ellipse. [Before and after](changes/tilted-ring-bond-resize.md)
- [Shift-drag with Select or Lasso](selection-and-groups.md) toggles each enclosed item. Shift-double-click a molecule to remove it if fully selected or complete a partial selection. Option/Alt-drag still only removes items.

  [Starting selection](images/desktop-followups/selection-initial.png) · [Previous Shift-drag](images/desktop-followups/selection-add.png) · [Shift-drag now](images/desktop-followups/selection-toggle.png) · [Shift-double-click the left molecule](images/desktop-followups/selection-remove.png)

- [3D generation](3d-keyboard-drawing.md#show-a-molecule-as-a-3d-model) can now use UFF for more structures when MMFF lacks parameters, including [alternating boron–nitrogen rings](images/desktop-followups/boron-uff.png). The model notes identify approximations.
- Set **Settings → Calculations → [3D model method](images/desktop-followups/model-method.png)** to choose how [Show as → 3D model or 2D and 3D](3d-keyboard-drawing.md#show-a-molecule-as-a-3d-model) builds new models. Existing models and separate calculations keep their settings.
