---
section: Fixes
issues: []
---

- Fixed a thin white line that could flash across a molecule while rotating or panning it in 3D Studio with GPU rendering.

  | Before                                                                                                | After                                                                                  |
  | ----------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
  | ![A gap across the upper part of a gold cluster](images/wgpu-tile-seams/au13-44-before.png)           | ![The same view with a continuous surface](images/wgpu-tile-seams/au13-44-after.png)   |
  | ![Another angle with a gap across the lower atoms](images/wgpu-tile-seams/au13-46-before.png)         | ![All the lower atoms are filled](images/wgpu-tile-seams/au13-46-after.png)            |
  | ![One row missing across four test tiles on Windows DX12](images/wgpu-tile-seams/dx12-row-before.png) | ![The same tiles meet without a white line](images/wgpu-tile-seams/dx12-row-after.png) |
