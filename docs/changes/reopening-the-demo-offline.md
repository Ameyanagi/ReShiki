# Reopening the browser demo offline

Open the packaged demo in a fresh Chromium profile. Wait for its application files to finish caching, leave the page, disable network access and return to `/demo/?offline`.

The build at `28549c6ebf` showed a network error. The integrated development build loaded the editor. With the network still disabled, importing aspirin returned 13 atoms and 13 bonds and exporting it produced a 119,395-byte PNG. This check used local production builds. A first visit needs a connection.

![On a return visit Chromium displays ERR_INTERNET_DISCONNECTED](../images/pr-reviews/stack-dist/pr1226-offline-before-main.png)

![The offline demo displays aspirin in the drawing editor](../images/pr-reviews/stack-dist/pr1226-offline-after-head.png)

## Retry an interrupted download

If the top bar says **Could not save for offline use**, reconnect and select **Retry**. Keep the editor open until the message changes to **Ready offline**.

![The interrupted download offers Retry above the open aspirin drawing](../images/pr-reviews/stack-dist/offline-interrupted.png)

![Ready offline appears above the same aspirin drawing at 215% zoom](../images/pr-reviews/stack-dist/offline-ready.png)

In this Chromium session the drawing saved before and after the retry was byte-for-byte identical. The offline cache holds the application files. Save your drawing separately.
