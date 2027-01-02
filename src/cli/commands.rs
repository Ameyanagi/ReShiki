//! The command grammar and help text for `reshiki --cli`.
use super::{
    ERROR_PREFIX, FAILURE, SUCCESS, USAGE, USAGE_PREFIX, WARNING_PREFIX, edition_help,
    heap::{DEFAULT_HEAP_MIB, HEAP_MIB, HEAP_VARIABLE, PET_MAX_AUTO_HEAP_MIB},
    input_formats, io,
    mcp_usage::{HEAP_MEANING, HEAP_UNIT, heap_environment_help},
    output_formats, render_formats,
};
use reshiki_agent::{
    ops::budget::Budgets,
    stability::{GUIDE_URL, NOTICE},
};
use reshiki_process_heap::RESOURCE_EXIT;
use reshiki_xtb_jobs::conformers::{
    BASE_SEED, DEFAULT_REPRESENTATIVES, DEFAULT_STARTS, DEFAULT_WINDOW_KCAL,
};
use serde_json::{Map, Value, json};

/// One option accepted by a command.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OptionSpec {
    pub(crate) flag: &'static str,
    /// The value name, or `None` for an option that takes no value.
    pub(crate) value: Option<&'static str>,
    pub(crate) help: &'static str,
    /// The value the command uses when the option is absent, if it has one.
    pub(crate) default: Option<fn() -> Value>,
    /// The argument set on a tool this command calls.
    pub(crate) sets: Option<&'static str>,
    /// The MCP argument the CLI implements itself, without calling that tool.
    pub(crate) equivalent: Option<&'static str>,
}

/// A command's positional argument.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Operand {
    pub(crate) name: &'static str,
    pub(crate) help: &'static str,
    pub(crate) sets: Option<&'static str>,
}

/// One command's grammar and help.
#[derive(Debug)]
pub(crate) struct CommandSpec {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    /// Exact text after `Usage: `, including any continuation-line wrap.
    /// `help` has its own invocation here, but its body prints the overview's
    /// generic usage instead, as do `help help` and the help aliases.
    pub(crate) usage: &'static str,
    pub(crate) options: &'static [OptionSpec],
    pub(crate) tools: &'static [&'static str],
    pub(crate) operand: Option<Operand>,
    pub(crate) body: fn() -> String,
}

// Command names identify specs; function pointers are not compared.
impl PartialEq for CommandSpec {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for CommandSpec {}

const SMILES: OptionSpec = OptionSpec {
    flag: "--smiles",
    value: Some("TEXT"),
    help: "Read SMILES text instead of a file or standard input; implies import.format smiles.",
    default: None,
    sets: Some("import.text"),
    equivalent: None,
};
const FROM: OptionSpec = OptionSpec {
    flag: "--from",
    value: Some("FORMAT"),
    help: "Choose the input format.",
    default: None,
    sets: Some("import.format"),
    equivalent: None,
};
const TO: OptionSpec = OptionSpec {
    flag: "--to",
    value: Some("FORMAT"),
    help: "Choose the output format.",
    default: None,
    sets: Some("export.format"),
    equivalent: None,
};
const IMAGE_TO: OptionSpec = OptionSpec {
    help: "Choose the image format.",
    sets: Some("render.format"),
    ..TO
};
const SVG_TEXT: OptionSpec = OptionSpec {
    flag: "--svg-text",
    value: Some("MODE"),
    help: "SVG text: outline (default) or live; ignored for other formats.",
    default: Some(|| "outline".into()),
    sets: Some("export.svg_text"),
    equivalent: None,
};
const RENDER_SVG_TEXT: OptionSpec = OptionSpec {
    sets: Some("render.svg_text"),
    ..SVG_TEXT
};
const NO_EDITABLE_DRAWING: OptionSpec = OptionSpec {
    flag: "--no-editable-drawing",
    value: None,
    help: "Leave the editable ReShiki drawing out of the picture.",
    default: None,
    sets: None,
    equivalent: None,
};
const OUTPUT: OptionSpec = OptionSpec {
    flag: "-o",
    value: Some("OUTPUT"),
    help: "Write to OUTPUT, or to standard output with -.",
    default: None,
    sets: None,
    equivalent: Some("file_save.path"),
};
const PAGES: OptionSpec = OptionSpec {
    flag: "--pages",
    value: None,
    help: "Export every publication page as one PDF.",
    default: None,
    sets: Some("export.pages"),
    equivalent: None,
};
const FORCE: OptionSpec = OptionSpec {
    flag: "--force",
    value: None,
    help: "Replace the output file if it exists.",
    default: None,
    sets: None,
    equivalent: Some("file_save.overwrite"),
};
/// render writes the preview itself; file_save writes export's files only.
const IMAGE_OUTPUT: OptionSpec = OptionSpec {
    equivalent: None,
    ..OUTPUT
};
const IMAGE_FORCE: OptionSpec = OptionSpec {
    equivalent: None,
    ..FORCE
};
const RECEIPT: OptionSpec = OptionSpec {
    flag: "--receipt",
    value: None,
    help: "Print one receipt JSON line when writing an output file.",
    default: None,
    sets: None,
    equivalent: None,
};
const WIDTH: OptionSpec = OptionSpec {
    flag: "--width",
    value: Some("N"),
    help: "Set the maximum PNG width in pixels.",
    default: Some(|| json!(Budgets::default().render.default_width)),
    sets: Some("render.max_width"),
    equivalent: None,
};
const HEIGHT: OptionSpec = OptionSpec {
    flag: "--height",
    value: Some("N"),
    help: "Set the maximum PNG height in pixels.",
    default: Some(|| json!(Budgets::default().render.default_height)),
    sets: Some("render.max_height"),
    equivalent: None,
};

const JSON: OptionSpec = OptionSpec {
    flag: "--json",
    value: None,
    help: "Print the command catalog as one JSON line.",
    default: None,
    sets: None,
    equivalent: None,
};

const NAME_JSON: OptionSpec = OptionSpec {
    help: "Print the name, its status and verified alternatives as one JSON line.",
    ..JSON
};

const LOCANTS: OptionSpec = OptionSpec {
    flag: "--locants",
    help: "Print JSON with parent locants in input atom order.",
    ..JSON
};

const ISOTOPE_STYLE: OptionSpec = OptionSpec {
    flag: "--isotope-style",
    value: Some("STYLE"),
    help: "Isotope notation: iupac (default) or boughton.",
    default: Some(|| "iupac".into()),
    sets: None,
    equivalent: None,
};

const NUCLEUS: OptionSpec = OptionSpec {
    flag: "--nucleus",
    value: Some("NUCLEUS"),
    help: "The nucleus to predict: 1H or 13C. Required.",
    default: None,
    sets: Some("predict_nmr.nucleus"),
    equivalent: None,
};

const LABEL_NUCLEUS: OptionSpec = OptionSpec {
    help: "With --labels, the nucleus to predict: 1H or 13C.",
    ..NUCLEUS
};

const LABELS: OptionSpec = OptionSpec {
    flag: "--labels",
    value: Some("FORMAT"),
    help: "Write the predicted shifts onto the atoms: value, numbers, ppm or both.",
    default: None,
    sets: Some("label_atoms.format"),
    equivalent: None,
};

const DECIMALS: OptionSpec = OptionSpec {
    flag: "--decimals",
    value: Some("N"),
    help: "With --labels, ppm decimal places, 0 to 4: 2 for 1H and 1 for 13C by default.",
    default: None,
    sets: Some("label_atoms.decimals"),
    equivalent: None,
};

const INPUT: Operand = Operand {
    name: "INPUT",
    help: "Read a file, or standard input with -; --smiles TEXT supplies text instead.",
    sets: Some("import.text"),
};

const CONVERT: CommandSpec = CommandSpec {
    name: "convert",
    summary: "Convert a structure or drawing to another file format",
    usage: "reshiki --cli convert (INPUT | - | --smiles TEXT) [--from FORMAT] [--to FORMAT]
                             [-o OUTPUT|-] [--svg-text MODE] [--pages]
                             [--no-editable-drawing] [--force] [--receipt]
                             [--nucleus NUCLEUS --labels FORMAT [--decimals N]]",
    options: &[
        SMILES,
        FROM,
        TO,
        OUTPUT,
        SVG_TEXT,
        NO_EDITABLE_DRAWING,
        PAGES,
        FORCE,
        RECEIPT,
        LABEL_NUCLEUS,
        LABELS,
        DECIMALS,
    ],
    tools: &["import", "predict_nmr", "label_atoms", "export"],
    operand: Some(INPUT),
    body: convert_help,
};

const RENDER: CommandSpec = CommandSpec {
    name: "render",
    summary: "Render a preview image of a structure or drawing",
    usage: "reshiki --cli render (INPUT | - | --smiles TEXT) [--from FORMAT] [--to FORMAT]
                            [-o OUTPUT|-] [--svg-text MODE] [--width N]
                            [--height N] [--no-editable-drawing] [--force]",
    options: &[
        SMILES,
        FROM,
        IMAGE_TO,
        IMAGE_OUTPUT,
        RENDER_SVG_TEXT,
        NO_EDITABLE_DRAWING,
        WIDTH,
        HEIGHT,
        IMAGE_FORCE,
    ],
    tools: &["import", "render"],
    operand: Some(INPUT),
    body: render_help,
};

const RENDER_ORBITAL: CommandSpec = CommandSpec {
    name: "render-orbital",
    summary: "Render a molecular orbital surface to SVG or PNG",
    #[cfg(not(feature = "desktop-lite"))]
    usage: "reshiki --cli render-orbital FILE -o OUT.svg|OUT.png [--force]
    [--orbital NAME] [--spin alpha|beta] [--iso X] [--result N]
    [--rotation W,X,Y,Z] [--theme light|dark] [--background #rrggbb] [--size PX]
    [--method gfn2|gxtb] [--charge N] [--uhf N] [--alpb NAME]",
    // ReShiki Lite has no xTB, so it takes neither XYZ input nor its options.
    #[cfg(feature = "desktop-lite")]
    usage: "reshiki --cli render-orbital FILE -o OUT.svg|OUT.png [--force]
    [--orbital NAME] [--spin alpha|beta] [--iso X] [--result N]
    [--rotation W,X,Y,Z] [--theme light|dark] [--background #rrggbb] [--size PX]",
    options: &[
        OptionSpec {
            flag: "-o",
            value: Some("OUT"),
            help: "Write to a .svg or .png file (required).",
            ..QC_OPTION
        },
        OptionSpec {
            equivalent: None,
            ..FORCE
        },
        OptionSpec {
            flag: "--orbital",
            value: Some("NAME"),
            help: "HOMO (default), LUMO, HOMO-n, LUMO+n or a 1-based MO number.",
            default: Some(|| json!("HOMO")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--spin",
            value: Some("SPIN"),
            help: "For an open shell, select alpha (default) or beta.",
            default: Some(|| json!("alpha")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--iso",
            value: Some("X"),
            help: "Surface isovalue from 0.005 to 0.2 (default 0.05).",
            default: Some(|| json!(0.05)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--result",
            value: Some("N"),
            help: "Zero-based result index in a .rsk (default first result with orbital coefficients).",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--rotation",
            value: Some("W,X,Y,Z"),
            help: "Nonzero view quaternion, normalized before drawing (default identity).",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--theme",
            value: Some("THEME"),
            help: "Use light (default) or dark drawing colors.",
            default: Some(|| json!("light")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--background",
            value: Some("#rrggbb"),
            help: "Paint a background color (default transparent).",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--size",
            value: Some("PX"),
            help: "PNG edge length, 1 to 4096 pixels (default 1200).",
            default: Some(|| json!(super::args::DEFAULT_ORBITAL_PNG_SIZE)),
            ..QC_OPTION
        },
        #[cfg(not(feature = "desktop-lite"))]
        OptionSpec {
            flag: "--method",
            value: Some("METHOD"),
            help: "For XYZ input, use gfn2 (default) or gxtb.",
            default: Some(|| json!("gfn2")),
            ..QC_OPTION
        },
        #[cfg(not(feature = "desktop-lite"))]
        CHARGE_OPTION,
        #[cfg(not(feature = "desktop-lite"))]
        UHF_OPTION,
        #[cfg(not(feature = "desktop-lite"))]
        ALPB_OPTION,
    ],
    tools: &[],
    operand: Some(Operand {
        name: "FILE",
        #[cfg(not(feature = "desktop-lite"))]
        help: "Read a ReShiki .rsk with orbital results or the first frame of a .xyz structure.",
        #[cfg(feature = "desktop-lite")]
        help: "Read a ReShiki .rsk with saved orbital coefficients.",
        sets: None,
    }),
    body: render_orbital_help,
};

const COMPOSE: CommandSpec = CommandSpec {
    name: "compose",
    summary: "Lay out an assistant Proposal (JSON) and write it as a file",
    usage: "reshiki --cli compose (PROPOSAL | -) [--to FORMAT] [-o OUTPUT|-] [--pages]
                             [--svg-text MODE] [--no-editable-drawing] [--force] [--receipt]",
    options: &[
        TO,
        OUTPUT,
        SVG_TEXT,
        PAGES,
        NO_EDITABLE_DRAWING,
        FORCE,
        RECEIPT,
    ],
    tools: &["compose", "export"],
    operand: Some(Operand {
        name: "PROPOSAL",
        help: "Read a Proposal JSON file, or standard input with -; replace_ids must be empty.",
        sets: Some("compose.proposal"),
    }),
    body: compose_help,
};

const ANALYZE: CommandSpec = CommandSpec {
    name: "analyze",
    summary: "Print molecular properties as one JSON line",
    usage: "reshiki --cli analyze (INPUT | - | --smiles TEXT) [--from FORMAT]",
    options: &[SMILES, FROM],
    tools: &["import", "analyze"],
    operand: Some(INPUT),
    body: analyze_help,
};

const REACTIONS: CommandSpec = CommandSpec {
    name: "reactions",
    summary: "Export recorded reaction steps and source references as JSON",
    usage: "reshiki --cli reactions FILE [-o FILE.json] [--force]",
    options: &[IMAGE_OUTPUT, IMAGE_FORCE],
    tools: &[],
    operand: Some(Operand {
        name: "FILE",
        help: "Read an editable .rsk, .cdx or .cdxml drawing.",
        sets: None,
    }),
    body: reactions_help,
};

const PREDICT_NMR: CommandSpec = CommandSpec {
    name: "predict-nmr",
    summary: "Print predicted NMR shifts as one JSON line",
    usage: "reshiki --cli predict-nmr (INPUT | - | --smiles TEXT) [--from FORMAT] --nucleus NUCLEUS",
    options: &[SMILES, FROM, NUCLEUS],
    tools: &["import", "predict_nmr"],
    operand: Some(INPUT),
    body: predict_nmr_help,
};

const QC_OPTION: OptionSpec = OptionSpec {
    flag: "",
    value: Some("TEXT"),
    help: "",
    default: None,
    sets: None,
    equivalent: None,
};

const CHARGE_OPTION: OptionSpec = OptionSpec {
    flag: "--charge",
    value: Some("N"),
    help: "Set the molecular charge (default 0).",
    default: Some(|| json!(0)),
    ..QC_OPTION
};

const UHF_OPTION: OptionSpec = OptionSpec {
    flag: "--uhf",
    value: Some("N"),
    help: "Set unpaired electrons (default from valence count).",
    ..QC_OPTION
};

const ALPB_OPTION: OptionSpec = OptionSpec {
    flag: "--alpb",
    value: Some("NAME"),
    help: "Use the ALPB solvent model.",
    ..QC_OPTION
};

const EXPORT_INPUT: CommandSpec = CommandSpec {
    name: "export-input",
    summary: "Write a quantum-chemistry input from an XYZ structure",
    usage: "reshiki --cli export-input INPUT.xyz --program gaussian|orca|gamess|xyz
                                  [--job JOB] [--template N|--method M --basis B]
                                  [--refinement-method M] [--refinement-basis B]
                                  [--charge C] [--multiplicity M] [--cores N]
                                  [--memory-gb G] [--title T] [--extra TEXT]
                                  [--reactant R.xyz] [--product P.xyz] [--hessian H.hess]
                                  [--out PATH]",
    options: &[
        OptionSpec {
            flag: "--program",
            value: Some("PROGRAM"),
            help: "gaussian, orca, gamess or xyz. Required.",
            sets: Some("export_input.program"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--job",
            value: Some("JOB"),
            help: "single-point, optimize, opt-freq, transition-state (ts), qst2, qst3, irc, neb-ts, excited-states, frequencies, stability, nmr, hirshfeld, nbo, nbo7 or two-level.",
            sets: Some("export_input.job"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--template",
            value: Some("N"),
            help: "Built-in template, 1 to 3. The default depends on the program.",
            sets: Some("export_input.method"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--method",
            value: Some("M"),
            help: "Method, given with --basis.",
            sets: Some("export_input.method"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--basis",
            value: Some("B"),
            help: "Basis; empty for an ORCA composite method.",
            sets: Some("export_input.basis"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--refinement-method",
            value: Some("M"),
            help: "Method for the single-point step in --job two-level.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--refinement-basis",
            value: Some("B"),
            help: "Basis for the single-point step in --job two-level.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--charge",
            value: Some("C"),
            help: "Total charge.",
            default: Some(|| json!(0)),
            sets: Some("export_input.charge"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--multiplicity",
            value: Some("M"),
            help: "2S + 1.",
            default: Some(|| json!(1)),
            sets: Some("export_input.multiplicity"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--cores",
            value: Some("N"),
            help: "Cores (8).",
            sets: Some("export_input.cores"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--memory-gb",
            value: Some("G"),
            help: "Total memory in GB (16).",
            sets: Some("export_input.memory_gb"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--title",
            value: Some("T"),
            help: "Title (the input file name).",
            sets: Some("export_input.title"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--extra",
            help: "More keywords, or GAMESS groups.",
            sets: Some("export_input.extra"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--reactant",
            value: Some("R.xyz"),
            help: "First reactant XYZ frame. Required for Gaussian qst2/qst3 and ORCA neb-ts.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--product",
            value: Some("P.xyz"),
            help: "First product XYZ frame. Required for Gaussian qst2/qst3 and ORCA neb-ts.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--hessian",
            value: Some("H.hess"),
            help: "ORCA Cartesian Hessian. Requires --program orca with --job ts or irc.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--out",
            value: Some("PATH"),
            help: "Main file. Required for ORCA neb-ts or when using --hessian.",
            ..QC_OPTION
        },
    ],
    tools: &["export_input"],
    operand: Some(Operand {
        name: "INPUT.xyz",
        help: "Read the first frame of a Cartesian XYZ file, in angstroms.",
        sets: Some("export_input.xyz"),
    }),
    body: export_input_help,
};

const NAME: CommandSpec = CommandSpec {
    name: "name",
    summary: "Print the systematic name of a structure",
    usage: "reshiki --cli name (INPUT | - | --smiles TEXT) [--from FORMAT] [--isotope-style STYLE] [--json] [--locants]",
    options: &[SMILES, FROM, ISOTOPE_STYLE, NAME_JSON, LOCANTS],
    tools: &["import"],
    operand: Some(INPUT),
    body: name_help,
};

const DOWNLOAD_MODEL: CommandSpec = CommandSpec {
    name: "download-model",
    summary: "Download and verify PET-OAM-L weights from Hugging Face",
    usage: "reshiki --cli download-model pet-oam-l",
    options: &[],
    tools: &[],
    operand: Some(Operand {
        name: "MODEL",
        help: "Only pet-oam-l is supported. The official download is about 772 MB.",
        sets: None,
    }),
    body: download_model_help,
};

const SIMULATE: CommandSpec = CommandSpec {
    name: "simulate",
    summary: "Run molecular or periodic simulations with an ML potential, Polymer FF or xTB",
    usage: "reshiki --cli simulate FILE.xyz --model MODEL
    [--task energy|gradient|optimize|cell-optimize|frequencies|md] [--batch]
    [--device auto|cpu|gpu] [--threads N] [--charge N] [--uhf N]
    [--steps N] [--convergence normal|tight] [--optimizer auto|anc|fixed30|adaptive|lbfgs]
    [--temperature K|--temperature-schedule STEP:K,...]
    [--timestep-fs FS] [--save-every N] [--seed N] [--out PATH]",
    options: &[
        OptionSpec {
            flag: "--model",
            value: Some("MODEL"),
            help: "orbmol-v2-fp16, orbmol-v2, orb-v3-conservative-20-omat, mace-mp-0b3, pet-oam-l, polymer-ff or, with xTB, gfn2, gfnff or gxtb.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--task",
            value: Some("TASK"),
            help: "Choose energy (default), gradient, optimize, cell-optimize, frequencies or md.",
            default: Some(|| json!("energy")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--batch",
            value: None,
            help: "Evaluate all periodic frames with MACE, PET-OAM-L or Orb OMat (energy only).",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--device",
            value: Some("DEVICE"),
            help: "Use auto (default), cpu or gpu. GPU requires an ML potential.",
            default: Some(|| json!("auto")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--threads",
            value: Some("N"),
            help: "CPU threads from 1 to 64. Defaults to the available count up to 8. Omit for MACE, PET-OAM-L and polymer-ff.",
            ..QC_OPTION
        },
        CHARGE_OPTION,
        OptionSpec {
            help: "Unpaired electrons. Defaults to the lowest spin for the electron count, or zero for MACE and PET-OAM-L.",
            ..UHF_OPTION
        },
        OptionSpec {
            flag: "--steps",
            value: Some("N"),
            help: "Maximum optimization steps (default 300) or MD steps (default 100).",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--convergence",
            value: Some("LEVEL"),
            help: "With --task optimize, use normal (default) or tight convergence.",
            default: Some(|| json!("normal")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--optimizer",
            value: Some("METHOD"),
            help: "PET-OAM-L fixed-cell optimize only. Use auto, anc (ANC-RFO throughout), fixed30 or adaptive (ANC-RFO to L-BFGS), or lbfgs from the start.",
            default: Some(|| json!("auto")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--temperature",
            value: Some("K"),
            help: "MD target temperature in kelvin (default 300).",
            default: Some(|| json!(300)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--temperature-schedule",
            value: Some("STEP:K,..."),
            help: "Linear MD ramps and holds, e.g. 0:300,200:500,400:500,600:300. Replaces --temperature. The last step sets --steps.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--timestep-fs",
            value: Some("FS"),
            help: "MD time step in femtoseconds (default 0.5 for polymer-ff, 1 otherwise).",
            default: Some(|| json!(1)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--save-every",
            value: Some("N"),
            help: "Keep every Nth MD step plus both endpoints. Defaults to the smallest interval that fits Studio.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--seed",
            value: Some("N"),
            help: "Unsigned 64-bit MD random seed (default 42).",
            default: Some(|| json!(42)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--out",
            value: Some("PATH"),
            help: "Write retained frames as extended XYZ to a new file. Existing files are preserved.",
            ..QC_OPTION
        },
    ],
    tools: &[],
    operand: Some(Operand {
        name: "FILE.xyz",
        help: "Read the first XYZ or extended XYZ frame in angstroms.",
        sets: None,
    }),
    body: simulate_help,
};

pub(super) const CRYSTAL_SEARCH_MODEL: &str = "orb-v3-conservative-20-omat";
const CRYSTAL_SEARCH: CommandSpec = CommandSpec {
    name: "crystal-search",
    summary: "Search for low-energy crystals at fixed, binary or ternary compositions",
    usage: "reshiki --cli crystal-search
    (--formula FORMULA [--formula-units N,...] | --elements A,B[,C] [--max-atoms N])
    [--model MODEL] [--also-model MODEL] [--device auto|cpu|gpu] [--workers N]
    [--population N] [--max-relaxations-per-size N] [--steps N] [--seed N]
    [--random-only | --explore] [--space-groups]
    [--grow-to N [--restack]] [--budget N] [--live] --out DIR",
    options: &[
        OptionSpec {
            flag: "--formula",
            value: Some("FORMULA"),
            help: "Search one composition, e.g. Si or NaCl. Limit each cell to 256 atoms.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--formula-units",
            value: Some("N,..."),
            help: "With --formula, try up to 16 distinct positive counts per cell (default 1).",
            default: Some(|| json!([1])),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--elements",
            value: Some("A,B[,C]"),
            help: "Search two or three elements including pure phases, e.g. Na,Cl or Li,Al,O.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--max-atoms",
            value: Some("N"),
            help: "Set the atom limit per cell to 2–12 for binary or 3–12 for ternary (default 4).",
            default: Some(|| json!(4)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--model",
            value: Some("MODEL"),
            help: "Use orb-v3-conservative-20-omat (default), mace-mp-0b3 (Apple Silicon Metal) or pet-oam-l (native Rust).",
            default: Some(|| json!(CRYSTAL_SEARCH_MODEL)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--also-model",
            value: Some("MODEL"),
            help: "Search independently with a different model and relax its retained candidates again with --model.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--device",
            value: Some("DEVICE"),
            help: "Choose auto (default), cpu or gpu for the primary model. MACE requires Metal.",
            default: Some(|| json!("auto")),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--workers",
            value: Some("N"),
            help: "Use 1 to 8 parallel relaxation workers. PET Metal defaults to a shared batch sized for the largest cell. Other backends default to 1.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--population",
            value: Some("N"),
            help: "Population size from 2 to 256 (default 12).",
            default: Some(|| json!(12)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--max-relaxations-per-size",
            value: Some("N"),
            help: "Attempt 1 to 10000 relaxations per exact composition and atom count (default 48).",
            default: Some(|| json!(48)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--steps",
            value: Some("N"),
            help: "Maximum steps per relaxation from 1 to 2000 (default 300).",
            default: Some(|| json!(300)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--seed",
            value: Some("N"),
            help: "Unsigned 64-bit random seed (default 42).",
            default: Some(|| json!(42)),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--grow-to",
            value: Some("N"),
            help: "Double the smallest cell per composition up to N atoms (maximum 256) and inherit structures. Enables --explore.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--restack",
            value: None,
            help: "With --grow-to, try half-turns and translations of a repeat or join compatible smaller cells.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--budget",
            value: Some("N"),
            help: "Adaptively share N attempts across cells after one initial population each. The per-size cap still applies.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--live",
            value: None,
            help: "Write live.html for each search to watch and replay its rankings.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--space-groups",
            value: None,
            help: "Sample space groups for some starting structures. Enables --explore. Relaxation is unconstrained.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--explore",
            value: None,
            help: "Mix in more lattice families and choose structurally diverse parents.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--random-only",
            value: None,
            help: "Generate fresh random candidates throughout the search. Disable evolution.",
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--out",
            value: Some("DIR"),
            help: "Write results to a new directory (required).",
            ..QC_OPTION
        },
    ],
    tools: &[],
    operand: None,
    body: crystal_search_help,
};

const CALCULATE: CommandSpec = CommandSpec {
    name: "calculate",
    summary: "Print a compact xTB calculation summary as one JSON line",
    usage: "reshiki --cli calculate [--task energy|optimize|frequencies|opt+freq]
    [--method gfn2|gxtb|gfnff] [--charge N] [--uhf N] [--solvent NAME]
    [--conventions axtb|xtb-6.8] [--etemp K] [--accuracy X] [--max-iter N]
    [--threads N] [--convergence normal|tight] [--fix N,N,...] FILE.xyz",
    options: &[
        OptionSpec {
            flag: "--task",
            value: Some("TASK"),
            help: "Calculate energy (default), optimize, frequencies or opt+freq.",
            default: Some(|| json!("energy")),
            sets: Some("calculate.task"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--method",
            value: Some("METHOD"),
            help: "Use gfn2 (default), gxtb or gfnff.",
            default: Some(|| json!("gfn2")),
            sets: Some("calculate.method"),
            ..QC_OPTION
        },
        OptionSpec {
            sets: Some("calculate.charge"),
            ..CHARGE_OPTION
        },
        OptionSpec {
            help: "Set unpaired electrons (default 0).",
            default: Some(|| json!(0)),
            sets: Some("calculate.uhf"),
            ..UHF_OPTION
        },
        OptionSpec {
            flag: "--solvent",
            value: Some("NAME"),
            help: "Use the named ALPB solvent.",
            sets: Some("calculate.solvent"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--conventions",
            value: Some("MODE"),
            help: "Use axtb (default) or xtb-6.8 conventions.",
            default: Some(|| json!("axtb")),
            sets: Some("calculate.conventions"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--etemp",
            value: Some("K"),
            help: "Set the electronic temperature in kelvin.",
            sets: Some("calculate.electronic_temperature_k"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--accuracy",
            value: Some("X"),
            help: "Set a positive SCF accuracy multiplier.",
            sets: Some("calculate.accuracy"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--max-iter",
            value: Some("N"),
            help: "Set a positive SCF iteration limit.",
            sets: Some("calculate.max_iterations"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--threads",
            value: Some("N"),
            help: "Use 1 to 64 worker threads (default available CPUs, at most 8).",
            sets: Some("calculate.threads"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--convergence",
            value: Some("LEVEL"),
            help: "Optimization convergence: normal (default) or tight.",
            sets: Some("calculate.convergence"),
            ..QC_OPTION
        },
        OptionSpec {
            flag: "--fix",
            value: Some("N,N,..."),
            help: "Fix unique XYZ atom numbers during optimization, counting from 1.",
            sets: Some("calculate.fixed_atoms"),
            ..QC_OPTION
        },
    ],
    tools: &["calculate"],
    operand: Some(Operand {
        name: "FILE.xyz",
        help: "Read the first structure of an XYZ file in angstroms.",
        sets: Some("calculate.xyz"),
    }),
    body: calculate_help,
};

const CONFORMERS: CommandSpec = CommandSpec {
    name: "conformers",
    summary: "Search for conformers and write a ranked XYZ ensemble",
    usage: "reshiki --cli conformers (INPUT | - | --smiles S) [--from FORMAT] [--object ID]
    [--minimizer mmff94s|mmff94|uff|gfnff|gfn2] [--method gfn2|gxtb|gfnff]
    [--alpb NAME | --gbsa NAME] [--charge N] [--uhf N]
    [--starts N] [--window KCAL] [--representatives N] [--diversity fine|normal|coarse] [--per-cluster 1|3]
    [--keep N] [--seed N] [--threads N] -o OUT.xyz [--json REPORT.json] [--force]",
    options: &[
        OptionSpec { value: Some("S"), help: "Read SMILES text instead of a structure file or standard input.", ..SMILES },
        FROM,
        OptionSpec { flag: "--object", value: Some("ID"), help: "Select one molecule by atom or molecule group ID.", ..QC_OPTION },
        OptionSpec { flag: "--minimizer", value: Some("METHOD"), help: "Minimize starts with mmff94s (default), mmff94, uff, gfnff or gfn2.", default: Some(|| json!("mmff94s")), ..QC_OPTION },
        OptionSpec { flag: "--method", value: Some("METHOD"), help: "Re-rank with gfn2 (default), gxtb or gfnff. An xTB minimizer sets the method for the whole search.", default: Some(|| json!("gfn2")), ..QC_OPTION },
        ALPB_OPTION,
        OptionSpec { flag: "--gbsa", value: Some("NAME"), help: "Use the GBSA solvent model.", ..QC_OPTION },
        OptionSpec { help: "Override the drawn molecular charge.", default: None, ..CHARGE_OPTION },
        OptionSpec { help: "Override the drawn number of unpaired electrons.", ..UHF_OPTION },
        OptionSpec { flag: "--starts", value: Some("N"), help: "Generate 1 to 300 starts (default 100).", default: Some(|| json!(DEFAULT_STARTS)), ..QC_OPTION },
        OptionSpec { flag: "--window", value: Some("KCAL"), help: "Keep starts within 0.1 to 100 kcal/mol of the lowest minimized start (default 15).", default: Some(|| json!(DEFAULT_WINDOW_KCAL)), ..QC_OPTION },
        OptionSpec { flag: "--representatives", value: Some("N"), help: "Re-rank up to this many representatives (1 to 60, default 20).", default: Some(|| json!(DEFAULT_REPRESENTATIVES)), ..QC_OPTION },
        OptionSpec { flag: "--diversity", value: Some("LEVEL"), help: "Set the clustering threshold to fine, normal (default) or coarse.", default: Some(|| json!("normal")), ..QC_OPTION },
        OptionSpec { flag: "--per-cluster", value: Some("N"), help: "Re-rank the lowest 1 (default) or 3 starts from each cluster.", default: Some(|| json!(1)), ..QC_OPTION },
        OptionSpec { flag: "--keep", value: Some("N"), help: "Write up to N of the lowest ranked conformers (default 20).", default: Some(|| json!(DEFAULT_REPRESENTATIVES)), ..QC_OPTION },
        OptionSpec { flag: "--seed", value: Some("N"), help: "Set the nonnegative ETKDG base seed. The default is the desktop card's fixed seed.", default: Some(|| json!(BASE_SEED)), ..QC_OPTION },
        OptionSpec { flag: "--threads", value: Some("N"), help: "Run 1 to 8 xTB jobs concurrently. Auto uses available CPUs, up to 8.", ..QC_OPTION },
        OptionSpec { value: Some("OUT.xyz"), help: "Write the ranked conformers as a multi-frame XYZ file. Required.", ..OUTPUT },
        OptionSpec { flag: "--json", value: Some("REPORT.json"), help: "Write a JSON report with the conformers and search details.", ..QC_OPTION },
        OptionSpec { help: "Replace existing output files.", ..FORCE },
    ],
    tools: &["import"],
    operand: Some(Operand { help: "Read a bonded structure file, or standard input with - and --from.", ..INPUT }),
    body: conformers_help,
};

const READ_OUTPUT: CommandSpec = CommandSpec {
    name: "read-output",
    summary: "Print quantum chemistry job summaries and calculated values as one JSON line",
    usage: "reshiki --cli read-output [--job N] FILE",
    options: &[OptionSpec {
        flag: "--job",
        value: Some("N"),
        help: "Select a zero-based job index; omit for the default job.",
        sets: Some("read_output.job"),
        ..QC_OPTION
    }],
    tools: &["read_output"],
    operand: Some(Operand {
        name: "FILE",
        help: "Read a quantum chemistry file; its name selects the format.",
        sets: Some("read_output.text"),
    }),
    body: read_output_help,
};

const CALC: CommandSpec = CommandSpec {
    name: "calc",
    summary: "Print an xTB calculation as one JSON line",
    usage: "reshiki --cli calc [--task energy|gradient|hessian|orbitals] [--method gfn2|gfnff|gxtb]
    [--charge N] [--uhf N] [--conventions axtb|xtb-6.8]
    [--alpb NAME | --gbsa NAME] [--solvent-correction gfn2]
    [--etemp K] [--accuracy X] [--max-iter N] [--scf-retry K[:N]]... [--threads N]
    [--thermo-temperature K] [--gradient] [--wbo]
    [--cube DIR [--orbitals LIST] [--spacing BOHR] [--esp]] [--localize ibo] FILE.xyz",
    options: &[
        OptionSpec {
            flag: "--task",
            value: Some("TASK"),
            help: "Calculate energy (default), gradient, hessian or orbitals.",
            default: Some(|| json!("energy")),
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--method",
            value: Some("METHOD"),
            help: "Use gfn2 (default), gfnff or gxtb.",
            default: Some(|| json!("gfn2")),
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--energy",
            value: None,
            help: "Accepted for compatibility. Energy is always included.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--gradient",
            value: None,
            help: "Include the Cartesian energy gradient.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--wbo",
            value: None,
            help: "Include Mayer–Wiberg bond orders.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--cube",
            value: Some("DIR"),
            help: "With --task orbitals, write each chosen orbital as a Gaussian cube in DIR.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--orbitals",
            value: Some("LIST"),
            help: "Orbitals for --cube: HOMO, LUMO, HOMO-1, LUMO+2 or MO numbers, comma-separated. None by default with --esp.",
            default: Some(|| json!("HOMO,LUMO")),
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--spacing",
            value: Some("BOHR"),
            help: "Cube grid spacing, 0.05 to 1 bohr. Defaults to 0.25, coarser for large orbital boxes.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--esp",
            value: None,
            help: "With --cube, also write density.cube (bohr^-3) and esp.cube (hartree/e) on one grid. ESP is exact where density >= 0.0005 and everywhere for spacing above 0.3 bohr. Not for gfnff.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--localize",
            value: Some("METHOD"),
            help: "With --task orbitals, ibo adds IBO-style localized orbitals and each occupied MO's share of them.",
            default: None,
            sets: None,
            equivalent: None,
        },
        CHARGE_OPTION,
        UHF_OPTION,
        OptionSpec {
            flag: "--conventions",
            value: Some("MODE"),
            help: "Use axtb (default) or xtb-6.8 conventions.",
            default: Some(|| json!("axtb")),
            sets: None,
            equivalent: None,
        },
        ALPB_OPTION,
        OptionSpec {
            flag: "--gbsa",
            value: Some("NAME"),
            help: "Use the GBSA solvent model.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--solvent-correction",
            value: Some("METHOD"),
            help: "Use gfn2 for g-xTB solvent calculations.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--etemp",
            value: Some("K"),
            help: "Set the electronic temperature in kelvin.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--thermo-temperature",
            value: Some("K"),
            help: "Thermochemistry temperature in kelvin (default 298.15)",
            default: Some(|| json!(298.15)),
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--accuracy",
            value: Some("X"),
            help: "Set a positive SCF accuracy multiplier (default 1).",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--max-iter",
            value: Some("N"),
            help: "Set the SCF iteration limit (default 250).",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--scf-retry",
            value: Some("K[:N]"),
            help: "Retry at K kelvin (optional N iterations). No rung may go below an explicitly given --etemp.",
            default: None,
            sets: None,
            equivalent: None,
        },
        OptionSpec {
            flag: "--threads",
            value: Some("N"),
            help: "Use 1 to 64 worker threads (default 1; --esp cubes default to every CPU).",
            default: None,
            sets: None,
            equivalent: None,
        },
    ],
    tools: &[],
    operand: Some(Operand {
        name: "FILE.xyz",
        help: "Read the first structure of an XYZ file in angstroms.",
        sets: None,
    }),
    body: calc_help,
};

const fn ts_option(
    flag: &'static str,
    value: Option<&'static str>,
    help: &'static str,
) -> OptionSpec {
    OptionSpec {
        flag,
        value,
        help,
        default: None,
        sets: None,
        equivalent: None,
    }
}

const TS: CommandSpec = CommandSpec {
    name: "ts",
    summary: "Search for a transition state with xTB or OrbMol-v2, or refine with g-xTB",
    usage: "reshiki --cli ts [--reactant R.xyz] [--product P.xyz] [--form I-J]... [--break I-J]...
    [--method gfn2|gxtb|orbmol-v2] [--device auto|cpu|gpu] [--refine gxtb (--ts TS.xyz | --from DIR)]
    [--etemp K] [--max-iter N] [--scf-retry K[:N]]...
    [--charge N] [--uhf N] [--alpb NAME | --gbsa NAME] [--images N] [--workers N] [--remap-hydrogens]
    [--keep-endpoints] [--out-dir DIR] [--json FILE]",
    options: &[
        OptionSpec {
            default: Some(|| json!("gfn2")),
            ..ts_option(
                "--method",
                Some("METHOD"),
                "Use GFN2-xTB (default), g-xTB or OrbMol-v2 FP32 for the entire search and verification.",
            )
        },
        ts_option("--device", Some("DEVICE"), "OrbMol-v2 only. Select auto (default), cpu or gpu."),
        ts_option(
            "--refine",
            Some("gxtb"),
            "Refine a TS with a g-xTB Hessian, saddle search, relaxed endpoints and IRC.",
        ),
        ts_option(
            "--ts",
            Some("TS.xyz"),
            "Start --refine from this TS and the usual endpoint or bond-change inputs.",
        ),
        ts_option(
            "--from",
            Some("DIR"),
            "Read a verified GFN2-xTB --out-dir; without report.json, use XYZ geometry seeds only.",
        ),
        ts_option(
            "--reactant",
            Some("R.xyz"),
            "Read the reactant from the first XYZ frame in angstroms.",
        ),
        ts_option(
            "--product",
            Some("P.xyz"),
            "Read the product from the first XYZ frame in angstroms.",
        ),
        ts_option(
            "--form",
            Some("I-J"),
            "Form a bond from reactant to product (1-based atom numbers, repeatable).",
        ),
        ts_option(
            "--break",
            Some("I-J"),
            "Break a bond from reactant to product (1-based atom numbers, repeatable).",
        ),
        CHARGE_OPTION,
        UHF_OPTION,
        ts_option(
            "--alpb",
            Some("NAME"),
            "Run every step in this ALPB solvent, as the app's Level block does.",
        ),
        ts_option(
            "--gbsa",
            Some("NAME"),
            "Run every step in this GBSA solvent. Use only one solvent model.",
        ),
        ts_option(
            "--etemp",
            Some("K"),
            "Set the initial electronic temperature in kelvin.",
        ),
        ts_option(
            "--max-iter",
            Some("N"),
            "Set the initial SCF iteration limit. Uses the method default when omitted.",
        ),
        ts_option(
            "--scf-retry",
            Some("K[:N]"),
            "Set a retry at K kelvin with optional N iterations (repeatable). K must be at least an explicit --etemp. Replaces the automatic retries.",
        ),
        OptionSpec {
            default: Some(|| json!(reshiki_optimize::ts::TsOptions::default().images)),
            ..ts_option(
                "--images",
                Some("N"),
                "Use 5 to 24 NEB images including endpoints (default 15).",
            )
        },
        ts_option(
            "--workers",
            Some("N"),
            "Use 1 to 8 workers. OrbMol-v2 defaults to 1 model copy. xTB defaults to at most 4, available CPUs and interior images.",
        ),
        ts_option(
            "--remap-hydrogens",
            None,
            "Reassign product hydrogens by least motion and list changed heavy-atom neighbors.",
        ),
        ts_option(
            "--keep-endpoints",
            None,
            "Skip relaxation of the search endpoints.",
        ),
        ts_option(
            "--out-dir",
            Some("DIR"),
            "Write endpoint, TS, path and IRC XYZ files, an ORCA Hessian and report.json. Save available geometries on failure.",
        ),
        ts_option("--json", Some("FILE"), "Write a JSON report."),
    ],
    tools: &[],
    operand: None,
    body: ts_help,
};

pub(crate) const TS_RSK: CommandSpec = CommandSpec {
    name: "ts --rsk",
    usage: "reshiki --cli ts --rsk SCHEME.rsk [--arrow ID] (-o OUT.rsk | --force)
    [--accept-proposed] [--pin A:B]... [--keep-stereo-change] [--keep-full]
    [--method gfn2|gxtb|gfnff] [--solvent NAME|gas] [--unit kcal/mol|kJ/mol|eV]",
    options: &[
        ts_option("--rsk", Some("SCHEME.rsk"), "Run a drawing."),
        ts_option("--arrow", Some("ID"), "Select an arrow ID."),
        ts_option("-o", Some("OUT.rsk"), "Save to this file."),
        ts_option(
            "--force",
            None,
            "Replace an existing output. Without -o, save in place.",
        ),
        ts_option(
            "--accept-proposed",
            None,
            "Accept an ambiguous proposed map or a drawn transition-state endpoint.",
        ),
        ts_option("--pin", Some("A:B"), "Pin drawing atom IDs."),
        ts_option("--keep-stereo-change", None, "Allow stereo changes."),
        ts_option("--keep-full", None, "Save full results."),
        ts_option("--method", Some("METHOD"), "Override the method."),
        ts_option("--solvent", Some("NAME"), "Override the solvent."),
        ts_option("--unit", Some("UNIT"), "Choose the energy unit."),
    ],
    ..TS
};

pub(crate) const TS_MOVIE: CommandSpec = CommandSpec {
    name: "ts --animate",
    usage: "reshiki --cli ts --from DIR|FILE.rsk --animate FILE.mp4 [--result N]
    [--orbital NAME]... [--localized NAME]... [--iso VALUE]
    [--size WIDTHxHEIGHT] [--camera W,X,Y,Z|fit-reacting-atoms] [--background white]
    [--fps N] [--duration SECONDS] [--ts-hold SECONDS] [--posters DIR]",
    options: &[
        ts_option(
            "--from",
            Some("PATH"),
            "Read a ts --out-dir with report.json and irc-path.json, or a full .rsk save.",
        ),
        ts_option(
            "--animate",
            Some("FILE.mp4"),
            "Create a new H.264 video of the reaction path.",
        ),
        ts_option(
            "--result",
            Some("N"),
            "Pick the zero-based calculation index in a drawing with several paths.",
        ),
        ts_option(
            "--orbital",
            Some("NAME"),
            "Show a TS level such as HOMO-1 or a canonical track name. Repeat for more panels.",
        ),
        ts_option(
            "--localized",
            Some("NAME"),
            "Show a localized track by label or one-based rank. Repeat for more panels.",
        ),
        ts_option(
            "--iso",
            Some("VALUE"),
            "Use the same isovalue for all panels (default 0.05).",
        ),
        ts_option(
            "--size",
            Some("WIDTHxHEIGHT"),
            "Use even pixel dimensions (default 1920x1080, up to 3840x2160).",
        ),
        ts_option(
            "--camera",
            Some("VIEW"),
            "Use a W,X,Y,Z quaternion or fit-reacting-atoms (default).",
        ),
        ts_option(
            "--background",
            Some("white"),
            "Use white paper. H.264 has no transparent background.",
        ),
        ts_option(
            "--fps",
            Some("N"),
            "Set the frame rate from 1 to 60 (default 30).",
        ),
        ts_option(
            "--duration",
            Some("SECONDS"),
            "Set the total running time, including the pause (default 6, maximum 60).",
        ),
        ts_option(
            "--ts-hold",
            Some("SECONDS"),
            "Hold the saddle for this long (default 0.6).",
        ),
        ts_option(
            "--posters",
            Some("DIR"),
            "Save R.png, TS.png and P.png beside each other in this directory.",
        ),
    ],
    ..TS
};

const SCHEME: CommandSpec = CommandSpec {
    name: "scheme",
    summary: "Calculate a reaction scheme and place its energy profile in a drawing",
    usage: "reshiki --cli scheme INPUT.rsk -o OUT.rsk [--arrows IDS] [--force]
    [--energies-only] [--accept-proposed] [--free-energy] [--images N] [--threads N]
    [--method gfn2|gxtb|gfnff] [--solvent NAME|gas] [--unit kcal/mol|kJ/mol|eV]",
    options: &[
        ts_option(
            "-o",
            Some("OUT.rsk"),
            "Write the drawing with the calculated results and profile.",
        ),
        ts_option("--force", None, "Replace an existing destination."),
        ts_option(
            "--arrows",
            Some("IDS"),
            "Use comma-separated arrow IDs. Defaults to every reaction arrow.",
        ),
        ts_option(
            "--energies-only",
            None,
            "Compute endpoint energies without searching for barriers.",
        ),
        ts_option(
            "--accept-proposed",
            None,
            "Accept proposed atom maps and endpoints marked as transition states.",
        ),
        ts_option(
            "--free-energy",
            None,
            "Include thermal corrections and Gibbs free energies.",
        ),
        ts_option(
            "--images",
            Some("N"),
            "Set the number of points for each barrier search.",
        ),
        ts_option(
            "--threads",
            Some("N"),
            "Use 1 to 64 worker threads. Defaults to one.",
        ),
        ts_option("--method", Some("METHOD"), "Override the drawing's method."),
        ts_option(
            "--solvent",
            Some("NAME"),
            "Use an ALPB solvent or the gas phase.",
        ),
        ts_option(
            "--unit",
            Some("UNIT"),
            "Choose the energy unit for the profile and JSON.",
        ),
    ],
    tools: &["calculate_scheme"],
    operand: Some(Operand {
        name: "INPUT.rsk",
        help: "An editable drawing with consecutive reaction arrows.",
        sets: None,
    }),
    body: scheme_help,
};

const PATH_ORBITALS: CommandSpec = CommandSpec {
    name: "path-orbitals",
    summary: "Compute the orbitals along a ts path, as the app's Path tab shows them",
    usage: "reshiki --cli path-orbitals --from DIR|FILE.rsk [--result N] [--place-arrows OUT.rsk]
    [--json FILE] [--svg FILE] [--png FILE] [--diagram energy|symmetry|wh] [--light] [--coefficients]",
    options: &[
        ts_option(
            "--from",
            Some("PATH"),
            "Read a saved path from a drawing or irc-path.json from a ts --out-dir.",
        ),
        ts_option(
            "--result",
            Some("N"),
            "Select a zero-based calculation index in a drawing with several paths.",
        ),
        ts_option(
            "--place-arrows",
            Some("OUT.rsk"),
            "Save a new drawing with editable electron-flow arrows on the reactants. Requires .rsk input.",
        ),
        ts_option(
            "--json",
            Some("FILE"),
            "Write frames, tracks, crossings, labels, verdict and localized orbitals.",
        ),
        ts_option(
            "--svg",
            Some("FILE"),
            "Write the figure the Path tab exports for the view, as Place in drawing adds it.",
        ),
        ts_option(
            "--png",
            Some("FILE"),
            "Write a PNG of the same orbital diagram as --svg.",
        ),
        ts_option(
            "--diagram",
            Some("VIEW"),
            "Show energy, symmetry (S/A labels) or wh (the correlation diagram).",
        ),
        ts_option(
            "--light",
            None,
            "Promote one electron from HOMO to LUMO in the wh verdict and figure.",
        ),
        ts_option(
            "--coefficients",
            None,
            "Add each frame's basis and the phase-aligned MO and IBO coefficients to --json.",
        ),
    ],
    tools: &["path_orbitals"],
    operand: None,
    body: path_orbitals_help,
};

const PIECES: CommandSpec = CommandSpec {
    name: "pieces",
    summary: "Check or render equipment piece files",
    usage: "reshiki --cli pieces (check FILE...
                           | render FILE [--to svg|png] [-o OUTPUT|-] [--dark] [--force])",
    options: &[
        OptionSpec {
            help: "Choose svg (default) or png for the preview.",
            default: Some(|| "svg".into()),
            ..IMAGE_TO
        },
        IMAGE_OUTPUT,
        OptionSpec {
            flag: "--dark",
            value: None,
            help: "Use dark canvas colors for the preview.",
            default: None,
            sets: None,
            equivalent: None,
        },
        IMAGE_FORCE,
    ],
    tools: &["render"],
    operand: Some(Operand {
        name: "FILE",
        help: "One or more .reshiki-piece files to check, or one to render.",
        sets: None,
    }),
    body: pieces_help,
};

/// The commands whose flags another command rejects by name ("X does not
/// take FLAG"); other flags are unknown options to the commands without them.
pub(crate) const FILE_COMMANDS: &[CommandSpec] = &[CONVERT, RENDER, COMPOSE, ANALYZE, PREDICT_NMR];

const INFO: CommandSpec = CommandSpec {
    name: "info",
    summary: "Print versions, limits and formats as one JSON line",
    usage: "reshiki --cli info",
    options: &[],
    tools: &["info"],
    operand: None,
    body: info_help,
};

const TOOLS: CommandSpec = CommandSpec {
    name: "tools",
    summary: "Print the agent tool catalog as one JSON line",
    usage: "reshiki --cli tools",
    options: &[],
    tools: &[],
    operand: None,
    body: tools_help,
};

const SCHEMA: CommandSpec = CommandSpec {
    name: "schema",
    summary: "Print a JSON Schema for a proposal or mechanism drawing",
    usage: "reshiki --cli schema NAME",
    options: &[],
    tools: &[],
    operand: Some(Operand {
        name: "NAME",
        help: "Choose proposal or mechanism.",
        sets: None,
    }),
    body: schema_help,
};

const SKILL_FOLDER: OptionSpec = OptionSpec {
    value: Some("FOLDER"),
    help: "Write the skill folder NAME inside FOLDER, which must exist.",
    equivalent: None,
    ..OUTPUT
};
const SKILL_NAME: OptionSpec = OptionSpec {
    flag: "--name",
    value: Some("NAME"),
    help: "Name the skill and its folder.",
    default: Some(|| json!(DEFAULT_SKILL_NAME)),
    sets: None,
    equivalent: None,
};
const SKILL_EXECUTABLE: OptionSpec = OptionSpec {
    flag: "--executable",
    value: Some("PATH"),
    help: "Absolute path of the ReShiki executable the skill runs; default: this executable.",
    default: None,
    sets: None,
    equivalent: None,
};
const SKILL_FORCE: OptionSpec = OptionSpec {
    help: "Replace the generated files of an existing skill folder; other files stay.",
    equivalent: None,
    ..FORCE
};
const SKILL_RECEIPT: OptionSpec = OptionSpec {
    help: "Print one receipt JSON line after writing the skill.",
    ..RECEIPT
};

/// The skill name without `--name`.
pub(crate) const DEFAULT_SKILL_NAME: &str = "reshiki";

const SKILL: CommandSpec = CommandSpec {
    name: "skill",
    summary: "Write an Agent Skill folder that teaches AI agents to use ReShiki",
    usage: "reshiki --cli skill -o FOLDER [--name NAME] [--executable PATH]
                           [--force] [--receipt]",
    options: &[
        SKILL_FOLDER,
        SKILL_NAME,
        SKILL_EXECUTABLE,
        SKILL_FORCE,
        SKILL_RECEIPT,
    ],
    tools: &[],
    operand: None,
    body: skill_help,
};

const HELP: CommandSpec = CommandSpec {
    name: "help",
    summary: "Show this help, or a command's help: reshiki --cli help <command>",
    usage: "reshiki --cli help [--json] [COMMAND]",
    options: &[JSON],
    tools: &[],
    operand: Some(Operand {
        name: "COMMAND",
        help: "Show one command's help or catalog entry; omit for every command.",
        sets: None,
    }),
    body: overview,
};

/// All documented commands, including optional xTB commands, in help order.
/// Option order is the parsing grammar.
pub(crate) const DOCUMENTED_COMMANDS: &[CommandSpec] = &[
    CONVERT,
    RENDER,
    RENDER_ORBITAL,
    COMPOSE,
    ANALYZE,
    REACTIONS,
    PREDICT_NMR,
    CALCULATE,
    CONFORMERS,
    READ_OUTPUT,
    EXPORT_INPUT,
    NAME,
    DOWNLOAD_MODEL,
    SIMULATE,
    CRYSTAL_SEARCH,
    CALC,
    TS,
    SCHEME,
    PATH_ORBITALS,
    PIECES,
    INFO,
    TOOLS,
    SCHEMA,
    SKILL,
    HELP,
];

#[cfg(feature = "xtb")]
pub(crate) const COMMANDS: &[CommandSpec] = DOCUMENTED_COMMANDS;
#[cfg(not(feature = "xtb"))]
pub(crate) const COMMANDS: &[CommandSpec] = &[
    CONVERT,
    RENDER,
    RENDER_ORBITAL,
    COMPOSE,
    ANALYZE,
    REACTIONS,
    PREDICT_NMR,
    READ_OUTPUT,
    EXPORT_INPUT,
    NAME,
    #[cfg(feature = "mlip")]
    DOWNLOAD_MODEL,
    #[cfg(feature = "mlip")]
    SIMULATE,
    #[cfg(feature = "mlip")]
    CRYSTAL_SEARCH,
    #[cfg(feature = "mlip")]
    TS,
    PIECES,
    INFO,
    TOOLS,
    SCHEMA,
    #[cfg(not(feature = "desktop-lite"))]
    SKILL,
    HELP,
];

const OVERVIEW_USAGE: &str = "reshiki --cli <command> [options]";
const XTB_OPTIONS_RULE: &str = "Repeatable options are --scf-retry (calc and ts) and --form and --break (ts). -- ends the options.";
const STDOUT_CONTRACT: &str = "\
stdout carries only the result: a file, a text report, one JSON line, or one receipt
  line with --receipt. With -o FILE and no --receipt it stays empty, except
  render-orbital, which prints one JSON line after writing the image.";
const XTB_STDOUT_CONTRACT: &str = "\
stdout carries only the result: a file, a text report, one JSON line, or one receipt
  line with --receipt. With -o FILE and no --receipt it usually stays empty.
  conformers and ts --rsk print text summaries. render-orbital and scheme print one JSON line.";
const SUCCESS_MEANING: &str = "success";
const FAILURE_MEANING: &str =
    "the operation failed, or reading the input or writing the output failed";
const USAGE_MEANING: &str = "usage error";
const RESOURCE_MEANING: &str = "the memory ceiling was reached";

fn contracts(commands: &[CommandSpec]) -> (&'static str, &'static str) {
    if commands.contains(&CALC) {
        (XTB_OPTIONS_RULE, XTB_STDOUT_CONTRACT)
    } else {
        ("-- ends the options.", STDOUT_CONTRACT)
    }
}

/// Machine-readable help from the same specs the parser and prose help use.
pub(crate) fn catalog_json(topic: Option<&CommandSpec>) -> Map<String, Value> {
    let (options_rule, stdout) = contracts(COMMANDS);
    let commands: Vec<_> = COMMANDS
        .iter()
        .filter(|spec| topic.is_none_or(|topic| *spec == topic))
        .map(|spec| {
            let operand = spec.operand.map(|operand| {
                json!({
                    "name": operand.name, "help": operand.help, "sets": operand.sets,
                })
            });
            let options: Vec<_> = spec
                .options
                .iter()
                .map(|option| {
                    json!({
                        "flag": option.flag, "value": option.value,
                        "default": option.default.map(|default| default()),
                        "help": option.help, "sets": option.sets,
                        "equivalent": option.equivalent,
                    })
                })
                .collect();
            json!({
                "name": spec.name, "summary": edition_help(spec.summary),
                "usage": one_line(&edition_help(spec.usage)),
                "tools": spec.tools, "operand": operand, "options": options,
            })
        })
        .collect();
    Map::from_iter([
        ("notice".into(), json!(NOTICE)),
        ("guide_url".into(), json!(GUIDE_URL)),
        ("usage".into(), json!(edition_help(OVERVIEW_USAGE))),
        ("commands".into(), json!(commands)),
        ("options_rule".into(), json!(options_rule)),
        (
            "output".into(),
            json!({
                "stdout": one_line(stdout),
                "stderr": {"warning": WARNING_PREFIX, "error": ERROR_PREFIX, "usage": USAGE_PREFIX},
            }),
        ),
        (
            "exit_codes".into(),
            json!([
                {"code": SUCCESS, "meaning": SUCCESS_MEANING},
                {"code": FAILURE, "meaning": FAILURE_MEANING},
                {"code": USAGE, "meaning": USAGE_MEANING},
                {"code": RESOURCE_EXIT,
                 "meaning": format!("{RESOURCE_MEANING} (see {HEAP_VARIABLE})")},
            ]),
        ),
        (
            "environment".into(),
            json!([{
                "name": HEAP_VARIABLE, "meaning": if COMMANDS.contains(&SIMULATE) {
                    format!("{HEAP_MEANING} (PET defaults to half the available memory, bounded to {DEFAULT_HEAP_MIB}-{PET_MAX_AUTO_HEAP_MIB} MiB)")
                } else { HEAP_MEANING.to_owned() }, "unit": HEAP_UNIT,
                "min": HEAP_MIB.start(), "max": HEAP_MIB.end(), "default": DEFAULT_HEAP_MIB,
                "invalid_exit": USAGE,
            }]),
        ),
    ])
}

/// `text` with its help-layout line breaks and indentation folded to spaces.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The command called `name`; the `--help` and `-h` aliases are not entries.
pub(crate) fn find(name: &str) -> Option<&'static CommandSpec> {
    // Explicit calls still explain that xTB is unavailable, while discovery
    // and generated agent references only list compiled commands.
    DOCUMENTED_COMMANDS.iter().find(|spec| spec.name == name)
}

/// The overview help, `help`'s body: the command list comes from [`COMMANDS`].
pub(crate) fn overview() -> String {
    overview_for(COMMANDS)
}

pub(in crate::cli) fn overview_for(commands: &[CommandSpec]) -> String {
    let width = commands
        .iter()
        .map(|spec| spec.name.len())
        .max()
        .unwrap_or_default();
    let mut text = format!("Usage: {OVERVIEW_USAGE}\n\nCommands:\n");
    for spec in commands {
        text.push_str(&format!("  {:width$}  {}\n", spec.name, spec.summary));
    }
    let (options_rule, stdout) = contracts(commands);
    let mut environment = heap_environment_help();
    if commands.contains(&SIMULATE) {
        environment.push_str(&format!(
            "  PET defaults to half the available memory, bounded to {DEFAULT_HEAP_MIB}-{PET_MAX_AUTO_HEAP_MIB} MiB.\n"
        ));
    }
    let end = format!(
        "\n\
{options_rule}

Examples:
  reshiki --cli convert --smiles 'CCO' -o ethanol.mol
  reshiki --cli convert scheme.rsk -o figure.pdf
  reshiki --cli render scheme.rsk -o preview.png
  reshiki --cli analyze --smiles 'c1ccccc1O'
  reshiki --cli predict-nmr --smiles 'CCOC(C)=O' --nucleus 13C
  reshiki --cli name --smiles 'CC(=O)O'
  reshiki --cli compose proposal.json -o scheme.svg

Output:
  {stdout}
  Warnings and errors go to stderr.

Exit status:
  {SUCCESS:<2}  {SUCCESS_MEANING}
  {FAILURE:<2}  {FAILURE_MEANING}
  {USAGE:<2}  {USAGE_MEANING}
  {RESOURCE_EXIT:<2}  {RESOURCE_MEANING} (see {HEAP_VARIABLE})

{environment}
Files named on the command line are read and written with your own
permissions. On Windows, release builds cannot write to a console window:
redirect the output, for example `reshiki --cli info > info.json`.

Documentation: {GUIDE_URL}
",
    );
    text.push_str(&end);
    text
}

const ANALYZE_HELP: &str = "\
Prints the molecular properties of a structure or drawing as one JSON line:
SMILES, formula, mass, exact mass, logP, TPSA, hydrogen-bond donors and
acceptors, rings, unpaired electrons, InChI and InChIKey, under
value.analysis. The input is read as for convert (reshiki --cli help convert).
";

const INFO_HELP: &str = "\
Prints ReShiki's versions, the limits it enforces and the input and output
formats as one JSON line.

grants and files describe the file tools of reshiki --mcp; the command line
uses neither.
";

/// The agent reference's Proposal section: the schema and an example.
const PROPOSAL_URL: &str = "https://reshiki.com/developer/agent-reference/#proposal";

/// Convert and compose print the export receipt's detail as a warning.
const EXPORT_DETAIL_HELP: &str = "\
Export details, such as PNG size and dpi, are printed to stderr as a
`reshiki: warning:` line; this does not mean the command failed.
";

fn convert_help() -> String {
    let budgets = Budgets::default();
    format!(
        "\
Usage: {usage}

Converts a structure or drawing, making the file as the app's Export does.

Input, exactly one of:
  INPUT          A file. Without --from, its extension picks the format:
                 .rsk, .reshiki and .moruno are ReShiki drawings; .mol, .rxn,
                 .rsmi, .smarts, .cdxml, .cdx, .cds and .inchi are read as such. Crystal files
                 (.cif, .pdb, .ent, .vasp, .poscar, .contcar, .xyz, .extxyz,
                 or POSCAR/CONTCAR names without a molecular extension)
                 are not supported by convert, including with --from auto.
                 PNG, SVG and PDF pictures open the ReShiki drawing inside.
                 Other names are read as SMILES.
  -              Standard input; needs --from.
  --smiles TEXT  SMILES text; cannot be combined with --from.

Options:
  --from FORMAT  The input format: {inputs}.
                 rsk is another name for reshiki. name reads a chemical
                 name, parsed offline:
                 echo caffeine | reshiki --cli convert - --from name --to smiles
  --to FORMAT    The output format: {outputs}.
                 rsmi is reaction SMILES; rxn and rsmi need a reaction.
                 Without --to, the extension of OUTPUT picks it (.smi is smiles).
  -o OUTPUT      Write the file to OUTPUT. Without -o, or with -o -, the file
                 goes to stdout and needs --to; pdf, png and cdx are never
                 written to a terminal.
  --pages        Export every publication page as one PDF (pdf only).
  --svg-text MODE
                 Draw svg text as outlines (outline, the default), the same
                 in every viewer, or keep it as text (live).
  --no-editable-drawing
                 Omit the editable drawing from PNG, SVG and single-figure PDF.
                 Use this for journal submissions. --pages always omits it.
  --force        Replace OUTPUT if it exists; otherwise that is an error.
  --receipt      With -o OUTPUT, print one JSON line to stdout:
                 {{\"receipt\": {{\"format\", \"byte_len\", \"detail\"}}, \"api\": {{…}}}}.
  --nucleus NUCLEUS --labels FORMAT
                 Predict 1H or 13C shifts as predict-nmr does and write
                 them as atom numbers, replacing any on those atoms.
                 Choose value (1.28), numbers (#3), ppm (1.28 ppm)
                 or both (#3 · 1.28 ppm). Only for {labels}.
                 Cite predict-nmr's credit with published values.
  --decimals N   With --labels, the ppm decimal places, 0 to 4: by default
                 2 for 1H (7.26 ppm) and 1 for 13C (128.4 ppm).

Inputs are at most {text} bytes ({cdx} for cdx), so a ReShiki drawing with
large embedded pictures that the app opens can be too large here. Use rsk
to keep an editable native drawing. EMF output is unavailable.

{EXPORT_DETAIL_HELP}",
        usage = CONVERT.usage,
        labels = super::args::LABEL_FORMATS.join(", "),
        inputs = input_formats().join(", "),
        outputs = output_formats().join(", "),
        text = budgets.max_text_bytes,
        cdx = io::limit("cdx", &budgets),
    )
}

fn render_help() -> String {
    let render = Budgets::default().render;
    format!(
        "\
Usage: {usage}

Renders the preview the assistant looks at: png on white, scaled to fit
--width × --height, or svg with a transparent surround. For figures to
publish, use convert. The input is read as for convert
(reshiki --cli help convert).

Options:
  --to FORMAT  The image format: {formats}.
               Without --to, the extension of OUTPUT picks it.
  -o OUTPUT    Write the image to OUTPUT. Without -o, or with -o -, it goes
               to stdout and needs --to; png is never written to a terminal.
  --svg-text MODE
               Draw svg text as outlines (outline, the default), the same
               in every viewer, or keep it as text (live).
  --no-editable-drawing
               Omit the editable drawing from PNG and SVG previews.
  --width N    The widest a png may be, in pixels (default {width}).
  --height N   The tallest a png may be, in pixels (default {height}).
               Each is {min} to {max}, and a png has at most {pixels} pixels.
  --force      Replace OUTPUT if it exists; otherwise that is an error.
",
        usage = RENDER.usage,
        formats = render_formats().join(", "),
        width = render.default_width,
        height = render.default_height,
        min = render.min_side,
        max = render.max_side,
        pixels = render.max_pixels,
    )
}

fn render_orbital_help() -> String {
    let input = if cfg!(feature = "desktop-lite") {
        "\
Draw one orbital from the coefficients saved with a single-geometry .rsk\n\
result. ReShiki Lite cannot calculate missing coefficients or read XYZ\n\
files. If full ReShiki can show the orbital, select it there and choose\n\
Appearance → Pin to model, or place it on the drawing. Then save the .rsk.\n"
    } else {
        "\
Draw one orbital from a single-geometry .rsk result or calculate the first\n\
frame of an XYZ file with xTB. The calculation options --method, --charge,\n\
--uhf and --alpb apply only to XYZ input. When a saved xTB result has no\n\
coefficient rows, xTB recomputes them. Stored rows render in any build.\n"
    };
    format!(
        "Usage: {}\n\n{input}\n\
After writing the image, print one JSON line with file, orbital, spin,\n\
energy_ev, iso and recomputed.\n\n{}",
        RENDER_ORBITAL.usage,
        option_help(&RENDER_ORBITAL, 20),
    )
}

fn compose_help() -> String {
    format!(
        "\
Usage: {usage}

Lays out a Proposal as ReShiki's assistant composes its drafts, in the
default style, then writes the drawing as convert does.

PROPOSAL is a JSON file, or - for standard input, of at most {text} bytes;
its replace_ids must be empty. The Proposal schema and an example are at
{PROPOSAL_URL}
Run `reshiki --cli schema proposal` for the schema.

Options:
  --to FORMAT  The output format: {outputs}.
               Without --to, the extension of OUTPUT picks it (.smi is smiles).
  -o OUTPUT    Write the file to OUTPUT. Without -o, or with -o -, the file
               goes to stdout and needs --to; pdf, png and cdx are never
               written to a terminal.
  --pages      Export every publication page as one PDF (pdf only).
  --svg-text MODE
               Draw svg text as outlines (outline, the default), the same
               in every viewer, or keep it as text (live).
  --no-editable-drawing
               Omit the drawing from PNG, SVG and single-figure PDF.
  --force      Replace OUTPUT if it exists; otherwise that is an error.
  --receipt    With -o OUTPUT, print one receipt JSON line to stdout, as
               convert does.

Use rsk for a native drawing with editable arrows, marks and brackets.

{EXPORT_DETAIL_HELP}",
        usage = COMPOSE.usage,
        text = Budgets::default().max_text_bytes,
        outputs = output_formats().join(", "),
    )
}

fn analyze_help() -> String {
    format!("Usage: {}\n\n{ANALYZE_HELP}", ANALYZE.usage)
}

fn download_model_help() -> String {
    format!(
        "Usage: {}

Download the official PET-OAM-L checkpoint from Hugging Face (about 772 MB)
and verify its SHA-256 digest before installing it in ReShiki's mlip-models
directory. A matching file is reused offline. A different file is left intact
and the command fails. No Python interpreter is required.

Print one JSON receipt with model, path, weights_sha256, bytes and license.
A warning indicates when RESHIKI_PET_MODEL overrides the downloaded file.
Neither simulate nor crystal-search downloads weights automatically.\n",
        DOWNLOAD_MODEL.usage
    )
}

const PET_SETUP: &str =
    "The native Rust engine reshiki-pet uses the local pet-oam-l-v0.1.1.ckpt file.
Run reshiki --cli download-model pet-oam-l to install it from Hugging Face
(about 772 MB) or set RESHIKI_PET_MODEL to its local path. Auto selects
Metal on Apple Silicon and CPU elsewhere. Set RESHIKI_PET_DEVICE to cpu or
metal (mps is an alias). An explicit --device cpu or --device gpu takes
precedence. PET GPU calculations require Apple Silicon.
PET can reuse exactly repeated sites in a periodic cell. Set
RESHIKI_PET_SITE_REUSE=0 for a full-cell run. Single-frame energy and
gradient results include network_sites, the number of centers evaluated.
The PET CLI heap defaults to half the available memory, bounded to 2-8 GiB.
RESHIKI_AGENT_HEAP_MB overrides it. Metal buffers have a separate device limit.";

fn simulate_help() -> String {
    format!(
        "Usage: {}\n\nRead the first .xyz or .extxyz frame in angstroms by default. With --batch,
MACE, PET-OAM-L or Orb OMat returns one energy per frame in input order. Each
frame needs its own Lattice and can have a different composition.

Use Orb-v3 OMat, MACE or PET-OAM-L for fixed-cell relaxation with optimize
or cell-optimize to relax the atoms and cell. Polymer FF is an experimental
CPU model for explicit-H PE, iPP and PET polymers. It supports energy,
gradient and md. MACE, PET-OAM-L and polymer-ff require a neutral periodic
cell with a Lattice and zero unpaired electrons. Omit --threads for these
models. MACE requires Apple Silicon Metal. Frequencies use the input molecular
geometry. Langevin MD uses friction 0.01 per fs.

{PET_SETUP}
PET manages parallelism automatically and omits threads from its JSON output.
PET energy skips derivatives. Use --task gradient for forces and stress.

Print one JSON line including the backend, energy in eV, steps and frame count.
Gradient results include forces in eV/angstrom. Check converged after relaxation.

{}",
        SIMULATE.usage,
        option_help(&SIMULATE, 20)
    )
}

fn crystal_search_help() -> String {
    format!(
        "Usage: {}\n\nInstall Orb-v3 OMat, MACE-MP-0b3 or PET-OAM-L. The search relaxes periodic
cells and ranks converged candidates by predicted energy per atom within each
composition. Each exact composition and atom count gets its own budget.
Failed proposals and relaxations count toward that budget.

The population size and remaining attempts limit how many workers can run at
once. By default PET Metal fits up to 8 independent optimizers into a
128-atom batch based on the largest cell. Each search in a two-model
campaign selects its own default. Pass --workers 1 to run serially.

For a fixed formula, choose the number of formula units per cell.
  reshiki --cli crystal-search --formula Si --formula-units 2,4,8 --out si

In larger cells, --restack uses part of the first generation to try new
stacking arrangements. It keeps independent starts and the same budget.
  reshiki --cli crystal-search --formula AuPdO2 --grow-to 16 --explore --restack --out au-pd-o2

{PET_SETUP}

With --also-model, install both selected models. Each search gets the full
attempt budget. The secondary search uses Orb on CPU, MACE on Metal or PET
on auto. Only primary-model energies enter the combined ranking and hull.
  reshiki --cli crystal-search --formula AuPdO2 --model mace-mp-0b3 --also-model orb-v3-conservative-20-omat --out paired

For a binary system, vary the ratio of two elements up to the atom limit.
With a limit of 4, the default budget allows 14 × 48 = 672 relaxation attempts.
  reshiki --cli crystal-search --elements Na,Cl --max-atoms 4 --out na-cl

For a ternary system, the sweep also includes all three binary pairs.
With a limit of 4, the default budget allows 34 × 48 = 1632 relaxation attempts.
  reshiki --cli crystal-search --elements Li,Al,O --max-atoms 4 --out li-al-o

The sampled convex hull is an MLIP estimate based on the phases found in this
run. Missing phases and model errors can change which structures appear stable.

Read the JSON summary on stdout or open result.json. Each search writes
attempts.jsonl and extended XYZ files. With --also-model, find the two reports
and optional live views under primary/ and secondary/. The top-level
refinements.jsonl tracks secondary candidates through the final relaxation.

{}",
        CRYSTAL_SEARCH.usage,
        option_help(&CRYSTAL_SEARCH, 28)
    )
}

fn reactions_help() -> String {
    format!(
        "Usage: {}\n\nExport the reaction steps recorded in a drawing. The version 1 JSON includes\nparticipants, coefficients, conditions, source references and links between steps.\nCheck summary.incomplete for partial records or arrows with no assigned roles.\nReShiki never infers roles from positions here.\n\nWrite one JSON line to standard output or use -o FILE.json. Add --force to\nreplace an existing JSON file. The input drawing stays unchanged.\n",
        REACTIONS.usage
    )
}

fn calc_help() -> String {
    let mut text = format!("Usage: {}\n\n", CALC.usage);
    text.push_str(&option_help(&CALC, 28));
    text.push_str(
        "\n--localize ibo adds an \"ibos\" object. Its orbitals are the IBO-style localized\n\
orbitals (lone pairs, bonds, π systems) with atom populations and AO coefficients.\n\
Each mo_weights row splits one occupied MO over them: weights sum to 1 over the\n\
MO's own spin, and mo is its row in orbitals (0-based), as the MO diagram numbers it.\n\
Virtual MOs, the LUMO and above, have no weights.\n\
\nUse calculate for the compact calculation summary.\nSee docs/xtb-worker.md (Command line)\n",
    );
    text
}

fn ts_help() -> String {
    let mut text = format!(
        "Usage: {}\n\n\
Search using GFN2-xTB (default) or g-xTB with axtb conventions, in the gas\n\
phase or in implicit solvent (--alpb or --gbsa). Both models accept\n\
{}.\n\
g-xTB adds the GFN2-xTB solvation energy, as in the app.\n\
g-xTB is closer to DFT energies; slower for large molecules. Requires the xtb feature.\n\
For --method orbmol-v2 install the full FP32 weights. Requires mlip or xtb.\n\
OrbMol uses no solvent or SCF settings and does not produce orbital data.\n\
Supply two atom-mapped XYZ files or one XYZ file with the bond changes.\n\
Each structure must have 2 to {} atoms. With two files, atom order\n\
defines the map. --remap-hydrogens requires two files and keeps heavy atoms\n\
mapped by order.\n\
For --refine gxtb, supply --ts with endpoint inputs, or --from a verified\n\
GFN2-xTB output directory. All refinement checks and endpoints use g-xTB.\n\
After an SCF failure the worker retries at 1000 K and then at 3000 K,\n\
with at least 1000 iterations. --scf-retry replaces these settings.\n\
Unverified g-xTB candidates never report a barrier. Output files must be new.\n\n\
{}\n\
Exit 0 requires a converged saddle, one frequency below -50 cm-1 in both\n\
checks, and IRC branches whose relaxed ends match both endpoints. Progress\n\
and the hydrogen mapping review go to stderr.\n\n\
Examples:\n  \
reshiki --cli ts --reactant hcn.xyz --product hnc.xyz --out-dir results\n  \
reshiki --cli ts --reactant hcn.xyz --form 1-3 --break 1-2 --json ts.json\n  \
reshiki --cli ts --method orbmol-v2 --reactant hcn.xyz --product hnc.xyz\n  \
reshiki --cli ts --method gxtb --reactant hcn.xyz --product hnc.xyz\n  \
reshiki --cli ts --alpb water --reactant complex.xyz --form 1-6 --break 1-2 --charge -1\n  \
reshiki --cli ts --refine gxtb --from results --out-dir refined\n",
        TS.usage,
        crate::science::SOLVENTS.join(", "),
        reshiki_optimize::ts::MAX_ATOMS,
        option_help(&TS, 28),
    );
    text.push_str(&format!(
        "\nDrawing mode (requires xTB)\n\nUsage: {}\n\n\
Run one arrow as the desktop Calculate card does. The drawing's saved method\n\
and solvent are used, with GFN2-xTB in the gas phase as the initial level.\n\
Resting-state schemes require the desktop app. Warnings go to stderr.\n\n\
{}\n\
Exit 0 for a verified transition state or discovered route, 1 for a calculation\n\
failure, unverified candidate or endpoint-only result, and 2 for usage or\n\
review errors. The drawing is saved only when there is a result to store.\n",
        TS_RSK.usage,
        option_help(&TS_RSK, 28),
    ));
    text.push_str(&format!(
        "\nReaction-path movie\n\nUsage: {}\n\n\
Show the structure or up to four synchronized orbital panels in argument order.\n\
The profile shows kcal/mol relative to the optimized reactant. Use path-orbitals\n\
to find orbital names and localized ranks. Output files must be new.\n\n{}",
        TS_MOVIE.usage,
        option_help(&TS_MOVIE, 28),
    ));
    text
}

fn scheme_help() -> String {
    format!(
        "Usage: {}\n\nCalculate consecutive reaction steps with xTB. Each shared species is computed once.
Write the updated drawing to -o and one JSON summary to stdout. Progress goes to stderr.
A missing barrier leaves a gap with a reason. A partial result exits 1 and keeps the
available energies. Use --energies-only to skip all barrier searches.\n\n{}\nExample:\n  reshiki --cli scheme chain.rsk -o profile.rsk --energies-only\n",
        SCHEME.usage, option_help(&SCHEME, 28)
    )
}

fn path_orbitals_help() -> String {
    format!(
        "Usage: {}\n\n\
Compute canonical and localized orbitals along a saved reaction path,\n\
as the app's Path tab does, at the path's own level: its method, solvent and\n\
charge. Rerun ts for another level. The bonds that form and break are the ts\n\
--form and --break pairs, or the endpoints' bond changes.\n\
Without --diagram, a path with mirror symmetry through its forming bonds shows\n\
the wh correlation diagram, and any other path the energy view.\n\
A summary goes to stdout and progress to stderr. Output files must be new.\n\n\
{}\n\
Examples:\n  \
reshiki --cli ts --reactant diene.xyz --form 1-6 --form 4-5 --out-dir da\n  \
reshiki --cli path-orbitals --from da --json orbitals.json --svg wh.svg --png wh.png\n  \
reshiki --cli path-orbitals --from da --diagram energy --svg energy.svg\n  \
reshiki --cli path-orbitals --from search.rsk --place-arrows mechanism.rsk\n",
        PATH_ORBITALS.usage,
        option_help(&PATH_ORBITALS, 28),
    )
}

fn option_help(spec: &CommandSpec, width: usize) -> String {
    let mut text = String::from("Options:\n");
    for option in spec.options {
        let label = match option.value {
            Some(value) => format!("{} {value}", option.flag),
            None => option.flag.to_string(),
        };
        text.push_str(&format!("  {label:<width$} {}\n", option.help));
    }
    text
}

fn calculate_help() -> String {
    let mut text = format!(
        "Usage: {}\n\nRuns the calculate tool and prints its labelled result as one JSON line.\nOnly available in builds with xTB. Reads at most {} bytes and {} atoms.\nFrequencies allow at most {} atoms. The calculation deadline is 30 minutes.\n\n",
        CALCULATE.usage,
        Budgets::default().max_text_bytes,
        crate::qcdata::MAX_CALC_ATOMS,
        crate::qcdata::MAX_HESSIAN_ATOMS,
    );
    text.push_str(&option_help(&CALCULATE, 26));
    text
}

fn conformers_help() -> String {
    format!(
        "Usage: {}

Search one molecule with the same defaults as Calculate → Conformers.
Only available in builds with xTB. The search needs bonds and does not accept XYZ input.
Read standard input with - and --from FORMAT, as for convert.
The default is gas phase. GFN-FF requires closed shells and runs in the gas phase.
XYZ and JSON contain the same ranked conformers, lowest energy first.
A short summary goes to stdout and notes go to stderr.
The default ETKDG base seed is {BASE_SEED}.

{}",
        CONFORMERS.usage,
        option_help(&CONFORMERS, 22),
    )
}

fn read_output_help() -> String {
    format!(
        "Usage: {}\n\nRuns the read_output tool and prints its labelled result as one JSON line,\nincluding job summaries, calculated values and the selected XYZ geometry.\n\nOptions:\n  --job N  Select a zero-based job index; omit for the default job.\n\nReads at most max_text_bytes ({} bytes).\n",
        READ_OUTPUT.usage,
        Budgets::default().max_text_bytes,
    )
}

fn predict_nmr_help() -> String {
    let body = "\
Predicts 1H or 13C NMR chemical shifts offline, as the app's Predict NMR
does, and prints them as one JSON line. The input is read as for convert
(reshiki --cli help convert) and must be exactly one molecule.

Options:
  --nucleus NUCLEUS  1H or 13C. Required.

value.rows has one row per site, in drawing order. atom is the drawing's
atom ID: for SMILES, the atom's position counting from 1 after explicit H
are removed as RDKit does, which is RDKit MolFromSmiles index atom - 1;
for a MOL file, its position in the atom block, counting from 1. A 1H row
names the heavy atom that carries the H. ppm, shell, references, sd, min
and max are null for a site without reference data, and note says why.
value also carries the method, data version, conditions, limitations and
credit; cite credit with published values.

A molecule with no sites for the nucleus, or with metals, charges,
radicals or isotope labels, is an error.
";
    format!("Usage: {}\n\n{body}", PREDICT_NMR.usage)
}

fn export_input_help() -> String {
    let mut text = format!(
        "Usage: {}\n\n\
Writes input for another program from the first frame of INPUT.xyz (Å).\n\
Without --out, the input goes to stdout. With --out, the main file is\n\
replaced and new companions go beside it. An existing companion file\n\
stops the export. Warnings go to stderr.\n\n\
Endpoint files are only for Gaussian qst2/qst3 and ORCA neb-ts. They must\n\
list the same elements as INPUT.xyz in the same order. Corresponding atoms\n\
must have the same index in every structure.\n\nOptions:\n",
        EXPORT_INPUT.usage,
    );
    for option in EXPORT_INPUT.options {
        let flag = match option.value {
            Some(value) => format!("{} {value}", option.flag),
            None => option.flag.into(),
        };
        text.push_str(&format!("  {flag:<19} {}\n", option.help));
    }
    text.push_str("\nTemplates:\n");
    for (index, template) in reshiki_io::qc_input::builtin_templates().iter().enumerate() {
        let only = template
            .only
            .map(|program| format!(" ({} only)", program.label()))
            .unwrap_or_default();
        text.push_str(&format!("  {}  {}{only}\n", index + 1, template.name));
    }
    text.push_str(
        "\nExample:\n  reshiki --cli export-input --program gaussian --job qst3 --reactant reactant.xyz --product product.xyz ts.xyz\n",
    );
    text
}

fn name_help() -> String {
    let body = "\
Prints the systematic name of one molecule or charge-balanced salt. The
input is read as for convert (reshiki --cli help convert). The name is
generated locally by the openclatura port and printed only after the OPSIN
port reconstructs the same structure (for a radical ion, its neutral parent).

Options:
  --isotope-style STYLE  iupac (default), as in (2H3)methanol, or boughton,
                         as in methanol-d3.
  --json                 Print the name, status, alternatives and curated
                         aliases as one JSON line.
  --locants              Print JSON with parent locants in input atom order.

Without --json or --locants, prints only the name followed by a newline. With either,
prints one JSON line with value, the import's warnings and versions.
value contains name, preferred, status, reason, detail, alternatives and aliases:
  preferred      true only when status is preferred.
  status         preferred = the preferred IUPAC name (IUPAC 2013);
                 not_preferred = systematic, known not to be the preferred
                 IUPAC name, with the reason;
                 unverified = systematic, preference not verified.
  reason         The snake_case naming-rule reason, or null for preferred.
  detail         The status detail sentence.
  aliases        Curated names matching the exact isomeric graph, or [].
  alternatives   Other verified names, each with name, status and reason.
With --locants, value also contains locants: one string or null per imported
atom, in input atom order. Atoms outside the principal parent have null.
";
    format!("Usage: {}\n\n{body}", NAME.usage)
}

fn info_help() -> String {
    format!("Usage: {}\n\n{INFO_HELP}", INFO.usage)
}

fn tools_help() -> String {
    let body = "\
Prints one JSON line with the experimental notice, the data-not-instructions
rule, the guide URL and every operation tool reshiki --mcp serves, including
its title, description, inputSchema and hints. The catalog is versioned by
api.operation_api. Run `reshiki --cli help --json` for the commands as JSON.
";
    format!("Usage: {}\n\n{body}", TOOLS.usage)
}

fn schema_help() -> String {
    let body = "\
Use proposal for the standard Proposal schema that compose reads. Use
mechanism to include electron arrows, atom marks and brackets in a sketch.
Both print a single JSON line that you can save as a schema file.
The MCP compose tool fills in explanation and replace_ids. Its schema
tool returns the sketch fields for the names sketch and mechanism.
";
    format!("Usage: {}\n\n{body}", SCHEMA.usage)
}

fn pieces_help() -> String {
    let body = "\
check validates lab equipment piece files (.reshiki-piece). It checks the
format, limits, references between shapes, joints, parts and parameters,
and whether each joint sits on the rim of its opening. It prints one JSON line,
{\"pieces\": [{\"file\", \"ok\", \"id\", \"revision\", \"hash\"} or
{\"file\", \"ok\": false, \"error\"}]}, and exits 1 when any file fails. The
hash is the piece's content identity.

render validates one piece and draws it alone in the default line style.
  --to FORMAT    Choose svg (default) or png.
  -o OUTPUT      Write to OUTPUT. Omit -o or use -o - for stdout.
                 PNG output to a terminal is refused.
  --dark         Use dark canvas colors.
  --force        Replace OUTPUT if it exists.
";
    format!("Usage: {}\n\n{body}", PIECES.usage)
}

fn skill_help() -> String {
    let body = "\
Writes an Agent Skill that teaches AI agents to use ReShiki: the folder
FOLDER/NAME with SKILL.md, references/cli.md, references/mcp-tools.md,
references/limits-and-errors.md, references/setup.md,
assets/proposal-schema.json and assets/examples/esterification.json.
Review the files before you install the skill. Nothing is sent over the
network.

Options:
  -o FOLDER          The folder that holds skills, such as ~/.claude/skills,
                     .claude/skills, ~/.agents/skills or .agents/skills. It
                     must exist; it is never created.
  --name NAME        The skill's name and folder name (default reshiki):
                     1 to 64 lowercase letters, digits and hyphens, with no
                     leading, trailing or double hyphen. It must not contain
                     claude or anthropic.
  --executable PATH  The absolute path of the ReShiki executable that the
                     recipes and setup snippets run (default: this
                     executable, as the system reports its path).
  --force            Replace the generated files if FOLDER/NAME exists; other
                     files in it are kept. A symbolic link in place of
                     FOLDER/NAME or one of its generated folders is refused.
  --receipt          Print one JSON line to stdout after writing:
                     {\"skill\": {\"path\", \"name\", \"files\"}, \"api\": {…}}.

Without --force, an existing FOLDER/NAME is an error and nothing is
written. A failure part-way leaves the files already written. Without
--receipt, stdout stays empty.
";
    format!("Usage: {}\n\n{body}", SKILL.usage)
}
