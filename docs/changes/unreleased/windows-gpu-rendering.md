---
section: Fixes
issues: []
---

- Reuse GPU geometry when panning an unchanged drawing. Composite antialiased layers within their bounds and [preserve visible artwork when nearby geometry is clipped](images/windows-gpu-rendering/clipped-mesh.png).
- Drawing tools show the standard pointer by default. Turn on **View → Crosshair** for a precision cursor and alignment guides. On Windows its dark arms and white outline stay visible on both paper colors. [See the cursor with Crosshair off and on](images/windows-gpu-rendering/drawing-pointer.png).
- [Dismiss context menus when clicking outside them](images/windows-gpu-rendering/inspector-click.png), including in the inspector and toolbars.
