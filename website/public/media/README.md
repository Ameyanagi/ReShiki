# ReShiki videos

## Drawing tutorial

The English ibuprofen lesson lives at [Draw (S)-ibuprofen](https://reshiki.com/guide/ibuprofen/). Its movie, captions, editable drawings and production project live in `reshiki-promo`. The Pages workflow verifies a versioned playback bundle on the `web-demo` release and expands it into `dist/media/ibuprofen/` after the site build. Local documentation uses the same public media URLs.

To update the tutorial, render it in `reshiki-promo/tutorials/ibuprofen`, upload the new bundle as a separate release asset and update its SHA-256 in `.github/workflows/docs.yml`. Check chapter times, links and captions before publishing. Keep tutorial files out of this directory.

## Earlier promotional videos

These videos and posters are unchanged copies from the sibling `reshiki-promo` project. The release highlights were imported on 2026-09-28 and the full tour on 2026-10-29.

- **Full tour:** `reshiki-promo.mp4`, from `out/reshiki-0.13.1.mp4`, is 237.40 seconds (displayed as 3:57). It shows ReShiki 0.13.1.
- **Release highlights:** `reshiki-0.9.1.mp4` is 130.45 seconds (displayed as 2:10). It covers the broader 0.9 features; the 0.9.1 patch fixes Windows dropdown shadows.
- Both are 1920 × 1080, with H.264 video, AAC audio, and English captions burned in.

| Website file               | Source file                | SHA-256                                                            |
| -------------------------- | -------------------------- | ------------------------------------------------------------------ |
| `reshiki-promo.mp4`        | `out/reshiki-0.13.1.mp4`   | `6012ea8663da49eb0ac848420d855d2680c76eb8d6e1c37a7babfa935e636058` |
| `reshiki-promo-poster.png` | `out/thumbnail-0.13.1.png` | `ece4d04cc538ffa419be389ec74b8b83c00329000bbe538b1c57330c99989fde` |
| `reshiki-0.9.1.mp4`        | `out/reshiki-0.9.1.mp4`    | `c26a65ae1c88d544217485bd590b267f4413ef05235bfb97fd74c358f2b9cb88` |
| `reshiki-0.9.1-poster.png` | `out/thumbnail-0.9.1.png`  | `78505bef819e38582370d544bea54af98445558d57cb69cb1d1815ab5a207804` |

The full tour remains available at its existing [video URL](https://reshiki.com/media/reshiki-promo.mp4) for older links. The [0.9.1 release notes](https://reshiki.com/developer/changes-0.9.1/) include the release highlights player. Both files are included in the static GitHub Pages build.
