---
section: Changes
issues: []
---

- A TD-DFT result from Gaussian or ORCA shows a **UV-Vis** tab: the ε curve on the left axis and oscillator-strength sticks on the right, in nm or eV, with Gaussian or Lorentzian bands of adjustable width. Point at a stick for its state, click it for its orbital pairs. **Copy** puts the plot and its table on the clipboard; export SVG, PNG, PDF or CSV, or place the plot in the drawing, where it shows **Outdated** after a new calculation of the same molecule and **Update** (or **Update from file…** for a rerun's output) redraws it. Drawings with a placed UV-Vis plot save as format version 47.
- An ORCA output with the default orbital print (occupied levels and ten virtuals) now pairs its `.molden` companion when the printed levels match, and an output that prints none pairs by geometry with a note. When a companion does not match, the UV-Vis tab says what differed instead of asking for the file. ORCA outputs name range-separated and other common functionals such as CAM-B3LYP, ωB97X-D and LC-ωPBE.
