---
section: Fixes
issues: [1647]
---

- Transition-state searches reject unphysical refinement geometries before frequency analysis. Unverified structures are labeled as candidates, and failure messages give the cause before SCF retry details.
