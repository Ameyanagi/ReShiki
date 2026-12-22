---
section: Changes
issues: [1118]
---

- On Wayland, opening a drawing in a running copy of ReShiki now passes
  the launcher's activation token to the desktop. When the desktop allows
  it, the existing window comes to the front. This also works when you
  launch ReShiki again without a file.
- On Linux and Windows, opening an Office drawing when ReShiki is closed
  gives the editor more time to start. A slow first launch could open
  two blank windows and leave the drawing unopened.
