import type { InputFormat, Input } from "./index.js";

/** `<reshiki-view src="…">`, defined by importing
 * `@ameyanagi/reshiki-headless/view`: a read-only 2D picture of a drawing or
 * structure, drawn by `renderSvg`. The picture is shown as an image, never
 * inlined in the page, so nothing in it can run. Each view keeps its own
 * zoom, pan and events.
 *
 * Attributes:
 * - `src`: the file to draw. Changing it, or `format` while it is set, loads
 *   again; removing it clears the view.
 * - `format`: what `renderSvg` reads; `rsk` by default.
 * - `theme`: `light` or `dark`. The picture then sits on white or near-black
 *   paper, so it reads on any page. Without it a drawing keeps its saved
 *   theme on a transparent background, and the zoom buttons follow the
 *   page's `color-scheme`.
 * - `alt`: the picture's accessible name; "Drawing" by default.
 * - `controls`: shows Zoom out, Zoom in and Fit buttons. None by default.
 *
 * The picture fits the element. Drag, two fingers, or the arrow keys pan;
 * pinch, Ctrl/⌘ with the wheel, or `+` and `-` zoom; `0`, Home or a double
 * click fit. A plain wheel scrolls the page, and at the fitted size one
 * finger does too. Tab and Escape always move on.
 *
 * Fires `load` once a picture is shown, and `error` (an `ErrorEvent`) when
 * the file cannot be downloaded, drawn or decoded; a failure clears the
 * picture rather than leaving the previous one. Style it with `::part()`: `frame`,
 * `stage`, `picture`, `status`, `bar`, `button`, `zoom-in`, `zoom-out` and
 * `fit`; and with `--reshiki-view-ink`, `-muted`, `-bar`, `-border`,
 * `-accent`, `-button`, `-background` (the paper behind the picture) and
 * `-min-height` (200px by default). */
export class ReshikiView extends HTMLElement {
  /** Draws `data` in place of the current content, fitted; `format` defaults
   * to the `format` attribute, else `rsk`. Resolves once it is shown; out
   * of the page it waits until the element is back. Rejects with the
   * render's or decode's error (also fired as `error`), or with an
   * `AbortError` `DOMException` when a later load or `src` replaced it. */
  load(data: Input, format?: InputFormat): Promise<void>;
  /** Zoom and pan back to the whole picture. */
  fit(): void;
  /** Zoom in by a quarter, about the centre; at most 8×. */
  zoomIn(): void;
  /** Zoom out by a fifth, about the centre; at least 0.5×. */
  zoomOut(): void;
}

declare global {
  interface HTMLElementTagNameMap {
    "reshiki-view": ReshikiView;
  }
}
