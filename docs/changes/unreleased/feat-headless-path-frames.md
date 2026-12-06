---
section: Developer
issues: [1598]
---

- A reaction-path scene in `@ameyanagi/reshiki-headless` draws any of its frames: `scene.render({ frame })` takes a frame index, `"R"`, `"TS"` or `"P"`, and `scene.path` lists the frames. Each frame is drawn as a placed path animation draws it, with its nearest orbital sample. Up to 30 samples past the frame rendered last's are meshed in the background while the rendering worker is idle (without a worker, only that frame's own), and `built` fires on the scene when the frame rendered last has a nearer one.
- A path scene's transition state now draws as the placed animation does: at the animation's scale, with each canonical orbital following its character track. Lobe signs and the molecule's size can differ from the earlier, unreleased transition-state picture.
