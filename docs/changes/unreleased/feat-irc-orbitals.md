---
section: Changes
issues: []
---

- xTB reaction paths calculate valence orbital energies and occupations after the barrier becomes available. Levels can be followed by energy or orbital overlap. The analysis identifies possible avoided crossings and ranks orbitals by their energy change and participation at atoms whose bonds change. Full saves include orbital coefficients, and light saves keep the sampled geometries for recomputation.
- Orbital tracks now carry bond or atom character at both endpoints and at the saddle. Near-degenerate orbitals use a continuous subspace basis, and encounters identify both tracks even when a level jumps several ranks between samples.
- The Path tab shows an orbital correlation diagram under the energy profile. It plots every valence level from reactant to product, with solid lines in energy order, dashed lines that follow orbital character, the HOMO–LUMO gap and circled avoided crossings. It follows the frame scrubber. Scroll to zoom, drag to pan, or use Frontier for HOMO−4 to LUMO+4.
- Clicking a line describes its orbital, for example "π C1=C2 → σ C1–C6 · occupied · moves 1.6 eV · 71% on reacting atoms". Pin to compare keeps a second line highlighted.
- Place in drawing adds the diagram as editable lines and text linked to its path. It shows Outdated after the molecule changes. The diagram also exports as SVG or PNG.
- The selected orbital appears on the 3D path animation, using the nearest computed sample with consistent phase, and as small pictures at the reactant, TS and product. Surfaces are built in the background; while the path moves, the animation uses the lighter surface.
