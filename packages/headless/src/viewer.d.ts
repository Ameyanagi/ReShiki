import type { OrbitalPick, Scene } from "./index.js";

/** `<reshiki-viewer src="…">`, defined by importing
 * `@ameyanagi/reshiki-headless/viewer`: a ReShiki drawing (`.rsk`) or Molden
 * file's molecule and orbitals, which the reader turns, zooms and, on a
 * reaction path, scrubs or plays. Every viewer on a page shares the package's
 * rendering worker.
 *
 * Attributes:
 * - `src`, `format` (`rsk`, or `molden` when the URL's path ends in
 *   `.molden`), `result` (a calculation result's index): what `openScene`
 *   opens. Changing any of them opens it again.
 * - `orbital`: the orbitals shown, separated by spaces: an index in its spin
 *   column, a name such as `HOMO-1`, or `ibo:0`, each after `beta:` for the
 *   beta column of an open shell, else alpha or the only column kept. HOMO
 *   by default.
 * - `orbitals`: the picker's orbitals, written the same way. By default
 *   HOMO−3 to LUMO+3, and a path's localized orbitals, among those the file
 *   keeps coefficients for.
 * - `iso`: the isovalue, 0.005 to 0.2; 0.05 by default.
 * - `colors`: lobe colours as `#rrggbb` pairs, positive then negative,
 *   separated by spaces: the first pair for the first orbital shown, and so
 *   on. Orbitals without a pair keep the theme's colours, as does one whose
 *   pair is not two `#rrggbb` colours, with a console warning.
 * - `frame`: a path's frame, an index or `R`, `TS` or `P`; TS by default.
 * - `rotation`: the starting quaternion, `w x y z`.
 * - `theme`: `light`, `dark`, or `auto` (the default), which follows
 *   `prefers-color-scheme`.
 * - `controls`: the controls shown, separated by spaces, from `frame play
 *   picker iso zoom reset`; all by default. Without `zoom`, gestures do not
 *   zoom either.
 *
 * One finger or the mouse turns the model; pinch, Ctrl/⌘ with the wheel, or
 * the buttons zoom; two fingers, or Shift with a drag, pan. A plain wheel
 * scrolls the page. With focus on the model, the arrow keys turn it, `+`,
 * `-` and `0` zoom and fit, Home resets, and Page Up and Page Down step a
 * path's frames. Tab and Escape always move on.
 *
 * Fires `change` once per finished drag, pinch, wheel zoom, key press or
 * control, and `error` when the file cannot be opened or the orbital drawn. Style it with `::part()`: `stage`, `picture`,
 * `status`, `bar`, `frame`, `frame-label`, `play`, `picker`, `iso`,
 * `iso-label`, `button`, `zoom-in`, `zoom-out`, `fit` and `reset`; and with
 * `--reshiki-viewer-ink`, `-muted`, `-bar`, `-border`, `-accent`, `-button`
 * and `-min-height` (280px by default). */
export class ReshikiViewer extends HTMLElement {
  /** The open scene, once loaded: draw from it directly, or listen for `built`. */
  readonly scene: Scene | undefined;
  /** Resolves with the scene once its orbital's picture is on the page;
   * rejects with the first load's error, such as an orbital it cannot draw.
   * A file without orbital coefficients resolves with the molecule and says
   * "Orbital needs full results". */
  readonly ready: Promise<Scene>;
  /** Unit quaternion `[w, x, y, z]`. */
  rotation: [number, number, number, number];
  /** A path's frame index; undefined for a single geometry. */
  frame: number | undefined;
  /** 0.5 to 8; 1 shows the whole model. */
  zoom: number;
  /** The isovalue; setting it sets the `iso` attribute. */
  iso: number;
  /** Back to the starting rotation, zoom and pan. Like the other setters,
   * it fires no `change`. */
  reset(): void;
  /** Zoom and pan back to the whole model. */
  fit(): void;
  addEventListener(
    type: "change",
    listener: (this: ReshikiViewer, event: ViewerChangeEvent) => unknown,
    options?: boolean | AddEventListenerOptions,
  ): void;
  addEventListener<K extends keyof HTMLElementEventMap>(
    type: K,
    listener: (this: ReshikiViewer, event: HTMLElementEventMap[K]) => unknown,
    options?: boolean | AddEventListenerOptions,
  ): void;
  addEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject,
    options?: boolean | AddEventListenerOptions,
  ): void;
  removeEventListener(
    type: "change",
    listener: (this: ReshikiViewer, event: ViewerChangeEvent) => unknown,
    options?: boolean | EventListenerOptions,
  ): void;
  removeEventListener<K extends keyof HTMLElementEventMap>(
    type: K,
    listener: (this: ReshikiViewer, event: HTMLElementEventMap[K]) => unknown,
    options?: boolean | EventListenerOptions,
  ): void;
  removeEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject,
    options?: boolean | EventListenerOptions,
  ): void;
}

/** What `change` carries: the view the reader settled on. */
export type ViewerChangeEvent = CustomEvent<{
  rotation: [number, number, number, number];
  frame: number | undefined;
  orbital: { orbital: OrbitalPick; spin?: "alpha" | "beta" }[];
  iso: number;
  zoom: number;
}>;

declare global {
  interface HTMLElementTagNameMap {
    "reshiki-viewer": ReshikiViewer;
  }
}
