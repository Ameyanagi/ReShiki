---
section: Fixes
issues: []
---

- Software rendering (Tiny Skia) no longer draws a hairline outline over fill-only paths, keeping translucent rear bonds and lone-pair dots free of darkened edges.

  ![Translucent rear bonds and lone-pair dots on Tiny Skia without double-blended edges](images/tiny-skia-rear-opacity/light-after.png)

  [Before the fix in light mode](images/tiny-skia-rear-opacity/light-before.png) · [Before in dark mode](images/tiny-skia-rear-opacity/dark-before.png) · [After in dark mode](images/tiny-skia-rear-opacity/dark-after.png)
