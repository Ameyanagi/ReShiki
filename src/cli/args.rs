//! Token parsing for the grammar in [`commands::COMMANDS`], described by
//! `reshiki --cli help`.
//!
//! Tokens stay [`OsString`]s, so paths need not be UTF-8. `--` ends the
//! options, and syntax errors are usage errors (exit 2) found before anything
//! is read or run.
use super::{
    PROGRAM,
    commands::{self, CommandSpec},
    input_format, input_formats, output_formats, render_formats,
};
use crate::{
    graphics::EnergyUnit,
    qcdata::{Spin, XtbMethod},
};
use reshiki_io::{
    orbital_scene::{DEFAULT_ISO, ISO_RANGE, Pick, Shown, Theme, View},
    qc_input::{Job, Program, Refinement, builtin_templates, recommended_templates},
};
use reshiki_xtb_jobs::conformers::{
    BASE_SEED, Config as ConformerConfig, DEFAULT_REPRESENTATIVES, DEFAULT_STARTS,
    DEFAULT_WINDOW_KCAL, Diversity, MAX_CONCURRENT_JOBS, Minimizer, Request as ConformerRequest,
};
use reshiki_xtb_worker::protocol::{
    Conventions, Method, MlipDevice, ScfRetry, ScfSettings, SolvationState, Solvent,
    SolventCorrection, SolventModel,
};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

/// A parsed command line.
#[derive(Debug, PartialEq)]
pub(crate) enum Command {
    Help {
        topic: Option<&'static CommandSpec>,
        json: bool,
    },
    Info,
    Version,
    Calc(Calc),
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    DownloadModel,
    Simulate(Simulate),
    CrystalSearch(CrystalSearch),
    Conformers(Conformers),
    Ts(Ts),
    TsRsk(TsRsk),
    TsMovie(TsMovie),
    Scheme(Scheme),
    PathOrbitals(PathOrbitals),
    Calculate(Calculate),
    ReadOutput(ReadOutput),
    Reactions {
        file: PathBuf,
        format: crate::notebook::Format,
        output: Option<PathBuf>,
        force: bool,
    },
    Tools,
    Schema(Schema),
    #[cfg(not(feature = "desktop-lite"))]
    Skill(Skill),
    Convert(Convert),
    Render(Render),
    RenderOrbital(RenderOrbital),
    Compose(Compose),
    Analyze(Input),
    PredictNmr(PredictNmr),
    ExportInput(ExportInput),
    Name(Name),
    PiecesCheck(Vec<PathBuf>),
    PiecesRender(PieceRender),
}

/// `path-orbitals`: a saved search or a `ts --out-dir` and its outputs.
#[derive(Debug, PartialEq)]
pub(crate) struct PathOrbitals {
    pub(crate) from: PathBuf,
    pub(crate) result: Option<usize>,
    pub(crate) place_arrows: Option<PathBuf>,
    pub(crate) json: Option<PathBuf>,
    pub(crate) svg: Option<PathBuf>,
    pub(crate) png: Option<PathBuf>,
    /// None picks the Path tab's: the correlation diagram when the path is labelled.
    pub(crate) view: Option<crate::path_orbitals::report::View>,
    pub(crate) light: bool,
    pub(crate) coefficients: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SimTask {
    Energy,
    Gradient,
    Optimize,
    CellOptimize,
    Frequencies,
    Md,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Simulate {
    pub(crate) file: PathBuf,
    pub(crate) batch: bool,
    pub(crate) task: SimTask,
    pub(crate) model: &'static str,
    pub(crate) method: Method,
    pub(crate) device: MlipDevice,
    pub(crate) charge: i32,
    pub(crate) uhf: Option<u32>,
    pub(crate) threads: u32,
    pub(crate) steps: usize,
    pub(crate) temperature: reshiki_xtb_jobs::periodic::MdTemperature,
    pub(crate) timestep_fs: f64,
    pub(crate) save_every: Option<usize>,
    pub(crate) tight: bool,
    pub(crate) optimizer: reshiki_xtb_jobs::periodic::PetOptimizer,
    pub(crate) seed: u64,
    pub(crate) output: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct CrystalSearch {
    pub(crate) formula: Option<String>,
    pub(crate) elements: Option<String>,
    pub(crate) formula_units: Vec<usize>,
    pub(crate) max_atoms: usize,
    pub(crate) model: &'static str,
    pub(crate) also_model: Option<&'static str>,
    pub(crate) device: MlipDevice,
    pub(crate) workers: Option<usize>,
    pub(crate) population: usize,
    pub(crate) max_relaxations_per_size: usize,
    pub(crate) steps: usize,
    pub(crate) seed: u64,
    pub(crate) random_only: bool,
    pub(crate) explore: bool,
    pub(crate) space_groups: bool,
    pub(crate) budget: Option<usize>,
    pub(crate) grow_to: Option<usize>,
    pub(crate) restack: bool,
    pub(crate) live: bool,
    pub(crate) output: PathBuf,
}

/// `calc`: the first XYZ frame and one xTB calculation.
#[derive(Debug, PartialEq)]
pub(crate) struct Calc {
    pub(crate) file: PathBuf,
    pub(crate) task: CalcTask,
    pub(crate) method: Method,
    pub(crate) gradient: bool,
    pub(crate) bond_orders: bool,
    pub(crate) charge: i32,
    pub(crate) uhf: Option<u32>,
    pub(crate) conventions: Conventions,
    pub(crate) solvent: Option<Solvent>,
    pub(crate) scf: Option<ScfSettings>,
    pub(crate) thermo_temperature_k: Option<f64>,
    /// `--threads`: the SCF uses 1 without it; the cubes use every CPU.
    pub(crate) threads: Option<u32>,
    pub(crate) cube: Option<CubeRequest>,
    /// `--localize ibo`: IBO-style localized orbitals and each occupied MO's makeup.
    pub(crate) localize: bool,
}

/// `calc --task orbitals --cube DIR`: which orbitals, how finely sampled.
#[derive(Debug, PartialEq)]
pub(crate) struct CubeRequest {
    pub(crate) dir: PathBuf,
    /// HOMO, LUMO, HOMO-n, LUMO+n or 1-based MO numbers.
    pub(crate) orbitals: Vec<String>,
    /// Grid spacing in bohr; the default coarsens to fit the app's cube reader.
    pub(crate) spacing: Option<f64>,
    /// `--esp`: also `density.cube` and `esp.cube` on one lattice.
    pub(crate) esp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalcTask {
    Energy,
    Gradient,
    Hessian,
    Orbitals,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Conformers {
    pub(crate) input: Input,
    pub(crate) request: ConformerRequest,
    pub(crate) solvent: Option<Solvent>,
    pub(crate) threads: u32,
    pub(crate) output: PathBuf,
    pub(crate) json: Option<PathBuf>,
    pub(crate) force: bool,
}

/// `ts`: mapped XYZ endpoints, or one XYZ with directed bond changes.
#[derive(Debug, PartialEq)]
pub(crate) struct Ts {
    pub(crate) device: MlipDevice,
    pub(crate) method: Method,
    pub(crate) refine: Option<Method>,
    pub(crate) ts: Option<PathBuf>,
    pub(crate) from: Option<PathBuf>,
    pub(crate) reactant: Option<PathBuf>,
    pub(crate) product: Option<PathBuf>,
    /// Pairs are canonicalized and use one-based XYZ atom numbers.
    pub(crate) form: Vec<(usize, usize)>,
    pub(crate) break_: Vec<(usize, usize)>,
    pub(crate) charge: i32,
    pub(crate) charge_explicit: bool,
    pub(crate) uhf: Option<u32>,
    /// Implicit solvent and its model. Omit for gas-phase calculations.
    pub(crate) solvent: Option<(SolventModel, &'static str)>,
    pub(crate) scf: Option<ScfSettings>,
    pub(crate) images: usize,
    pub(crate) workers: usize,
    pub(crate) remap_hydrogens: bool,
    pub(crate) keep_endpoints: bool,
    pub(crate) out_dir: Option<PathBuf>,
    pub(crate) json: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct TsMovie {
    pub from: PathBuf,
    pub result: Option<usize>,
    pub output: PathBuf,
    pub posters: Option<PathBuf>,
    pub settings: crate::path_orbitals::MovieSettings,
}

/// `scheme`: consecutive reaction arrows in an editable drawing.
#[derive(Debug, PartialEq)]
pub(crate) struct Scheme {
    pub(crate) input: PathBuf,
    pub(crate) output: PathBuf,
    pub(crate) force: bool,
    pub(crate) arrows: Vec<u64>,
    pub(crate) level: DrawingLevel,
    pub(crate) accept_proposed: bool,
    pub(crate) energies_only: bool,
    pub(crate) free_energy: bool,
    pub(crate) images: usize,
    pub(crate) threads: u32,
}

#[derive(Debug, PartialEq)]
pub(crate) struct DrawingLevel {
    pub(crate) method: Option<XtbMethod>,
    pub(crate) solvent: Option<Option<&'static str>>,
    pub(crate) unit: EnergyUnit,
}

/// `ts --rsk`: one native drawing and the choices for saving its search.
#[derive(Debug, PartialEq)]
pub(crate) struct TsRsk {
    pub(crate) input: PathBuf,
    pub(crate) output: PathBuf,
    pub(crate) force: bool,
    pub(crate) arrow: Option<u64>,
    pub(crate) method: Option<XtbMethod>,
    /// Some(None) selects the gas phase instead of the saved solvent.
    pub(crate) solvent: Option<Option<&'static str>>,
    pub(crate) unit: EnergyUnit,
    pub(crate) accept_proposed: bool,
    pub(crate) pins: Vec<(u64, u64)>,
    pub(crate) keep_stereo_change: bool,
    pub(crate) keep_full: bool,
}

impl Ts {
    #[cfg(any(feature = "xtb", feature = "mlip", test))]
    pub(crate) fn target_method(&self) -> Method {
        self.refine.unwrap_or(self.method)
    }

    /// The selected solvent model, with the target method's energy correction.
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    pub(crate) fn solvent(&self) -> Option<Solvent> {
        self.solvent.map(|(model, name)| {
            super::ts_solvent::worker(self.target_method().xtb_method(), model, name)
        })
    }

    #[cfg(any(feature = "xtb", feature = "mlip"))]
    pub(crate) fn threads_per_worker(&self) -> u32 {
        if self.target_method() == Method::Mlip && self.workers == 1 {
            reshiki_xtb_jobs::threads(0)
        } else {
            1
        }
    }

    #[cfg(any(feature = "xtb", feature = "mlip"))]
    pub(crate) fn ts_scf(&self) -> Option<ScfSettings> {
        (self.target_method() != Method::Mlip)
            .then(|| reshiki_xtb_jobs::scf::ts_settings(self.scf.clone().unwrap_or_default()))
    }

    #[cfg(any(feature = "xtb", feature = "mlip"))]
    pub(crate) fn method_key(&self) -> &'static str {
        match self.target_method() {
            Method::Gxtb => "gxtb",
            Method::Mlip => "orbmol-v2",
            _ => "gfn2",
        }
    }

    #[cfg(any(feature = "xtb", feature = "mlip"))]
    pub(crate) fn method_label(&self) -> &'static str {
        match self.target_method() {
            Method::Gxtb => "g-xTB",
            Method::Mlip => "OrbMol-v2 FP32",
            _ => "GFN2-xTB",
        }
    }
}

/// `calculate`: one XYZ file and the compact calculation tool's settings.
#[derive(Debug, PartialEq)]
pub(crate) struct Calculate {
    pub(crate) file: PathBuf,
    pub(crate) task: &'static str,
    pub(crate) method: &'static str,
    pub(crate) charge: i32,
    pub(crate) uhf: u32,
    pub(crate) solvent: Option<String>,
    pub(crate) conventions: &'static str,
    pub(crate) electronic_temperature_k: Option<f64>,
    pub(crate) accuracy: Option<f64>,
    pub(crate) max_iterations: Option<u32>,
    pub(crate) threads: Option<u32>,
    pub(crate) convergence: Option<&'static str>,
    pub(crate) fixed_atoms: Option<Vec<u32>>,
}

/// `read-output`: a quantum chemistry file and an optional zero-based job.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReadOutput {
    pub(crate) file: PathBuf,
    pub(crate) job: Option<usize>,
}

/// A schema the CLI can print without a tool host.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Schema {
    Proposal,
    Mechanism,
}

/// Where the input comes from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Source {
    File(PathBuf),
    Stdin,
    Smiles(String),
}

/// The input and its import format, one of the ops import formats.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Input {
    pub(crate) source: Source,
    pub(crate) format: String,
}

/// `predict-nmr`: one molecule and the nucleus, `1H` or `13C`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PredictNmr {
    pub(crate) input: Input,
    pub(crate) nucleus: &'static str,
}

/// `export-input`: the first Cartesian XYZ frame and calculation settings.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ExportInput {
    pub(crate) input: PathBuf,
    pub(crate) program: Program,
    pub(crate) job: Job,
    pub(crate) reactant: Option<PathBuf>,
    pub(crate) product: Option<PathBuf>,
    pub(crate) hessian: Option<PathBuf>,
    pub(crate) refinement: Option<Refinement>,
    pub(crate) method: String,
    pub(crate) basis: String,
    pub(crate) charge: i32,
    pub(crate) multiplicity: u32,
    pub(crate) cores: u32,
    pub(crate) memory_gb: u32,
    pub(crate) title: Option<String>,
    pub(crate) extra: String,
    pub(crate) output: Output,
}

/// `name`: one structure, with optional preference status in JSON.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Name {
    pub(crate) input: Input,
    pub(crate) json: bool,
    pub(crate) locants: bool,
    pub(crate) isotope_style: crate::naming::IsotopeStyle,
}

/// Where the output goes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Output {
    Stdout,
    File(PathBuf),
}

/// How SVG labels are written, passed to the tools as `svg_text`; other
/// output formats ignore it.
pub(crate) use reshiki_agent::ops::wire::SvgText;

/// The file convert and compose write: `format` is one of the ops export
/// formats.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Export {
    pub(crate) format: String,
    pub(crate) svg_text: SvgText,
    pub(crate) output: Output,
    pub(crate) pages: bool,
    pub(crate) force: bool,
    pub(crate) receipt: bool,
}

/// `convert`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Convert {
    pub(crate) editable: bool,
    pub(crate) input: Input,
    pub(crate) export: Export,
    pub(crate) labels: Option<Labels>,
}

/// `convert --nucleus NUCLEUS --labels FORMAT`: the predicted shifts to
/// write onto the atoms, and how.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Labels {
    pub(crate) nucleus: &'static str,
    pub(crate) format: String,
    pub(crate) decimals: u8,
}

/// The output formats that keep atom numbers, so `--labels` is allowed.
pub(crate) const LABEL_FORMATS: &[&str] = &["svg", "png", "pdf", "cdxml", "cdx"];

/// `render`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Render {
    pub(crate) editable: bool,
    pub(crate) input: Input,
    pub(crate) preview: Preview,
}

/// `render-orbital`: one orbital, drawn to an SVG or PNG file.
#[derive(Debug, PartialEq)]
pub(crate) struct RenderOrbital {
    pub(crate) input: OrbitalInput,
    pub(crate) output: PathBuf,
    pub(crate) png_size: Option<u32>,
    pub(crate) force: bool,
    pub(crate) shown: Shown,
    pub(crate) view: View,
}

#[derive(Debug, PartialEq)]
pub(crate) enum OrbitalInput {
    Native {
        file: PathBuf,
        result: Option<usize>,
    },
    Xyz(Box<Calc>),
}

pub(super) const DEFAULT_ORBITAL_PNG_SIZE: u32 = 1200;
/// The largest PNG edge: 64 MB of pixels.
pub(super) const MAX_ORBITAL_PNG_SIZE: u32 = 4096;

/// `pieces render`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PieceRender {
    pub(crate) file: PathBuf,
    pub(crate) dark: bool,
    pub(crate) preview: Preview,
}

/// The image to write. `width` and `height` are `None` for the tool's default.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Preview {
    pub(crate) format: String,
    pub(crate) svg_text: SvgText,
    pub(crate) output: Output,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) force: bool,
}

/// `compose`: the Proposal file, or `None` for standard input.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Compose {
    pub(crate) editable: bool,
    pub(crate) proposal: Option<PathBuf>,
    pub(crate) export: Export,
}

/// `skill`: an existing parent folder and the generated skill's identity.
#[cfg(not(feature = "desktop-lite"))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Skill {
    pub(crate) folder: PathBuf,
    pub(crate) name: String,
    pub(crate) executable: Option<PathBuf>,
    pub(crate) force: bool,
    pub(crate) receipt: bool,
}

/// Parses `name` and the tokens after it; `Err` is the usage message.
pub(crate) fn parse(name: &OsStr, rest: &[OsString]) -> Result<Command, String> {
    let lossy = name.to_string_lossy();
    if matches!(lossy.as_ref(), "--help" | "-h") {
        return help(rest);
    }
    if lossy == "--version" {
        return if rest.is_empty() {
            Ok(Command::Version)
        } else {
            Err("--version takes no arguments".into())
        };
    }
    let spec = commands::find(&lossy).ok_or_else(|| unknown_command(&lossy))?;
    match spec.name {
        "help" => help(rest),
        "info" if rest.is_empty() => Ok(Command::Info),
        "info" => Err("info takes no arguments".into()),
        "tools" if rest.is_empty() => Ok(Command::Tools),
        "tools" => Err("tools takes no arguments".into()),
        "schema" => schema(&options(spec, rest)?),
        #[cfg(not(feature = "desktop-lite"))]
        "skill" => skill(&options(spec, rest)?),
        "pieces" => pieces(spec, rest),
        "calc" => calc(&options(spec, rest)?),
        #[cfg(any(feature = "xtb", feature = "mlip"))]
        "download-model" => {
            if options(spec, rest)?.input.as_deref()
                != Some(OsStr::new(crate::mlip_download::PET.id))
            {
                return Err("download-model requires the model name pet-oam-l".into());
            }
            Ok(Command::DownloadModel)
        }
        "simulate" => simulate(&options(spec, rest)?),
        "crystal-search" => crystal_search(&options(spec, rest)?),
        "ts" if has_ts_option(spec, rest, "--animate") => {
            ts_movie(options(&commands::TS_MOVIE, rest)?)
        }
        "ts" if has_ts_option(spec, rest, "--rsk") => ts_rsk(&options(&commands::TS_RSK, rest)?),
        "ts" => ts(&options(spec, rest)?),
        "scheme" => scheme(&options(spec, rest)?),
        "conformers" => conformers(&options(spec, rest)?),
        "path-orbitals" => path_orbitals(&options(spec, rest)?),
        "calculate" => calculate(&options(spec, rest)?),
        "read-output" => read_output(&options(spec, rest)?),
        "reactions" => {
            use crate::notebook::Format;
            let options = options(spec, rest)?;
            let file = PathBuf::from(options.input.ok_or("reactions needs a drawing file")?);
            let format = match crate::compatibility::file_format(&file) {
                Some("reshiki") => Format::Rsk,
                Some("cdx") => Format::Cdx,
                Some("cdxml") => Format::Cdxml,
                _ => return Err("reactions reads .rsk, .cdx or .cdxml files".into()),
            };
            let output = options.output.filter(|path| path != "-").map(PathBuf::from);
            if let Some(path) = &output
                && !extension(path).eq_ignore_ascii_case("json")
            {
                return Err("Use -o FILE.json to keep the source drawing separate".into());
            }
            if options.force && output.is_none() {
                return Err("--force needs -o FILE.json".into());
            }
            Ok(Command::Reactions {
                file,
                format,
                output,
                force: options.force,
            })
        }
        "convert" => convert(&options(spec, rest)?),
        "render" => render(&options(spec, rest)?),
        "render-orbital" => render_orbital(&options(spec, rest)?),
        "compose" => compose(&options(spec, rest)?),
        "analyze" => input(spec.name, &options(spec, rest)?).map(Command::Analyze),
        "predict-nmr" => {
            let options = options(spec, rest)?;
            let input = input(spec.name, &options)?;
            let nucleus = options
                .nucleus
                .as_deref()
                .ok_or("predict-nmr needs --nucleus 1H or 13C")?;
            Ok(Command::PredictNmr(PredictNmr {
                input,
                nucleus: nucleus_code(nucleus)?,
            }))
        }
        "export-input" => export_input(&options(spec, rest)?),
        "name" => {
            let options = options(spec, rest)?;
            Ok(Command::Name(Name {
                input: input(spec.name, &options)?,
                json: options.json,
                locants: options.locants,
                isotope_style: match options.isotope_style.as_deref().map(OsStr::to_str) {
                    None | Some(Some("iupac")) => crate::naming::IsotopeStyle::Iupac,
                    Some(Some("boughton")) => crate::naming::IsotopeStyle::Boughton,
                    _ => return Err("--isotope-style must be iupac or boughton".into()),
                },
            }))
        }
        _ => Err(unknown_command(&lossy)),
    }
}

pub(super) fn mlip_device(value: Option<&OsStr>) -> Result<MlipDevice, String> {
    match option_text("--device", value)? {
        None | Some("auto") => Ok(MlipDevice::Auto),
        Some("cpu") => Ok(MlipDevice::Cpu),
        Some("gpu") => Ok(MlipDevice::Gpu),
        _ => Err("--device must be auto, cpu or gpu".into()),
    }
}

fn simulate(options: &Options) -> Result<Command, String> {
    let file = options
        .input
        .as_ref()
        .map(PathBuf::from)
        .filter(|p| crate::crystal::extension_format(&extension(p)) == Some("xyz"))
        .ok_or("simulate needs a .xyz or .extxyz file")?;
    let task = match option_text("--task", options.task.as_deref())? {
        None | Some("energy") => SimTask::Energy,
        Some("gradient") => SimTask::Gradient,
        Some("optimize") => SimTask::Optimize,
        Some("cell-optimize") => SimTask::CellOptimize,
        Some("frequencies") => SimTask::Frequencies,
        Some("md") => SimTask::Md,
        _ => {
            return Err(
                "--task must be energy, gradient, optimize, cell-optimize, frequencies or md"
                    .into(),
            );
        }
    };
    let (model, method) = match option_text("--model", options.model.as_deref())? {
        Some("polymer-ff") => ("polymer-ff", Method::Mlip),
        Some("mace-mp-0b3") => ("mace-mp-0b3", Method::Mlip),
        Some("pet-oam-l") => ("pet-oam-l", Method::Mlip),
        Some("gfn2") => ("gfn2", Method::Gfn2),
        Some("gfnff") => ("gfnff", Method::Gfnff),
        Some("gxtb") => ("gxtb", Method::Gxtb),
        Some(id) => (
            reshiki_mlip::find_catalog(id)
                .ok_or_else(|| format!("unknown --model `{id}`"))?
                .id,
            Method::Mlip,
        ),
        None => return Err("simulate needs --model".into()),
    };
    let device = mlip_device(options.device.as_deref())?;
    if model == "polymer-ff" && !matches!(task, SimTask::Energy | SimTask::Gradient | SimTask::Md) {
        return Err(format!(
            "{model} supports energy, gradient and md at fixed cell"
        ));
    }
    let direct_mlip = matches!(model, "mace-mp-0b3" | "pet-oam-l");
    if direct_mlip && task == SimTask::Frequencies {
        return Err(format!("{model} does not support frequencies"));
    }
    if model == "polymer-ff" && device == MlipDevice::Gpu {
        return Err("polymer-ff runs on CPU. Use --device cpu or auto".into());
    }
    if model == "mace-mp-0b3" && device == MlipDevice::Cpu {
        return Err("mace-mp-0b3 requires Metal. Use --device gpu or auto".into());
    }
    if method != Method::Mlip && device == MlipDevice::Gpu {
        return Err("--device gpu requires an ML potential".into());
    }
    if task == SimTask::CellOptimize
        && !direct_mlip
        && !reshiki_mlip::find_catalog(model).is_some_and(|m| m.periodic_capable)
    {
        return Err("--task cell-optimize needs a periodic ML potential such as orb-v3-conservative-20-omat".into());
    }
    let threads = optional_integer("--threads", options.threads.as_deref())?;
    if threads.is_some_and(|n| !(1..=64).contains(&n)) {
        return Err("--threads must be from 1 to 64".into());
    }
    let threads = if model == "pet-oam-l" {
        if threads.is_some() {
            return Err("Omit --threads for pet-oam-l. The backend manages parallelism".into());
        }
        // One driver calls the native backend, which manages its own parallelism.
        1
    } else if matches!(model, "polymer-ff" | "mace-mp-0b3") {
        let count = if model == "polymer-ff" { 1 } else { 4 };
        if threads.is_some_and(|n| n != count) {
            return Err(format!("Omit --threads for {model} or set it to {count}"));
        }
        count
    } else {
        reshiki_xtb_jobs::threads(threads.unwrap_or_default())
    };
    if options.steps.is_some()
        && !matches!(
            task,
            SimTask::Optimize | SimTask::CellOptimize | SimTask::Md
        )
    {
        return Err("--steps requires --task optimize, cell-optimize or md".into());
    }
    if task != SimTask::Md
        && (options.temperature.is_some()
            || options.temperature_schedule.is_some()
            || options.timestep_fs.is_some()
            || options.save_every.is_some()
            || options.seed.is_some())
    {
        return Err(
            "--temperature, --temperature-schedule, --timestep-fs, --save-every and --seed require --task md".into(),
        );
    }
    let temperature = if let Some(schedule) = option_text(
        "--temperature-schedule",
        options.temperature_schedule.as_deref(),
    )? {
        if options.temperature.is_some() {
            return Err("choose either --temperature or --temperature-schedule".into());
        }
        schedule
            .parse()
            .map_err(|e: &str| format!("--temperature-schedule: {e}"))?
    } else {
        let kelvin = option_text("--temperature", options.temperature.as_deref())?
            .unwrap_or("300")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.)
            .ok_or("--temperature must be finite and at least 0 K")?;
        reshiki_xtb_jobs::periodic::MdTemperature::constant(kelvin)
    };
    let scheduled = temperature.scheduled_steps();
    let steps = integer(
        "--steps",
        options.steps.as_deref(),
        scheduled.unwrap_or(if task == SimTask::Md { 100 } else { 300 }),
    )?;
    if steps == 0 {
        return Err("--steps must be at least 1".into());
    }
    if scheduled.is_some_and(|end| end != steps) {
        return Err("--steps must match the final step in --temperature-schedule".into());
    }
    let timestep_fs = option_text("--timestep-fs", options.timestep_fs.as_deref())?
        .unwrap_or(if model == "polymer-ff" { "0.5" } else { "1" })
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
        .ok_or("--timestep-fs must be finite and positive")?;
    let tight = match option_text("--convergence", options.convergence.as_deref())? {
        None => false,
        Some(_) if task != SimTask::Optimize => {
            return Err("--convergence requires --task optimize".into());
        }
        Some("normal") => false,
        Some("tight") => true,
        Some(_) => return Err("--convergence must be normal or tight".into()),
    };
    use reshiki_xtb_jobs::periodic::PetOptimizer;
    let optimizer = match option_text("--optimizer", options.optimizer.as_deref())? {
        None => PetOptimizer::Auto,
        Some(_) if model != "pet-oam-l" || task != SimTask::Optimize => {
            return Err("--optimizer requires --model pet-oam-l --task optimize".into());
        }
        Some("auto") => PetOptimizer::Auto,
        Some("anc") => PetOptimizer::Anc,
        Some("fixed30") => PetOptimizer::Fixed30,
        Some("adaptive") => PetOptimizer::Adaptive,
        Some("lbfgs") => PetOptimizer::Lbfgs,
        Some(_) => return Err("--optimizer must be auto, anc, fixed30, adaptive or lbfgs".into()),
    };
    let save_every = optional_integer("--save-every", options.save_every.as_deref())?;
    if save_every == Some(0) {
        return Err("--save-every must be at least 1".into());
    }
    let output = options
        .output
        .as_deref()
        .map(|path| {
            (!path.is_empty() && path != "-")
                .then(|| PathBuf::from(path))
                .ok_or("--out needs a file path")
        })
        .transpose()?;
    let charge = charge(options.charge.as_deref())?;
    // MACE and PET have no spin input, including for odd-electron periodic cells.
    let default_uhf = direct_mlip.then_some(0);
    let uhf = uhf(options.uhf.as_deref())?.or(default_uhf);
    if model == "pet-oam-l" && (charge != 0 || uhf != Some(0)) {
        return Err("pet-oam-l requires --charge 0 and --uhf 0".into());
    }
    if options.batch {
        if !(direct_mlip || model == "orb-v3-conservative-20-omat") || task != SimTask::Energy {
            return Err(
                "--batch requires mace-mp-0b3, pet-oam-l or orb-v3-conservative-20-omat and --task energy"
                    .into(),
            );
        }
        if output.is_some() {
            return Err("--batch does not support --out".into());
        }
        if charge != 0 || uhf != default_uhf {
            return Err(
                "--batch requires neutral cells. Omit --uhf so each frame uses the model default"
                    .into(),
            );
        }
    }
    Ok(Command::Simulate(Simulate {
        file,
        batch: options.batch,
        task,
        model,
        method,
        device,
        threads,
        charge,
        uhf,
        steps,
        temperature,
        timestep_fs,
        save_every,
        tight,
        optimizer,
        seed: integer("--seed", options.seed.as_deref(), 42)?,
        output,
    }))
}

fn crystal_search(options: &Options) -> Result<Command, String> {
    fn bounded(
        flag: &str,
        value: Option<&OsStr>,
        default: usize,
        min: usize,
        max: usize,
    ) -> Result<usize, String> {
        let n = integer(flag, value, default)?;
        if !(min..=max).contains(&n) {
            return Err(format!("{flag} must be from {min} to {max}"));
        }
        Ok(n)
    }

    fn search_model(flag: &str, value: Option<&OsStr>) -> Result<Option<&'static str>, String> {
        match option_text(flag, value)? {
            None => Ok(None),
            Some(commands::CRYSTAL_SEARCH_MODEL) => Ok(Some(commands::CRYSTAL_SEARCH_MODEL)),
            Some("mace-mp-0b3") => Ok(Some("mace-mp-0b3")),
            Some("pet-oam-l") => Ok(Some("pet-oam-l")),
            _ => Err(format!(
                "crystal-search {flag} must be orb-v3-conservative-20-omat, mace-mp-0b3 or pet-oam-l"
            )),
        }
    }

    if options.input.is_some() {
        return Err("crystal-search takes no positional input".into());
    }
    let formula = option_text("--formula", options.formula.as_deref())?;
    let elements = option_text("--elements", options.elements.as_deref())?;
    match (formula, elements) {
        (Some(_), None) if options.max_atoms.is_some() => {
            return Err("--max-atoms requires --elements".into());
        }
        (None, Some(_)) if options.formula_units.is_some() => {
            return Err("--formula-units requires --formula".into());
        }
        (Some(_), None) | (None, Some(_)) => {}
        _ => return Err("crystal-search needs exactly one of --formula or --elements".into()),
    }
    let formula_units = option_text("--formula-units", options.formula_units.as_deref())?
        .unwrap_or("1")
        .split(',')
        .map(|count| count.trim().parse::<usize>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "--formula-units needs comma-separated positive integers")?;
    if options.grow_to.is_some() && options.random_only {
        return Err("--grow-to cannot be used with --random-only".into());
    }
    if options.space_groups && options.random_only {
        return Err("--space-groups cannot be used with --random-only".into());
    }
    if options.explore && options.random_only {
        return Err("choose either --explore or --random-only".into());
    }
    if options.restack && options.grow_to.is_none() {
        return Err("--restack requires --grow-to N".into());
    }
    let device = mlip_device(options.device.as_deref())?;
    let model = search_model("--model", options.model.as_deref())?
        .unwrap_or(commands::CRYSTAL_SEARCH_MODEL);
    if model == "mace-mp-0b3" && device == MlipDevice::Cpu {
        return Err("mace-mp-0b3 requires Metal. Use --device gpu or auto".into());
    }
    let also_model = search_model("--also-model", options.also_model.as_deref())?;
    if also_model == Some(model) {
        return Err("--also-model must differ from the primary --model".into());
    }
    let output = options
        .output
        .as_deref()
        .filter(|path| !path.is_empty() && *path != "-")
        .ok_or("crystal-search needs --out DIR for a new directory")?;
    Ok(Command::CrystalSearch(CrystalSearch {
        formula: formula.map(str::to_owned),
        elements: elements.map(str::to_owned),
        formula_units,
        max_atoms: bounded("--max-atoms", options.max_atoms.as_deref(), 4, 2, 12)?,
        model,
        also_model,
        device,
        workers: options
            .workers
            .as_deref()
            .map(|v| bounded("--workers", Some(v), 1, 1, 8))
            .transpose()?,
        population: bounded("--population", options.population.as_deref(), 12, 2, 256)?,
        max_relaxations_per_size: bounded(
            "--max-relaxations-per-size",
            options.max_relaxations_per_size.as_deref(),
            48,
            1,
            10_000,
        )?,
        steps: bounded("--steps", options.steps.as_deref(), 300, 1, 2000)?,
        seed: integer("--seed", options.seed.as_deref(), 42)?,
        random_only: options.random_only,
        explore: options.explore || options.grow_to.is_some() || options.space_groups,
        space_groups: options.space_groups,
        restack: options.restack,
        grow_to: options
            .grow_to
            .as_deref()
            .map(|v| bounded("--grow-to", Some(v), 1, 1, 256))
            .transpose()?,
        budget: options
            .budget
            .as_deref()
            .map(|v| bounded("--budget", Some(v), 1, 1, usize::MAX))
            .transpose()?,
        live: options.live,
        output: PathBuf::from(output),
    }))
}

fn calc(options: &Options) -> Result<Command, String> {
    let file = options
        .input
        .as_ref()
        .filter(|file| !file.is_empty() && *file != "-")
        .map(PathBuf::from)
        .ok_or("calc needs an XYZ file: FILE.xyz")?;
    if !file
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("xyz"))
    {
        return Err("calc needs an XYZ file: FILE.xyz".into());
    }
    calc_options(file, options, true).map(Command::Calc)
}

fn calc_options(file: PathBuf, options: &Options, allow_gfnff: bool) -> Result<Calc, String> {
    let charge = charge(options.charge.as_deref())?;
    let uhf = uhf(options.uhf.as_deref())?;
    let conventions = match options.conventions.as_deref().map(OsStr::to_str) {
        None | Some(Some("axtb")) => Conventions::Axtb,
        Some(Some("xtb-6.8")) => Conventions::Xtb68,
        _ => return Err("--conventions must be axtb or xtb-6.8".into()),
    };
    let task = match options.task.as_deref().map(OsStr::to_str) {
        None | Some(Some("energy")) => CalcTask::Energy,
        Some(Some("gradient")) => CalcTask::Gradient,
        Some(Some("hessian")) => CalcTask::Hessian,
        Some(Some("orbitals")) => CalcTask::Orbitals,
        _ => return Err("--task must be energy, gradient, hessian or orbitals".into()),
    };
    if task != CalcTask::Hessian && options.thermo_temperature.is_some() {
        return Err("--thermo-temperature needs --task hessian".into());
    }
    let method = match options.method.as_deref().map(OsStr::to_str) {
        None | Some(Some("gfn2")) => Method::Gfn2,
        Some(Some("gfnff")) if allow_gfnff => Method::Gfnff,
        Some(Some("gxtb")) => Method::Gxtb,
        _ if allow_gfnff => return Err("--method must be gfn2, gfnff or gxtb".into()),
        _ => return Err("--method must be gfn2 or gxtb".into()),
    };
    let correction = match options.solvent_correction.as_deref().map(OsStr::to_str) {
        None => None,
        Some(Some("gfn2")) => Some(SolventCorrection::Gfn2),
        _ => return Err("--solvent-correction must be gfn2".into()),
    };
    let solvent = solvent(options, correction)?;
    let thermo_temperature_k = options
        .thermo_temperature
        .as_deref()
        .map(|value| {
            value
                .to_str()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| *value > 0.0 && *value <= 10_000.0)
                .ok_or("--thermo-temperature must be greater than 0 K and at most 10000 K")
        })
        .transpose()?;
    let accuracy = options
        .accuracy
        .as_deref()
        .map(|value| {
            value
                .to_str()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or("--accuracy must be finite and positive")
        })
        .transpose()?;
    let scf = scf_settings(options, accuracy)?;
    let threads = options
        .threads
        .as_deref()
        .map(|value| {
            value
                .to_str()
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|value| (1..=64).contains(value))
                .ok_or("--threads must be a whole number from 1 to 64")
        })
        .transpose()?;
    let dir = options
        .cube
        .as_deref()
        .map(|dir| {
            (!dir.is_empty() && dir != "-")
                .then(|| PathBuf::from(dir))
                .ok_or("--cube needs a directory path")
        })
        .transpose()?;
    if options.esp && method == Method::Gfnff {
        return Err("--esp needs --method gfn2 or gxtb; GFN-FF has no electron density".into());
    }
    let cube = match dir {
        None if options.orbitals.is_some() || options.spacing.is_some() || options.esp => {
            return Err("--orbitals, --spacing and --esp need --cube DIR".into());
        }
        None => None,
        Some(_) if task != CalcTask::Orbitals => {
            return Err("--cube needs --task orbitals".into());
        }
        Some(dir) => Some(CubeRequest {
            dir,
            orbitals: match options.orbitals.as_deref() {
                None if options.esp => vec![],
                None => vec!["HOMO".into(), "LUMO".into()],
                // HOMO, HOMO-n, LUMO, LUMO+n or an MO number, with the app's U+2212
                // minus accepted as copied, so each file name is known before the run.
                // Numbers parse as u32, so 007 is MO 7 and an overflow is refused.
                Some(list) => list
                    .to_str()
                    .and_then(|list| {
                        list.split(',')
                            .map(|name| {
                                let name = name.trim().replace('−', "-");
                                let digits = name.find(|c: char| c.is_ascii_digit());
                                let (kind, digits) = name.split_at(digits.unwrap_or(name.len()));
                                match (kind.to_ascii_lowercase().as_str(), digits.parse::<u32>()) {
                                    ("homo" | "lumo", _) if digits.is_empty() => Some(name.clone()),
                                    ("" | "homo-" | "lumo+", Ok(n @ 1..)) => {
                                        Some(format!("{kind}{n}"))
                                    }
                                    _ => None,
                                }
                            })
                            .collect()
                    })
                    .ok_or("--orbitals must be a comma-separated list such as HOMO,LUMO+1,7")?,
            },
            spacing: options
                .spacing
                .as_deref()
                .map(|value| {
                    value
                        .to_str()
                        .and_then(|value| value.parse::<f64>().ok())
                        .filter(|value| (0.05..=1.).contains(value))
                        .ok_or("--spacing must be from 0.05 to 1 bohr")
                })
                .transpose()?,
            esp: options.esp,
        }),
    };
    let localize = match options.localize.as_deref().map(OsStr::to_str) {
        None => false,
        Some(Some("ibo")) if task == CalcTask::Orbitals => true,
        Some(Some("ibo")) => return Err("--localize needs --task orbitals".into()),
        _ => return Err("--localize must be ibo".into()),
    };
    Ok(Calc {
        file,
        task,
        method,
        gradient: options.gradient,
        bond_orders: options.wbo,
        charge,
        uhf,
        conventions,
        solvent,
        scf,
        thermo_temperature_k,
        threads,
        cube,
        localize,
    })
}

fn render_orbital(options: &Options) -> Result<Command, String> {
    let file = options
        .input
        .as_ref()
        .map(PathBuf::from)
        .ok_or("render-orbital needs a .rsk or .xyz file")?;
    let input = match extension(&file).to_ascii_lowercase().as_str() {
        "rsk" => {
            for (flag, value) in [
                ("--method", &options.method),
                ("--charge", &options.charge),
                ("--uhf", &options.uhf),
                ("--alpb", &options.alpb),
            ] {
                if value.is_some() {
                    return Err(format!("{flag} is only for .xyz input"));
                }
            }
            OrbitalInput::Native {
                file,
                result: optional_integer("--result", options.result.as_deref())?,
            }
        }
        "xyz" => {
            if options.result.is_some() {
                return Err("--result is only for .rsk input".into());
            }
            let mut calc = calc_options(file, options, false)?;
            calc.task = CalcTask::Orbitals;
            OrbitalInput::Xyz(Box::new(calc))
        }
        _ => return Err("render-orbital needs a .rsk or .xyz file".into()),
    };
    let output = options
        .output
        .as_ref()
        .map(PathBuf::from)
        .ok_or("render-orbital needs -o OUT.svg or -o OUT.png")?;
    let size = integer("--size", options.size.as_deref(), DEFAULT_ORBITAL_PNG_SIZE)?;
    if !(1..=MAX_ORBITAL_PNG_SIZE).contains(&size) {
        return Err(format!(
            "--size must be from 1 to {MAX_ORBITAL_PNG_SIZE} pixels"
        ));
    }
    let png_size = match extension(&output).to_ascii_lowercase().as_str() {
        "svg" => None,
        "png" => Some(size),
        _ => return Err("render-orbital output must have a .svg or .png extension".into()),
    };
    let orbital = orbital_pick(option_text("--orbital", options.orbital.as_deref())?)?;
    let spin = match option_text("--spin", options.spin.as_deref())? {
        None => None,
        Some("alpha") => Some(Spin::Alpha),
        Some("beta") => Some(Spin::Beta),
        _ => return Err("--spin must be alpha or beta".into()),
    };
    let iso = isovalue(options.iso.as_deref())?;
    let rotation = option_text("--rotation", options.rotation.as_deref())?
        .map(|value| quaternion("--rotation", value))
        .transpose()?;
    let theme = match option_text("--theme", options.theme.as_deref())? {
        None | Some("light") => Theme::Light,
        Some("dark") => Theme::Dark,
        _ => return Err("--theme must be light or dark".into()),
    };
    let background = option_text("--background", options.background.as_deref())?;
    if background.is_some_and(|value| {
        !value
            .strip_prefix('#')
            .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    }) {
        return Err("--background must be a #rrggbb color".into());
    }
    Ok(Command::RenderOrbital(RenderOrbital {
        input,
        output,
        png_size,
        force: options.force,
        shown: Shown {
            orbital,
            spin,
            iso,
            colors: None,
        },
        view: View {
            rotation,
            theme,
            background: background.map(str::to_owned),
            ..View::default()
        },
    }))
}

fn isovalue(value: Option<&OsStr>) -> Result<f32, String> {
    option_text("--iso", value)?
        .map(|s| {
            s.parse::<f32>()
                .ok()
                .filter(|iso| ISO_RANGE.contains(iso))
                .ok_or_else(|| "--iso must be a number from 0.005 to 0.2".to_owned())
        })
        .transpose()
        .map(|iso| iso.unwrap_or(DEFAULT_ISO))
}

fn quaternion(flag: &str, value: &str) -> Result<[f32; 4], String> {
    let invalid = || format!("{flag} must be a nonzero quaternion W,X,Y,Z");
    let mut parts = value.split(',');
    let mut q = [0_f32; 4];
    for part in &mut q {
        *part = parts
            .next()
            .and_then(|v| v.trim().parse().ok())
            .ok_or_else(invalid)?;
    }
    let norm = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if parts.next().is_some() || !norm.is_finite() || norm < 1e-6 {
        return Err(invalid());
    }
    Ok(q)
}

fn orbital_pick(value: Option<&str>) -> Result<Pick, String> {
    let value = value.unwrap_or("HOMO").trim();
    if let Some(index) = value.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
        return Ok(Pick::Index(index));
    }
    let name = value.to_ascii_uppercase().replace('−', "-");
    if matches!(name.as_str(), "HOMO" | "LUMO") {
        return Ok(Pick::Name(name));
    }
    for (prefix, frontier) in [("HOMO-", "HOMO"), ("LUMO+", "LUMO")] {
        if let Some(offset) = name.strip_prefix(prefix)
            && !offset.is_empty()
            && offset.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(offset) = offset.parse::<u32>()
        {
            return Ok(Pick::Name(if offset == 0 {
                frontier.into()
            } else {
                format!("{prefix}{offset}")
            }));
        }
    }
    Err("--orbital must be HOMO, LUMO, HOMO-n, LUMO+n or a 1-based MO number".into())
}

fn scf_settings(options: &Options, accuracy: Option<f64>) -> Result<Option<ScfSettings>, String> {
    let temperature = |name, value: &OsStr| {
        value
            .to_str()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .ok_or_else(|| format!("{name} must be finite and at least 0 K"))
    };
    let iterations = |name, value: &OsStr| {
        value
            .to_str()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| *value > 0)
            .ok_or_else(|| format!("{name} must be a whole number from 1 to 4294967295"))
    };
    let electronic_temperature_k = options
        .etemp
        .as_deref()
        .map(|value| temperature("--etemp", value))
        .transpose()?;
    let max_iterations = options
        .max_iter
        .as_deref()
        .map(|value| iterations("--max-iter", value))
        .transpose()?;
    let mut retries = Vec::with_capacity(options.scf_retry.len());
    for retry in &options.scf_retry {
        let text = retry.to_str().ok_or("--scf-retry must be K or K:N")?;
        let (kelvin, count) = text
            .split_once(':')
            .map_or((text, None), |(kelvin, count)| (kelvin, Some(count)));
        let kelvin = temperature("--scf-retry temperature", OsStr::new(kelvin))?;
        if electronic_temperature_k.is_some_and(|initial| kelvin < initial) {
            return Err("--scf-retry temperature must be at least the explicit --etemp".into());
        }
        retries.push(ScfRetry {
            electronic_temperature_k: Some(kelvin),
            max_iterations: count
                .map(|value| iterations("--scf-retry iterations", OsStr::new(value)))
                .transpose()?,
        });
    }
    Ok(
        if electronic_temperature_k.is_some()
            || accuracy.is_some()
            || max_iterations.is_some()
            || !retries.is_empty()
        {
            Some(ScfSettings {
                accuracy,
                electronic_temperature_k,
                max_iterations,
                retries,
            })
        } else {
            None
        },
    )
}

fn solvent(
    options: &Options,
    correction: Option<SolventCorrection>,
) -> Result<Option<Solvent>, String> {
    Ok(match (&options.alpb, &options.gbsa) {
        (Some(_), Some(_)) => return Err("--alpb and --gbsa cannot be combined".into()),
        (None, None) => {
            if correction.is_some() {
                return Err("--solvent-correction needs --alpb or --gbsa".into());
            }
            None
        }
        (alpb, gbsa) => {
            let (model, name) = match (alpb, gbsa) {
                (Some(name), _) => (SolventModel::Alpb, name),
                (_, Some(name)) => (SolventModel::Gbsa, name),
                _ => return Err("a solvent name is required".into()),
            };
            let name = name
                .to_str()
                .filter(|name| !name.trim().is_empty())
                .ok_or("the solvent name must be nonempty UTF-8 text")?;
            Some(Solvent {
                model,
                name: name.into(),
                state: SolvationState::Gsolv,
                correction,
            })
        }
    })
}

fn charge(value: Option<&OsStr>) -> Result<i32, &'static str> {
    optional_integer("--charge", value)
        .map(|charge| charge.unwrap_or_default())
        .map_err(|_| "--charge must be a whole number in the signed 32-bit range")
}

fn uhf(value: Option<&OsStr>) -> Result<Option<u32>, &'static str> {
    optional_integer("--uhf", value)
        .map_err(|_| "--uhf must be a nonnegative whole number in the unsigned 32-bit range")
}

/// Find the mode switch without interpreting XYZ option values as flags.
fn has_ts_option(spec: &CommandSpec, tokens: &[OsString], flag: &str) -> bool {
    let mut tokens = tokens.iter();
    while let Some(token) = tokens.next() {
        if token == "--" {
            break;
        }
        if token == flag {
            return true;
        }
        if spec
            .options
            .iter()
            .chain(commands::TS_RSK.options)
            .chain(commands::TS_MOVIE.options)
            .any(|option| token == option.flag && option.value.is_some())
        {
            tokens.next();
        }
    }
    false
}

fn ts_movie(o: Options) -> Result<Command, String> {
    use crate::path_orbitals::{MovieSettings as Settings, MovieTrack as Track};
    if o.input.is_some() {
        return Err("ts --animate reads the directory or drawing named by --from".into());
    }
    let path = |flag: &str, s: OsString| {
        if s.is_empty() || s == "-" {
            Err(format!("{flag} needs a path"))
        } else {
            Ok(PathBuf::from(s))
        }
    };
    let from = path(
        "--from",
        o.from.ok_or("ts --animate needs --from DIR or FILE.rsk")?,
    )?;
    let output = path("--animate", o.animate.ok_or("Missing movie path")?)?;
    if !extension(&output).eq_ignore_ascii_case("mp4") {
        return Err("--animate needs an MP4 path ending in .mp4".into());
    }
    let posters = o.posters.map(|v| path("--posters", v)).transpose()?;
    if posters.as_ref() == Some(&output) {
        return Err("Use separate paths for the MP4 file and poster directory".into());
    }
    let result = optional_integer("--result", o.result.as_deref())?;
    let size = option_text("--size", o.size.as_deref())?.unwrap_or("1920x1080");
    let (width, height) = size
        .split_once(['x', 'X'])
        .and_then(|(w, h)| Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?)))
        .filter(|&(w, h)| {
            w.is_multiple_of(2)
                && h.is_multiple_of(2)
                && (320..=3840).contains(&w)
                && (180..=2160).contains(&h)
                && w >= h
        })
        .ok_or("--size needs even landscape dimensions from 320x180 through 3840x2160")?;
    let rotation = match option_text("--camera", o.camera.as_deref())? {
        None | Some("fit-reacting-atoms") => None,
        Some(value) => {
            let q = quaternion("--camera", value)?;
            let norm = q.iter().map(|v| v * v).sum::<f32>().sqrt();
            Some(q.map(|v| v / norm))
        }
    };
    if !matches!(
        option_text("--background", o.background.as_deref())?,
        None | Some("white")
    ) {
        return Err("H.264 MP4 supports an opaque background. Use --background white.".into());
    }
    let fps = integer::<u16>("--fps", o.fps.as_deref(), 30)?;
    if !(1..=60).contains(&fps) {
        return Err("--fps must be from 1 to 60".into());
    }
    let seconds = |name: &str, value: Option<&OsStr>, default: f64| {
        option_text(name, value)?
            .map(|v| {
                v.parse::<f64>()
                    .ok()
                    .filter(|v| (0.0..=60.).contains(v))
                    .ok_or_else(|| format!("{name} needs a number of seconds from 0 to 60"))
            })
            .transpose()
            .map(|s| s.unwrap_or(default))
    };
    let duration = seconds("--duration", o.duration.as_deref(), 6.)?;
    let hold = seconds("--ts-hold", o.ts_hold.as_deref(), 0.6)?;
    if (duration * f64::from(fps)).round() < (hold * f64::from(fps)).round().max(1.) + 2. {
        return Err("Choose a duration and TS hold that leave time for both endpoints".into());
    }
    if o.movie_tracks.len() > 4 {
        return Err("Choose at most four orbitals for a movie".into());
    }
    let mut tracks = Vec::new();
    for (localized, name) in o.movie_tracks {
        let name = name
            .into_string()
            .map_err(|_| "Orbital names must be UTF-8")?;
        if name.trim().is_empty() {
            return Err("Choose a named orbital or localized rank".into());
        }
        tracks.push(if localized {
            Track::Localized(name)
        } else {
            Track::Canonical(name)
        });
    }
    if tracks.is_empty() && o.iso.is_some() {
        return Err("--iso needs --orbital or --localized".into());
    }
    let iso = isovalue(o.iso.as_deref())?;
    Ok(Command::TsMovie(TsMovie {
        from,
        result,
        output,
        posters,
        settings: Settings {
            size: [width, height],
            fps,
            duration,
            hold,
            rotation,
            iso,
            tracks,
        },
    }))
}

fn ts_rsk(options: &Options) -> Result<Command, String> {
    if options.input.is_some() {
        return Err("ts --rsk takes one drawing, supplied after --rsk".into());
    }
    let file_path = |value: &OsStr| {
        let path = Path::new(value);
        path.extension()
            .and_then(OsStr::to_str)
            .is_some_and(crate::compatibility::is_native_extension)
            .then(|| path.to_owned())
    };
    let input = options
        .rsk
        .as_deref()
        .and_then(file_path)
        .ok_or("ts --rsk needs a drawing file (.rsk)")?;
    let output = match options.output.as_deref() {
        Some(path) => file_path(path).ok_or("-o needs a drawing file (.rsk)")?,
        None if options.force => input.clone(),
        None => return Err("ts --rsk needs -o OUT.rsk or --force to save in place".into()),
    };
    let id = |text: &str| text.parse::<u64>().ok().filter(|&id| id > 0);
    let arrow = option_text("--arrow", options.arrow.as_deref())?
        .map(|text| id(text).ok_or("--arrow needs a positive drawing arrow ID"))
        .transpose()?;
    let pins = options
        .pins
        .iter()
        .map(|pin| {
            pin.to_str()
                .and_then(|text| text.split_once(':'))
                .and_then(|(a, b)| Some((id(a)?, id(b)?)))
                .filter(|(a, b)| a != b)
                .ok_or_else(|| {
                    format!(
                        "--pin needs two distinct positive drawing atom IDs as A:B, got `{}`",
                        pin.to_string_lossy()
                    )
                })
        })
        .collect::<Result<_, _>>()?;
    let DrawingLevel {
        method,
        solvent,
        unit,
    } = drawing_level(options)?;
    Ok(Command::TsRsk(TsRsk {
        input,
        output,
        force: options.force,
        arrow,
        method,
        solvent,
        unit,
        accept_proposed: options.accept_proposed,
        pins,
        keep_stereo_change: options.keep_stereo_change,
        keep_full: options.keep_full,
    }))
}

fn drawing_level(options: &Options) -> Result<DrawingLevel, String> {
    let method = match option_text("--method", options.method.as_deref())? {
        None => None,
        Some("gfn2") => Some(XtbMethod::Gfn2Xtb),
        Some("gxtb") => Some(XtbMethod::GXtb),
        Some("gfnff") => Some(XtbMethod::GfnFf),
        _ => return Err("--method must be gfn2, gxtb or gfnff".into()),
    };
    let solvent = option_text("--solvent", options.solvent.as_deref())?
        .map(|name| {
            if name.eq_ignore_ascii_case("gas") {
                return Ok(None);
            }
            crate::science::SOLVENTS
                .into_iter()
                .find(|solvent| solvent.eq_ignore_ascii_case(name))
                .map(Some)
                .ok_or_else(|| {
                    format!(
                        "--solvent must be gas or one of {}",
                        crate::science::SOLVENTS.join(", ")
                    )
                })
        })
        .transpose()?;
    let unit = option_text("--unit", options.unit.as_deref())?
        .map(|name| {
            EnergyUnit::ALL
                .into_iter()
                .find(|unit| unit.label().eq_ignore_ascii_case(name))
                .ok_or("--unit must be kcal/mol, kJ/mol or eV")
        })
        .transpose()?
        .unwrap_or_default();
    Ok(DrawingLevel {
        method,
        solvent,
        unit,
    })
}

fn scheme(options: &Options) -> Result<Command, String> {
    let native = |path: &OsStr| {
        let path = Path::new(path);
        path.extension()
            .and_then(OsStr::to_str)
            .is_some_and(crate::compatibility::is_native_extension)
            .then(|| path.to_owned())
    };
    let input = options
        .input
        .as_deref()
        .and_then(native)
        .ok_or("scheme needs a drawing file (.rsk)")?;
    let output = options
        .output
        .as_deref()
        .and_then(native)
        .ok_or("scheme needs -o OUT.rsk")?;
    let mut arrows = Vec::new();
    if let Some(ids) = option_text("--arrows", options.arrows.as_deref())? {
        for token in ids.split(',') {
            let id = token
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|&id| id > 0)
                .ok_or("--arrows needs positive drawing IDs separated by commas")?;
            if arrows.contains(&id) {
                return Err("--arrows must not repeat an arrow ID".into());
            }
            arrows.push(id);
        }
    }
    let images = crate::reactions::review::path_images(
        option_text("--images", options.images.as_deref())?
            .unwrap_or(crate::reactions::review::DEFAULT_PATH_POINTS),
    )?;
    if options.energies_only && options.images.is_some() {
        return Err("--images requires a barrier search".into());
    }
    let threads = optional_integer("--threads", options.threads.as_deref())?.unwrap_or(1);
    if !(1..=64).contains(&threads) {
        return Err("--threads must be a whole number from 1 to 64".into());
    }
    Ok(Command::Scheme(Scheme {
        input,
        output,
        arrows,
        level: drawing_level(options)?,
        images,
        threads,
        force: options.force,
        accept_proposed: options.accept_proposed,
        energies_only: options.energies_only,
        free_energy: options.free_energy,
    }))
}

fn conformers(options: &Options) -> Result<Command, String> {
    let mut input = input("conformers", options)?;
    if options.from.is_none()
        && let Source::File(path) = &input.source
        && ["sdf", "sd"]
            .iter()
            .any(|ext| extension(path).eq_ignore_ascii_case(ext))
    {
        input.format = "mol".into();
    }
    let minimizer = match option_text("--minimizer", options.minimizer.as_deref())? {
        None | Some("mmff94s") => Minimizer::Mmff94s,
        Some("mmff94") => Minimizer::Mmff94,
        Some("uff") => Minimizer::Uff,
        Some("gfnff") => Minimizer::GfnFf,
        Some("gfn2") => Minimizer::Gfn2,
        _ => return Err("--minimizer must be mmff94s, mmff94, uff, gfnff or gfn2".into()),
    };
    let method = match option_text("--method", options.method.as_deref())? {
        None | Some("gfn2") => crate::qcdata::XtbMethod::Gfn2Xtb,
        Some("gxtb") => crate::qcdata::XtbMethod::GXtb,
        Some("gfnff") => crate::qcdata::XtbMethod::GfnFf,
        _ => return Err("--method must be gfn2, gxtb or gfnff".into()),
    };
    let solvent = solvent(options, None)?;
    if solvent.is_some()
        && !reshiki_xtb_jobs::method::supports_solvent(minimizer.effective_method(method))
    {
        return Err("GFN-FF does not support --alpb or --gbsa".into());
    }
    let diversity = match option_text("--diversity", options.diversity.as_deref())? {
        None => Diversity::default(),
        Some(label) => Diversity::ALL
            .into_iter()
            .find(|choice| choice.label() == label)
            .ok_or("--diversity must be fine, normal or coarse")?,
    };
    let window = match option_text("--window", options.window.as_deref())? {
        None => DEFAULT_WINDOW_KCAL,
        Some(value) => value
            .parse()
            .map_err(|_| "--window must be a number in kcal/mol")?,
    };
    let representatives = integer(
        "--representatives",
        options.representatives.as_deref(),
        DEFAULT_REPRESENTATIVES,
    )?;
    let mut config = ConformerConfig::new(
        integer("--starts", options.starts.as_deref(), DEFAULT_STARTS)?,
        minimizer,
        diversity,
        window,
        representatives,
        integer("--per-cluster", options.per_cluster.as_deref(), 1)?,
    )?;
    let seed = integer("--seed", options.seed.as_deref(), BASE_SEED)?;
    if !(0..=reshiki_io::geometry::GENERATION_SEED_MAX).contains(&seed) {
        return Err(format!(
            "--seed must be from 0 to {}",
            reshiki_io::geometry::GENERATION_SEED_MAX
        ));
    }
    config.seed = seed;
    let keep = integer("--keep", options.keep.as_deref(), DEFAULT_REPRESENTATIVES)?;
    if keep == 0 {
        return Err("--keep must be at least 1".into());
    }
    let threads = optional_integer("--threads", options.threads.as_deref())?;
    if threads.is_some_and(|n| !(1..=MAX_CONCURRENT_JOBS).contains(&n)) {
        return Err(format!("--threads must be from 1 to {MAX_CONCURRENT_JOBS}"));
    }
    let output = options
        .output
        .as_deref()
        .filter(|path| !path.is_empty() && *path != "-")
        .map(PathBuf::from)
        .ok_or("conformers needs -o OUT.xyz")?;
    let json = options
        .json_file
        .as_deref()
        .map(|path| {
            (!path.is_empty() && path != "-")
                .then(|| PathBuf::from(path))
                .ok_or("--json needs a file path")
        })
        .transpose()?;
    Ok(Command::Conformers(Conformers {
        input,
        request: ConformerRequest {
            config,
            method,
            object: optional_integer("--object", options.object.as_deref())?,
            charge: optional_integer("--charge", options.charge.as_deref())?,
            uhf: uhf(options.uhf.as_deref())?,
            keep: Some(keep),
        },
        solvent,
        threads: reshiki_xtb_jobs::threads(threads.unwrap_or_default()),
        output,
        json,
        force: options.force,
    }))
}

fn ts(options: &Options) -> Result<Command, String> {
    if options.input.is_some() {
        return Err("ts takes no positional input; use --reactant or --product".into());
    }
    let path = |flag, value: Option<&OsStr>| {
        value
            .map(|value| {
                if value.is_empty() || value == "-" {
                    Err(format!("{flag} needs a file or directory path"))
                } else {
                    Ok(PathBuf::from(value))
                }
            })
            .transpose()
    };
    let method = match option_text("--method", options.method.as_deref())? {
        None | Some("gfn2") => Method::Gfn2,
        Some("gxtb") => Method::Gxtb,
        Some("orbmol-v2") => Method::Mlip,
        _ => return Err("--method must be gfn2, gxtb or orbmol-v2".into()),
    };
    let device = mlip_device(options.device.as_deref())?;
    let scf = scf_settings(options, None)?;
    if method == Method::Mlip {
        if scf.is_some() || options.alpb.is_some() || options.gbsa.is_some() {
            return Err("OrbMol-v2 TS searches do not use ALPB, GBSA or SCF settings".into());
        }
    } else if options.device.is_some() {
        return Err("--device requires --method orbmol-v2 for TS searches".into());
    }
    let refine = match option_text("--refine", options.refine.as_deref())? {
        None => None,
        Some("gxtb") => Some(Method::Gxtb),
        _ => return Err("--refine must be gxtb".into()),
    };
    let ts = path("--ts", options.ts.as_deref())?;
    let from = path("--from", options.from.as_deref())?;
    if refine.is_none() && (ts.is_some() || from.is_some()) {
        return Err("--ts and --from require --refine gxtb".into());
    }
    if refine.is_some() && options.method.is_some() {
        return Err(
            "--method cannot be combined with --refine; the refinement method is gxtb".into(),
        );
    }
    if refine.is_some() && ts.is_none() == from.is_none() {
        return Err("--refine gxtb requires exactly one of --ts TS.xyz or --from DIR".into());
    }
    let reactant = path("--reactant", options.reactant.as_deref())?;
    let product = path("--product", options.product.as_deref())?;
    let has_edits = !options.form.is_empty() || !options.break_.is_empty();
    if options.remap_hydrogens && has_edits {
        return Err(
            "--remap-hydrogens requires two XYZ endpoints without --form or --break".into(),
        );
    }
    if from.is_some()
        && (reactant.is_some()
            || product.is_some()
            || has_edits
            || options.remap_hydrogens
            || options.keep_endpoints)
    {
        return Err("--from reads source endpoints; do not combine it with endpoint, bond, --keep-endpoints or remapping options".into());
    }
    if refine.is_some() && (options.keep_endpoints || options.remap_hydrogens) {
        return Err("refinement requires relaxed endpoints and the original atom map; omit --keep-endpoints and --remap-hydrogens".into());
    }
    if method == Method::Gxtb && options.keep_endpoints {
        return Err("g-xTB requires relaxed endpoints; omit --keep-endpoints".into());
    }
    match (&reactant, &product, has_edits) {
        (None, None, false) if from.is_some() => {}
        (None, None, _) => return Err("ts needs --reactant or --product".into()),
        (Some(_), Some(_), true) => {
            return Err("--form and --break require exactly one XYZ endpoint".into());
        }
        (Some(_), None, false) | (None, Some(_), false) => {
            return Err("one XYZ endpoint requires at least one --form or --break".into());
        }
        _ => {}
    }
    let form = ts_pairs("--form", &options.form)?;
    let break_ = ts_pairs("--break", &options.break_)?;
    if let Some(&(i, j)) = form.iter().find(|pair| break_.contains(pair)) {
        return Err(format!(
            "atom pair {i}-{j} cannot be both formed and broken"
        ));
    }
    let solvent = super::ts_solvent::parse(options.alpb.as_deref(), options.gbsa.as_deref())?;
    let count = |value: Option<&OsStr>, flag, min, max| {
        value
            .map(|value| {
                value
                    .to_str()
                    .and_then(|text| text.parse::<usize>().ok())
                    .filter(|value| (min..=max).contains(value))
                    .ok_or_else(|| format!("{flag} must be a whole number from {min} to {max}"))
            })
            .transpose()
    };
    let images = count(
        options.images.as_deref(),
        "--images",
        5,
        crate::qcdata::MAX_TS_IMAGES,
    )?
    .unwrap_or_else(|| reshiki_optimize::ts::TsOptions::default().images);
    let workers = count(options.workers.as_deref(), "--workers", 1, 8)?.unwrap_or_else(|| {
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        if method == Method::Mlip {
            1
        } else {
            4.min(cpus).min(images - 2)
        }
    });
    Ok(Command::Ts(Ts {
        device,
        method,
        refine,
        ts,
        from,
        reactant,
        product,
        form,
        break_,
        charge: charge(options.charge.as_deref())?,
        charge_explicit: options.charge.is_some(),
        uhf: uhf(options.uhf.as_deref())?,
        solvent,
        scf,
        images,
        workers,
        remap_hydrogens: options.remap_hydrogens,
        keep_endpoints: options.keep_endpoints,
        out_dir: path("--out-dir", options.out_dir.as_deref())?,
        json: path("--json", options.json_file.as_deref())?,
    }))
}

fn path_orbitals(options: &Options) -> Result<Command, String> {
    use crate::path_orbitals::report::View;
    if options.input.is_some() {
        return Err("path-orbitals takes no positional input; use --from DIR or FILE.rsk".into());
    }
    let path = |flag: &str, value: Option<&OsStr>| match value {
        Some(value) if value.is_empty() || value == "-" => {
            Err(format!("{flag} needs a file or directory path"))
        }
        value => Ok(value.map(PathBuf::from)),
    };
    let view = match option_text("--diagram", options.diagram.as_deref())? {
        None => None,
        Some("energy") => Some(View::Energy),
        Some("symmetry") => Some(View::Symmetry),
        Some("wh") => Some(View::Wh),
        _ => return Err("--diagram must be energy, symmetry or wh".into()),
    };
    Ok(Command::PathOrbitals(PathOrbitals {
        from: path("--from", options.from.as_deref())?
            .ok_or("path-orbitals needs --from DIR or FILE.rsk")?,
        result: optional_integer("--result", options.result.as_deref())?,
        place_arrows: path("--place-arrows", options.place_arrows.as_deref())?,
        json: path("--json", options.json_file.as_deref())?,
        svg: path("--svg", options.svg.as_deref())?,
        png: path("--png", options.png.as_deref())?,
        view,
        light: options.light,
        coefficients: options.coefficients,
    }))
}

fn ts_pairs(flag: &str, values: &[OsString]) -> Result<Vec<(usize, usize)>, String> {
    fn atom(text: &str) -> Option<usize> {
        if !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        text.parse::<usize>().ok().filter(|&value| value > 0)
    }
    values
        .iter()
        .map(|value| {
            let pair = value.to_str().and_then(|text| {
                let (i, j) = text.split_once('-')?;
                Some((atom(i)?, atom(j)?))
            });
            match pair {
                Some((i, j)) if i != j => Ok((i.min(j), i.max(j))),
                _ => Err(format!(
                    "{flag} needs two distinct positive atom numbers as I-J, got `{}`",
                    value.to_string_lossy()
                )),
            }
        })
        .collect()
}

fn calculate(options: &Options) -> Result<Command, String> {
    let file = options
        .input
        .as_ref()
        .filter(|file| !file.is_empty() && *file != "-")
        .map(PathBuf::from)
        .filter(|file| {
            file.extension()
                .and_then(OsStr::to_str)
                .is_some_and(|extension| extension.eq_ignore_ascii_case("xyz"))
        })
        .ok_or("calculate needs an XYZ file: FILE.xyz")?;
    let task = match option_text("--task", options.task.as_deref())? {
        None | Some("energy") => "energy",
        Some("optimize") => "optimize",
        Some("frequencies") => "frequencies",
        Some("opt+freq") => "opt+freq",
        _ => return Err("--task must be energy, optimize, frequencies or opt+freq".into()),
    };
    let method = match option_text("--method", options.method.as_deref())? {
        None | Some("gfn2") => "gfn2",
        Some("gxtb") => "gxtb",
        Some("gfnff") => "gfnff",
        _ => return Err("--method must be gfn2, gxtb or gfnff".into()),
    };
    let conventions = match option_text("--conventions", options.conventions.as_deref())? {
        None | Some("axtb") => "axtb",
        Some("xtb-6.8") => "xtb-6.8",
        _ => return Err("--conventions must be axtb or xtb-6.8".into()),
    };
    let uhf = integer("--uhf", options.uhf.as_deref(), 0_u32)?;
    if uhf == u32::MAX {
        return Err("--uhf is too large for a spin multiplicity".into());
    }
    let solvent = option_text("--solvent", options.solvent.as_deref())?
        .map(|text| {
            if text.trim().is_empty() {
                Err("--solvent needs a nonempty name")
            } else {
                Ok(text.to_owned())
            }
        })
        .transpose()?;
    let electronic_temperature_k = option_text("--etemp", options.etemp.as_deref())?
        .map(|text| {
            text.parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && *value >= 0.0)
                .ok_or("--etemp must be finite and at least 0 K")
        })
        .transpose()?;
    let accuracy = option_text("--accuracy", options.accuracy.as_deref())?
        .map(|text| {
            text.parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or("--accuracy must be finite and positive")
        })
        .transpose()?;
    let max_iterations = option_text("--max-iter", options.max_iter.as_deref())?
        .map(|text| {
            text.parse::<u32>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or("--max-iter must be a whole number from 1 to 4294967295")
        })
        .transpose()?;
    let threads = option_text("--threads", options.threads.as_deref())?
        .map(|text| {
            text.parse::<u32>()
                .ok()
                .filter(|value| (1..=64).contains(value))
                .ok_or("--threads must be a whole number from 1 to 64")
        })
        .transpose()?;
    let convergence = match option_text("--convergence", options.convergence.as_deref())? {
        None => None,
        Some("normal") => Some("normal"),
        Some("tight") => Some("tight"),
        _ => return Err("--convergence must be normal or tight".into()),
    };
    let fixed_atoms = option_text("--fix", options.fix.as_deref())?
        .map(|text| {
            let mut atoms = Vec::new();
            for atom in text.split(',') {
                let atom = atom
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|atom| *atom > 0)
                    .ok_or("--fix must list atom numbers starting at 1, separated by commas")?;
                if atoms.contains(&atom) {
                    return Err("--fix atom numbers must be unique");
                }
                atoms.push(atom);
            }
            Ok(atoms)
        })
        .transpose()?;
    if !matches!(task, "optimize" | "opt+freq") {
        if convergence.is_some() {
            return Err("--convergence requires --task optimize or opt+freq".into());
        }
        if fixed_atoms.is_some() {
            return Err("--fix requires --task optimize or opt+freq".into());
        }
    }
    Ok(Command::Calculate(Calculate {
        file,
        task,
        method,
        charge: integer("--charge", options.charge.as_deref(), 0)?,
        uhf,
        solvent,
        conventions,
        electronic_temperature_k,
        accuracy,
        max_iterations,
        threads,
        convergence,
        fixed_atoms,
    }))
}

fn read_output(options: &Options) -> Result<Command, String> {
    let file = options
        .input
        .as_ref()
        .filter(|file| !file.is_empty() && *file != "-")
        .map(PathBuf::from)
        .ok_or("read-output needs a file: FILE")?;
    let job = option_text("--job", options.job.as_deref())?
        .map(|text| {
            text.parse::<usize>()
                .map_err(|_| "--job must be a nonnegative whole number")
        })
        .transpose()?;
    Ok(Command::ReadOutput(ReadOutput { file, job }))
}

fn pieces(spec: &CommandSpec, rest: &[OsString]) -> Result<Command, String> {
    let Some((sub, tokens)) = rest.split_first() else {
        return Err("pieces needs a subcommand: check or render".into());
    };
    match sub.to_str() {
        Some("check") => pieces_check(tokens),
        Some("render") => {
            let mut options = parse_options("pieces render", spec, tokens)?;
            let file = options.input.take().ok_or("pieces render needs a FILE")?;
            options.to.get_or_insert_with(|| "svg".into());
            Ok(Command::PiecesRender(PieceRender {
                file: file.into(),
                dark: options.dark,
                preview: preview(&options)?,
            }))
        }
        _ => Err(format!(
            "unknown pieces subcommand `{}`; the subcommands are check and render",
            sub.to_string_lossy()
        )),
    }
}

/// `pieces check FILE…`: one or more files.
fn pieces_check(files: &[OsString]) -> Result<Command, String> {
    let mut paths = Vec::new();
    let mut options_ended = false;
    for token in files {
        if !options_ended && token == "--" {
            options_ended = true;
        } else if !options_ended && token.to_string_lossy().starts_with('-') {
            return Err(format!("unknown option `{}`", token.to_string_lossy()));
        } else {
            paths.push(PathBuf::from(token));
        }
    }
    if paths.is_empty() {
        return Err("pieces check needs at least one FILE".into());
    }
    Ok(Command::PiecesCheck(paths))
}

/// The usage message for a command name that is not in the table.
fn unknown_command(name: &str) -> String {
    if cfg!(feature = "desktop-lite") && name == "skill" {
        return "skill needs full ReShiki. ReShiki Lite has no MCP server for agents to use."
            .into();
    }
    format!("unknown command `{name}`; run `{PROGRAM} --cli help`")
}

/// The usage message for an option `command` does not take: a file command's
/// flag names the command; any other flag, such as help's --json, stays an
/// unknown option there, as it was before another command took it. `name`
/// is excluded from FILE_COMMANDS to preserve these errors for --json.
fn foreign_option(command: &str, token: &OsStr) -> String {
    if command == "ts --rsk" && token == "--gbsa" {
        return "ts --rsk uses the drawing’s ALPB level. Use --solvent NAME or run ts with XYZ input for GBSA.".into();
    }
    match commands::FILE_COMMANDS
        .iter()
        .flat_map(|command| command.options)
        .find(|option| token == option.flag)
    {
        Some(known) => format!("{command} does not take {}", known.flag),
        None => format!("unknown option `{}`", token.to_string_lossy()),
    }
}

/// `help [--json] [COMMAND]`; without `--json`, keep the original grammar.
fn help(rest: &[OsString]) -> Result<Command, String> {
    let mut json = false;
    let mut topics = Vec::new();
    for token in rest {
        if token == "--json" {
            if json {
                return Err("--json given more than once".into());
            }
            json = true;
        } else {
            topics.push(token);
        }
    }
    let [topic] = topics.as_slice() else {
        return if topics.is_empty() {
            Ok(Command::Help { topic: None, json })
        } else {
            Err("help takes at most one command".into())
        };
    };
    let name = topic.to_string_lossy();
    let topic = commands::COMMANDS
        .iter()
        .find(|spec| spec.name == name)
        .ok_or_else(|| unknown_command(&name))?;
    Ok(Command::Help {
        topic: Some(topic),
        json,
    })
}

/// `schema NAME`; reuse the standard option and positional-input errors.
fn schema(options: &Options) -> Result<Command, String> {
    let name = options
        .input
        .as_ref()
        .ok_or("schema needs a name: proposal or mechanism")?
        .to_string_lossy();
    match name.as_ref() {
        "proposal" => Ok(Command::Schema(Schema::Proposal)),
        "mechanism" => Ok(Command::Schema(Schema::Mechanism)),
        _ => Err(format!(
            "unknown schema `{name}`; supported: proposal, mechanism"
        )),
    }
}

/// The tokens after a command.
#[derive(Default)]
struct Options {
    /// INPUT, PROPOSAL, FILE or `-`.
    input: Option<OsString>,
    smiles: Option<OsString>,
    from: Option<OsString>,
    to: Option<OsString>,
    output: Option<OsString>,
    width: Option<OsString>,
    height: Option<OsString>,
    orbital: Option<OsString>,
    animate: Option<OsString>,
    movie_tracks: Vec<(bool, OsString)>,
    camera: Option<OsString>,
    duration: Option<OsString>,
    ts_hold: Option<OsString>,
    posters: Option<OsString>,
    fps: Option<OsString>,
    spin: Option<OsString>,
    iso: Option<OsString>,
    result: Option<OsString>,
    place_arrows: Option<OsString>,
    rotation: Option<OsString>,
    theme: Option<OsString>,
    background: Option<OsString>,
    size: Option<OsString>,
    #[cfg(not(feature = "desktop-lite"))]
    name: Option<OsString>,
    #[cfg(not(feature = "desktop-lite"))]
    executable: Option<OsString>,
    isotope_style: Option<OsString>,
    nucleus: Option<OsString>,
    labels: Option<OsString>,
    decimals: Option<OsString>,
    program: Option<OsString>,
    job: Option<OsString>,
    template: Option<OsString>,
    method: Option<OsString>,
    refine: Option<OsString>,
    ts: Option<OsString>,
    basis: Option<OsString>,
    refinement_method: Option<OsString>,
    refinement_basis: Option<OsString>,
    charge: Option<OsString>,
    multiplicity: Option<OsString>,
    cores: Option<OsString>,
    memory_gb: Option<OsString>,
    title: Option<OsString>,
    extra: Option<OsString>,
    uhf: Option<OsString>,
    object: Option<OsString>,
    minimizer: Option<OsString>,
    starts: Option<OsString>,
    window: Option<OsString>,
    representatives: Option<OsString>,
    diversity: Option<OsString>,
    per_cluster: Option<OsString>,
    keep: Option<OsString>,
    seed: Option<OsString>,
    conventions: Option<OsString>,
    task: Option<OsString>,
    batch: bool,
    save_every: Option<OsString>,
    timestep_fs: Option<OsString>,
    temperature: Option<OsString>,
    temperature_schedule: Option<OsString>,
    steps: Option<OsString>,
    device: Option<OsString>,
    model: Option<OsString>,
    also_model: Option<OsString>,
    formula: Option<OsString>,
    elements: Option<OsString>,
    formula_units: Option<OsString>,
    max_atoms: Option<OsString>,
    population: Option<OsString>,
    max_relaxations_per_size: Option<OsString>,
    random_only: bool,
    explore: bool,
    space_groups: bool,
    budget: Option<OsString>,
    grow_to: Option<OsString>,
    restack: bool,
    live: bool,
    alpb: Option<OsString>,
    gbsa: Option<OsString>,
    solvent_correction: Option<OsString>,
    etemp: Option<OsString>,
    thermo_temperature: Option<OsString>,
    accuracy: Option<OsString>,
    max_iter: Option<OsString>,
    scf_retry: Vec<OsString>,
    threads: Option<OsString>,
    reactant: Option<OsString>,
    product: Option<OsString>,
    hessian: Option<OsString>,
    form: Vec<OsString>,
    break_: Vec<OsString>,
    images: Option<OsString>,
    workers: Option<OsString>,
    remap_hydrogens: bool,
    keep_endpoints: bool,
    rsk: Option<OsString>,
    arrow: Option<OsString>,
    arrows: Option<OsString>,
    energies_only: bool,
    free_energy: bool,
    pins: Vec<OsString>,
    unit: Option<OsString>,
    accept_proposed: bool,
    keep_stereo_change: bool,
    keep_full: bool,
    out_dir: Option<OsString>,
    cube: Option<OsString>,
    localize: Option<OsString>,
    orbitals: Option<OsString>,
    spacing: Option<OsString>,
    json_file: Option<OsString>,
    solvent: Option<OsString>,
    convergence: Option<OsString>,
    optimizer: Option<OsString>,
    fix: Option<OsString>,
    svg: Option<OsString>,
    png: Option<OsString>,
    diagram: Option<OsString>,
    svg_text: SvgText,
    no_editable_drawing: bool,
    pages: bool,
    dark: bool,
    force: bool,
    receipt: bool,
    json: bool,
    locants: bool,
    gradient: bool,
    wbo: bool,
    esp: bool,
    light: bool,
    coefficients: bool,
}

/// Splits `tokens` into the command's options and one positional input.
fn options(spec: &CommandSpec, tokens: &[OsString]) -> Result<Options, String> {
    parse_options(spec.name, spec, tokens)
}

fn parse_options(
    command: &str,
    spec: &CommandSpec,
    tokens: &[OsString],
) -> Result<Options, String> {
    let mut options = Options::default();
    let mut seen: Vec<&str> = Vec::new();
    let mut ended = false;
    let mut tokens = tokens.iter();
    while let Some(token) = tokens.next() {
        if !ended && token == "--" {
            ended = true;
            continue;
        }
        if ended || token == "-" || !token.as_encoded_bytes().starts_with(b"-") {
            if options.input.is_some() {
                return Err(format!(
                    "{command} takes one input; unexpected `{}`",
                    token.to_string_lossy()
                ));
            }
            options.input = Some(token.clone());
            continue;
        }
        let Some(option) = spec.options.iter().find(|option| token == option.flag) else {
            return Err(foreign_option(command, token));
        };
        let name = option.flag;
        let movie_track =
            command == commands::TS_MOVIE.name && matches!(name, "--orbital" | "--localized");
        if !movie_track
            && !matches!(name, "--scf-retry" | "--form" | "--break" | "--pin")
            && seen.contains(&name)
        {
            return Err(format!("{name} given more than once"));
        }
        seen.push(name);
        if option.value.is_some() {
            // The next token is the value, whatever it looks like.
            let value = tokens
                .next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))?;
            match name {
                "--smiles" => options.smiles = Some(value),
                "--from" => options.from = Some(value),
                "--to" => options.to = Some(value),
                "--width" => options.width = Some(value),
                "--height" => options.height = Some(value),
                _ if movie_track => options.movie_tracks.push((name == "--localized", value)),
                "--animate" => options.animate = Some(value),
                "--camera" => options.camera = Some(value),
                "--duration" => options.duration = Some(value),
                "--ts-hold" => options.ts_hold = Some(value),
                "--posters" => options.posters = Some(value),
                "--fps" => options.fps = Some(value),
                "--orbital" => options.orbital = Some(value),
                "--spin" => options.spin = Some(value),
                "--iso" => options.iso = Some(value),
                "--result" => options.result = Some(value),
                "--place-arrows" => options.place_arrows = Some(value),
                "--rotation" => options.rotation = Some(value),
                "--theme" => options.theme = Some(value),
                "--background" => options.background = Some(value),
                "--size" => options.size = Some(value),
                #[cfg(not(feature = "desktop-lite"))]
                "--name" => options.name = Some(value),
                #[cfg(not(feature = "desktop-lite"))]
                "--executable" => options.executable = Some(value),
                "--isotope-style" => options.isotope_style = Some(value),
                "--nucleus" => options.nucleus = Some(value),
                "--labels" => options.labels = Some(value),
                "--decimals" => options.decimals = Some(value),
                "--program" => options.program = Some(value),
                "--job" => options.job = Some(value),
                "--template" => options.template = Some(value),
                "--method" => options.method = Some(value),
                "--refine" => options.refine = Some(value),
                "--ts" => options.ts = Some(value),
                "--basis" => options.basis = Some(value),
                "--refinement-method" => options.refinement_method = Some(value),
                "--refinement-basis" => options.refinement_basis = Some(value),
                "--charge" => options.charge = Some(value),
                "--multiplicity" => options.multiplicity = Some(value),
                "--cores" => options.cores = Some(value),
                "--memory-gb" => options.memory_gb = Some(value),
                "--title" => options.title = Some(value),
                "--extra" => options.extra = Some(value),
                "--uhf" => options.uhf = Some(value),
                "--object" => options.object = Some(value),
                "--minimizer" => options.minimizer = Some(value),
                "--starts" => options.starts = Some(value),
                "--window" => options.window = Some(value),
                "--representatives" => options.representatives = Some(value),
                "--diversity" => options.diversity = Some(value),
                "--per-cluster" => options.per_cluster = Some(value),
                "--keep" => options.keep = Some(value),
                "--seed" => options.seed = Some(value),
                "--conventions" => options.conventions = Some(value),
                "--task" => options.task = Some(value),
                "--save-every" => options.save_every = Some(value),
                "--timestep-fs" => options.timestep_fs = Some(value),
                "--temperature" => options.temperature = Some(value),
                "--temperature-schedule" => options.temperature_schedule = Some(value),
                "--steps" => options.steps = Some(value),
                "--device" => options.device = Some(value),
                "--model" => options.model = Some(value),
                "--also-model" => options.also_model = Some(value),
                "--formula" => options.formula = Some(value),
                "--elements" => options.elements = Some(value),
                "--formula-units" => options.formula_units = Some(value),
                "--max-atoms" => options.max_atoms = Some(value),
                "--population" => options.population = Some(value),
                "--grow-to" => options.grow_to = Some(value),
                "--budget" => options.budget = Some(value),
                "--max-relaxations-per-size" => options.max_relaxations_per_size = Some(value),
                "--alpb" => options.alpb = Some(value),
                "--gbsa" => options.gbsa = Some(value),
                "--solvent-correction" => options.solvent_correction = Some(value),
                "--etemp" => options.etemp = Some(value),
                "--thermo-temperature" => options.thermo_temperature = Some(value),
                "--accuracy" => options.accuracy = Some(value),
                "--max-iter" => options.max_iter = Some(value),
                "--scf-retry" => options.scf_retry.push(value),
                "--threads" => options.threads = Some(value),
                "--rsk" => options.rsk = Some(value),
                "--arrow" => options.arrow = Some(value),
                "--arrows" => options.arrows = Some(value),
                "--pin" => options.pins.push(value),
                "--unit" => options.unit = Some(value),
                "--reactant" => options.reactant = Some(value),
                "--product" => options.product = Some(value),
                "--hessian" => options.hessian = Some(value),
                "--form" => options.form.push(value),
                "--break" => options.break_.push(value),
                "--images" => options.images = Some(value),
                "--workers" => options.workers = Some(value),
                "--out-dir" => options.out_dir = Some(value),
                "--cube" => options.cube = Some(value),
                "--localize" => options.localize = Some(value),
                "--orbitals" => options.orbitals = Some(value),
                "--spacing" => options.spacing = Some(value),
                "--json" => options.json_file = Some(value),
                "--solvent" => options.solvent = Some(value),
                "--convergence" => options.convergence = Some(value),
                "--optimizer" => options.optimizer = Some(value),
                "--fix" => options.fix = Some(value),
                "--svg" => options.svg = Some(value),
                "--png" => options.png = Some(value),
                "--diagram" => options.diagram = Some(value),
                "--svg-text" => {
                    options.svg_text = match value.to_str() {
                        Some("live") => SvgText::Live,
                        Some("outline") => SvgText::Outline,
                        _ => return Err("--svg-text must be live or outline".into()),
                    };
                }
                _ => options.output = Some(value),
            }
        } else {
            match name {
                "--no-editable-drawing" => options.no_editable_drawing = true,
                "--pages" => options.pages = true,
                "--dark" => options.dark = true,
                "--force" => options.force = true,
                "--receipt" => options.receipt = true,
                "--json" => options.json = true,
                "--locants" => options.locants = true,
                "--gradient" => options.gradient = true,
                "--random-only" => options.random_only = true,
                "--explore" => options.explore = true,
                "--space-groups" => options.space_groups = true,
                "--restack" => options.restack = true,
                "--live" => options.live = true,
                "--batch" => options.batch = true,
                "--wbo" => options.wbo = true,
                "--esp" => options.esp = true,
                "--remap-hydrogens" => options.remap_hydrogens = true,
                "--keep-endpoints" => options.keep_endpoints = true,
                "--accept-proposed" => options.accept_proposed = true,
                "--energies-only" => options.energies_only = true,
                "--free-energy" => options.free_energy = true,
                "--keep-stereo-change" => options.keep_stereo_change = true,
                "--keep-full" => options.keep_full = true,
                "--light" => options.light = true,
                "--coefficients" => options.coefficients = true,
                _ => {}
            }
        }
    }
    Ok(options)
}

/// A portable Agent Skill name, also used as exactly one directory component.
#[cfg(not(feature = "desktop-lite"))]
pub(super) fn valid_skill_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && !name.contains("claude")
        && !name.contains("anthropic")
}

/// `skill`: the folder that receives NAME, the name and the executable path.
#[cfg(not(feature = "desktop-lite"))]
fn skill(options: &Options) -> Result<Command, String> {
    if let Some(input) = &options.input {
        return Err(format!(
            "skill takes no input; unexpected `{}`",
            input.to_string_lossy()
        ));
    }
    let folder = options
        .output
        .as_ref()
        .filter(|path| !path.is_empty() && *path != "-")
        .ok_or("skill writes a folder; pass -o FOLDER")?;
    let name = options
        .name
        .as_deref()
        .unwrap_or(OsStr::new(commands::DEFAULT_SKILL_NAME))
        .to_str()
        .ok_or("--name must be UTF-8")?;
    if !valid_skill_name(name) {
        let message = "--name must be 1-64 lowercase letters, digits or hyphens, with no leading, \
trailing or double hyphen, and cannot contain claude or anthropic";
        return Err(message.into());
    }
    let executable = options
        .executable
        .as_ref()
        .map(|path| {
            let text = path.to_str().ok_or("--executable must be UTF-8")?;
            if text.chars().any(char::is_control) {
                return Err("--executable must not contain control characters");
            }
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err("--executable must be an absolute path");
            }
            Ok(path)
        })
        .transpose()?;
    Ok(Command::Skill(Skill {
        folder: PathBuf::from(folder),
        name: name.into(),
        executable,
        force: options.force,
        receipt: options.receipt,
    }))
}

/// The one input source and its format.
fn input(command: &str, options: &Options) -> Result<Input, String> {
    let source = match (&options.input, &options.smiles) {
        (Some(_), Some(_)) => {
            return Err(format!(
                "{command} takes one input: INPUT, - or --smiles, not both"
            ));
        }
        (None, None) => {
            return Err(format!(
                "{command} needs an input: a file, - for standard input, or --smiles TEXT"
            ));
        }
        (Some(path), None) if path == "-" => Source::Stdin,
        (Some(path), None) => Source::File(PathBuf::from(path)),
        (None, Some(text)) => Source::Smiles(
            text.to_str()
                .ok_or("--smiles text must be UTF-8")?
                .to_owned(),
        ),
    };
    // `auto` detects supported molecular formats from their contents. It must
    // not turn a known crystal path into the SMILES fallback. An explicit
    // supported format still overrides a misleading filename.
    if let Source::File(path) = &source
        && options.from.as_deref().is_none_or(|from| from == "auto")
        && let Some(format) = crate::compatibility::file_format(path)
        && crate::crystal::is_crystal_format(format)
    {
        return Err(unsupported_crystal_input(command, format));
    }
    let format = match (&source, &options.from) {
        (Source::Smiles(_), Some(_)) => {
            return Err("--smiles cannot be combined with --from".into());
        }
        (Source::Smiles(_), None) => "smiles".to_owned(),
        (Source::Stdin, None) => {
            return Err("reading standard input (-) needs --from FORMAT".into());
        }
        (Source::File(path), None) => input_format(&extension(path)).to_owned(),
        (_, Some(from)) => {
            let from = from.to_string_lossy();
            let formats = input_formats();
            if !formats.contains(&from.as_ref()) {
                if let Some(format) = crate::crystal::extension_format(&from) {
                    return Err(unsupported_crystal_input(command, format));
                }
                return Err(format!(
                    "unknown input format `{from}`; supported: {}",
                    formats.join(", ")
                ));
            }
            from.into_owned()
        }
    };
    Ok(Input { source, format })
}

fn unsupported_crystal_input(command: &str, format: &str) -> String {
    if (command, format) == ("conformers", "xyz") {
        return "conformers needs bonds and does not accept XYZ input".into();
    }
    format!(
        "{command} does not support crystal input ({format}); supported input formats: {}",
        input_formats().join(", ")
    )
}

/// The extension as the app reads it: empty unless it is UTF-8.
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_owned()
}

/// `convert`: the input, then the file to write and the labels.
fn convert(options: &Options) -> Result<Command, String> {
    let input = input("convert", options)?;
    let export = export(options)?;
    if options.decimals.is_some() && options.labels.is_none() {
        return Err("--decimals needs --labels value, numbers, ppm or both".into());
    }
    let labels = match (&options.nucleus, &options.labels) {
        (None, None) => None,
        (_, None) => return Err("--nucleus needs --labels value, numbers, ppm or both".into()),
        (None, _) => return Err("--labels needs --nucleus 1H or 13C".into()),
        (Some(nucleus), Some(format)) => {
            let format = format
                .to_str()
                .filter(|format| crate::nmr::LabelFormat::from_code(format).is_some())
                .ok_or("--labels must be value, numbers, ppm or both")?;
            if !LABEL_FORMATS.contains(&export.format.as_str()) {
                return Err(format!(
                    "--labels needs an output that keeps atom numbers: {}",
                    LABEL_FORMATS.join(", ")
                ));
            }
            let nucleus = nucleus_code(nucleus)?;
            let decimals = match &options.decimals {
                None => crate::nmr::default_decimals(crate::nmr::Nucleus::from_code(nucleus)),
                Some(value) => value
                    .to_str()
                    .and_then(|text| text.parse::<u8>().ok())
                    .filter(|decimals| *decimals <= crate::nmr::MAX_DECIMALS)
                    .ok_or("--decimals must be a whole number from 0 to 4")?,
            };
            Some(Labels {
                nucleus,
                format: format.to_owned(),
                decimals,
            })
        }
    };
    Ok(Command::Convert(Convert {
        editable: !options.no_editable_drawing,
        input,
        export,
        labels,
    }))
}

/// A `--nucleus` value: `1H` or `13C`, never Rust's `H1` or `C13`.
fn nucleus_code(nucleus: &OsStr) -> Result<&'static str, String> {
    nucleus
        .to_str()
        .and_then(crate::nmr::Nucleus::from_code)
        .map(crate::nmr::Nucleus::code)
        .ok_or_else(|| "--nucleus must be 1H or 13C".into())
}

fn export_input(options: &Options) -> Result<Command, String> {
    let input = options
        .input
        .as_ref()
        .ok_or("export-input needs INPUT.xyz")?;
    if input == "-" {
        return Err("export-input needs an XYZ file path".into());
    }
    let program = match options.program.as_deref().and_then(OsStr::to_str) {
        Some("gaussian") => Program::Gaussian,
        Some("orca") => Program::Orca,
        Some("gamess") => Program::Gamess,
        Some("xyz") => Program::Xyz,
        _ => return Err("--program must be gaussian, orca, gamess or xyz".into()),
    };
    if options.template.is_some() && (options.method.is_some() || options.basis.is_some()) {
        return Err("--template cannot be combined with --method or --basis".into());
    }
    if options.method.is_some() != options.basis.is_some() {
        return Err("--method and --basis must be given together".into());
    }
    let templates = builtin_templates();
    let recommended = recommended_templates(program);
    let template = if options.template.is_some() {
        integer("--template", options.template.as_deref(), 1_usize)?
            .checked_sub(1)
            .and_then(|index| templates.get(index))
            .ok_or_else(|| format!("--template must be from 1 to {}", templates.len()))?
    } else {
        recommended.first().unwrap_or(&templates[0])
    };
    if template.only.is_some_and(|only| only != program) {
        return Err(format!("{} is available only for ORCA", template.name));
    }
    let job = match option_text("--job", options.job.as_deref())? {
        Some(text) => Job::parse(text)
            .ok_or_else(|| format!("Unknown --job. See {PROGRAM} --cli help export-input."))?,
        None => template.job,
    };
    let path = |flag, value: Option<&OsStr>| {
        value
            .map(|value| {
                if value.is_empty() || value == "-" {
                    Err(format!("{flag} needs a file path"))
                } else {
                    Ok(PathBuf::from(value))
                }
            })
            .transpose()
    };
    let reactant = path("--reactant", options.reactant.as_deref())?;
    let product = path("--product", options.product.as_deref())?;
    let hessian = path("--hessian", options.hessian.as_deref())?;
    if matches!(
        (program, job),
        (Program::Gaussian, Job::Qst2 | Job::Qst3) | (Program::Orca, Job::NebTs)
    ) {
        let missing = match (&reactant, &product) {
            (None, None) => Some("--reactant and --product"),
            (None, Some(_)) => Some("--reactant"),
            (Some(_), None) => Some("--product"),
            (Some(_), Some(_)) => None,
        };
        if let Some(missing) = missing {
            return Err(format!("{} requires {missing}", job.label()));
        }
    } else if reactant.is_some() || product.is_some() {
        return Err("--reactant and --product require Gaussian qst2/qst3 or ORCA neb-ts".into());
    }
    if hessian.is_some()
        && !(program == Program::Orca && matches!(job, Job::TransitionState | Job::Irc))
    {
        return Err("--hessian requires --program orca with --job ts or irc".into());
    }
    let output = match &options.output {
        None => Output::Stdout,
        Some(path) if path == "-" => Output::Stdout,
        Some(path) if path.is_empty() => return Err("--out needs a file path".into()),
        Some(path) => Output::File(path.into()),
    };
    if output == Output::Stdout
        && (hessian.is_some() || (program == Program::Orca && job == Job::NebTs))
    {
        return Err("use --out PATH to write the main input and its companion files".into());
    }
    let template = if matches!(job, Job::ExcitedStates | Job::Nmr | Job::TwoLevel)
        && options.template.is_none()
        && options.method.is_none()
    {
        recommended
            .iter()
            .find(|template| template.job == job)
            .unwrap_or(template)
    } else {
        template
    };
    let refinement_method =
        option_text("--refinement-method", options.refinement_method.as_deref())?;
    let refinement_basis = option_text("--refinement-basis", options.refinement_basis.as_deref())?;
    let refinement = if refinement_method.is_some() || refinement_basis.is_some() {
        if job != Job::TwoLevel {
            return Err("Refinement options require --job two-level".into());
        }
        let defaults = Refinement::for_program(program);
        let method = refinement_method.unwrap_or(&defaults.method);
        let basis = refinement_basis.unwrap_or(&defaults.basis);
        let extra = if method == defaults.method && basis == defaults.basis {
            defaults.extra
        } else {
            String::new()
        };
        Some(Refinement {
            method: method.into(),
            basis: basis.into(),
            extra,
        })
    } else {
        None
    };
    let method = option_text("--method", options.method.as_deref())?.unwrap_or(&template.method);
    let basis = option_text("--basis", options.basis.as_deref())?.unwrap_or(&template.basis);
    Ok(Command::ExportInput(ExportInput {
        input: input.into(),
        program,
        job,
        reactant,
        product,
        hessian,
        refinement,
        method: method.into(),
        basis: basis.into(),
        charge: integer("--charge", options.charge.as_deref(), 0)?,
        multiplicity: integer("--multiplicity", options.multiplicity.as_deref(), 1)?,
        cores: integer("--cores", options.cores.as_deref(), template.cores)?,
        memory_gb: integer(
            "--memory-gb",
            options.memory_gb.as_deref(),
            template.memory_gb,
        )?,
        title: option_text("--title", options.title.as_deref())?.map(str::to_owned),
        extra: option_text("--extra", options.extra.as_deref())?
            .unwrap_or(&template.extra)
            .into(),
        output,
    }))
}

fn option_text<'a>(flag: &str, value: Option<&'a OsStr>) -> Result<Option<&'a str>, String> {
    value
        .map(|value| {
            value
                .to_str()
                .ok_or_else(|| format!("{flag} must be UTF-8"))
        })
        .transpose()
}

fn integer<T: std::str::FromStr>(
    flag: &str,
    value: Option<&OsStr>,
    default: T,
) -> Result<T, String> {
    optional_integer(flag, value).map(|value| value.unwrap_or(default))
}

fn optional_integer<T: std::str::FromStr>(
    flag: &str,
    value: Option<&OsStr>,
) -> Result<Option<T>, String> {
    option_text(flag, value)?
        .map(|text| {
            text.parse()
                .map_err(|_| format!("{flag} must be a whole number"))
        })
        .transpose()
}

/// `render`: the input, the image format and destination, then the size.
fn render(options: &Options) -> Result<Command, String> {
    Ok(Command::Render(Render {
        editable: !options.no_editable_drawing,
        input: input("render", options)?,
        preview: preview(options)?,
    }))
}

fn preview(options: &Options) -> Result<Preview, String> {
    let (format, output) = destination(options, render_formats())?;
    Ok(Preview {
        format,
        svg_text: options.svg_text,
        output,
        width: side("--width", options.width.as_deref())?,
        height: side("--height", options.height.as_deref())?,
        force: options.force,
    })
}

/// `compose`: the Proposal file or `-`, then the file to write.
fn compose(options: &Options) -> Result<Command, String> {
    let proposal = match &options.input {
        None => {
            return Err("compose needs a proposal: a JSON file, or - for standard input".into());
        }
        Some(path) if path == "-" => None,
        Some(path) => Some(PathBuf::from(path)),
    };
    let export = export(options)?;
    Ok(Command::Compose(Compose {
        editable: !options.no_editable_drawing,
        proposal,
        export,
    }))
}

/// A `--width` or `--height` value: a `u32`, which the render tool then
/// checks against its limits.
fn side(name: &str, value: Option<&OsStr>) -> Result<Option<u32>, String> {
    let parse = |value: &OsStr| {
        let number = value.to_str().and_then(|text| text.parse().ok());
        number.ok_or_else(|| {
            format!(
                "{name} must be a whole number of pixels, not `{}`",
                value.to_string_lossy()
            )
        })
    };
    value.map(parse).transpose()
}

/// The file convert and compose write: the format and destination, then
/// `--pages` for pdf only and `--receipt` only with `-o FILE`.
fn export(options: &Options) -> Result<Export, String> {
    let (format, output) = destination(options, &output_formats())?;
    if options.pages && format != "pdf" {
        return Err("--pages is valid only with pdf output".into());
    }
    if options.receipt && output == Output::Stdout {
        return Err("--receipt needs -o FILE".into());
    }
    Ok(Export {
        format,
        svg_text: options.svg_text,
        output,
        pages: options.pages,
        force: options.force,
        receipt: options.receipt,
    })
}

/// Where the output goes and its format, one of `formats`: `--to`, or the
/// extension of `-o FILE` (`.smi` is smiles).
fn destination(options: &Options, formats: &[&str]) -> Result<(String, Output), String> {
    let output = match &options.output {
        Some(path) if path == "-" => Output::Stdout,
        Some(path) if path.is_empty() => return Err("-o needs a file name".into()),
        Some(path) => Output::File(PathBuf::from(path)),
        None => Output::Stdout,
    };
    let format = match (&options.to, &output) {
        (Some(to), _) => to.to_string_lossy().into_owned(),
        (None, Output::File(path)) => match extension_lossy(path) {
            Some(extension) if extension == "smi" => "smiles".to_owned(),
            Some(extension) => extension,
            None => {
                return Err(format!(
                    "cannot tell the output format of `{}`; pass --to FORMAT",
                    path.display()
                ));
            }
        },
        (None, Output::Stdout) => {
            return Err("writing to standard output needs --to FORMAT".into());
        }
    };
    if !formats.contains(&format.as_str()) {
        return Err(format!(
            "unsupported output format `{format}`; supported: {}",
            formats.join(", ")
        ));
    }
    Ok((format, output))
}

/// The lowercased extension of an output path, if it has one.
fn extension_lossy(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_string_lossy().to_ascii_lowercase();
    (!extension.is_empty()).then_some(extension)
}
