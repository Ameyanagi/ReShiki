---
section: Fixes
issues: [1581]
---

- Transition-state searches retry failed SCFs at the selected xTB method. The `ts` CLI accepts SCF overrides and saves the available endpoints, NEB band and diagnostics if a search fails.
