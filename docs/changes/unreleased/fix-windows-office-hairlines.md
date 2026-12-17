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

  At 49 × 48 pixels the ring below lost its diagonal bonds. The outline now closes, and the center stays empty. The next zoom level shows the same ring on both versions.

  | Ring and chain | Before                                                                                       | After                                                                                         |
  | -------------- | -------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
  | 49 × 48        | ![Only the vertical ring bonds are visible](images/windows-gdi-bonds/mixed-before-49x48.png) | ![A closed six-membered ring above the chain](images/windows-gdi-bonds/mixed-after-49x48.png) |
  | 50 × 49        | ![The original ring at the next size](images/windows-gdi-bonds/mixed-before-50x49.png)       | ![The same pixels at the next size](images/windows-gdi-bonds/mixed-after-50x49.png)           |
