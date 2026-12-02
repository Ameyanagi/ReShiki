---
section: Changes
issues: []
---

- The Path tab's orbital section has a Canonical | Localized switch. Localized lists the IBO-style xTB orbitals whose atomic population changes by at least 0.1 e, largest first, each with a sparkline of that change along the shared path scrubber; smaller changes stay under Show more. Orbital names use the drawing's atom numbers, as the review and the canvas do; atoms without a unique map number on the drawn reactant, such as implicit hydrogens, show their calculation index marked with #, for example H#7, and a short note explains the mark whenever one is shown. Clicking an orbital, or a canonical line, shows it on the 3D path animation at once when the file keeps its orbital coefficients, with reactant, TS and product pictures. Fractional-occupation and endpoint-check warnings appear in the panel with the scrubber's frame numbers.
- Place curly arrows draws the candidate electron-flow arrows from the orbital tracks on the drawn reactant as ordinary editable arrows, in one undo step: curved arrows for electron pairs and fishhooks for single α or β electrons. The arrows go on the reactant of the path's own reaction step. When the search started from the product, they reach that reactant through the reaction's atom map; without a map, or for a path that does not start at the reactant, nothing is placed and the status says why. An arrow whose atoms are not drawn, such as an implicit hydrogen, is skipped and named in the status. The arrows are inferences from xTB orbitals, not a verified mechanism.
- If computing localized orbitals for an older path fails, the Localized view shows the error next to Compute.
- In the 320 pt inspector, a long result title gets its own line below Dock bottom and Close, so it no longer runs into them.
