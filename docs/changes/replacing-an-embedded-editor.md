# Replacing an embedded editor

Mount a `<reshiki-editor>` element and wait for it to be ready. In the same JavaScript turn, call `first.after(next)` and then `first.remove()`. Load aspirin in the second editor.

In Chromium the build at `28549c6ebf` reports a mount conflict and leaves the page with no canvas. The integrated build waits for the first editor to release its runtime, then shows one canvas with 13 atoms and 13 bonds. The test host displays the canvas count above the editor.

![The host reports an already-mounted error and zero canvases after removing the old editor](../images/pr-reviews/stack-embed/pr431-mounted-swap-before-main.png)

![The same host reports one canvas, 13 atoms and 13 bonds and displays aspirin](../images/pr-reviews/stack-embed/pr431-mounted-swap-after-head.png)
