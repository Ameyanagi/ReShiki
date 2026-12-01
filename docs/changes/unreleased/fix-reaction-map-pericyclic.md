---
section: Fixes
issues: []
---

- Automatic atom mapping recognises concerted reactions. A drawn Claisen, Cope, ene, Diels–Alder or aromatic, aza- or thia-Claisen now maps as the [3,3]/six-centre rearrangement instead of a forbidden [1,3] shift, so the xTB transition-state search starts from the right reaction (the drawn Claisen gave a 72.9 kcal/mol barrier before). When the mapper can't decide, the review sheet asks.
