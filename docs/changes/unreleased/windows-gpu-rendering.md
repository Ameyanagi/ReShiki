---
section: Fixes
issues: []
---

- Reuse GPU geometry when panning an unchanged drawing. Composite antialiased layers within their bounds and [preserve visible artwork when nearby geometry is clipped](images/windows-gpu-rendering/clipped-mesh.png).
- Use the Windows pointer for drawing tools so it [stays visible on light canvas backgrounds](images/windows-gpu-rendering/drawing-pointer.png).
- [Dismiss context menus when clicking outside them](images/windows-gpu-rendering/inspector-click.png), including in the inspector and toolbars.
