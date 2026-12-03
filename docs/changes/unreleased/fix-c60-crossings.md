---
section: Fixes
issues: []
---

- Projected 3D cages keep the silhouette continuous and foreground bonds connected at visible atoms. Rear strokes clear foreground ink at the rim and at interior crossings. Collapsed double-bond strokes and isolated rear fragments are omitted. Projected bonds paint from back to front on the canvas and in exports. [Original export](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-crossings-before.png) · [Revised export](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-crossings-after.png) · [Previous canvas](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-canvas-before.png) · [Revised canvas](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-canvas-after.png) · [Previous SVG](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-before.svg) · [Revised SVG](https://github.com/Ameyanagi/ReShiki/blob/main/docs/images/pr-reviews/c60-rim-after.svg)
- When the optimizer creates a 3D view, its preview can start at a clearer nearby angle if the fitted view obscures bonds or double-bond strokes.
