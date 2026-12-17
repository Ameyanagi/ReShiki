---
section: Fixes
issues: []
---

- **3D Studio → Input → Save bundle** checks for existing files before writing to the selected folder. If another export creates a file during the save, Studio preserves that file, stops and asks you to choose another folder. Files already saved remain in place. You can keep a [user-supplied POTCAR](images/studio-bundle-conflicts/reserved.png) in place.

  | Existing file         | Before                                                                         | After                                                                          |
  | --------------------- | ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------ |
  | VASP product          | [Product replaced](images/studio-bundle-conflicts/existing-before.png)         | [Product preserved](images/studio-bundle-conflicts/existing-after.png)         |
  | Earlier path endpoint | [Two endpoints in one folder](images/studio-bundle-conflicts/stale-before.png) | [Previous endpoint identified](images/studio-bundle-conflicts/stale-after.png) |
  | KPOINTS               | [Grid replaced](images/studio-bundle-conflicts/plain-before.png)               | [Grid preserved](images/studio-bundle-conflicts/plain-after.png)               |
  | ORCA product          | [Coordinates replaced](images/studio-bundle-conflicts/orca-before.png)         | [Coordinates preserved](images/studio-bundle-conflicts/orca-after.png)         |
