import type {
  CalculateOptions,
  CalculateResult,
  ChangeDetail,
  ChangeSource,
  DocumentOptions,
  Editor,
  EditorDocument,
  LoadOptions,
  MarkSavedOptions,
  OpenHook,
  OpenResult,
  SaveDetails,
  SaveHook,
  Theme,
  XtbCalculateOptions,
  XtbMethod,
  XtbProvider,
} from "./editor.js";

export type {
  CalculateOptions,
  CalculateResult,
  ChangeDetail,
  ChangeSource,
  DocumentOptions,
  EditorDocument,
  LoadOptions,
  MarkSavedOptions,
  OpenHook,
  OpenResult,
  SaveDetails,
  SaveHook,
  Theme,
  XtbCalculateOptions,
  XtbMethod,
  XtbProvider,
};

export interface EmbedOptions {
  /** Optional frame page URL (for example a separately hosted or cross-origin
   * `frame.html`). When omitted, `embed()` creates a same-origin `srcdoc`
   * iframe backed by the package's bundled `dist/frame.js`,
   * `dist/frame-worker.js`, and WebAssembly assets, which bundlers such as
   * Vite and webpack emit automatically with no inline scripts or styles.
   * When serving `src/frame.html` directly via `frameUrl`, keep the package's
   * `src` and `dist` folders beside it. Against an older frame that does not
   * advertise the matching capability, untargeted `load`, `save` and
   * `exportImage` still work while unsupported options and calls (`name`,
   * `readOnly: true`, `theme`, `onSave`, `onOpen`, `documents()`,
   * `markSaved()`, `undo()`, `redo()`, `focus()`, `{ document }`, `{ name }`,
   * `{ protectUnsaved: true }`) reject. */
  frameUrl?: string | URL;
  /** The iframe's accessible title. */
  title?: string;
  /** Optional document name shown on the initial tab. */
  name?: string;
  /** Mount the editor in read-only mode, disallowing user edits as well as
   * `undo()` and `redo()`; `false` by default. Rejects startup against an
   * older frame that does not confirm read-only support. */
  readOnly?: boolean;
  /** Initial editor theme: `"light"`, `"dark"`, or `"system"`. Rejects startup
   * against an older frame that does not confirm theme support. */
  theme?: Theme;
  /** Called after each edit or host load (detail is omitted by older frames). */
  onChange?: (detail?: ChangeDetail) => void;
  /** As for mount(); `isDirty()` is `false` until the frame is ready. */
  onDirtyChange?: (dirty: boolean) => void;
  /** As for mount(). The page's `document.title` stays its own. */
  onTitleChange?: (title: string) => void;
  /** As for mount(). Called with the active tab's opaque ID when the tab in
   * front changes, before `onChange` and `onDirtyChange`. */
  onTabChange?: (id: string) => void;
  /** Opt-in host hook for Save / Save As. Bytes are posted only to the
   * embedding page's origin when this hook is provided. */
  onSave?: SaveHook;
  /** Opt-in host hook for Open, invoked via `postMessage` when provided. */
  onOpen?: OpenHook;
  /** Optional host-supplied xTB provider (such as `createXtb()` from
   * `@ameyanagi/reshiki-headless/xtb/browser` in `@next`). When provided, panel
   * byte requests are bridged over `postMessage` to the host with cancellation
   * and teardown handling, and `editor.calculate()` snapshots via `save("rsk")`
   * and runs on the host provider. Rejects startup against an older frame that
   * does not confirm xTB support. When omitted, no xTB traffic occurs and no
   * engine is loaded. */
  xtb?: XtbProvider;
  /** Font URLs, as for mount(); relative URLs resolve against this page. */
  fonts?: (string | URL)[];
  /** The CJK fallback's URL, or `false` for none, as for mount(). */
  cjkFont?: string | URL | false;
  /** Called with recoverable font errors; they are logged by default. */
  onError?: (error: Error) => void;
  /** Called once if the embedded editor stops after a fatal runtime error
   * (during startup or while running). Pending and future calls reject, the
   * crashed frame is detached while `isDirty()` keeps its last known value
   * until `destroy()`, and the host can recover by calling `destroy()` and
   * creating a replacement iframe with `embed()`. Older frames that do not
   * emit crash events continue behaving as before. */
  onCrash?: (error: Error) => void;
  /** Milliseconds to wait for the frame to start before `ready` and waiting
   * calls reject; 60000 by default. */
  timeout?: number;
}

export interface EmbeddedEditor extends Omit<Editor, "onChange"> {
  /** Resolves once the editor in the frame runs. */
  readonly ready: Promise<void>;
  /** Older frames can omit the change details. Returns a function that stops listening. */
  onChange(callback: (detail?: ChangeDetail) => void): () => void;
  /** Call `callback` if the embedded editor stops after a fatal runtime error;
   * returns a function that stops listening. If the editor has already crashed
   * and has not been destroyed, `callback` is invoked asynchronously once. */
  onCrash(callback: (error: Error) => void): () => void;
}

/** Put the editor in an iframe inside `element`, which it fills. Each frame
 * has its own editor, so a page can embed several. Requires a non-opaque page
 * origin (both for the default `srcdoc` iframe and for an explicit `frameUrl`),
 * since the frame pins and verifies its embedding page's origin. */
export function embed(element: HTMLElement, options?: EmbedOptions): EmbeddedEditor;
