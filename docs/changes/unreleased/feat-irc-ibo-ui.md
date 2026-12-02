---
section: Changes
issues: []
---

- The Path tab's orbital section has a Canonical | Localized switch. Localized lists the IBO-style xTB orbitals whose atomic population changes by at least 0.1 e, largest first, each with a sparkline of that change along the shared path scrubber; smaller changes stay under Show more. Clicking an orbital shows it on the 3D path animation with reactant, TS and product pictures. Fractional-occupation and endpoint-check warnings appear in the panel with the scrubber's frame numbers.
- Place curly arrows draws the candidate electron-flow arrows from the orbital tracks on the reactant as ordinary editable curly arrows, in one undo step. An arrow whose atoms are not drawn, such as an implicit hydrogen, is skipped and named in the status. The arrows are inferences from xTB orbitals, not a verified mechanism.
