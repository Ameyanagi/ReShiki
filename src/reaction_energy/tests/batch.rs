use super::*;
use crate::calculation_result::{StoreInput, commit_store, prepare_store};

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
fn batch_replays_desktop_stereo_review_discard() {
    replay("stereo");
}

#[test]
fn batch_replays_desktop_later_failure() {
    replay("later-failure");
}

fn replay(case: &str) {
    let mut events = CAPTURE
        .lines()
        .filter_map(|line| {
            let (label, json) = line.split_once('\t')?;
            (label == case).then(|| serde_json::from_str::<Value>(json).unwrap())
        })
        .peekable();
    let Begin {
        arrow,
        mut document,
        level,
        task,
        species,
        source_search,
        threads,
    } = serde_json::from_value(events.next().unwrap()["begin"].clone()).unwrap();
    assert_eq!(task, "Optimize");
    let mut batch = Batch::new(
        &document,
        arrow,
        species.into_iter().map(Species::from).collect(),
        CalcTask::Optimize,
        Level::from_doc(&level),
    )
    .unwrap();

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
                        "attachment": term.attachment,
                        "frame": term.result.frame,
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
                    converted: Converted { result, frames },
                } = serde_json::from_value(events.next().unwrap()["report"].clone()).unwrap();
                let reported_launch = science::Launch::from(reported_launch);
                if let Some(launch) = launch {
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
                let mut prepared = prepare_store(
                    &document,
                    StoreInput {
                        launch: &reported_launch,
                        frames: &frames,
                        result: &result,
                        generated: None,
                        accepted: None,
                        pushed: false,
                        same_source: true,
                        segments: &[],
                        energy_arrow: Some(arrow),
                    },
                )
                .unwrap();
                if events
                    .peek()
                    .is_some_and(|event| event.get("review").is_some())
                {
                    let review = events.next().unwrap();
                    assert_eq!(review["review"]["stored"], count);
                    let check =
                        science::stereo_changes(&document, &reported_launch.atoms, &frames[0]);
                    assert!(!matches!(check, Ok(changes) if changes.is_empty()));
                    if events.peek().unwrap().get("final").is_some() {
                        assert_eq!(case, "stereo");
                        assert!(batch.inputs().is_empty());
                        assert!(batch.result(&document).is_none());
                        break;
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
                    assert_eq!(reason, StopReason::SpeciesNotConverged);
                    assert_eq!(batch.inputs().len(), 1);
                    assert!(batch.result(&document).is_none());
                    break;
                }
            }
            Step::Complete(result) => {
                assert_eq!(
                    event["complete"],
                    json!({
                        "attachments": batch.inputs().iter().map(|input| input.attachment).collect::<Vec<_>>(),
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
