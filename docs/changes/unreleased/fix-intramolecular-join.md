---
section: Fixes
issues: []
---

- **Intramolecular Join (`Cmd+J` / `Ctrl+J`)**: Selecting two compatible atoms in the same molecule and pressing Join now merges them in place (e.g. closing a ring) instead of failing with a destination-fragment error; joining a terminal stub onto a higher-degree or ring vertex keeps the ring vertex in place.
