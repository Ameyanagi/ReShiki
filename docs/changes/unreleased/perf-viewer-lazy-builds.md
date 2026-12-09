---
section: Developer
issues: [1598]
---

- A headless path scene meshes only the shown frame's orbital sample and two more, instead of up to 30 at once, so a page of several viewers draws its first pictures sooner and keeps the worker free. When `<reshiki-viewer>` plays a path, each frame waits for its own sample the first time through; afterwards the rest of the path is meshed in the background and kept, so later loops run smoothly.
- Viewers on one page that load the same file at once download it once.
