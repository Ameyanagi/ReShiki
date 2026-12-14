---
section: Fixes
issues: []
---

- Applying an unchanged trajectory frame (such as Step 0) or reverting to an identical structure in 3D Studio no longer records a no-op Undo step or causes the next frame application after Undo to discard the calculation results as stale.

  ![Applying frame 1 after Step 0 and Undo keeps the optimization trajectory intact](images/studio-frame-zero-history/after.png)

  [Before the fix, Undo made the trajectory look stale and cleared it](images/studio-frame-zero-history/before.png) · [After applying Step 0 without a spurious dirty mark](images/studio-frame-zero-history/zero-applied.png)
