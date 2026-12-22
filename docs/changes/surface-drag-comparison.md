# Checking an isolated cube during a drag

The [WGPU drag check](../../src/canvas/performance/drag_audit.rs) moves the isolated cube by 360 pixels horizontally and 8 vertically at 100% zoom with guides off. Both crops show the same part of a 960 × 420 viewport. The first is from main at `28549c6ebf` with the pixel probe. The second is from the integrated development build.

The original preview differed from its own full redraw at 134 pixels. The updated preview matched its own full redraw throughout the viewport. Each comparison uses the full redraw from that same build.

![Selected cube surface during the original drag](../images/pr-reviews/stack-drag/surface-before.png)

![The same surface during the updated drag](../images/pr-reviews/stack-drag/surface-after.png)
