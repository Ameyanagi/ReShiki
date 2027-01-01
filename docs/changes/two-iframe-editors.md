# Two independent embedded editors

Open the [iframe example](../../packages/editor/examples/iframe.html) in a served build, load aspirin on the left and copy it to the right. Each frame has its own runtime. The right editor can list its documents and report whether its drawing has unsaved changes independently of the left one.

This is the integrated development build in Chromium. A page can still mount only one editor directly.

![Two embedded editors display aspirin after the copy between frames](../images/pr-reviews/stack-embed/pr431-iframe-after-head.png)
