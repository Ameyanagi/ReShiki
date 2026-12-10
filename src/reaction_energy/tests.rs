use super::*;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CAPTURE: &str = include_str!("tests/desktop-energy-capture.txt");
const OCTATRIENE: &[u8] = include_bytes!("../../tests/fixtures/octatriene-energy-profile.rsk");

fn capture_line(name: &str) -> &str {
    CAPTURE
        .lines()
        .find_map(|line| {
            let (label, json) = line.split_once('\t')?;
            (label == name).then_some(json)
        })
        .unwrap_or_else(|| panic!("missing desktop capture line {name}"))
}

fn captured<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_str(capture_line(name)).unwrap()
}

fn assert_captured(name: &str, actual: Value) {
    let actual = serde_json::to_string(&actual).unwrap();
    assert_eq!(actual, capture_line(name), "{name}");
}

#[derive(Clone, Deserialize)]
struct SpeciesInput {
    atoms: Vec<u64>,
    coefficient: u32,
    product: bool,
    charge: i32,
    multiplicity: u32,
}

impl From<SpeciesInput> for Species {
    fn from(input: SpeciesInput) -> Self {
        let SpeciesInput {
            atoms,
            coefficient,
            product,
            charge,
            multiplicity,
        } = input;
        Self {
            atoms,
            coefficient,
            product,
            charge,
            multiplicity,
        }
    }
}

#[derive(Deserialize)]
struct ReuseInput {
    document: Document,
    species: SpeciesInput,
    level: science::Level,
}

#[derive(Deserialize)]
struct LaunchInput {
    frame: Arc<Frame>,
    atoms: Vec<Option<u64>>,
    baseline: String,
}

impl From<LaunchInput> for science::Launch {
    fn from(input: LaunchInput) -> Self {
        let LaunchInput {
            frame,
            atoms,
            baseline,
        } = input;
        Self {
            frame,
            atoms,
            baseline,
        }
    }
}

#[derive(Deserialize)]
struct Converted {
    result: CalcResult,
    frames: Vec<Frame>,
}

#[derive(Deserialize)]
struct JobOutput {
    converted: Converted,
}

#[derive(Deserialize)]
struct SummaryInput {
    species: Vec<SpeciesInput>,
}

#[test]
fn desktop_minimum_reuse() {
    let ReuseInput {
        document,
        species,
        level,
    } = captured("water.reuse-input");
    let level = Level::from_doc(&level);
    let species = Species::from(species);
    for choice in [
        "matching",
        "method",
        "solvent",
        "spin",
        "thermo",
        "chemistry",
        "electronic",
    ] {
        let mut doc = document.clone();
        let mut species = species.clone();
        let mut level = level;
        let mut task = CalcTask::OptFreq;
        match choice {
            "matching" => {}
            "method" => level.method = qcdata::XtbMethod::GXtb,
            "solvent" => level.solvent = None,
            "spin" => species.multiplicity = 3,
            "thermo" => {
                doc.science.results.remove(0);
            }
            "chemistry" => doc.atom_mut(species.atoms[0]).unwrap().isotope = 18,
            "electronic" => task = CalcTask::Optimize,
            _ => unreachable!(),
        }
        let selected = reusable(&doc, &species, task, level);
        assert_captured(
            &format!("water.reuse.{choice}"),
            json!(selected.map(|view| json!({
                "attachment": view.stored.attachment, "frame": view.stored.result.frame,
                "energy": view.stored.result.energy_hartree,
            }))),
        );
    }
}

#[derive(Deserialize)]
struct TermInput {
    launch: LaunchInput,
}

struct Term {
    attachment: Option<u64>,
    result: Arc<CalcResult>,
    frame: Arc<Frame>,
}

fn captured_term(
    doc: &mut Document,
    name: &str,
    species: &Species,
    task: CalcTask,
    level: Level,
) -> Term {
    let TermInput { launch } = captured(&format!("{name}.input"));
    let launch = science::Launch::from(launch);
    let JobOutput {
        converted: Converted { result, frames },
    } = captured(&format!("{name}.output"));
    if species.atoms.is_empty() {
        assert!(reusable(doc, species, task, level).is_none());
        let expected = hydrogen_launch();
        assert_eq!(launch.atoms, expected.atoms);
        assert_eq!(launch.baseline, expected.baseline);
        assert_eq!(launch.frame, expected.frame);
        let [frame] = frames.try_into().unwrap();
        assert!(matches_minimum(&result, &frame, species, task, level));
        return Term {
            attachment: None,
            result: Arc::new(result),
            frame: Arc::new(frame),
        };
    }
    science::attach(doc, &launch, frames, result).unwrap();
    stored_term(newly_stored(doc, species, task, level).unwrap())
}

fn stored_term(view: science::ResultView<'_>) -> Term {
    Term {
        attachment: Some(view.stored.attachment),
        result: view.stored.result.clone(),
        frame: view.frame.clone(),
    }
}

fn summary_species(case: &str) -> Vec<Species> {
    let summary: SummaryInput = captured(&format!("{case}.summary"));
    summary.species.into_iter().map(Species::from).collect()
}

fn check_endpoints(
    case: &str,
    species: &[Species],
    terms: &[Term],
    task: CalcTask,
    level: Level,
) -> EndpointResult {
    let totals = totals(
        species
            .iter()
            .zip(terms)
            .map(|(species, term)| (species, term.result.as_ref())),
        task,
        level,
    )
    .unwrap();
    let endpoint = EndpointResult::with_frames(
        totals,
        species
            .iter()
            .zip(terms)
            .map(|(species, term)| (species, Some(&term.frame))),
    )
    .unwrap();
    assert_captured(
        &format!("{case}.summary"),
        json!({
            "species": species.iter().map(|species| json!({
                "atoms": species.atoms,
                "coefficient": species.coefficient,
                "product": species.product,
                "charge": species.charge,
                "multiplicity": species.multiplicity,
            })).collect::<Vec<_>>(),
            "attachments": terms.iter().map(|term| term.attachment).collect::<Vec<_>>(),
            "endpoints": qcdata::IndependentEndpoints {
                energy_kcal: endpoint.totals.energy,
                gibbs_kcal: endpoint.totals.gibbs,
                frames: endpoint.frames.each_ref().map(|side| side.iter().map(|frame| frame.hash()).collect()),
            }
        }),
    );
    endpoint
}

#[test]
fn desktop_octatriene_independent_endpoints() {
    assert_captured(
        "octatriene.fixture",
        json!(format!("{:x}", Sha256::digest(OCTATRIENE))),
    );
    let mut doc = Document::from_native_file(OCTATRIENE).unwrap();
    doc.science = captured("octatriene.science");
    let source = doc.science.results[0].result.clone();
    let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
    let task = CalcTask::Optimize;
    let species = summary_species("octatriene");
    let terms: Vec<_> = ["reactant", "product"]
        .into_iter()
        .zip(&species)
        .map(|(name, species)| {
            captured_term(
                &mut doc,
                &format!("octatriene.{name}"),
                species,
                task,
                level,
            )
        })
        .collect();
    let endpoint = check_endpoints("octatriene", &species, &terms, task, level);
    endpoint.record(&mut doc.science, &source).unwrap();
    let stored = &doc.science.results[0].result;
    assert_captured(
        "octatriene.saved",
        json!(saved_search(stored).unwrap().independent_endpoints),
    );
    let read = EndpointResult::from_search(&doc, stored).unwrap();
    let saved = |totals: &Totals| (totals.level, totals.energy, totals.gibbs);
    assert_eq!(saved(&read.totals), saved(&endpoint.totals));
    // The separated reactants are saved apart, with a 2→2 search.
    assert_eq!(read.totals.reactants, None);
    assert_eq!(read.frames, endpoint.frames);
}

#[test]
fn desktop_gibbs_reuses_an_older_minimum_and_keeps_coefficients() {
    let ReuseInput {
        mut document,
        level,
        ..
    } = captured("water.reuse-input");
    let level = Level::from_doc(&level);
    let task = CalcTask::OptFreq;
    let species = summary_species("water");
    let reactant = stored_term(reusable(&document, &species[0], task, level).unwrap());
    let product = captured_term(&mut document, "water.product", &species[1], task, level);
    check_endpoints("water", &species, &[reactant, product], task, level);
}

#[test]
fn desktop_calculation_only_hydrogen_enters_totals_without_an_attachment() {
    let mut doc = captured("hydrogen.drawing");
    let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
    let task = CalcTask::Optimize;
    let species = summary_species("hydrogen");
    let terms: Vec<_> = species
        .iter()
        .enumerate()
        .map(|(index, species)| {
            captured_term(&mut doc, &format!("hydrogen.{index}"), species, task, level)
        })
        .collect();
    assert_eq!(doc.science.results.len(), 2);
    check_endpoints("hydrogen", &species, &terms, task, level);
}

#[cfg(not(target_arch = "wasm32"))]
mod jobs;

mod batch;
