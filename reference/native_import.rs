//! Complete import responses against the unchanged worker and pinned chemistry.
#[path = "support/axial_extension.rs"]
mod axial_extension;
#[path = "support/cx_lenience.rs"]
mod cx_lenience;
#[path = "support/drawing_basis.rs"]
mod drawing_basis;
#[path = "support/empty_heads.rs"]
mod empty_heads;
#[path = "support/longest_lived_mass.rs"]
mod longest_lived_mass;
#[path = "support/partial_import.rs"]
mod partial_import;
#[path = "support/query_nicknames.rs"]
mod query_nicknames;
#[path = "support/rdkit_parity.rs"]
mod rdkit_parity;
#[path = "support/reference_response.rs"]
mod reference_response;
#[path = "support/smiles_extensions.rs"]
#[allow(dead_code)]
mod smiles_extensions;
#[path = "support/superatoms.rs"]
mod superatoms;
#[path = "support/unspecified_ez.rs"]
mod unspecified_ez;
use anyhow::Context;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reshiki::{
    chemistry::inchi::generator,
    engine::{
        ChemistryEngine, PythonEngine, Request, Response,
        native_import::{self, Deferred, Error, Outcome},
        native_response::Config,
    },
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

fn helper(name: &str) -> anyhow::Result<Option<PathBuf>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("artifacts/inchi-helper")
        .join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        });
    if path.is_file() {
        return Ok(Some(path));
    }
    anyhow::ensure!(
        std::env::var_os("RESHIKI_REQUIRE_INCHI_HELPER").is_none(),
        "Build the native helper first"
    );
    eprintln!("Skipping optional native import checks; build the standalone helper first");
    Ok(None)
}

#[path = "support/coordinate_free_wedges.rs"]
mod coordinate_free_wedges;
#[path = "support/molfile_restrictions.rs"]
mod molfile_restrictions;
#[path = "support/reaction_presentation.rs"]
mod reaction_presentation;
#[path = "support/reference_annotations.rs"]
mod reference_annotations;
#[path = "support/reference_cdx.rs"]
mod reference_cdx;
#[path = "support/reference_dative.rs"]
mod reference_dative;
#[path = "support/reference_diagnostics.rs"]
mod reference_diagnostics;
#[path = "support/reference_mol.rs"]
mod reference_mol;

#[derive(Deserialize)]
struct Case {
    name: String,
    text: String,
    format: Option<String>,
    expected: Option<Value>,
    failure: Option<String>,
    restriction: Option<Value>,
    molecular_extension: Option<Value>,
    display: Option<Value>,
    generic: Option<Value>,
    generic_extension: Option<Value>,
    unspecified_ez: Option<unspecified_ez::UnspecifiedEz>,
    #[serde(default)]
    sssr: Option<Vec<Vec<usize>>>,
    superatoms: Option<Vec<superatoms::Group>>,
}

fn compare(actual: Response, expected: Response) -> anyhow::Result<()> {
    compare_response(actual, expected, None)
}

fn compare_response(
    actual: Response,
    expected: Response,
    import_format: Option<&str>,
) -> anyhow::Result<()> {
    let mut a = serde_json::to_value(actual)?;
    let mut b = reference_response::for_request(expected, "import", import_format)?;
    // The Python reference has no display formula or mass percentages.
    for side in [&mut a, &mut b] {
        if let Some(analysis) = side
            .get_mut("analysis")
            .and_then(|value| value.as_object_mut())
        {
            analysis.remove("display_formula");
            analysis.remove("mass_percent");
        }
    }
    // #878 keeps singlet spin on two-electron atoms; RDKit keeps only the count.
    for atom in a["document"]["atoms"].as_array_mut().into_iter().flatten() {
        atom.as_object_mut().map(|atom| atom.remove("singlet"));
    }
    // #877: IUPAC 2023 masses for unlabelled Tc, Db, Hs, Nh, Mc and Ts.
    let change = longest_lived_mass::change(&a["document"]["atoms"]);
    if change != 0.
        && let Some(mass) = b["analysis"]["mass"].as_f64()
    {
        b["analysis"]["mass"] = (mass + change).into();
    }
    // #777: curves carry `heads`; only empty ones are dropped.
    if let Some(document) = a.get_mut("document") {
        *document = empty_heads::without(document.take());
    }
    reaction_presentation::adapt_import("import", import_format, &a, &mut b)?;
    for key in ["mass", "exact_mass", "logp", "tpsa"] {
        if let (Some(x), Some(y)) = (a["analysis"][key].as_f64(), b["analysis"][key].as_f64())
            && (x - y).abs() <= y.abs().max(1.) * 1e-12
        {
            a["analysis"][key] = Value::Null;
            b["analysis"][key] = Value::Null;
        }
    }
    let differences = reference_diagnostics::differences(&a, &b, "response");
    let mut categories = std::collections::BTreeMap::<&str, usize>::new();
    for difference in &differences {
        let category = if difference.starts_with("response.analysis.") {
            "analysis"
        } else if difference.contains(".length:") {
            "response-length"
        } else {
            "response-field"
        };
        *categories.entry(category).or_default() += 1;
    }
    if !differences.is_empty() {
        eprintln!("Full response changed: categories={categories:?}");
    }
    anyhow::ensure!(differences.is_empty(), "{}", differences.join("\n"));
    Ok(())
}

// Match the real bridge's deferred-image and Value -> Response boundary.
fn wire_response(mut value: Value) -> anyhow::Result<Response> {
    if let Some(graphics) = value
        .get_mut("document")
        .and_then(|v| v.get_mut("graphics"))
        .and_then(Value::as_array_mut)
    {
        let mut budget = reshiki::pictures::exchange::Budget::default();
        for graphic in graphics {
            if let Some(source) = graphic.get("picture_source") {
                let bytes =
                    STANDARD.decode(source["data"].as_str().context("Missing picture bytes")?)?;
                let picture = reshiki::pictures::exchange::import(
                    &bytes,
                    source["format"]
                        .as_str()
                        .context("Missing picture format")?,
                    source["opacity"]
                        .as_f64()
                        .context("Missing picture opacity")?,
                    &mut budget,
                )
                .map_err(anyhow::Error::msg)?;
                let object = graphic.as_object_mut().context("Invalid picture")?;
                object.remove("picture_source");
                object.insert("picture".into(), STANDARD.encode(picture.png()).into());
            }
        }
    }
    let response: Response = serde_json::from_value(value)?;
    if let Some(document) = &response.document {
        document.validate().map_err(anyhow::Error::msg)?;
    }
    Ok(response)
}

/// The frozen worker's refusals of a drawing style or object, which the
/// import approximates instead.
const DRAWING_REFUSALS: &[&str] = &[
    "Filled or faded CDXML arrows",
    "Unsupported CDXML arrow",
    "Unsupported CDXML no-go mark",
    "Unsupported arrowhead center size",
    "This arrowed CDXML spline",
    "Graphic line width is outside",
    "Transparent/faded CDXML graphics",
    "Arrowed, shaded or doubled CDXML curves",
    "Invalid CDXML Bézier control-point sequence",
    "Graphic is missing its two defining points",
    "Gradient-shaded CDXML orbitals",
    "Unsupported CDXML orbital",
    "Unsupported CDXML chemical symbol",
    "Unsupported graphic line style",
    "Shadowed/shaded rectangle styles",
    "Unsupported oval style",
    "This CDXML graphic type is not supported",
    "Outlined/shadowed CDXML text",
    "Unsupported CDXML text color or font size",
    "This CDXML text alignment",
    "This CDXML paragraph spacing or width",
    "Rotated CDXML text",
    "CDXML contains unsupported drawing objects",
    "Mixed fonts within a CDXML atom label",
    "Circular/elliptical CDXML arrows",
    "Single CDXML brackets need explicit orientation",
    "Invalid drawing style font_size_pt",
];
async fn reference_cases(format: &str, script: &str) -> anyhow::Result<()> {
    let Some(helper) = helper("reshiki-inchi-helper")? else {
        return Ok(());
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let python = if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    };
    let mut process = Command::new(root.join(python))
        .arg(root.join(script))
        .env("PYTHONUTF8", "1")
        .stdout(Stdio::piped())
        .spawn()?;
    let lines = BufReader::new(process.stdout.take().context("Missing reference output")?).lines();
    let (mut accepted, mut rejected, mut restricted, mut lenient, mut basis_layouts) =
        (0, 0, 0, 0, 0);
    let mut failures = Vec::new();
    let mut dative_extensions = 0;
    let mut partial_imports = 0;
    let mut categories = std::collections::BTreeMap::<String, usize>::new();
    let mut restrictions = std::collections::BTreeMap::<String, usize>::new();
    let (mut folded, mut generic, mut extensions) = (0, 0, 0);
    let (mut omitted_default, mut explicit_default) = (None, None);
    for line in lines {
        let record: Value = serde_json::from_str(&line?)?;
        if record.get("name").is_none() {
            assert_eq!(record["rdkit_version"], reshiki::chemistry::RDKIT_VERSION);
            continue;
        }
        let case: Case = serde_json::from_value(record)?;
        let format = case.format.as_deref().unwrap_or(format);
        let request = Request::import(format, &case.text);
        let before = serde_json::to_value(&request)?;
        let actual =
            native_import::execute(request.clone(), Some(Config::new(helper.clone()))).await;
        assert_eq!(
            serde_json::to_value(request)?,
            before,
            "{} request changed",
            case.name
        );
        if let Some(expected) = &case.molecular_extension {
            anyhow::ensure!(
                case.expected.is_none(),
                "Legacy importer unexpectedly accepted extension"
            );
            let Outcome::Complete(response) = actual? else {
                anyhow::bail!("Missing complete annotated import");
            };
            let analysis = response
                .analysis
                .context("Missing validated annotation chemistry")?;
            assert_eq!(analysis.smiles, expected["smiles"].as_str().unwrap());
            reference_annotations::check(
                &response.document.context("Missing annotated document")?,
                expected,
            )?;
            accepted += 1;
            continue;
        }
        if let Some(restriction) = &case.restriction
            && matches!(format, "mol" | "rxn")
        {
            let restriction: molfile_restrictions::GenericRestriction =
                serde_json::from_value(restriction.clone())?;
            if let Some(error) = molfile_restrictions::rejection_difference(
                &restriction,
                case.expected.is_some() && case.failure.is_none(),
                &actual,
            ) {
                *categories.entry("Restriction contract".into()).or_default() += 1;
                failures.push(format!("{}: {error}", case.name));
            } else {
                *restrictions.entry(restriction.category).or_default() += 1;
                restricted += 1;
            }
            continue;
        }
        if case.restriction.is_some() {
            anyhow::ensure!(
                actual.is_err(),
                "{} lost explicit import restriction",
                case.name
            );
            restricted += 1;
            continue;
        }
        if case.name == "preparation/single-scale/None" {
            // An omitted BondLength is the drawing default of 30pt since
            // #1214, where the original worker fails bond association. Keep
            // that recorded refusal; the response is compared after the loop
            // with the worker's response to the explicit 30pt control.
            anyhow::ensure!(
                case.expected.is_none()
                    && case.failure.as_deref()
                        == Some("Could not safely associate CDXML bond appearance with its atoms"),
                "The original worker no longer refuses an omitted BondLength"
            );
            omitted_default = Some((case.text, actual));
            continue;
        }
        if case.name == "preparation/single-scale/30" {
            explicit_default = Some((case.text.clone(), case.expected.clone()));
        }
        if case.expected.is_none()
            && case.restriction.is_none()
            && case.generic_extension.is_none()
            && let Some(expected) =
                axial_extension::import_expectation(format, case.failure.as_deref(), &case.text)?
        {
            let Outcome::Complete(response) = actual.with_context(|| case.name.clone())? else {
                anyhow::bail!("{} unexpectedly deferred", case.name);
            };
            compare_response(*response, expected, Some(format))
                .with_context(|| case.name.clone())?;
            accepted += 1;
            continue;
        }
        let projected = if format == "cdxml" {
            case.expected.as_ref().and_then(|legacy| {
                let original = wire_response(legacy.clone());
                if original.as_ref().err().is_some_and(|error| {
                    error.to_string() == "Unsupported bond appearance for this order"
                }) {
                    match reference_dative::has_projection(&case.text) {
                        Ok(true) => {
                            let adapted = reference_dative::response(&case.text, legacy.clone());
                            if let Err(error) = &adapted {
                                failures
                                    .push(format!("{}: dative expectation: {error}", case.name));
                            }
                            // A correctly adapted raw response may still fail
                            // an unrelated original document boundary.
                            return Some(adapted.and_then(wire_response));
                        }
                        Ok(false) => (),
                        Err(error) => {
                            failures.push(format!("{}: dative classification: {error}", case.name))
                        }
                    }
                }
                None
            })
        } else {
            None
        };
        if let Some(extension) = &case.generic_extension {
            let result = (|| -> anyhow::Result<()> {
                anyhow::ensure!(
                    format == "mol" && case.expected.is_none(),
                    "Generic extension lacks legacy rejection"
                );
                anyhow::ensure!(
                    case.failure.as_deref() == extension["failure"].as_str(),
                    "Generic extension legacy reason changed"
                );
                let Outcome::Complete(response) = actual? else {
                    anyhow::bail!("Generic extension did not return a complete drawing");
                };
                compare(*response, wire_response(extension["expected"].clone())?)
            })();
            if let Err(error) = result {
                *categories
                    .entry("Generic acceptance extension".into())
                    .or_default() += 1;
                failures.push(format!("{}: {error:#}", case.name));
            } else {
                extensions += 1;
            }
            continue;
        }
        let expected = if format == "mol" {
            case.expected
                .map(|value| {
                    reference_mol::adapt_response(
                        value,
                        case.display.as_ref(),
                        case.generic.as_ref(),
                    )
                })
                .transpose()
        } else {
            Ok(case.expected)
        };
        let expected = match expected {
            Ok(expected)
                if format == "mol" && (case.display.is_some() || case.generic.is_some()) =>
            {
                match expected
                    .context("Missing adapted MOL response")
                    .and_then(wire_response)
                {
                    Ok(response) => Some(response),
                    Err(error) => {
                        *categories
                            .entry("MOL expectation contract".into())
                            .or_default() += 1;
                        failures.push(format!(
                            "{}: Invalid independently adapted response: {error:#}",
                            case.name
                        ));
                        continue;
                    }
                }
            }
            Ok(expected) => expected.and_then(|value| wire_response(value).ok()),
            Err(error) => {
                *categories
                    .entry("MOL expectation contract".into())
                    .or_default() += 1;
                failures.push(format!("{}: {error:#}", case.name));
                continue;
            }
        };
        let error = match (actual, expected) {
            (Ok(Outcome::Complete(a)), None) if projected.is_some() => {
                // The original complete response exists, but its order-5 paint
                // fails the exact projection validation above. Derive only the
                // documented dative fields before comparing the whole response.
                accepted += 1;
                dative_extensions += 1;
                projected
                    .unwrap()
                    .and_then(|expected| compare(*a, expected))
                    .err()
                    .map(|error| error.to_string())
            }
            (Ok(Outcome::Complete(a)), None)
                if a.document.as_ref().is_some_and(|doc| {
                    axial_extension::accepted(
                        &case.name,
                        case.failure.as_deref(),
                        format,
                        &case.text,
                        axial_extension::Checked::Document(doc),
                    )
                }) =>
            {
                accepted += 1;
                None
            }
            // RDKit 2026.09 applies a leniently read SMARTSQ (rdkit#9273).
            (Ok(Outcome::Complete(_)), None)
                if matches!(format, "mol" | "rxn") && cx_lenience::lenient_query(&case.text) =>
            {
                lenient += 1;
                None
            }
            (Ok(Outcome::Complete(a)), None)
                if partial_import::replaces_failure(
                    format,
                    case.failure.as_deref(),
                    &a.warnings,
                ) =>
            {
                accepted += 1;
                partial_imports += 1;
                None
            }
            (Ok(Outcome::Complete(a)), None)
                if partial_import::implicit_dummy_query(
                    format,
                    &case.text,
                    case.failure.as_deref(),
                    &a.warnings,
                ) =>
            {
                accepted += 1;
                partial_imports += 1;
                None
            }
            // Partial import draws an atom whose invalid `@AL` tag the strict
            // reader refuses (#892) and the frozen worker silently drops.
            (Ok(Outcome::Complete(a)), Some(_))
                if format == "smiles"
                    && reshiki::chemistry::smiles::read(&case.text).is_err_and(|error| {
                        smiles_extensions::refused_allene(&case.text, &error.to_string())
                    })
                    && partial_import::drops_allene_tag(&a.warnings) =>
            {
                accepted += 1;
                partial_imports += 1;
                let text = partial_import::without_allene_tags(&case.text);
                let config = Some(Config::new(helper.clone()));
                match native_import::execute(Request::import(format, &text), config).await {
                    Ok(Outcome::Complete(plain)) => {
                        partial_import::matches_without_allene_tags(&a, &plain)
                            .err()
                            .map(|e| e.to_string())
                    }
                    other => Some(format!("The input without @AL tags gave {other:?}")),
                }
            }
            // A ChemDraw style or object ReShiki cannot draw yet imports as the
            // nearest one with a notice, where the frozen worker refuses the
            // file for that drawing.
            (Ok(Outcome::Complete(a)), None)
                if format == "cdxml"
                    // The worker gives one message for objects and for pages.
                    && case.text.matches("<page").count() <= 1
                    && case.failure.as_deref().is_some_and(|failure| {
                        DRAWING_REFUSALS.iter().any(|r| failure.starts_with(r))
                    })
                    && reshiki::chemistry::cdxml::approximate(&case.text)
                        .1
                        .is_some_and(|notice| a.warnings.contains(&notice)) =>
            {
                accepted += 1;
                None
            }
            (Ok(Outcome::Complete(a)), None) if format == "cdxml" => {
                // Drawing interchange now retains unresolved chemical input.
                // Strict molecular preparation must still reject the same
                // assignment, and no properties may be presented as validated.
                let check = (|| -> anyhow::Result<()> {
                    let strict = reshiki::chemistry::cdxml::prepare_cdxml(&case.text)
                        .err()
                        .context("Unexpected relaxation of drawing validation")?;
                    // Exact A/a/Q nicknames are queries in RDKit 2026.09
                    // (rdkit#9567); ReShiki has no query atoms and imports them
                    // as labelled dummy atoms.
                    let query = query_nicknames::present(&case.text)
                        && strict.cause.to_string().ends_with("query atom");
                    anyhow::ensure!(
                        query
                            || matches!(
                                strict.cause,
                                reshiki::chemistry::cdxml::PreparationCause::Sanitization(_)
                            )
                    );
                    anyhow::ensure!(a.analysis.is_none() && !a.warnings.is_empty());
                    let doc = a.document.context("Missing retained drawing")?;
                    doc.validate().map_err(anyhow::Error::msg)?;
                    anyhow::ensure!(query || reshiki::chemistry::document::prepare(&doc).is_err());
                    Ok(())
                })();
                accepted += 1;
                check
                    .err()
                    .map(|error| format!("document rejected: {error}; Rust accepted"))
            }
            (Ok(Outcome::Complete(a)), Some(mut b)) => {
                accepted += 1;
                let other_basis = drawing_basis::differs(case.sssr.as_ref(), a.document.as_ref());
                if let Some(open) = &case.unspecified_ez {
                    unspecified_ez::adapt(open, &a, &mut b);
                }
                let superatoms = case
                    .superatoms
                    .as_deref()
                    .map_or(Ok(()), |groups| superatoms::adapt(groups, &a, &mut b));
                folded += usize::from(case.display.is_some());
                generic += usize::from(case.generic.is_some());
                let expected = if let Err(error) = superatoms {
                    Err(error)
                } else if format == "mol" {
                    reference_mol::mol_source_xyz(b, &case.text)
                } else {
                    Ok(b)
                };
                expected
                    .and_then(|b| {
                        let comparison = compare_response(*a, b, Some(format));
                        if coordinate_free_wedges::changed(format, &case.text, &comparison) {
                            Ok(())
                        } else if comparison.is_err() && other_basis {
                            basis_layouts += 1;
                            Ok(())
                        } else {
                            comparison
                        }
                    })
                    .err()
                    .map(|e| e.to_string())
            }
            (Err(_), None) => {
                rejected += 1;
                None
            }
            (Err(error), Some(_))
                if format == "smiles"
                    && smiles_extensions::refused_allene(&case.text, &error.to_string()) =>
            {
                rejected += 1;
                None
            }
            // RDKit 2026.09 reads CX numbers leniently (rdkit#9273).
            (Err(_), Some(_)) if format == "smiles" && cx_lenience::lenient_number(&case.text) => {
                lenient += 1;
                None
            }
            (Err(error), Some(_)) if matches!(format, "mol" | "rxn") => {
                Some(format!("Unexpected rejection: {error}"))
            }
            // Enhanced stereo groups import since #766.
            (Ok(Outcome::Complete(_)), None)
                if case.failure.as_deref()
                    == Some(
                        "Enhanced stereo groups are not supported yet; import was cancelled.",
                    ) =>
            {
                accepted += 1;
                None
            }
            (a, b) => Some(format!(
                "Outcome changed: {a:?} != {b:?}; native error {:?}",
                case.failure
            )),
        };
        if let Some(error) = error {
            if matches!(format, "mol" | "rxn") {
                *categories
                    .entry(
                        error
                            .lines()
                            .next()
                            .unwrap_or("Unknown mismatch")
                            .to_owned(),
                    )
                    .or_default() += 1;
            }
            failures.push(format!("{}: {error}", case.name));
        }
    }
    anyhow::ensure!(process.wait()?.success(), "Reference capture failed");
    if format == "cdxml" {
        let (omitted, actual) = omitted_default.context("Missing omitted-BondLength case")?;
        let (explicit, expected) = explicit_default.context("Missing explicit-30pt control")?;
        // Only the root's explicit 30pt attribute differs between the inputs.
        assert_eq!(explicit.matches(" BondLength=\"30\"").count(), 1);
        assert_eq!(omitted, explicit.replacen(" BondLength=\"30\"", "", 1));
        let result = match actual {
            Ok(Outcome::Complete(a)) => {
                accepted += 1;
                expected
                    .context("Missing explicit-30pt response")
                    .and_then(wire_response)
                    .and_then(|b| compare_response(*a, b, Some("cdxml")))
            }
            other => Err(anyhow::anyhow!("Outcome changed: {other:?}")),
        };
        match result {
            Ok(()) => println!(
                "Omitted-BondLength extension: 1 response equal to the explicit 30pt control"
            ),
            Err(error) => failures.push(format!("omitted-BondLength extension: {error:#}")),
        }
    }
    if !failures.is_empty() {
        std::fs::write(
            root.join(format!("artifacts/native-import-{format}-failures.log")),
            failures.join("\n"),
        )?;
    }
    println!(
        "Native {format} import: {accepted} complete responses, {rejected} matching failures, {restricted} explicit bounds, {lenient} accepted where RDKit applies a leniently read SMARTSQ, {basis_layouts} responses from a different RDKit SSSR basis"
    );
    if format == "cdxml" {
        println!("Projected-dative response extensions: {dative_extensions}");
    }
    if partial_imports != 0 {
        println!("Partial imports replacing original refusals (#1138): {partial_imports}");
    }
    if matches!(format, "mol" | "rxn") {
        eprintln!("Native {format} mismatch categories: {categories:?}");
        eprintln!(
            "Native {format} restrictions: {restrictions:?}; H folding {folded}, generic drawings {generic}, acceptance extensions {extensions}"
        );
    }
    reference_diagnostics::report(&format!("Native {format} import"), &failures)?;
    if format == "cdxml" {
        assert_eq!(dative_extensions, 9);
    }
    anyhow::ensure!(
        accepted > 50 && rejected > 0,
        "Insufficient complete-response cases"
    );
    Ok(())
}

#[tokio::test]
async fn mol_import_retains_original_responses_with_source_xyz() -> anyhow::Result<()> {
    rdkit_parity::enable();
    reference_cases("mol", "reference/molfile_engine_reference.py").await
}
#[tokio::test]
async fn rxn_import_matches_complete_original_responses() -> anyhow::Result<()> {
    rdkit_parity::enable();
    reference_cases("rxn", "reference/reaction_engine_reference.py").await
}
#[tokio::test]
async fn drawing_and_coordinate_reactions_match_complete_original_responses() -> anyhow::Result<()>
{
    rdkit_parity::enable();
    reference_cases("cdxml", "reference/native_import_reference.py").await
}

const MOLECULE: &str = "<CDXML BondLength='14.4'><page id='10'><fragment id='7000'><n id='1' p='0 0'/><n id='2' p='14.4 0' Element='8'/><b id='3' B='1' E='2'/></fragment></page></CDXML>";
const FIGURE: &str =
    "<CDXML><page><t id='1' p='12 24'><s>Reaction conditions</s></t></page></CDXML>";

#[tokio::test]
async fn routing_distinguishes_layouts_errors_and_helper_failures() -> anyhow::Result<()> {
    rdkit_parity::enable();
    let dir = tempfile::tempdir()?;
    let missing = Config::new(dir.path().join("missing-helper"));
    for (format, text) in [
        ("smiles", "C"),
        ("inchi", "InChI=1S/CH4/h1H4"),
        ("rsmi", "C>>O"),
    ] {
        assert!(matches!(
            native_import::execute(Request::import(format, text), Some(missing.clone())).await,
            Err(Error::Analysis(
                reshiki::engine::native_response::Error::Helper(generator::Error::Io(_))
            ))
        ));
    }
    let request = Request::molecule("analyze", Default::default());
    assert!(matches!(
        native_import::execute(request, Some(missing.clone())).await?,
        Outcome::Deferred(Deferred::OtherOperation)
    ));
    for (format, text) in [
        ("mol", "invalid"),
        ("rxn", "invalid"),
        ("cdxml", "<bad"),
        ("cdx", "!"),
        ("rsmi", "invalid"),
        ("unknown", "x"),
    ] {
        assert!(
            native_import::execute(Request::import(format, text), Some(missing.clone()))
                .await
                .is_err(),
            "{format} error became deferred"
        );
    }
    let mut protocol = Request::import("cdxml", FIGURE);
    protocol.protocol = 2;
    assert!(matches!(
        native_import::execute(protocol, None).await,
        Err(Error::Protocol)
    ));
    let Outcome::Complete(figure) =
        native_import::execute(Request::import("cdxml", FIGURE), Some(missing.clone())).await?
    else {
        anyhow::bail!("Empty figure was deferred");
    };
    assert!(figure.analysis.is_none());
    assert_eq!(
        figure.document.context("Missing figure")?.annotations.len(),
        1
    );
    assert!(matches!(
        native_import::execute(Request::import("cdxml", MOLECULE), Some(missing)).await,
        Err(Error::Analysis(
            reshiki::engine::native_response::Error::Helper(generator::Error::Io(_))
        ))
    ));
    Ok(())
}

#[tokio::test]
async fn cdx_conversion_and_kernel_budget_keep_import_atomic() -> anyhow::Result<()> {
    rdkit_parity::enable();
    let Some(path) = helper("reshiki-inchi-helper")? else {
        return Ok(());
    };
    let config = Config::new(path);
    let reference = PythonEngine::default();
    for (name, xml) in [
        ("molecule", MOLECULE),
        (
            "ethanol",
            include_str!("../tests/fixtures/ui-drawn-ethanol.cdxml"),
        ),
        (
            "atom labels",
            include_str!("../tests/fixtures/atom-labels-chemdraw.cdxml"),
        ),
        (
            "graphics",
            include_str!("../tests/fixtures/graphics-chemdraw.cdxml"),
        ),
    ] {
        let document = reference
            .execute(Request::import("cdxml", xml))
            .await
            .map_err(anyhow::Error::msg)?
            .document
            .context("Missing reference drawing")?;
        let mut export = Request::molecule("export", document);
        export.format = Some("cdxml".into());
        let xml = reference
            .execute(export)
            .await
            .map_err(anyhow::Error::msg)?
            .output
            .context("Missing original drawing export")?;
        let encoded = reference_cdx::roundtrip(&xml)?;
        assert_eq!(reference_cdx::decode(&encoded.binary)?, encoded.decoded);
        let request = Request::import("cdx", &encoded.binary);
        let expected = reference
            .execute(Request::import("cdxml", &encoded.decoded))
            .await
            .map_err(anyhow::Error::msg)?;
        let Outcome::Complete(actual) = native_import::execute(request, Some(config.clone()))
            .await
            .with_context(|| format!("Native CDX import: {name}"))?
        else {
            anyhow::bail!("Binary drawing deferred");
        };
        // CDX deliberately quantizes coordinates/styles to signed 16.16. Compare
        // its complete original import after independent decoding, not the
        // pre-quantized XML drawing or the old codec's whole-point line heights.
        compare(*actual, expected)?;
    }
    let tiny = Config {
        limits: generator::Limits {
            heap_bytes: 1,
            timeout: Duration::from_secs(5),
        },
        ..config.clone()
    };
    assert!(matches!(
        native_import::execute(Request::import("cdxml", MOLECULE), Some(tiny)).await,
        Err(Error::Analysis(
            reshiki::engine::native_response::Error::Helper(generator::Error::ResourceLimit { .. })
        ))
    ));
    assert!(matches!(
        native_import::execute(Request::import("cdxml", MOLECULE), Some(config)).await?,
        Outcome::Complete(_)
    ));
    assert!(matches!(
        native_import::execute(
            Request::import(
                "cdx",
                &"A".repeat(reshiki::exchange::LIMIT.div_ceil(3) * 4 + 1)
            ),
            None
        )
        .await,
        Err(Error::BinaryLimit)
    ));
    Ok(())
}

#[tokio::test]
async fn layouts_match_complete_original_import_responses() -> anyhow::Result<()> {
    rdkit_parity::enable();
    reference_cases("layout", "reference/native_import_layout_reference.py").await
}

#[tokio::test]
async fn layout_and_inchi_reader_failures_preserve_the_entire_request() -> anyhow::Result<()> {
    rdkit_parity::enable();
    let Some(path) = helper("reshiki-inchi-helper")? else {
        return Ok(());
    };
    let config = Config::new(path);
    for (format, text) in [
        ("smiles", "CC |atomProp:1._CIPRank.bad|"),
        ("rsmi", "CC>>O |atomProp:1._chiralAtomRank.bad|"),
    ] {
        let source = std::sync::Arc::new(Request::import(format, text));
        let before = serde_json::to_value(source.as_ref())?;
        assert!(matches!(
            native_import::execute(source.clone(), Some(config.clone())).await,
            Err(Error::Layout(_))
        ));
        assert_eq!(serde_json::to_value(source.as_ref())?, before);
    }
    let source = std::sync::Arc::new(Request::import(
        "inchi",
        "InChI=1S/C2H6O/c1-2-3/h3H,2H2,1H3",
    ));
    let before = serde_json::to_value(source.as_ref())?;
    let tiny = Config {
        limits: generator::Limits {
            heap_bytes: 1,
            ..config.limits
        },
        ..config.clone()
    };
    assert!(matches!(
        native_import::execute(source.clone(), Some(tiny)).await,
        Err(Error::Analysis(
            reshiki::engine::native_response::Error::Helper(generator::Error::ResourceLimit { .. })
        ))
    ));
    assert_eq!(serde_json::to_value(source.as_ref())?, before);
    let Outcome::Complete(response) =
        native_import::execute(source.clone(), Some(config.clone())).await?
    else {
        anyhow::bail!("Recovered InChI import was deferred");
    };
    assert_eq!(
        response
            .document
            .context("Missing recovered drawing")?
            .atoms
            .len(),
        3
    );
    assert_eq!(serde_json::to_value(source.as_ref())?, before);
    assert!(matches!(
        native_import::execute(Request::import("inchi", "InChI=1S/invalid"), Some(config)).await,
        Err(Error::Parse)
    ));
    Ok(())
}
