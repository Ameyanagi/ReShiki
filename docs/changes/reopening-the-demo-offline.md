# Reopening the browser demo offline

Open the packaged demo in a fresh Chromium profile. Wait for its application files to finish caching, leave the page, disable network access and return to `/demo/?offline`.

The build at `28549c6ebf` showed a network error. The integrated development build loaded the editor. With the network still disabled, importing aspirin returned 13 atoms and 13 bonds and exporting it produced a 119,395-byte PNG. This check used local production builds. A first visit needs a connection.

This record covers a build that saved every tool on the first visit. The demo now saves the editor and examples first. Choose **Keep all tools offline** to repeat the image export above without a connection. The [editor README](../../packages/editor/README.md#use-the-demo-offline) describes the current messages and limits.

On a phone, **Examples & tools** opens a drawer that shows what is saved on the device. Compare [2D drawing saved](../images/phone-drawing/offline-drawing.png) with [all tools saved](../images/phone-drawing/offline-tools.png).

![On a return visit Chromium displays ERR_INTERNET_DISCONNECTED](../images/pr-reviews/stack-dist/pr1226-offline-before-main.png)

![The offline demo displays aspirin in the drawing editor](../images/pr-reviews/stack-dist/pr1226-offline-after-head.png)

## Retry an interrupted download

If the top bar says **Could not save for offline use**, reconnect and select **Retry**. In the build shown here, the message changed to **Ready offline**. The current demo shows **2D ready offline. Tools download as needed.** or **All tools ready offline**.

![The interrupted download offers Retry above the open aspirin drawing](../images/pr-reviews/stack-dist/offline-interrupted.png)

![Ready offline appears above the same aspirin drawing at 215% zoom](../images/pr-reviews/stack-dist/offline-ready.png)

In this Chromium session the drawing saved before and after the retry was byte-for-byte identical. The offline cache holds the application files. Save your drawing separately.
