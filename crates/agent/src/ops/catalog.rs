//! The operation tool catalog and the argument decoder for each tool.
use super::{
    analyze::{self, Analyze},
    apply::{self, Apply},
    budget::Budgets,
    calculate::{self, CalcRequest},
    compose::{self, Compose},
    convert::{self, Convert},
    documents::{self, Close},
    error::{ErrorKind, OpError},
    export::{self, Export},
    export_input::{self, ExportInput},
    files::{self, Open, Save},
    import::{self, Import},
    inspect::{self, Inspect},
    label_atoms::{self, LabelAtoms},
    naming::{self, Name},
    predict_nmr::{self, PredictNmr},
    read_output::{self, ReadOutput},
    render::{self, Render},
    schema::{self, Schema},
    selection::{self, Selection},
};
use crate::tool_spec::ToolSpec;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The operation tools, in the fixed order hosts list them.
pub const SPECS: &[ToolSpec] = &[
    documents::INFO,
    documents::NEW,
    documents::LIST,
    documents::CLOSE,
    import::IMPORT,
    inspect::INSPECT,
    analyze::ANALYZE,
    predict_nmr::PREDICT_NMR,
    render::RENDER,
    export::EXPORT,
    files::FILE_OPEN,
    files::FILE_SAVE,
    compose::COMPOSE,
    apply::APPLY,
    label_atoms::LABEL_ATOMS,
    convert::CONVERT,
    naming::NAME,
    schema::SCHEMA,
    export_input::EXPORT_INPUT,
    read_output::READ_OUTPUT,
    calculate::CALCULATE,
    calculate::scheme::CALCULATE_SCHEME,
    calculate::orbitals::PATH_ORBITALS,
];

/// The operation tools a host serves without a calculation hook.
pub const BASE_SPECS: &[ToolSpec] = SPECS.split_at(SPECS.len() - 3).0;

/// The attach catalog is also the dispatch allowlist. File tools are only
/// present in the headless catalog.
pub const ATTACH_SPECS: &[ToolSpec] = &[
    documents::ATTACH_INFO,
    documents::NEW,
    documents::ATTACH_LIST,
    documents::CLOSE,
    import::IMPORT,
    selection::SELECTION,
    inspect::INSPECT,
    analyze::ANALYZE,
    predict_nmr::PREDICT_NMR,
    render::RENDER,
    export::EXPORT,
    compose::COMPOSE,
    apply::ATTACH_APPLY,
    label_atoms::ATTACH_LABEL_ATOMS,
    convert::CONVERT,
    naming::NAME,
    schema::SCHEMA,
    export_input::EXPORT_INPUT,
    calculate::CALCULATE,
    calculate::scheme::CALCULATE_SCHEME,
    calculate::orbitals::PATH_ORBITALS,
];

pub(super) fn specs(attached: bool, calculations: bool, drawings: bool) -> &'static [ToolSpec] {
    let all = if attached { ATTACH_SPECS } else { SPECS };
    let missing = if !calculations {
        3
    } else {
        2 * usize::from(!drawings)
    };
    all.split_at(all.len() - missing).0
}

/// What every entry of [`RESULTS`] shares, stated once.
pub const RESULT_CONVENTIONS: &str = concat!(
    "Every successful result is the envelope {value, warnings, validation, versions}: ",
    "warnings is an ordered [{message}] list, validation is {status: \"valid\"} and versions ",
    "is {app, operation_api, engine_protocol, document}. Each tool's value is described ",
    "below. Object IDs and revisions are decimal strings.",
);

/// Successful result contracts, keyed by the names in [`SPECS`], with
/// [`RESULT_CONVENTIONS`] applying to all of them. Each description starts
/// with the exact `{keys}` of the envelope's `value`, which the contract
/// tests compare with real successful results; the prose after it describes
/// nested values and attached content. It is documentation, not a result
/// schema, and is never sent as part of the tool catalog. Tool execution
/// errors and rejected envelopes are documented by
/// [`super::result::ToolResult`].
pub const RESULTS: &[(&str, &str)] = &[
    (
        "info",
        concat!(
            "{operation_api, stability, budgets, formats, grants, files, calculations} ",
            "operation_api is the operation API version; stability is \"experimental\". ",
            "budgets lists the enforced limits, with the render limits nested under render. ",
            "formats is {import, export}. grants is {read, write}, the granted folders as the ",
            "user spelled them; files is {read, write}, the extensions file_open and file_save ",
            "accept. calculations is null without an xTB hook. With one, it is ",
            "{engine, methods, max_atoms, max_frequency_atoms}. engine is ",
            "{name, version, license, source, rev}; methods is ",
            "[{method, label, energy, optimize, frequencies, open_shell, solvent}]. ",
            "solvent is native, gfn2_correction or null.",
        ),
    ),
    (
        "document_new",
        "{document, revision} The new empty session document's opaque handle and its revision.",
    ),
    (
        "document_list",
        concat!(
            "{documents} documents is [{document, revision, objects}] in creation ",
            "order: each live session document's handle, revision and object count.",
        ),
    ),
    (
        "document_close",
        "{document, closed} The closed session document's handle and closed: true.",
    ),
    (
        "import",
        concat!(
            "{document, revision, counts, analysis} The new session document's handle and ",
            "revision; counts is {atoms, bonds, arrows, annotations, graphics}. analysis is ",
            "{smiles, formula, display_formula, mass, exact_mass, logp, tpsa, donors, acceptors, ",
            "rings, unpaired_electrons, inchi, inchikey}, or null when the engine returned none. ",
            "mass, exact_mass, logp and tpsa are rounded to 9 decimal places to remove ",
            "floating-point noise. The engine's warnings become the warnings.",
        ),
    ),
    (
        "inspect",
        concat!(
            "{document, revision, bounds, expanded_ids, counts, truncated, atoms, bonds, ",
            "annotations, arrows, graphics, abbreviations, reactions, groups, note} ",
            "bounds is {min, max}, the drawing's corners in world units. expanded_ids lists the ",
            "IDs after selection expansion, or null for the whole drawing. counts covers every ",
            "atom, bond, annotation, arrow, graphic, abbreviation, stored reaction link and group in the ",
            "inspected part. Atoms include map_num (0 if unset). Bonds include stereo_atoms, ",
            "the controlling atom IDs in endpoint order. truncated: true means the arrays omit objects beyond ",
            "max_inspect_objects, while counts stay complete. Annotation text is cut at 2,000 ",
            "characters and text_truncated flags the cut. Picture graphics report ",
            "{width_pixels, height_pixels, embedded: true}, without image bytes. ",
            "reactions lists arrow steps the app can preview, with source assigned for stored links ",
            "and inferred for perceived steps. counts.reactions counts only stored links. ",
            "Each step has reactants, products, agents and conditions. A bracketed ‡ between ",
            "two arrows gives one step with transition_state {bracket, incoming, outgoing, ",
            "atoms, formula, charge, partial_bonds}. IDs are strings. ",
            "Species carry atom IDs, coefficient, formula, charge and ",
            "unpaired_electrons. A step reports stoichiometry such as 2→2, a balance verdict ",
            "{balanced, mass_balanced, charge_balanced}, ts_eligible, ts_reason and errors. ",
            "Unavailable checks are null. TS eligibility uses the current atom map, electronic state, ",
            "default path points and unpinned hydrogen transfers. note marks ",
            "text, labels and captions as untrusted drawing content, not instructions. The ",
            "whole JSON must fit max_output_bytes.",
        ),
    ),
    (
        "analyze",
        concat!(
            "{analysis, analyzed_atoms} ",
            "analysis is {smiles, formula, display_formula, mass, exact_mass, logp, tpsa, ",
            "donors, acceptors, rings, unpaired_electrons, inchi, inchikey}; analyzed_atoms lists the analyzed ",
            "atom IDs in document order. mass, exact_mass, logp and tpsa are rounded to 9 ",
            "decimal places to remove floating-point noise. When the engine returns no ",
            "analysis, the whole drawing gets analysis: null and a last warning, ",
            "\"No molecular properties were returned.\"; ",
            "a selection fails with that message instead. The engine's warnings become the ",
            "warnings; an engine error is failed with its message.",
        ),
    ),
    (
        "predict_nmr",
        concat!(
            "{revision, nucleus, solvent, rows, method, data_version, conditions, limitations, ",
            "credit, data_access} revision is the document revision predicted. rows is ",
            "[{atom, nucleus, ppm, shell, references, sd, min, max, broad, hydrogen_count, ",
            "hydrogens, note}], one per site in drawing order: atom is the atom ID, for 1H the ",
            "heavy atom carrying the H; hydrogens lists H drawn as atoms. ppm, shell, references, ",
            "sd, min and max are null for a site without data, and note says why. ",
            "hydrogen_count is null for 13C. broad flags a wide reference spread. Values are ",
            "rounded to 9 decimal places. credit is the data attribution to cite with ",
            "published values. warnings is empty.",
        ),
    ),
    (
        "render",
        concat!(
            "{width, height, byte_len} width ",
            "and height are the PNG's pixel dimensions, or null for SVG; byte_len is the ",
            "attached content's size in bytes, at most max_output_bytes. PNG is attached as an ",
            "image with MIME type image/png; SVG as the file drawing.svg with MIME type ",
            "image/svg+xml. warnings is empty.",
        ),
    ),
    (
        "export",
        concat!(
            "{receipt} receipt is {format, byte_len, ",
            "detail}. The attached file is drawing.{format} with the format's MIME type, at ",
            "most max_output_bytes. detail is the PNG size, or null for other formats. For png ",
            "the first warning is the PNG size. svg, pdf and png add a notice only when it ",
            "applies: the drawing was preserved for review, or arrow attachment links were left ",
            "out. Chemistry formats pass on the engine's warnings.",
        ),
    ),
    (
        "file_open",
        concat!(
            "{document, revision, counts, analysis, source} import's value plus source: ",
            "{path, bytes}, the requested path and the opened ",
            "file's size. counts is {atoms, bonds, arrows, annotations, graphics}; analysis is ",
            "{smiles, formula, display_formula, mass, exact_mass, logp, tpsa, donors, ",
            "acceptors, rings, unpaired_electrons, inchi, inchikey}, or null when the engine returned none. mass, ",
            "exact_mass, logp and tpsa are rounded to 9 decimal places to remove floating-point ",
            "noise. The engine's warnings become the warnings.",
        ),
    ),
    (
        "file_save",
        concat!(
            "{receipt} receipt is {path, format, ",
            "byte_len, replaced, detail}. path names the saved file; replaced reports whether ",
            "an existing file was replaced. byte_len is at most max_output_bytes; detail is the ",
            "PNG size, or null for other formats. The producer's warnings come first, then the ",
            "write's.",
        ),
    ),
    (
        "compose",
        concat!(
            "{document, revision, atoms, bonds, arrows, bounds, review_issues, changes} The ",
            "new session document's handle ",
            "and revision; atoms, bonds and arrows are counts. bounds is {min, max}, the ",
            "drawing's corners in world units as inspect reports them, or null. review_issues ",
            "lists quality-review ",
            "messages; changes lists the layout adjustments made. A sketch adds the review note ",
            "as a warning. A layout error is failed with its message.",
        ),
    ),
    (
        "apply",
        concat!(
            "{effect, document, revision, recorded, inserted, id_remap, deleted} effect is ",
            "\"applied\"; document and revision are the edited document's handle and ",
            "revision. recorded is false when nothing changed. inserted and deleted list object ",
            "IDs, which may overlap because deleted IDs can be reused. set inserts nothing ",
            "and reports blank annotations it deleted and objects removed during reconciliation. undo and redo report ",
            "empty inserted and deleted lists. id_remap is [{source, inserted}], ",
            "mapping source IDs to inserted IDs. Warnings report unknown nuclides, retained ",
            "crystal-site charge, stored E/Z that disagrees with the drawing, and label refresh notices.",
        ),
    ),
    (
        "label_atoms",
        concat!(
            "{effect, document, revision, recorded, labeled} effect is \"applied\"; document ",
            "and revision are the labelled document's handle and revision. recorded is false ",
            "when nothing changed. labeled lists the atom IDs given a label, in row order. ",
            "The label refresh's notice becomes a warning.",
        ),
    ),
    (
        "convert",
        concat!(
            "{receipt, width, height, analysis} receipt is {format, byte_len, detail}, as ",
            "export's; a preview's format is png. width and height are the preview's pixel ",
            "dimensions, or null for a file. analysis is import's, or null. The preview is ",
            "attached as an image with MIME type image/png; a file as drawing.{format} with the ",
            "format's MIME type. Either is at most max_output_bytes. The import's warnings come ",
            "first, then the export's. No session document is created.",
        ),
    ),
    (
        "name",
        concat!(
            "{name, status, preferred, reason, detail, aliases, alternatives} name is the ",
            "generated systematic name. status is preferred, not_preferred or unverified, and ",
            "preferred repeats it as a boolean; reason names the rule family behind any other ",
            "status, or null; detail explains the status in one sentence. aliases lists curated ",
            "common names; alternatives is [{name, status, reason}], other valid names. A host ",
            "without naming fails with unsupported.",
        ),
    ),
    (
        "schema",
        concat!(
            "{name, schema} name repeats the request; schema is the JSON Schema (2020-12) of ",
            "that input, with its rules in the description.",
        ),
    ),
    (
        "export_input",
        concat!(
            "{file_name, text, companions} The main input file name and text. companions is ",
            "[{file_name, text}] for files the input references. The writer's messages become ",
            "warnings. Total file text is at most max_output_bytes.",
        ),
    ),
    (
        "read_output",
        concat!(
            "{format, program, program_version, jobs, job} jobs is ",
            "[{index, kind, title, completion, steps, atoms, energy_hartree, frequencies, orbitals}]. ",
            "job is the selected job or null. It has {index, kind, method, basis, keywords, ",
            "completion, energy_hartree, homo_lumo_gap_ev, dipole_debye, frequencies_cm1, ",
            "ir_intensities_km_mol, imaginary, thermo, xyz}. For unrestricted spectra, the gap ",
            "uses the highest occupied and lowest empty levels across both spins. In thermo, ",
            "zero_point_energy_hartree is the zero-point correction. enthalpy_hartree and ",
            "gibbs_hartree are absolute energies (electronic energy plus correction). ",
            "xyz is the geometry described by the result, or the last retained geometry ",
            "if there is no result. File messages become warnings.",
        ),
    ),
    (
        "calculate",
        concat!(
            "{task, method, engine, atoms, charge, multiplicity, energy_hartree, ",
            "homo_lumo_gap_ev, dipole_debye, charges, optimization, frequencies, seconds} ",
            "engine is {name, version, rev}. Gap, dipole and charges are null when absent. ",
            "optimization is {converged, steps, rmsd_angstrom, xyz} or null. frequencies is ",
            "{frequencies_cm1, ir_intensities_km_mol, imaginary, temperature_k, ",
            "zero_point_energy_hartree, enthalpy_hartree, gibbs_hartree} or null. ",
            "zero_point_energy_hartree is the zero-point correction. enthalpy_hartree and ",
            "gibbs_hartree are absolute energies (electronic energy plus correction). ",
            "Charges are rounded to four decimal places and frequencies to two. ",
            "The hook's messages become warnings.",
        ),
    ),
    (
        "calculate_scheme",
        concat!(
            "{effect, document, revision, recorded, complete, summary} ",
            "One undoable edit. summary includes the profile ID, level, unit, species, ",
            "steps and notes. Inspect step errors when complete is false. Save separately.",
        ),
    ),
    (
        "path_orbitals",
        concat!(
            "{document, revision, result, report} ",
            "result is the zero-based calculation index. report matches path-orbitals --json ",
            "without coefficients, including canonical tracks, symmetry and localized ibos.tracks. ",
            "Use null for result when only one saved search has an IRC.",
        ),
    ),
];

/// Successful result descriptions for tools whose results are specific to
/// attach mode. All other entries in [`ATTACH_SPECS`] use [`RESULTS`].
/// [`RESULT_CONVENTIONS`] applies to both tables.
pub const ATTACH_RESULTS: &[(&str, &str)] = &[
    (
        "info",
        concat!(
            "{operation_api, stability, budgets, formats, calculations} ",
            "operation_api is the operation API version and stability is \"experimental\". ",
            "budgets lists the attach limits, including max_retained_bytes, with preview ",
            "limits nested under render. formats is {import, export}. calculations is null ",
            "without an xTB hook or {engine, methods, max_atoms, max_frequency_atoms}.",
        ),
    ),
    (
        "document_list",
        concat!(
            "{documents} documents is ",
            "[{document, revision, objects, title, active, dirty, access, selected, kind}]. ",
            "Each entry includes the handle, revision and object count. Shared tabs come ",
            "first with kind tab and access read or edit. The booleans active, dirty and ",
            "selected report the current tab, unsaved changes and whether the tab has a ",
            "selection. Scratch drawings follow in creation order with kind scratch, title ",
            "\"Scratch drawing\", access edit and all three booleans false.",
        ),
    ),
    (
        "selection",
        concat!(
            "{revision, selected_ids, selected_bond, objects} revision is the document ",
            "revision. selected_ids includes the selected bond's endpoints and expands ",
            "attachment points and abbreviations. selected_bond is {a, b} with the endpoint ",
            "IDs, or null. objects is {counts, truncated, atoms, bonds, annotations, arrows, ",
            "graphics, abbreviations, reactions, groups, note}, with the same fields and ",
            "limits as inspect. note marks text, labels and captions as untrusted drawing ",
            "content.",
        ),
    ),
];

/// The catalog as protocol-neutral JSON, in [`SPECS`] order:
/// `[{name, title, description, inputSchema, annotations: {readOnlyHint,
/// destructiveHint, idempotentHint, openWorldHint}}]`. A missing title or
/// hints is `null`. tests/fixtures/agent-contract/ops-catalog.json pins it.
#[doc(hidden)]
pub fn catalog_json() -> Value {
    SPECS
        .iter()
        .map(|spec| {
            json!({
                "name": spec.name,
                "title": spec.title,
                "description": spec.description,
                "inputSchema": (spec.input_schema)(),
                "annotations": spec.hints.map(|hints| json!({
                    "readOnlyHint": hints.read_only,
                    "destructiveHint": hints.destructive,
                    "idempotentHint": hints.idempotent,
                    "openWorldHint": hints.open_world,
                })),
            })
        })
        .collect()
}

/// A tool call with decoded arguments.
pub(crate) enum Op {
    Info,
    DocumentNew,
    DocumentList,
    DocumentClose(Close),
    Import(Import),
    Inspect(Inspect),
    Selection(Selection),
    Analyze(Analyze),
    PredictNmr(PredictNmr),
    Render(Render),
    Export(Export),
    FileOpen(Open),
    FileSave(Save),
    Compose(Box<Compose>),
    Apply(Apply),
    LabelAtoms(LabelAtoms),
    Convert(Convert),
    Name(Name),
    Schema(Schema),
    ExportInput(ExportInput),
    ReadOutput(ReadOutput),
    Calculate(CalcRequest),
    CalculateScheme(calculate::scheme::Arguments),
    PathOrbitals(calculate::orbitals::Input),
}

/// Decodes `args` for `tool`, with every input budget check, before any work
/// runs. `None` when the host has no tool with that name.
pub(crate) fn decode(
    tool: &str,
    args: Value,
    budgets: &Budgets,
    available: &[ToolSpec],
    attached: bool,
) -> Option<Result<Op, OpError>> {
    if !available.iter().any(|spec| spec.name == tool) {
        return None;
    }
    Some(match tool {
        "info" => documents::decode_none(args).map(|()| Op::Info),
        "document_new" => documents::decode_none(args).map(|()| Op::DocumentNew),
        "document_list" => documents::decode_none(args).map(|()| Op::DocumentList),
        "document_close" => documents::decode_close(args).map(Op::DocumentClose),
        "import" => import::decode(args, budgets).map(Op::Import),
        "selection" => selection::decode(args).map(Op::Selection),
        "inspect" => inspect::decode(args, budgets).map(Op::Inspect),
        "analyze" => analyze::decode(args, budgets).map(Op::Analyze),
        "predict_nmr" => predict_nmr::decode(args, budgets).map(Op::PredictNmr),
        "render" => render::decode(args, budgets).map(Op::Render),
        "export" => export::decode(args).map(Op::Export),
        "file_open" => files::decode_open(args).map(Op::FileOpen),
        "file_save" => files::decode_save(args).map(Op::FileSave),
        "compose" => compose::decode(args).map(|compose| Op::Compose(Box::new(compose))),
        "apply" => apply::decode(args, budgets, attached).map(Op::Apply),
        "label_atoms" => label_atoms::decode(args, budgets, attached).map(Op::LabelAtoms),
        "convert" => convert::decode(args, budgets).map(Op::Convert),
        "name" => naming::decode(args).map(Op::Name),
        "schema" => schema::decode(args).map(Op::Schema),
        "export_input" => export_input::decode(args, budgets).map(Op::ExportInput),
        "read_output" => read_output::decode(args, budgets).map(Op::ReadOutput),
        "calculate" => calculate::decode(args, budgets).map(Op::Calculate),
        "path_orbitals" => arguments(args).map(Op::PathOrbitals),
        "calculate_scheme" => {
            calculate::scheme::decode(args, budgets, attached).map(Op::CalculateScheme)
        }
        _ => return None,
    })
}

/// Whether `args` decode for `tool` under the default [`Budgets`], for the
/// schema and decoder contract tests. `Err` carries the decoder's message.
#[doc(hidden)]
pub fn decode_check(tool: &str, args: Value) -> Result<(), String> {
    match decode(tool, args, &Budgets::default(), SPECS, false) {
        None => Err(format!("Unknown tool {tool}")),
        Some(decoded) => decoded.map(drop).map_err(|error| error.message),
    }
}

/// Decodes a tool's arguments, which must be a JSON object. serde also reads
/// structs from JSON arrays, which the schemas forbid.
pub(crate) fn arguments<T: DeserializeOwned>(args: Value) -> Result<T, OpError> {
    if !args.is_object() {
        return Err(OpError::new(
            ErrorKind::InvalidArguments,
            "Tool arguments must be a JSON object",
        ));
    }
    serde_json::from_value(args)
        .map_err(|error| OpError::new(ErrorKind::InvalidArguments, error.to_string()))
}
