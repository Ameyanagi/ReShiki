# Timing the first move of a linked atom

Both runs used an M1 MacBook Air with 16 GB, WGPU, the release profile with xTB, and the [drag audit](../../src/canvas/performance/drag_audit.rs). The captures summarize nine paired rounds at the same 3,600 × 2,500 viewport. The first is from main with timing probes and the second from the integrated build.

With guides on in the busy orbital drawing, the median time from the move through draw submission fell from 38.195 to 13.949 ms. Warm movements rose from 1.332 to 1.418 ms at the median. The times exclude display presentation.

![Original input and drawing times with the cube pixel differences below](../images/pr-reviews/stack-drag/performance-before.png)

![Updated timings and zero differing cube pixels at all six positions](../images/pr-reviews/stack-drag/performance-after.png)
