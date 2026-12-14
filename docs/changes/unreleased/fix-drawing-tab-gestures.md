---
section: Fixes
issues: []
---

- Switching tabs while drawing a bond or moving a selection now cancels the unfinished gesture. Releasing the mouse in another drawing leaves that drawing and its Undo history unchanged. When a history shortcut and a tab switch arrive together, Undo and Redo follow the order you pressed the keys in. Undo also cancels a bond in progress, and opening a file ends an active eraser stroke.

  ![Toluene stays intact when you release a bond started in another drawing](images/drawing-tab-gestures/after.png)

  [Start a bond in the ethanol tab](images/drawing-tab-gestures/start.png) · [Before the fix, the bond landed in the toluene tab](images/drawing-tab-gestures/before.png)
