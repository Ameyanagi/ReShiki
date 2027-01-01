# Canceling a 3D calculation in the browser

Load oxytocin, select all 69 atoms and start **3D optimize**. Ask Chromium to send Escape after 1.5 seconds. Keep the original drawing selected so that any change to its 71 bonds is easy to spot.

In one paired run the main-thread build at `28549c6ebf` took 11,336 ms to show the cancellation notice. The integrated development build sent the geometry job to a worker and showed the same notice after 59 ms. These timings include the delay in delivering the keystroke. Local compilation was active during this run.

![Without a geometry worker the cancellation message takes 11,336 milliseconds to arrive](../images/pr-reviews/stack-worker/cancel-before.png)

![The geometry worker receives the job and the cancellation message appears after 59 milliseconds](../images/pr-reviews/stack-worker/cancel-after.png)
