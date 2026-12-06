---
section: Fixes
issues: [1586]
---

- xTB calculations on an opened file of several molecules (an ion pair, an encounter complex, or a saddle whose leaving group is not bonded) run on the whole 3D model instead of failing with "The 3D model holds more than this molecule". The charge from the drawing counts every molecule in the model.
