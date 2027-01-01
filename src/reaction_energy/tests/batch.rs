use super::*;
use crate::calculation_result::{PreparedStore, StoreInput, commit_store, prepare_store};

const CAPTURE: &str = include_str!("desktop-batch-capture.txt");

#[derive(Deserialize)]
struct Begin {
    arrow: u64,
    document: Document,
    level: science::Level,
    task: String,
    species: Vec<SpeciesInput>,
    source_search: Option<usize>,
    threads: u32,
}

impl Begin {
    fn start(self) -> (Document, Batch) {
        assert_eq!(self.task, "Optimize");
        let batch = Batch::new(
            &self.document,
            self.arrow,
            self.species.into_iter().map(Species::from).collect(),
            CalcTask::Optimize,
            Level::from_doc(&self.level),
        )
        .unwrap();
        (self.document, batch)
    }
}

#[derive(Deserialize)]
struct Report {
    launch: LaunchInput,
    #[serde(flatten)]
    converted: Converted,
}

#[test]
fn batch_replays_desktop_octatriene_fallback() {
    replay("octatriene");
}

#[test]
fn batch_replays_desktop_hydrogenation() {
    replay("hydrogen");
}

#[test]
fn batch_replays_desktop_cached_minimum() {
    replay("reuse");
}

#[test]
fn batch_replays_desktop_stereo_review() {
    replay("stereo");
}

#[test]
fn batch_replays_desktop_later_failure() {
    replay("later-failure");
}

#[test]
fn batch_tracks_both_outer_endpoints_of_inferred_and_assigned_sn2_pairs() {
    let mut doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    let outer = doc.reactions.remove(0);
    let (inputs, shape) = crate::reactions::review::inputs(&doc, &outer).unwrap();
    assert_eq!(shape, (2, 2));
    let species: Vec<_> = inputs.into_iter().map(|input| input.species).collect();
    let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
    for assigned in [false, true] {
        if assigned {
            let previews = crate::reactions::Previews::new(&doc);
            doc.reactions = vec![previews.raw(19).unwrap(), previews.raw(20).unwrap()];
        }
        for arrow in [19, 20] {
            let mut batch =
                Batch::new(&doc, arrow, species.clone(), CalcTask::Optimize, level).unwrap();
            assert_eq!(batch.arrow(), 19);
            assert!(batch.is_current(&doc));
            assert!(matches!(
                batch.step(&doc, 1).unwrap(),
                Step::Run { atoms, .. } if atoms == [1]
            ));

            let mut changed = doc.clone();
            changed.atom_mut(18).unwrap().isotope = 81;
            assert!(matches!(
                batch.step(&changed, 1),
                Err(StopReason::ReactionChanged)
            ));
            if assigned {
                // Changing only the second arrow must invalidate the first.
                let mut changed = doc.clone();
                changed.reactions[1].products.pop();
                assert!(!batch.is_current(&changed));
            }
        }
    }
}

#[test]
fn ordinary_batch_still_requires_accepted_roles() {
    let (mut doc, batch, _) = start_case("reuse");
    let assigned = doc.reactions.remove(0);
    assert_eq!(
        crate::reactions::preview(&doc, batch.arrow()).unwrap(),
        assigned
    );
    assert!(!batch.is_current(&doc));
    assert!(matches!(
        Batch::new(
            &doc,
            batch.arrow(),
            batch.species().to_vec(),
            batch.task(),
            batch.level()
        ),
        Err(StartError::MissingReaction)
    ));
}

#[test]
fn batch_stops_after_a_reaction_coefficient_edit() {
    let (mut document, mut batch, threads) = batch_after_reuse();
    document.reactions[0].products[0].coefficient = 2;
    assert!(matches!(
        batch.step(&document, threads),
        Err(StopReason::ReactionChanged)
    ));
}

#[test]
fn batch_rejects_a_stale_attachment_with_unchanged_reaction_chemistry() {
    check_invalidated_input(|document, attachment_id| {
        let atom = document.science.attachment(attachment_id).unwrap().atoms[0].unwrap();
        let mut earlier = document.clone();
        earlier.atom_mut(atom).unwrap().isotope = 18;
        let baseline = science::baseline(&earlier, &[atom]);
        let attachment = document
            .science
            .attachments
            .iter_mut()
            .find(|attachment| attachment.id == attachment_id)
            .unwrap();
        attachment.baseline = baseline;
        assert_eq!(
            document
                .science
                .attachment(attachment_id)
                .unwrap()
                .freshness(document),
            Freshness::Stale
        );
    });
}

#[test]
fn batch_rejects_an_untracked_replacement_even_on_the_same_attachment() {
    check_invalidated_input(|document, attachment_id| {
        let stored = document
            .science
            .results
            .iter_mut()
            .find(|stored| stored.attachment == attachment_id)
            .unwrap();
        stored.result = Arc::new((*stored.result).clone());
        assert_eq!(
            document
                .science
                .attachment(attachment_id)
                .unwrap()
                .freshness(document),
            Freshness::Current
        );
    });
}

fn check_invalidated_input(invalidate: impl FnOnce(&mut Document, u64)) {
    let (document, mut batch, threads) = batch_after_reuse();
    let report = captured_report("reuse", 0);
    let launch = science::Launch::from(report.launch);
    let mut staged = stage(&document, batch.arrow(), &launch, &report.converted);
    assert!(
        batch
            .finishing_result(staged.for_figure_refresh().0)
            .is_some()
    );
    let original = commit_store(staged).unwrap().document;
    let mut document = original.clone();
    invalidate(&mut document, batch.inputs()[0].attachment().unwrap());

    assert!(batch.is_current(&document));
    assert!(batch.finishing_result(&document).is_none());
    batch.accept_stored(&document).unwrap();
    assert!(batch.result(&original).is_some());
    assert!(batch.result(&document).is_none());
    assert!(matches!(
        batch.step(&document, threads),
        Err(StopReason::StaleResult)
    ));
}

#[test]
fn batch_stops_when_calculation_only_hydrogen_does_not_converge() {
    let (document, mut batch, threads) = start_case("hydrogen");
    assert!(matches!(
        batch.step(&document, threads).unwrap(),
        Step::Run { launch: None, .. }
    ));
    let report = captured_report("hydrogen", 0);
    let launch = science::Launch::from(report.launch);
    let document = commit_store(stage(&document, batch.arrow(), &launch, &report.converted))
        .unwrap()
        .document;
    batch.accept_stored(&document).unwrap();
    assert!(matches!(
        batch.step(&document, threads).unwrap(),
        Step::Run { atoms, launch: Some(_), .. } if atoms.is_empty()
    ));
    let Converted { mut result, frames } = captured_report("hydrogen", 1).converted;
    result.status = captured_report("later-failure", 1).converted.result.status;
    assert_eq!(
        batch.accept_hydrogen(&document, result, frames.into_iter().next()),
        Err(StopReason::HydrogenNotConverged)
    );
    assert_eq!(batch.inputs().len(), 1);
}

#[test]
fn batch_follows_a_lighter_result_and_matches_the_undo_identity() {
    let (mut document, mut batch, _) = batch_after_reuse();
    let old = document.science.results[0].clone();
    document.science.results[0].keep_full = true;
    assert_eq!(science::make_lighter(&mut document), 1);
    let new = &document.science.results[0];
    assert!(!Arc::ptr_eq(&old.result, &new.result));

    batch.follow_result(&old, new);
    let input = &batch.inputs()[0];
    assert!(Arc::ptr_eq(input.result(), &new.result));
    assert!(input.matches(&old.result));
}

fn batch_after_reuse() -> (Document, Batch, u32) {
    let (document, mut batch, threads) = start_case("reuse");
    assert!(matches!(
        batch.step(&document, threads).unwrap(),
        Step::Reused
    ));
    assert!(matches!(
        batch.step(&document, threads).unwrap(),
        Step::Run { .. }
    ));
    (document, batch, threads)
}

fn start_case(case: &str) -> (Document, Batch, u32) {
    let begin: Begin =
        serde_json::from_value(capture_events(case).next().unwrap()["begin"].clone()).unwrap();
    let threads = begin.threads;
    let (document, batch) = begin.start();
    (document, batch, threads)
}

fn captured_report(case: &str, index: usize) -> Report {
    let report = capture_events(case)
        .filter_map(|mut event| event.as_object_mut()?.remove("report"))
        .nth(index)
        .unwrap();
    serde_json::from_value(report).unwrap()
}

fn stage<'a>(
    document: &'a Document,
    arrow: u64,
    launch: &science::Launch,
    converted: &Converted,
) -> PreparedStore<'a> {
    prepare_store(
        document,
        StoreInput {
            launch,
            frames: &converted.frames,
            result: &converted.result,
            generated: None,
            accepted: None,
            pushed: false,
            same_source: true,
            segments: &[],
            energy_arrow: Some(arrow),
            withheld: false,
        },
    )
    .unwrap()
}

fn capture_events(case: &str) -> impl Iterator<Item = Value> + '_ {
    CAPTURE.lines().filter_map(move |line| {
        let (label, json) = line.split_once('\t')?;
        (label == case).then(|| serde_json::from_str(json).unwrap())
    })
}

fn replay(case: &str) {
    let mut events = capture_events(case).peekable();
    let begin: Begin = serde_json::from_value(events.next().unwrap()["begin"].clone()).unwrap();
    let (arrow, source_search, threads) = (begin.arrow, begin.source_search, begin.threads);
    let (mut document, mut batch) = begin.start();

    let mut searches = Vec::new();
    if let Some(index) = source_search {
        let source = Arc::clone(&document.science.results[index].result);
        searches.push(Arc::downgrade(&source));
        document.science.results[index].keep_full = true;
        assert_eq!(science::make_lighter(&mut document), 1);
        searches.push(Arc::downgrade(&document.science.results[index].result));
    }

    loop {
        let event = events.next().unwrap();
        match batch.step(&document, threads).unwrap() {
            Step::Reused => {
                let term = batch.inputs().last().unwrap();
                assert_eq!(
                    event["reuse"],
                    json!({
                        "index": batch.inputs().len() - 1,
                        "attachment": term.attachment(),
                        "frame": term.result().frame,
                    })
                );
            }
            Step::Run {
                atoms,
                config,
                launch,
            } => {
                assert_eq!(event["job"]["atoms"], json!(atoms));
                assert_eq!(event["job"]["config"], format!("{config:?}"));
                let Report {
                    launch: reported_launch,
                    converted,
                } = serde_json::from_value(events.next().unwrap()["report"].clone()).unwrap();
                let reported_launch = science::Launch::from(reported_launch);
                if let Some(launch) = launch {
                    let Converted { result, frames } = converted;
                    assert_eq!(launch.atoms, reported_launch.atoms);
                    assert_eq!(launch.frame, reported_launch.frame);
                    assert_eq!(launch.baseline, reported_launch.baseline);
                    batch
                        .accept_hydrogen(&document, result, frames.into_iter().next())
                        .unwrap();
                    continue;
                }
                assert_eq!(
                    reported_launch
                        .atoms
                        .iter()
                        .flatten()
                        .copied()
                        .collect::<Vec<_>>(),
                    atoms
                );
                let count = document.science.results.len();
                let mut prepared = stage(&document, arrow, &reported_launch, &converted);
                if events
                    .peek()
                    .is_some_and(|event| event.get("review").is_some())
                {
                    let review = events.next().unwrap();
                    assert_eq!(review["review"]["stored"], count);
                    let check = science::stereo_changes(
                        &document,
                        &reported_launch.atoms,
                        &converted.frames[0],
                    );
                    assert!(!matches!(check, Ok(changes) if changes.is_empty()));
                    if events.peek().unwrap().get("final").is_some() {
                        assert_eq!(case, "stereo");
                        assert_eq!(
                            batch.accept_stored(&document),
                            Err(StopReason::SpeciesNotConverged)
                        );
                        // The app test `discarding_a_stereo_change_stops_the_batch` covers the discard.
                        return;
                    }
                }
                let finishing = batch.finishing_result(prepared.for_figure_refresh().0);
                if let Some(complete) = events.peek().and_then(|event| event.get("complete")) {
                    assert_eq!(frames_by_side(&finishing.unwrap()), complete["frames"]);
                } else {
                    assert!(finishing.is_none());
                }
                document = commit_store(prepared).unwrap().document;
                assert_eq!(document.science.results.len(), count + 1);
                if let Err(reason) = batch.accept_stored(&document) {
                    assert_eq!(case, "later-failure");
                    let captured = &events.peek().unwrap()["final"]["stopped"][1];
                    // The app maps non-Done outcomes that end the batch to SpeciesNotConverged itself.
                    let expected = match captured.as_str().unwrap() {
                        "Reaction energy stopped: the species optimization did not converge" => {
                            StopReason::SpeciesNotConverged
                        }
                        status => panic!("unexpected captured stop status {status}"),
                    };
                    assert_eq!(reason, expected);
                    assert_eq!(batch.inputs().len(), 1);
                    assert!(batch.result(&document).is_none());
                    break;
                }
            }
            Step::Complete(result) => {
                assert_eq!(
                    event["complete"],
                    json!({
                        "attachments": batch.inputs().iter().map(Input::attachment).collect::<Vec<_>>(),
                        "energy": result.totals.energy,
                        "gibbs": result.totals.gibbs,
                        "frames": frames_by_side(&result),
                        "reused": batch.reused(),
                    })
                );
                result
                    .record_for_searches(&mut document.science, &searches)
                    .unwrap();
                break;
            }
        }
    }
    let end = events.next().unwrap();
    let native: Value = serde_json::from_slice(&document.file_json().unwrap()).unwrap();
    assert_eq!(
        native["science"], end["final"]["native"]["science"],
        "{case}"
    );
    assert_eq!(
        native["version"], end["final"]["native"]["version"],
        "{case}"
    );
    assert!(events.next().is_none());
}

fn frames_by_side(result: &EndpointResult) -> Value {
    json!(
        result
            .frames
            .each_ref()
            .map(|side| { side.iter().map(|frame| frame.hash()).collect::<Vec<_>>() })
    )
}
