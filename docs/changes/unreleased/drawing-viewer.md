---
section: Changes
issues: [1582]
---

- `@ameyanagi/reshiki-headless/view` defines `<reshiki-view>` (`ReshikiView`), a
  read-only 2D drawing element backed by `renderSvg`. Figures are shown inside a
  shadow root as blob-backed `<img>` elements rather than inline SVG, with pan,
  zoom and fit via pointer, pinch, Ctrl/⌘-wheel, keyboard shortcuts and an
  optional `controls` bar. Attributes configure `src`, `format` (default `rsk`),
  `theme` (`light`, `dark`, or inherited when omitted), `alt` and `controls`;
  script can call `load(data, format?)`, `fit()`, `zoomIn()` and `zoomOut()` and
  listen for `load` and `error` events.
