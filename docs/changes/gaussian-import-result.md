# The imported drawing with the default settings

Accept the defaults in the [six-step Gaussian example](gaussian-import-selection.md).
Both Arch Linux captures show the imported drawing at 119% zoom in
the same 1280 × 820 window. The nightly from `28549c6ebf` also opened
the results panel. The integrated development build kept the geometry
without attaching the calculation. Enabling **Include calculation results**
still imports available results.

The molecular drawing region matched pixel for pixel. The new build also
uses a different name for the 3D command.

![The imported molecule and its calculation results share the editor](../images/pr-reviews/stack-compute/accepted-before.png)

![The same geometry opens without an attached calculation](../images/pr-reviews/stack-compute/accepted-after.png)
