---
section: Fixes
issues: []
---

- **3D Studio → Input → Copy submit.sh** now launches a Quantum ESPRESSO path with `neb.x -inp`. Check the target above the button to see whether the script runs the [captured path](images/studio-neb-submit/path-after.png) or [separate jobs](images/studio-neb-submit/batch-after.png). If an input is invalid, Studio [explains the problem](images/studio-neb-submit/blocked-after.png) and leaves the clipboard alone.

  | Previous behavior                      | Example                                                                                                        |
  | -------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
  | The path and the batch looked alike    | [Captured path](images/studio-neb-submit/path-before.png) · [Batch](images/studio-neb-submit/batch-before.png) |
  | An invalid path still reported success | [Copy confirmation](images/studio-neb-submit/blocked-before.png)                                               |
