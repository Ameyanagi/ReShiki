/** A native CLI run. Check complete before relying on a barrier or profile. */
export interface PathResult {
  /** False for exit 1 with a saved report, including failed XYZ searches. */
  complete: boolean;
  /** Drawing JSON, XYZ search report, orbital report or scheme summary. */
  report: Record<string, unknown>;
  stdout: string;
  stderr: string;
}

interface NativeOptions {
  /** ReShiki executable with xTB support. Defaults to reshiki on PATH. */
  executable?: string;
}

type DrawingId = string | number;
interface DrawingOptions extends NativeOptions {
  force?: boolean;
  acceptProposed?: boolean;
  method?: "gfn2" | "gxtb" | "gfnff";
  solvent?: string;
  unit?: "kcal/mol" | "kJ/mol" | "eV";
}

export type DrawingTsOptions = DrawingOptions & {
  rsk: string;
  arrow?: DrawingId;
  pins?: readonly (readonly [DrawingId, DrawingId])[];
  keepStereoChange?: boolean;
  /** Save full results for subsequent orbital analysis. Defaults to true. */
  keepFull?: boolean;
} & ({ output: string } | { output?: string; force: true });

export interface XyzTsOptions extends NativeOptions {
  outDir: string;
  /** Optional additional copy of report.json. */
  json?: string;
  reactant?: string;
  product?: string;
  /** One-based XYZ atom pairs, ordered from reactant to product. */
  form?: readonly (readonly [number, number])[];
  break?: readonly (readonly [number, number])[];
  method?: "gfn2" | "gxtb";
  refine?: "gxtb";
  ts?: string;
  from?: string;
  charge?: number;
  uhf?: number;
  alpb?: string;
  gbsa?: string;
  etemp?: number;
  maxIter?: number;
  /** Retry temperatures in kelvin, optionally with iteration limits as K:N. */
  scfRetry?: readonly (number | string)[];
  images?: number;
  workers?: number;
  remapHydrogens?: boolean;
  keepEndpoints?: boolean;
}

export interface PathOrbitalsOptions extends NativeOptions {
  /** A TS output directory or a native drawing. */
  from: string;
  /** Zero-based result index in a drawing. */
  result?: number;
  /** Save a new drawing with arrows placed on the selected reaction. */
  placeArrows?: string;
  /** Keep the report at this path as well as returning it. */
  json?: string;
  svg?: string;
  png?: string;
  diagram?: "energy" | "symmetry" | "wh";
  light?: boolean;
  coefficients?: boolean;
}

export interface SchemeOptions extends DrawingOptions {
  input: string;
  output: string;
  arrows?: readonly DrawingId[];
  energiesOnly?: boolean;
  freeEnergy?: boolean;
  images?: number;
  threads?: number;
}

/** Search a drawing, two XYZ endpoints or one endpoint with bond changes. */
export function ts(options: DrawingTsOptions | XyzTsOptions): Promise<PathResult>;
/** Compute or read orbitals along a saved path. */
export function pathOrbitals(options: PathOrbitalsOptions): Promise<PathResult>;
/** Write a drawing with a reaction profile and return its JSON summary. */
export function calculateScheme(options: SchemeOptions): Promise<PathResult>;
