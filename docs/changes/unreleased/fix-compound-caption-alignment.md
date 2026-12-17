---
section: Fixes
issues: []
---

- Changing the font size keeps compound labels centered under their structures. Adding a background leaves space below the formula. A long caption can wrap immediately when you add padding or increase the type size.

  ![The compound numbers and yields now sit below all three formulas](images/caption-clearance/caption-stack-after.png)

  | Edit                   | Before                                                                               | After                                                                                        |
  | ---------------------- | ------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------- |
  | Increase the font size | [Labels shift right](images/caption-clearance/editor-font-before.png)                | [Labels stay centered](images/caption-clearance/editor-font-after.png)                       |
  | Add a filled box       | [Formulas partly hidden](images/caption-clearance/caption-stack-before.png)          | [Space below each formula](images/caption-clearance/caption-stack-after.png)                 |
  | Pad adjacent captions  | [Boxes overlap](images/caption-clearance/caption-wrap-before.png)                    | [The note moves to a second line](images/caption-clearance/caption-wrap-after.png)           |
  | Change a shared number | [Updated labels keep the offset](images/caption-clearance/editor-renamed-before.png) | [All three captions keep their alignment](images/caption-clearance/editor-renamed-after.png) |
