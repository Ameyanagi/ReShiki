---
section: Developer
issues: [1598]
---

- A headless scene's `render()` takes `surface: { fill, mesh, opacity }`, the desktop's surface look for every shown orbital: shaded, solid, outline or no fill, mesh lines, and 20–100% opacity. An outline fills the lobes with the render's `background`. A see-through look keeps the atoms visible inside lobes without a node, such as methane's lowest orbital; without it the picture is unchanged.
