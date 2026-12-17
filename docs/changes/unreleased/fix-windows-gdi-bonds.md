---
section: Fixes
issues: []
---

- In very small [editable Office figures](clipboard.md#office-and-macos), Windows could hide solid bonds at one zoom level and show them again at the next. New vector previews keep a one-pixel line under each eligible bond in classic GDI. This can make a thin line look slightly heavier in older viewers. GDI+ keeps the original strokes.

  The same drawing at 49 × 48 pixels, enlarged eight times to show the individual pixels.

  | Before                                                                                       | After                                                                               |
  | -------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
  | ![Chlorine and oxygen with both bonds missing](images/windows-gdi-bonds/before-49-large.png) | ![Both bonds reach the central carbon](images/windows-gdi-bonds/after-49-large.png) |

  | Playback        | Original size                                                                                     | Enlarged                                                                                                      |
  | --------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
  | 49 × 48         | [Before](images/windows-gdi-bonds/before-49.png) · [After](images/windows-gdi-bonds/after-49.png) | Above                                                                                                         |
  | 50 × 49         | [Before](images/windows-gdi-bonds/before-50.png) · [After](images/windows-gdi-bonds/after-50.png) | [Before](images/windows-gdi-bonds/before-50-large.png) · [After](images/windows-gdi-bonds/after-50-large.png) |
  | 74 × 72         | [Before](images/windows-gdi-bonds/before-74.png) · [After](images/windows-gdi-bonds/after-74.png) | [Before](images/windows-gdi-bonds/before-74-large.png) · [After](images/windows-gdi-bonds/after-74-large.png) |
  | GDI+ at 49 × 48 | [Unchanged](images/windows-gdi-bonds/gdiplus-49.png)                                              | [Unchanged](images/windows-gdi-bonds/gdiplus-49-large.png)                                                    |
