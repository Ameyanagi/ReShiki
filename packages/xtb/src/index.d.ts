/** Browser calculations are isolated in dedicated module workers. */
export type XtbMethod = "gfn2" | "gfnff" | "gxtb";
export type Molecule =
  | string
  | { rsk: string }
  | {
      /** Atomic numbers, including hydrogens. */
      numbers: readonly number[];
      /** Cartesian coordinates in angstroms, one xyz triple per atom. */
      positions: readonly (readonly number[])[];
      charge?: number;
      /** Unpaired electrons. Defaults to the parity of the electron count. */
      uhf?: number;
    };
export interface XtbOptions {
  /** Defaults to GFN2-xTB. */
  method?: XtbMethod;
  optimize?: boolean;
  /** Up to 999 accepted steps. Applies to optimization only. */
  maxSteps?: number;
  /** Both frequency analysis and hessian request an analytic Hessian. */
  frequencies?: boolean;
  hessian?: "analytic";
  signal?: AbortSignal;
}
export interface XtbResult {
  engine: { name: string; version: string; rev: string; source: string; license: string };
  method: XtbMethod;
  /** Unpaired valence electrons used by the engine after any core-electron adjustment. */
  uhf: number;
  numbers: number[];
  /** Final positions in angstroms. */
  positions: number[][];
  /** Final energy and history in hartree. */
  energy: number;
  energies: number[];
  /** Cartesian gradient in hartree/bohr. */
  gradient: number[][];
  converged: boolean;
  steps: number;
  charges?: number[];
  /** Vibrational wavenumbers in inverse centimeters. */
  frequencies?: number[];
  hessianMethod?: "analytic";
  /** Row-major 3N by 3N matrix in hartree/bohr². */
  hessian?: number[];
}
export interface XtbSession {
  /** One desktop xTB v3 request, including its header. The reply includes any binary frames. */
  exchange(frame: Uint8Array, options?: { signal?: AbortSignal }): Promise<Uint8Array>;
  /** Stop an in-flight calculation and release this session's worker. */
  close(): void;
  readonly closed: boolean;
}
export interface Xtb {
  calculate(input: Molecule, options?: XtbOptions): Promise<XtbResult>;
  optimize(input: Molecule, options?: Omit<XtbOptions, "optimize">): Promise<XtbResult>;
  /** Editor provider hook. The editor owns the opaque job and report format. */
  runJob(request: Uint8Array, options?: { signal?: AbortSignal }): Promise<Uint8Array>;
  openSession(): XtbSession;
}
export function createXtb(options?: {
  /** Deadline per request, including worker startup. Defaults to 120000 ms. */
  timeoutMs?: number;
  /** Replacement worker entry point, served from your origin. */
  workerUrl?: string | URL;
}): Xtb;
/** Link to the engine notices, corresponding source and replacement instructions. */
export const xtbNoticesUrl: string;
/** Browser entry point, worker, loader and Wasm URLs for an unbundled service worker cache. */
export function xtbAssets(): string[];
