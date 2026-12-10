---
section: Fixes
issues: [1587]
---

- Drawing, removing or changing a bond between the atoms of an opened XYZ keeps its 3D model and the file's coordinates instead of removing the model. A wedge or hash drawn on its bonds, or a bond to an atom outside it, still removes it, as before.
