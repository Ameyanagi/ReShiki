---
section: Fixes
issues: []
---

- On Windows, older [editable Office objects](clipboard.md#office-and-macos) with only a PNG preview could appear too small on a scaled display. ReShiki now fits the preview to the original physical frame. Existing vector previews stay unchanged.

  | Before at 150% display scaling                                                               | After at the same scale                                                                    |
  | -------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
  | ![Small numbered compounds in a large frame](images/windows-ole-preview-scale/before-96.png) | ![Both compounds fill their original frame](images/windows-ole-preview-scale/after-96.png) |

  [Previous per-monitor result](images/windows-ole-preview-scale/before-144.png) · [Test pattern before](images/windows-ole-preview-scale/before-bands-96.png) · [Test pattern after](images/windows-ole-preview-scale/after-bands-96.png)
