---
section: Changes
issues: [1580]
---

- `reshiki --cli path-orbitals --from DIR` computes the orbitals along a `ts` path as the Path tab does, in the path's `--alpb` solvent (gas-phase g-xTB orbitals after `--refine gxtb`, whose solvent enters only through the GFN2-xTB correction), and writes its tracks, crossings, S/A labels, Woodward–Hoffmann verdict and localized orbitals as JSON and its figure as SVG. `ts --out-dir` now also writes the `irc-path.json` it reads.
