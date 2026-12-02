---
section: Changes
issues: []
---

- xTB paths now track IBO-style localized orbitals and rank them by the largest change in each orbital’s atomic population (e). The calculation uses fourth-power Pipek–Mezey localization on Löwdin populations of the xTB valence basis, the minimal-basis limit of Knizia’s IAO/IBO construction. These populations are specific to xTB and cannot be compared directly with DFT IBO populations. If a third orbital qualifies on the same atom pair, as can occur with a polarized lone pair or a triple bond, the group keeps its original localized orientation for that frame. Light saves keep orbital names, populations and the frames where their character changes. Full saves also keep the localized coefficients.
