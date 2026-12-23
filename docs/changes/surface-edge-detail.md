# A closer look at the surface boundary

These sixfold enlargements show the same region of the [drag captures](surface-drag-comparison.md). Nearest-neighbor display keeps the individual samples visible. Compare the left edge and the gradient along the base of the upper surface.

The difference is subtle at normal size. The [renderer check](../../src/canvas/performance/drag_audit.rs) compares all four channels to an independent full redraw at each drag position.

![Original preview at sixfold magnification, showing the boundary and the color key](../images/pr-reviews/stack-drag/detail-before.png)

![Updated preview at the same magnification and drag offset](../images/pr-reviews/stack-drag/detail-after.png)
