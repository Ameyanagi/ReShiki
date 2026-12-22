# Returning to the running editor on Wayland

With ethane open, use a focused launcher to open methanol. Focus the launcher
again and start ReShiki without a file. These captures show that last step
in nested Mutter 46.2 at 1600 × 1000. The nightly from `28549c6ebf` stayed
behind the launcher. The integrated development build used the second
launch's activation token to bring the same two tabs to the front.

Focus events confirmed the result on Mutter and KWin. Sway marked the
window urgent under its default policy. Activation is a request and the
compositor decides whether to grant it. See the
[desktop handoff checks](windows-linux-open-tabs.md) for the file and
Office cases.

![Before the fix, the dark test launcher still covers the drawing window](../images/pr-reviews/stack-desktop/focus-before.png)

![After the fix, the running editor comes forward with both drawings open](../images/pr-reviews/stack-desktop/focus-after.png)
