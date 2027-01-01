---
section: Fixes
issues: []
---

- When you [resize a single bond](selection-transforms.md) from its free end, the opposite end stays fixed in depth as well as on the page. A tilted aromatic ring at that end keeps its inner ellipse. [Before and after](changes/tilted-ring-bond-resize.md)
- [3D Studio](crystal-structures.md#in-a-3d-studio-tab) measures the frame on screen, identifies previews and protects them from edits. Undo restores a trajectory after a geometry edit. Export all frames from **Input**.
- Use the cube to edit a selection in Studio or start a blank tab. Linked models keep their drawing style. Studio controls support keyboard atom picks and announce measurements and frame changes.
- [Studio commands](contextual-shortcuts.md#3d-studio) follow the active tab. Named saves keep the working structure and input settings in one `.rsk3d` file. Multi-file calculation inputs go into a new folder or a browser ZIP.
- **Save all** is the default for large calculations. **Save lighter copy** leaves the original untouched. Changes to **Keep full results** prompt before closing. Saving over a file open in another tab offers to switch there.
- **Repeat this result** uses the recorded settings. **Run current setup** uses the current controls. Updating linked energy figures after a unit change is optional.
- [Publication copy](figure-export.md) leaves out editable drawing data. The Export panel shows copy scope. Browser Cut checks that editable data can be recovered before removing the selection.
- [3D Studio molecular dynamics](crystal-structures.md#run-molecular-dynamics-in-3d-studio) shows the moving structure, temperature and estimated time remaining. Native runs can cover up to one million steps. Exported trajectories retain time and temperature.
- The [command-line calculation guide](cli-calculations.md) covers molecular and periodic simulations with `simulate`, including cell relaxation and dynamics. Use `ts --method orbmol-v2` to search for and verify a molecular transition state with OrbMol-v2.
