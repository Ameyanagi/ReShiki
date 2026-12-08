---
section: Fixes
issues: [1647]
---

- Transition-state searches reject unphysical refinement geometries before frequency analysis and report the failure before SCF retry details. Usable unverified saddles write `candidate.xyz` and `candidate.hess`, with `candidate-irc.xyz` when branches are available. The `ts.xyz`, `ts.hess`, and `irc.xyz` filenames are reserved for verified results, and unverified reports set `energies.ts` and `structures.ts` to null.
