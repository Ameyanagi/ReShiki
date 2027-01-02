/** Formats a structure or drawing can be read from. `rsk` (also `reshiki`,
 * the name the MCP tools and the CLI use) is a native ReShiki drawing, `cdx`
 * the binary ChemDraw file, `rsmi` reaction SMILES; `auto` tells the text
 * formats apart. */
export type InputFormat =
  | "rsk"
  | "reshiki"
  | "mol"
  | "smiles"
  | "smarts"
  | "inchi"
  | "cdxml"
  | "cdx"
  | "rxn"
  | "rsmi"
  | "auto";

/** Outputs returned as bytes. */
export type BinaryFormat = "png" | "pdf" | "cdx";
/** Outputs returned as text. */
export type TextFormat =
  "rsk" | "reshiki" | "svg" | "mol" | "smiles" | "smarts" | "inchi" | "cdxml" | "rxn" | "rsmi";
export type OutputFormat = BinaryFormat | TextFormat;

/** Text is read as UTF-8; `cdx` input must be bytes. */
export type Input = string | Uint8Array;

/** Figures as the desktop's Export makes them. */
export type ImageFormat = "svg" | "png" | "pdf";

/** Appearance theme for the mounted editor. */
export type Theme = "light" | "dark" | "system";

/** Semi-empirical or force-field method supported by an xTB provider. */
export type XtbMethod = "gfn2" | "gfnff" | "gxtb";

/** Options forwarded to an xTB provider's `calculate()` method. */
export interface XtbCalculateOptions {
  method?: XtbMethod;
  optimize?: boolean;
  frequencies?: boolean;
  hessian?: "analytic";
  signal?: AbortSignal;
  /** Optimization step limit (`1` to `999`). */
  maxSteps?: number;
}

/** Options for {@link Editor.calculate}. `document` selects which open tab to
 * snapshot locally and is not forwarded to the xTB provider. */
export interface CalculateOptions extends XtbCalculateOptions, DocumentOptions {}

/** Minimal structural result returned by {@link Editor.calculate}. */
export interface CalculateResult {
  energy: number;
  positions: number[][];
  numbers: number[];
  gradient: number[][];
  converged: boolean;
  steps: number;
  frequencies?: number[];
  hessian?: number[];
  hessianMethod?: "analytic";
}

/** Structural interface for an optional xTB provider supplied by the host
 * (for example, `createXtb()` from `@ameyanagi/reshiki-xtb`
 * in `@next`). Must provide `runJob` (for the editor's built-in xTB panel),
 * `calculate` (for {@link Editor.calculate}), or both. */
export type XtbProvider =
  | {
      /** Run an opaque binary calculation request for the editor's built-in xTB panel. */
      runJob(request: Uint8Array, options: { signal: AbortSignal }): Promise<Uint8Array>;
      /** Run a programmatic xTB calculation on a serialized `.rsk` drawing. */
      calculate?: (
        input: { rsk: string },
        options?: XtbCalculateOptions,
      ) => Promise<CalculateResult>;
    }
  | {
      /** Run an opaque binary calculation request for the editor's built-in xTB panel. */
      runJob?: (request: Uint8Array, options: { signal: AbortSignal }) => Promise<Uint8Array>;
      /** Run a programmatic xTB calculation on a serialized `.rsk` drawing. */
      calculate(input: { rsk: string }, options?: XtbCalculateOptions): Promise<CalculateResult>;
    };

/** Whether a change came from user editing or a host `load`. */
export type ChangeSource = "user" | "host";

/** Details reported to {@link Editor.onChange} after an edit or load. */
export interface ChangeDetail {
  /** Whether the change came from user editing or a host `load`. */
  source: ChangeSource;
  /** Opaque revision token for the tab after the change. */
  revision: string;
  /** Opaque tab ID of the changed tab. */
  document: string;
}

/** Details passed to an opted-in `onSave` host hook. */
export interface SaveDetails {
  /** Whether the user invoked Save As rather than Save. */
  saveAs: boolean;
  /** Suggested document name. */
  name: string;
  /** Opaque tab ID of the tab being saved. */
  document: string;
  /** Opaque revision token of the saved snapshot. */
  revision: string;
}

/** A drawing returned by an opted-in `onOpen` host hook. */
export interface OpenResult {
  /** Drawing contents; text is read as UTF-8, binary formats (`cdx`) as bytes. */
  data: Input;
  /** The format of `data`; `auto` by default. */
  format?: InputFormat;
  /** Optional document name shown on the tab. */
  name?: string;
}

/** Opted-in host hook invoked on Save / Save As instead of the browser's
 * built-in file download or picker. Return `true` once saved, `false` if
 * cancelled, or reject on error. */
export type SaveHook = (
  format: string,
  bytes: Uint8Array,
  details: SaveDetails,
) => boolean | Promise<boolean>;

/** Opted-in host hook invoked on Open instead of the browser's built-in file
 * picker. Return `null` or `undefined` if cancelled, or reject on error. */
export type OpenHook = () => OpenResult | null | undefined | Promise<OpenResult | null | undefined>;

export interface MountOptions {
  /** Where to load the editor's WebAssembly from; next to this package's
   * `dist/editor/reshiki_bg.wasm` by default. */
  module?: string | URL | Request | Response | BufferSource | WebAssembly.Module;
  /** A drawing or structure to open. */
  data?: Input;
  /** The format of `data`; `auto` by default. */
  format?: InputFormat;
  /** Optional document name shown on the initial tab. */
  name?: string;
  /** Show the drawing with pan and zoom only. Host loads and exports still
   * work. User edits, `undo()` and `redo()` are disabled. Defaults to false. */
  readOnly?: boolean;
  /** Initial editor appearance. The user's next interface choice overrides it. */
  theme?: Theme;
  /** Called after each edit or host load to the drawing in front. */
  onChange?: (detail: ChangeDetail) => void;
  /** Called with `true` when a tab gains unsaved changes and `false` when
   * none has any left. */
  onDirtyChange?: (dirty: boolean) => void;
  /** Called with the title, `Name • — ReShiki` while it has unsaved
   * changes, whenever it changes. */
  onTitleChange?: (title: string) => void;
  /** Called with the active tab's opaque ID whenever the tab in front
   * changes, before `onChange` and `onDirtyChange`; `isDirty()` already
   * reflects the new state. */
  onTabChange?: (id: string) => void;
  /** Opt-in host hook for Save / Save As. When omitted, the editor uses the
   * browser's built-in save picker or file download. */
  onSave?: SaveHook;
  /** Opt-in host hook for Open. When omitted, the editor uses the browser's
   * built-in file picker. */
  onOpen?: OpenHook;
  /** Optional host-supplied xTB provider (such as `createXtb()` from
   * `@ameyanagi/reshiki-xtb` in `@next`). Enables the editor's
   * xTB panel and {@link Editor.calculate}. When omitted, no xTB engine is loaded. */
  xtb?: XtbProvider;
  /** Make the title the page's `document.title`, as the desktop window's
   * is; `false` by default, so the page keeps its own. */
  title?: boolean;
  /** TrueType or OpenType fonts (or collections) to draw with, as URLs or
   * bytes. They load before the editor starts; text whose font lacks a glyph
   * falls back to them. URLs on another origin need CORS. */
  fonts?: FontSource[];
  /** The Chinese, Japanese and Korean (CJK) fallback, loaded the first time
   * a caption, tab name or the status line needs one when no other font has
   * its glyphs.
   * The computer's own font for that language is used when the page already
   * has Local Font Access permission; otherwise this URL is downloaded once
   * for every language, or by default the language's Noto Sans subset (JP, KR
   * or SC) from jsDelivr. `false` loads nothing. */
  cjkFont?: string | URL | false;
  /** What a URL in `fonts` or `cjkFont` that redirects does: "follow" it,
   * the default, or "error", which reports the font through `onError`
   * without asking the address it redirects to. `frame.html` uses "error". */
  fontRedirect?: "follow" | "error";
  /** Called with fonts that could not be loaded; they are logged by default. */
  onError?: (error: Error) => void;
  /** Called once if the editor stops on an internal error; see
   * {@link Editor.onCrash}. A crash while mounting also rejects `mount`. */
  onCrash?: (error: Error) => void;
}

/** A font's URL, or its bytes. */
export type FontSource = string | URL | Uint8Array | ArrayBuffer;

export interface LoadResult {
  /** Import warnings, in order; the editor's status line shows them too. */
  warnings: string[];
}

/** Summary of an open tab in the editor. */
export interface EditorDocument {
  /** Opaque tab ID for `load`, `save`, `exportImage` and `markSaved`. */
  id: string;
  /** The tab's title. */
  title: string;
  /** Whether this tab is currently in front. */
  active: boolean;
  /** Whether this tab has unsaved changes. */
  dirty: boolean;
  /** Opaque revision token for `markSaved` and matching `onChange` details. */
  revision: string;
}

/** Options targeting a specific open tab. */
export interface DocumentOptions {
  /** Opaque tab ID from {@link Editor.documents} or
   * {@link Editor.onTabChange}. When omitted, the tab in front is used. */
  document?: string;
}

/** Options for {@link Editor.load}. */
export interface LoadOptions extends DocumentOptions {
  /** Optional document name shown on the tab. */
  name?: string;
  /** Reject a load over unsaved changes, unapplied edits or pending drawing
   * imports, insertions and pastes. Checked before replacement. Defaults to false. */
  protectUnsaved?: boolean;
}

/** Options for {@link Editor.markSaved}. */
export interface MarkSavedOptions extends DocumentOptions {
  /** Opaque revision token from {@link Editor.documents},
   * {@link ChangeDetail}, or {@link SaveDetails}. When given, `markSaved`
   * rejects if the tab has moved past that revision. */
  revision?: string;
}

export interface Editor {
  /** Replace the drawing in front and return its import warnings. When
   * `options.document` is given, that tab must be in front and must remain in
   * front while the load runs; otherwise the promise rejects without replacing
   * another tab. `options.name` sets the tab's document name. Rejects with
   * the app's message when the data cannot be read. */
  load(data: Input, format?: InputFormat, options?: LoadOptions): Promise<LoadResult>;
  /** Save a drawing; `rsk` (a native drawing) by default. Saves the tab in
   * front unless `options.document` names a specific tab, which may be in the
   * background; rejects if that tab does not exist. */
  save(format: BinaryFormat, options?: DocumentOptions): Promise<Uint8Array>;
  save(format?: TextFormat, options?: DocumentOptions): Promise<string>;
  save(format: OutputFormat, options?: DocumentOptions): Promise<string | Uint8Array>;
  /** Export a drawing as a figure; `svg` by default. Exports the tab in front
   * unless `options.document` names a specific tab, which may be in the
   * background; rejects if that tab does not exist. */
  exportImage(format?: "svg", options?: DocumentOptions): Promise<string>;
  exportImage(format: "png" | "pdf", options?: DocumentOptions): Promise<Uint8Array>;
  exportImage(format: ImageFormat, options?: DocumentOptions): Promise<string | Uint8Array>;
  /** Snapshot the current drawing (or `options.document`) via `save("rsk")`
   * and run a calculation through the configured `xtb` provider without
   * replacing the open document. Rejects if no `xtb` provider was supplied. */
  calculate(options?: CalculateOptions): Promise<CalculateResult>;
  /** List the editor's open tabs with their opaque IDs, titles, states and
   * revisions. */
  documents(): Promise<EditorDocument[]>;
  /** Mark the tab in front (or `options.document`) as saved. When
   * `options.revision` is given, rejects if the tab's current revision no
   * longer matches. */
  markSaved(options?: MarkSavedOptions): Promise<void>;
  /** Undo the last edit on the tab in front. Rejects in read-only mode. */
  undo(): Promise<void>;
  /** Redo the last undone edit on the tab in front. Rejects in read-only mode. */
  redo(): Promise<void>;
  /** Focus this editor's mounted canvas. */
  focus(options?: FocusOptions): Promise<void>;
  /** Call `callback` after each edit or host load; returns a function that
   * stops it. */
  onChange(callback: (detail: ChangeDetail) => void): () => void;
  /** Whether any tab has unsaved changes. Leaving the page then asks first. */
  isDirty(): boolean;
  /** Call `callback` when `isDirty()` changes; returns a function that stops it. */
  onDirtyChange(callback: (dirty: boolean) => void): () => void;
  /** Call `callback` with the title when it changes; returns a function that
   * stops it. */
  onTitleChange(callback: (title: string) => void): () => void;
  /** Call `callback` with the active tab's opaque ID when the tab in front
   * changes, before `onChange` and `onDirtyChange`; returns a function that
   * stops it. */
  onTabChange(callback: (id: string) => void): () => void;
  /** Call `callback` once, with an error named `ReshikiCrashError`, if the
   * editor stops on an internal error (at once when it already has). Calls in
   * flight and later calls then reject, and `isDirty()` keeps its last value,
   * as does the warning before leaving the page, until `destroy()`. Reload
   * the page, or replace the frame, to edit again. Returns a function that
   * stops it. */
  onCrash(callback: (error: Error) => void): () => void;
  /** Stop the editor and empty its element; calls in flight reject. The page
   * can then mount another editor, unless this one crashed. */
  destroy(): void;
}

/** Load the editor's WebAssembly; mount() calls it. */
export function initEditor(module?: MountOptions["module"]): Promise<void>;

/** Start the editor in `element`, which it fills. A page holds one editor at
 * a time: a mount before the previous editor's `destroy()` rejects, and so
 * does every mount after a crash. Data that cannot be read rejects before the
 * editor starts, so the page can mount again. */
export function mount(element: HTMLElement, options?: MountOptions): Promise<Editor>;
