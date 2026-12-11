---
section: Changes
issues: []
---

- Orbitals tab: place any number of orbitals, canonical or localized, as captioned panels under the molecule. A list row's tick box shows whether that orbital is on the canvas: ticking adds it as a panel and clearing removes it, each one Undo step, and **Place HOMO + LUMO** adds the frontier pair without replacing earlier panels. A new panel scrolls into view at the current zoom. When a reopened xTB result no longer holds an orbital's coefficients, its tick, **Place HOMO + LUMO** and **Place MO diagram** (also under **Add**) recompute them first: the tick shows at once, the status line says the orbitals are computing, and the placement follows as one Undo step; clearing the tick before then cancels it. The highlight of the previewed row includes its tick box. Panels wrap four to a row, save and reopen with their coefficient rows, and a selected model's Properties can remove one, clear them, or **Open in Orbitals**.
- Choosing a level or localized orbital only previews it: an orbital pinned on the model stays until **Replace on model** or **Remove**. **Pin to model** replaces the former Place orbital and sits under **Appearance**.
- Summary shows Energy, Gap and Dipole first, then **Surfaces** with **Place ESP surface**; once placed, its isovalue, range, smooth color bar and **Place as panel** fold under **ESP controls**.
- Vibrations keeps the IR spectrum's commands right under the plot, above the 3D box, and the plot marks the playing mode with an accent line and its wavenumber. The inspector's Path tab offers **Place energy profile** under its header.
- Placing an MO diagram, spectrum or energy profile from the inspector's results shows **← Back to calculation results** atop its Properties, returning to the result tab it came from.
