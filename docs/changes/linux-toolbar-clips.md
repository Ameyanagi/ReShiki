# Toolbar icons after a bond edit

Open ethane at 250% zoom, select Single bond, then extend the left carbon.
These matching crops show the same 1280 × 820 window on Arch Linux with
Mesa llvmpipe and OpenGL under Xvfb. The nightly from `28549c6ebf` lost
the icons drawn before the last clipped mesh. The integrated development
build kept the tools visible. The first cell of the focused rendering test
went from zero ink pixels to passing on OpenGL, Vulkan and Metal.

The change resets the scissor after drawing the last mesh, before the MSAA
resolve. Each mesh keeps its own clip. A physical Linux GPU remains untested.

![Before the fix, most tool buttons have no visible icon after a bond edit](../images/pr-reviews/stack-desktop/opengl-before.png)

![After the fix, file, history and drawing tools keep their icons](../images/pr-reviews/stack-desktop/opengl-after.png)
