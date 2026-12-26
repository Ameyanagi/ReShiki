---
section: Fixes
issues: []
---

- Retained out-of-plane 3D projection depth (`atom.depth`) when embedding a 3D Studio structure into a 2D drawing (including across detached sends), so embedded 3D molecules can be tilted in full 3D with the 2D **3D tilt** tool and automatic front-over-back bond crossings instead of being flattened to a plane.
- Added a `+` new-tab button directly to the header tab strip.
- The header **3D** button returns to the last tab in the other workspace. If none is open, it switches a blank tab in place or opens a new tab to preserve your work.

![3D Studio structure embedded into 2D and tilted in 3D](images/studio3d-2d-depth-tab-ux/embedded-3d-tilted-in-2d.png)

![Tab strip plus button and blank 2D/3D in-place toggle](images/studio3d-2d-depth-tab-ux/tab-strip-plus-and-blank-toggle.png)
