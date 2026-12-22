# Independent metal geometry choices

In a drawing with two iron centers, open the 3D optimization preview
with Ctrl+Shift+D on Linux. Choose **Relaxed** and **UFF**, set Fe 2 to
Octahedral, then select Fe 1. Changing Fe 1 from Auto to Tetrahedral
leaves Fe 2 on Octahedral. The dot follows the selected atom. Each
change restarts the preview and clears its pins.

Both crops show the integrated development build at 223% zoom in a
1280 × 820 Arch Linux window. The test checks control behavior. It
cannot establish a preferred coordination geometry. Cancel restored
all pixels in the 637 × 369 drawing region, left the document clean
and kept the source file unchanged.

![Fe 1 uses Auto while Fe 2 uses Octahedral](../images/pr-reviews/stack-compute/iron-auto.png)

![Fe 1 switches to Tetrahedral and Fe 2 stays Octahedral](../images/pr-reviews/stack-compute/iron-tetrahedral.png)
