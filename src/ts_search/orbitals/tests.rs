use super::*;
use crate::{
    document::{Document, Point},
    science::{MAX_SCIENCE_RECORDS, Stored},
};

const CAPTURE: &str = include_str!("tests/desktop-orbitals-capture.txt");
const INPUTS: &str = include_str!("tests/desktop-orbitals-inputs.txt");

fn record(fixtures: &'static str, name: &str) -> &'static str {
    fixtures
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find_map(|(key, json)| (key == name).then_some(json))
        .unwrap()
}

fn stored_document() -> Document {
    let json = record(INPUTS, "stored-full");
    let mut doc: Document = serde_json::from_str(json).unwrap();
    let native: serde_json::Value = serde_json::from_str(json).unwrap();
    let stored = &mut doc.science.results[0];
    // Loading a saved CalcResult recomputes arc lengths from single-precision
    // geometries. Replay starts from the live post-store path instead, so take
    // the recorded path directly and keep its exact recorded coordinates.
    *path_mut(Arc::make_mut(&mut stored.result)) = serde_json::from_value(
        native["science"]["results"][0]["result"]["run"]["transition_state"]["irc"].clone(),
    )
    .unwrap();
    // The input was written with full data to keep the live path geometries.
    stored.keep_full = false;
    doc
}

fn path_mut(result: &mut CalcResult) -> &mut IrcPath {
    result
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .irc
        .as_mut()
        .unwrap()
}

fn diagram(name: &str) -> Arc<WalshDiagram> {
    Arc::new(serde_json::from_str(record(INPUTS, name)).unwrap())
}

fn assert_native_json(doc: &Document, case: &str) {
    for (mode, full) in [("light", false), ("full", true)] {
        let expected = record(CAPTURE, &format!("{case}-{mode}"));
        let captured: Document = serde_json::from_str(expected).unwrap();
        let mut doc = doc.clone();
        doc.science.results[0].keep_full = full;
        let mut native = doc.current();
        // Text measurement can move the generated caption and the model under
        // it by about 0.4 units across macOS and Linux. Allow up to one unit
        // per coordinate on those positions. Compare every other byte exactly.
        let near = |a: Point, b: Point| (a.x - b.x).abs() <= 1. && (a.y - b.y).abs() <= 1.;
        let ([caption], [expected_caption]) = (
            native.annotations.as_mut_slice(),
            captured.annotations.as_slice(),
        ) else {
            panic!("expected a single generated caption");
        };
        assert_eq!(caption.id, expected_caption.id);
        assert!(near(caption.position, expected_caption.position));
        caption.position = expected_caption.position;
        let ([model], [expected_model]) =
            (native.models.as_mut_slice(), captured.models.as_slice())
        else {
            panic!("expected a single generated model");
        };
        assert!(near(model.offset, expected_model.offset));
        model.offset = expected_model.offset;
        let actual = serde_json::to_string(&native).unwrap();
        assert!(
            actual == expected,
            "{case}-{mode} first differs at byte {} (actual length {}, capture length {})",
            actual
                .bytes()
                .zip(expected.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(actual.len().min(expected.len())),
            actual.len(),
            expected.len(),
        );
    }
}

#[test]
fn publication_matches_desktop_light_and_full_saves() {
    let mut doc = stored_document();
    let stored = doc.science.results[0].clone();
    let path = needs_calculation(&stored.result).unwrap();
    assert_eq!(path.orbital_sample_indices(), [0, 1, 2]);
    let computed = diagram("computed");
    let saved = doc.clone();

    assert_eq!(
        publish(&mut doc.science, &path.orbitals, true, computed.clone()),
        Ok(Publication::Attached)
    );
    assert_ne!(doc.science.orbital_revision, saved.science.orbital_revision);
    assert_eq!(doc.science.attachments, saved.science.attachments);
    let row = &doc.science.results[0];
    assert_eq!(row.attachment, stored.attachment);
    assert_eq!(row.row, stored.row);
    assert_eq!(row.keep_full, stored.keep_full);
    assert!(Arc::ptr_eq(&row.result, &stored.result));
    assert!(Arc::ptr_eq(&path.orbitals.get().unwrap(), &computed));
    assert!(needs_calculation(&row.result).is_none());
    assert_native_json(&doc, "published");
}

#[test]
fn science_budget_rejection_matches_desktop() {
    let mut doc = stored_document();
    let stored = doc.science.results[0].clone();
    let cache = needs_calculation(&stored.result).unwrap().orbitals.clone();
    let previous = diagram("previous");
    cache.publish(previous.clone());
    assert!(needs_calculation(&stored.result).is_some());
    let computed = diagram("computed");

    let science = &mut doc.science;
    let mut ballast = (*stored.result).clone();
    ballast.energy_terms.insert("x".repeat(32_768), -0.375);
    let weight = size_of::<CalcResult>() + ballast.heap_bytes();
    let copies = 1 + (MAX_SCIENCE_BYTES - science.heap_bytes()) / weight;
    assert!(copies + science.frames.len() + science.attachments.len() < MAX_SCIENCE_RECORDS);
    science.results.resize(
        copies,
        Stored::new(stored.attachment, true, Arc::new(ballast)),
    );
    let before = science.heap_bytes();
    assert!(before <= MAX_SCIENCE_BYTES);
    assert!(before + (computed.heap_bytes() - previous.heap_bytes()) * copies > MAX_SCIENCE_BYTES);
    let revision = science.orbital_revision;

    assert_eq!(
        publish(science, &cache, true, computed),
        Err("Path orbitals exceed the document calculation storage limit".into())
    );
    assert_eq!(science.orbital_revision, revision);
    assert_eq!(science.heap_bytes(), before);
    assert!(Arc::ptr_eq(&cache.get().unwrap(), &previous));
    // The desktop capture also drops the shared ballast after checking the limit.
    science.results.truncate(1);
    assert_native_json(&doc, "budget");
}

#[test]
fn late_publication_to_a_replaced_path_matches_desktop_rejection() {
    let mut doc = stored_document();
    let old = doc.science.results[0].result.clone();
    let cache = &needs_calculation(&old).unwrap().orbitals;
    let replacement = Arc::make_mut(&mut doc.science.results[0].result);
    replacement
        .energy_terms
        .insert("replacement fixture".into(), -0.0625);
    path_mut(replacement).orbitals = OrbitalCache::default();
    let revision = doc.science.orbital_revision;

    assert_eq!(
        publish(&mut doc.science, cache, true, diagram("computed")),
        Ok(Publication::Stale)
    );
    assert!(!old.energy_terms.contains_key("replacement fixture"));
    assert!(cache.is_empty());
    assert_eq!(doc.science.orbital_revision, revision);
    assert_native_json(&doc, "stale");
}

#[test]
fn complete_orbitals_skip_work_as_on_desktop() {
    let doc = stored_document();
    let result = &doc.science.results[0].result;
    let path = needs_calculation(result).unwrap();
    path.orbitals.publish(diagram("complete"));
    assert!(needs_calculation(result).is_none());
    assert_native_json(&doc, "complete");
}

#[test]
fn calculation_reports_missing_sample_geometry_before_starting_a_worker() {
    let doc = stored_document();
    let mut result = (*doc.science.results[0].result).clone();
    let path = path_mut(&mut result);
    path.trajectory.positions_angstrom.clear();
    path.orbital_geometries.clear();
    assert_eq!(
        calculate(&result, &Cancel::default(), |_, _| panic!(
            "unexpected progress"
        )),
        Err("Missing sampled path geometry".into()),
    );
}
