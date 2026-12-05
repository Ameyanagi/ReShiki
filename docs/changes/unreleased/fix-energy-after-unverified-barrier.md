---
section: Fixes
issues: []
---

- When a reaction search cannot verify a barrier, calculate the requested
  reaction energy from independently optimized reactants and products. Inspect
  the candidate path and its diagnostics from the reaction result.
  Older saved searches with unverified barriers open without ΔE. Recalculate
  to get the independently optimized reaction energy.
