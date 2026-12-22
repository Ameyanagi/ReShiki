# Focusing a read-only drawing

Open the [two-drawing example](../../packages/headless/examples/view.html) in the built headless package. The first frame shows both drawings fitted at a viewport size of 1,180 × 760. In the second capture, the left drawing has focus. Pressing `=`, Right and Up enlarged and panned only that drawing.

With the drawing focused, `+` also zooms in, `-` zooms out and the four arrow keys pan. Use `Home` or `0` to fit. Both reset keys restored the original framing. The neighboring caffeine view stayed fixed during these checks. The screenshots use the integrated development build in Chromium on macOS ARM64.

![Diels–Alder drawing and caffeine fitted independently](../images/pr-reviews/stack-scene/pr1582-reshiki-view.png)

![After zooming and panning the focused reaction, the dark caffeine view stays in place](../images/pr-reviews/stack-scene/keys-pan.png)

![The separate orbital viewer example showing three 3D surfaces](../images/pr-reviews/stack-scene/pr1598-reshiki-viewer.png)
