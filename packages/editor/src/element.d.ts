import type {
  CalculateOptions,
  CalculateResult,
  ChangeDetail,
  Editor,
  XtbCalculateOptions,
  XtbMethod,
  XtbProvider,
} from "./editor.js";

export type { CalculateOptions, CalculateResult, XtbCalculateOptions, XtbMethod, XtbProvider };

/** `<reshiki-editor src="…" format="…" name="…" read-only theme="…" fonts="…" cjk-font="…">`,
 * defined by importing `@ameyanagi/reshiki/element`. `name` sets the initial
 * document name; `read-only` mounts in read-only mode (boolean attribute, or
 * `"true"` / `"false"`); `theme` sets the initial theme (`"light"`, `"dark"`,
 * or `"system"`); `fonts` lists font URLs separated by spaces; `cjk-font` is
 * the CJK fallback's URL, or `false` for none. These mount attributes are read
 * when the editor starts.
 * Fires `ready`, `change` ({@link ChangeEvent} with `{ source, revision,
 * document }`), `error` (`ErrorEvent`) for recoverable font errors or a `src`
 * that could not be loaded, and `crash` ({@link CrashEvent}, an `ErrorEvent`)
 * for a fatal runtime crash.
 *
 * Moving the element synchronously within the page keeps the running editor;
 * disconnecting it aborts in-flight loads, destroys the editor and clears the
 * handle so reconnecting starts a fresh editor (including inside an open shadow
 * root, subject to the single active direct mount per page limit). If the
 * initial `src` fetch fails, changing or re-setting `src`, removing `src`, or
 * reconnecting retries startup.
 *
 * Changing `src` or `format` once the editor runs loads the drawing at `src`
 * in place of the one in front. Once the file is fetched it fires a cancelable
 * `beforeload` {@link BeforeLoadEvent}; `preventDefault()` keeps the current
 * drawing. A `src` that cannot be loaded fires `error` and keeps it too. */
export class ReshikiEditor extends HTMLElement {
  /** Optional host-supplied xTB provider (`runJob`, `calculate`, or both).
   * May be set before or after the element connects; setting `undefined` or
   * `null` clears it. */
  get xtb(): XtbProvider | undefined;
  set xtb(value: XtbProvider | null | undefined);
  /** Resolves once the editor runs. */
  readonly ready: Promise<Editor>;
  load: Editor["load"];
  save: Editor["save"];
  exportImage: Editor["exportImage"];
  calculate: Editor["calculate"];
  documents: Editor["documents"];
  markSaved: Editor["markSaved"];
  undo: Editor["undo"];
  redo: Editor["redo"];
  /** Focus the mounted editor canvas synchronously when live, falling back to
   * native element focus semantics otherwise. */
  focus(options?: FocusOptions): void;
}

/** Fired after each edit or host load to the drawing in front. */
export type ChangeEvent = CustomEvent<ChangeDetail>;

/** Fired when the mounted editor stops after a fatal runtime error. */
export type CrashEvent = ErrorEvent;

/** Fired before a changed `src` or `format` replaces the drawing in front. */
export type BeforeLoadEvent = CustomEvent<{
  /** The new `src` attribute. */
  src: string;
  /** The new `format` attribute; `auto` without one. */
  format: string;
  /** Whether any tab has unsaved changes, as `isDirty()` reports. */
  dirty: boolean;
}>;

declare global {
  interface HTMLElementTagNameMap {
    "reshiki-editor": ReshikiEditor;
  }
}
