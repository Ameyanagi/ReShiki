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

/** The `code` of every Error these functions reject with, as the MCP tools
 * and the CLI report the same failure: `invalid_arguments` for a format or
 * option or nucleus that is not accepted, `failed` when the structure cannot be read,
 * drawn or written. */
export type ErrorCode = "invalid_arguments" | "failed";

/** What every function here rejects with. */
export interface ReShikiError extends Error {
  code: ErrorCode;
}

export interface SvgOptions {
  /** `outline` (the default) turns SVG text into paths, for the same
   * appearance in every viewer; `live` keeps text elements. The MCP tools,
   * the CLI and Python name this option `svg_text`. Other formats ignore it. */
  svgText?: "outline" | "live";
  /** `light` draws for a white page; `dark` uses the editor's dark-canvas
   * ink and colours, for a dark page. Without it a drawing keeps its saved
   * theme (light for other formats). renderSvg only. */
  theme?: Theme;
  /** Prefix of the SVG's IDs, such as gradient and clip IDs: a letter, then
   * up to 63 letters, digits, `-` or `_`. By default each call gets a fresh
   * one, so pictures inlined in one page never share definitions; pass one
   * for byte-identical output. renderSvg only. */
  idPrefix?: string;
}

export type Theme = "light" | "dark";

/** Text is read as UTF-8; `cdx` input must be bytes. */
export type Input = string | Uint8Array;

export interface ReadResult {
  /** The native ReShiki drawing (rsk), for convert(drawing, "rsk", to). */
  drawing: string;
  /** Import warnings, in order; empty when nothing was changed or assumed. */
  warnings: string[];
}

export interface PngOptions {
  /** Default 1600; 1 to 8192. */
  maxWidth?: number;
  /** Default 1000; 1 to 8192. */
  maxHeight?: number;
}

export type NmrNucleus = "1H" | "13C";

/** One carbon site (13C), or the H attached to one heavy atom (1H).
 * Sites without a prediction retain their row, null values and a note. */
export interface NmrShift {
  /** Decimal atom ID; for 1H, the heavy atom the H are attached to. */
  atom: string;
  nucleus: NmrNucleus;
  /** Median chemical shift in ppm. */
  ppm: number | null;
  /** Sphere radius of the reference match. */
  shell: number | null;
  references: number | null;
  sd: number | null;
  min: number | null;
  max: number | null;
  broad: boolean;
  /** Attached H count for 1H; null for 13C. */
  hydrogen_count: number | null;
  /** Decimal IDs of attached H drawn as atoms; implicit H have none. */
  hydrogens: string[];
  note: string | null;
}

/** The CLI's NMR result without its session revision. */
export interface NmrPrediction {
  nucleus: NmrNucleus;
  solvent: string;
  rows: NmrShift[];
  method: string;
  data_version: string;
  conditions: string;
  limitations: string;
  /** Cite this nmrshiftdb2 attribution with published values. */
  credit: string;
  data_access: string;
}

/** Load the WebAssembly module. Every function calls it, so calling it first
 * is needed only to load from somewhere other than next to this package's
 * `reshiki_web_bg.wasm`, or from bytes or a compiled module. */
export function init(
  module?: string | URL | Request | Response | BufferSource | WebAssembly.Module,
): Promise<void>;

/** Read a drawing or structure, returning its native drawing and any import
 * warnings. Rejects with a ReShikiError carrying the app's message when
 * unreadable. */
export function read(data: Input, format: InputFormat): Promise<ReadResult>;

/** Convert between formats. svg, png and pdf are figures as the desktop's
 * Export makes them; SVG text is outlined unless `svgText` is `live`.
 * Rejects with a ReShikiError carrying the app's message. */
export function convert(
  data: Input,
  from: InputFormat,
  to: BinaryFormat,
  options?: SvgOptions,
): Promise<Uint8Array>;
export function convert(
  data: Input,
  from: InputFormat,
  to: TextFormat,
  options?: SvgOptions,
): Promise<string>;
export function convert(
  data: Input,
  from: InputFormat,
  to: OutputFormat,
  options?: SvgOptions,
): Promise<string | Uint8Array>;

/** The editor's SVG preview, with a transparent surround; text is outlined
 * unless `svgText` is `live`. */
export function renderSvg(data: Input, format: InputFormat, options?: SvgOptions): Promise<string>;

/** The editor's PNG preview on white, scaled up to 3x and down to fit. */
export function renderPng(
  data: Input,
  format: InputFormat,
  options?: PngOptions,
): Promise<Uint8Array>;

export interface EspOptions {
  /** Density isovalue in bohr⁻³. Defaults to 0.002. */
  iso?: number;
  /** Symmetric colour limit in hartree per elementary charge. Defaults to 0.05. */
  rangeEhPerE?: number;
  /** Include the mapped mesh. Defaults to false. */
  mesh?: boolean;
}

export interface EspMesh {
  schemaVersion: 1;
  iso: number;
  rangeEhPerE: number;
  units: { iso: "bohr^-3"; vertices: "angstrom"; esp: "Eh/e" };
  /** Positions in the cube's model coordinates, in ångströms. */
  vertices: [number, number, number][];
  /** Zero-based vertex indices, wound outward. */
  faces: [number, number, number][];
  /** Unclamped potential at each vertex, in the same order as vertices. */
  esp: number[];
}

export interface EspResult {
  svg: string;
  mesh?: EspMesh;
  /** Notices for cube kinds inferred from the argument positions. */
  warnings?: string[];
}

/** Render a single-field density cube mapped with a compatible ESP cube. */
export function renderEsp(
  densityCube: Input,
  espCube: Input,
  options?: EspOptions,
): Promise<EspResult>;

/** An orbital: its zero-based index, its name around the frontier
 * (`"HOMO"`, `"LUMO+1"`, `"HOMO-2"`), or a localized (IBO-style) orbital's
 * rank, as {@link SceneOrbital.orbital} lists them. */
export type OrbitalPick = number | string | { ibo: number };

export interface ShownOrbital {
  orbital: OrbitalPick;
  /** The spin column of an open shell; alpha when not given. */
  spin?: "alpha" | "beta";
  /** Isovalue in bohr^-3/2, 0.005 to 0.2; default 0.05, as the desktop. */
  iso?: number;
  /** Positive and negative lobe colours as `#rrggbb`; default the theme's. */
  colors?: [string, string];
}

export interface SceneOrbital {
  /** What {@link Scene.showOrbital} takes for this orbital. */
  orbital: OrbitalPick;
  /** The spin column, for open shells and spin-tagged localized orbitals. */
  spin?: "alpha" | "beta";
  /** As the desktop labels it: "HOMO−1", "α LUMO", "π C3=C4". */
  label: string;
  energyEv?: number;
  occupation?: number;
  /** Whether the file keeps the coefficients needed to draw it. Light saves
   * keep only placed orbitals; save with Keep full results for the rest. */
  available: boolean;
}

export interface SceneView {
  /** Square side in pixels, 1 to 4000. SVG uses the model's natural size
   * by default. PNG defaults to 1024. */
  size?: number;
  /** Unit quaternion `[w, x, y, z]` (normalized here); identity by default. */
  rotation?: [number, number, number, number];
  theme?: Theme;
  /** `transparent` (the default) or a `#rrggbb` page colour behind the model. */
  background?: string;
  /** `full` (the default), or `turning`: the coarse mesh and flat tones the
   * desktop draws while a model turns, several times faster. */
  quality?: "full" | "turning";
  /** Prefix of the SVG's IDs; a fresh one per render by default. See
   * `SvgOptions.idPrefix`. */
  idPrefix?: string;
  /** A reaction path's frame: an integer index below
   * {@link ScenePath.frames}, or `"R"`, `"TS"` or `"P"`; the transition
   * state by default. Single geometries take none. */
  frame?: number | "R" | "TS" | "P";
  /** How every shown orbital's surface is drawn, as the desktop's surface
   * look: `fill` (`shaded` by default, or `solid`, `outline` or `none`),
   * `mesh` lines (off by default; `fill: "none"` needs them) and `opacity`
   * (20 to 100; 100 by default). `null` or omitted is the default, shaded
   * and opaque. */
  surface?: SurfaceLook | null;
}

export interface SurfaceLook {
  fill?: "solid" | "shaded" | "outline" | "none";
  mesh?: boolean;
  opacity?: number;
}

/** A reaction path's frames, as a placed path animation plays them. */
export interface ScenePath {
  /** Frames a view takes: every IRC frame of a full save, only the orbital
   * samples' frames of a light save. */
  frames: number;
  /** The transition state's frame. */
  ts: number;
  /** The end frames that reached a reactant or a product. */
  reactant?: number;
  product?: number;
  /** Orbital samples along the path; each frame shows the nearest one built. */
  samples: number;
}

/** One calculation's molecule and orbitals, kept with their meshes in the
 * rendering worker until closed. A path scene builds the shown orbitals at
 * the frame rendered last's sample and two more (the path's ends first) in
 * the background, once the worker has been idle for 300 ms; without a
 * worker, only that frame's own sample. `built` follows the frame rendered
 * last: it fires when that frame has a nearer sample to show, so render it
 * again then. It never fires for a selection replaced meanwhile, or after
 * `close`.
 *
 * ```js
 * const stop = new AbortController();
 * scene.addEventListener("built", () => redraw(), { signal: stop.signal });
 * // Later: stop.abort();
 * ```
 */
export interface Scene extends EventTarget {
  /** The index of the drawn result among the file's calculation results. */
  result: number;
  /** `single` for one geometry; `path` for a reaction path. */
  kind: "single" | "path";
  atoms: number;
  /** Canonical orbitals (a path's as at its transition state), then a
   * path's localized orbitals. */
  orbitals: SceneOrbital[];
  path?: ScenePath;
  /** What the reader left out or assumed, such as orbital shapes it cannot
   * read from a Molden file; empty for `.rsk`. */
  warnings: string[];
  /** Show one orbital, or none (`null`); builds its mesh once per isovalue
   * (on a path: at the transition state and the frame rendered last). */
  showOrbital(orbital: OrbitalPick | ShownOrbital | null): Promise<void>;
  /** Show several orbitals together, depth-sorted in one picture. */
  showOrbitals(orbitals: (OrbitalPick | ShownOrbital)[]): Promise<void>;
  /** SVG of the model and its orbitals over a fixed square frame, so the
   * picture keeps its place and size while it turns. */
  render(view?: SceneView): Promise<string>;
  /** PNG of the same view. Keeps transparency unless given a background. */
  renderPng(view?: SceneView): Promise<Uint8Array>;
  /** Free the scene and its meshes. */
  close(): Promise<void>;
}

export interface SceneOptions {
  /** The index of a calculation result, an integer from 0. By default the
   * first with orbital coefficients: a single geometry, else a reaction
   * path; in a light save with none, the first with orbitals. */
  result?: number;
}

/** What `openScene` reads: a ReShiki drawing, or a Molden file such as
 * `xtb --molden` or ORCA's `orca_2mkl` writes. */
export type SceneFormat = "rsk" | "molden";

/** Open a ReShiki drawing (`.rsk`) that keeps xTB orbital coefficients, or a
 * Molden file, to draw its orbitals as the desktop does at any rotation.
 * `format` is `rsk` when not given. Rejects with `failed` when the file
 * cannot be read or has no orbitals; a Molden file whose shapes the reader
 * leaves out opens with its levels and says why in `warnings`. */
export function openScene(
  data: Input,
  format?: SceneFormat,
  options?: SceneOptions,
): Promise<Scene>;

/** Pair XYZ coordinates with the full JSON result of `calc --task orbitals`.
 * For a path, supply concatenated XYZ frames and an array of results in
 * the same order, as JSON text, UTF-8 bytes or parsed objects. The optional
 * zero-based reference frame sets the orbital names and initial view. */
export function openOrbitals(
  xyz: Input,
  calculations: Input | Record<string, unknown> | readonly Record<string, unknown>[],
  options?: { reference?: number },
): Promise<Scene>;

/** The canonical SMILES. */
export function smiles(data: Input, format: InputFormat): Promise<string>;

/** Standard InChI, or nonstandard InChI for a representable single AND or OR stereo group. */
export function inchi(data: Input, format: InputFormat): Promise<string>;

/** Predict offline 1H or 13C chemical shifts for exactly one whole molecule.
 * Cite the result's credit with published values. Rejects with
 * invalid_arguments for another nucleus, or failed for unsupported chemistry,
 * more than one molecule or no sites for the requested nucleus. */
export function predictNmr(
  data: Input,
  format: InputFormat,
  nucleus: NmrNucleus,
): Promise<NmrPrediction>;

/** Add a TrueType or OpenType font (or collection), from a URL or bytes, for
 * figures and previews; text whose font lacks a glyph, such as Japanese,
 * falls back to it. Resolves to the number of faces added. */
export function addFont(font: string | URL | Uint8Array | ArrayBuffer): Promise<number>;

/** The ReShiki release version, shared with the application and npm package. */
export function version(): Promise<string>;
