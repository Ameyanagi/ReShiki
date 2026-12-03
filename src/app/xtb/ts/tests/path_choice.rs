//! Which reaction path an arrow opens when it has both a search and a scan.
//! The searches run through the normal job flow with fabricated worker events.
use super::*;

/// The newest stored search, stored again as a forming-bond scan of the same arrow:
/// a stand-in for the scan, so the search stays the realistic result.
fn add_scan(app: &mut App) -> Arc<CalcResult> {
    let mut stored = app
        .tab
        .doc
        .science
        .results
        .iter()
        .rev()
        .find(|s| is_ts(&s.result))
        .unwrap()
        .clone();
    Arc::make_mut(&mut stored.result).task = CalcTask::FormingBondScan;
    let scan = stored.result.clone();
    app.tab.doc.science.results.push(stored);
    scan
}

fn shows(app: &App, result: &Arc<CalcResult>) -> bool {
    app.xtb_shown()
        .is_some_and(|s| Arc::ptr_eq(&s.stored.result, result))
}

fn reselect(app: &mut App, arrow: u64) {
    let _ = app.update(Message::Canvas(crate::canvas::Edit::Select(vec![])));
    select(app, arrow);
}

fn show_path(app: &mut App) {
    send(app, XtbAction::Ts(Action::Card(card::Action::ShowPath)));
}

#[test]
fn the_cards_show_path_opens_the_newest_current_path() {
    let (mut app, arrow) = irc_profile::finished();
    let search = app.tab.doc.science.results[0].result.clone();
    let scan = add_scan(&mut app);
    select(&mut app, arrow);
    app.xtb_show_result(&search);
    show_path(&mut app);
    assert!(shows(&app, &scan));
}

#[test]
fn an_outdated_scan_does_not_beat_a_current_search() {
    let (mut app, arrow) = irc_profile::finished();
    let search = app.tab.doc.science.results[0].result.clone();
    add_scan(&mut app);
    // The scan no longer matches the reactant it was run for.
    let stored = app.tab.doc.science.results.last_mut().unwrap();
    Arc::make_mut(&mut stored.result)
        .run
        .as_mut()
        .and_then(|r| r.transition_state.as_mut())
        .and_then(|s| s.context.as_mut())
        .unwrap()
        .reactant_chemistry = "an edited reactant".into();
    let scan = app.tab.doc.science.results.last().unwrap().result.clone();
    select(&mut app, arrow);
    app.xtb_show_result(&scan);
    reselect(&mut app, arrow);
    assert!(shows(&app, &search));
    app.xtb_show_result(&scan);
    show_path(&mut app);
    assert!(shows(&app, &search));
}

#[test]
fn a_search_finished_while_another_arrow_is_selected_opens_on_reselect() {
    let (mut app, arrow) = irc_profile::finished();
    let other = append_reaction(&mut app.tab.doc, "Other");
    let scan = add_scan(&mut app);
    select(&mut app, arrow);
    app.xtb_show_result(&scan);
    // Search the arrow again; finish it while the other arrow is selected.
    calculate(&mut app, arrow);
    if app.tab.model_job.is_some() {
        finish_model(&mut app);
    }
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let report = irc_profile::connected_report(run.launch.as_ref().unwrap());
    select(&mut app, other);
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );
    let search = app
        .tab
        .doc
        .science
        .results
        .iter()
        .rev()
        .find(|s| is_ts(&s.result))
        .unwrap()
        .result
        .clone();
    assert!(!Arc::ptr_eq(
        &search,
        &app.tab.doc.science.results[0].result
    ));
    reselect(&mut app, arrow);
    assert!(shows(&app, &search), "{}", app.status);
}

#[test]
fn a_search_and_its_refinement_count_as_one_result() {
    let (mut app, arrow) = irc_profile::finished();
    let parent = app.tab.doc.science.results[0].result.clone();
    let scan = add_scan(&mut app);
    select(&mut app, arrow);
    // A g-xTB refinement after the scan, which does not converge: the card keeps
    // showing its GFN2 source.
    send(
        &mut app,
        XtbAction::Ts(Action::RefineGxtb(arrow, parent.clone())),
    );
    let run = app.tab.xtb.run.as_ref().unwrap();
    let serial = run.serial;
    let mut report = Arc::unwrap_or_clone(example_report(run.launch.as_ref().unwrap()));
    let reshiki::qcdata::Settings::Xtb(settings) = &mut report.result.settings else {
        unreachable!()
    };
    settings.method = XtbMethod::GXtb;
    report.result.provenance.method = Some(settings.method.label().into());
    report.result.trajectory = None;
    report.extras.image_positions.clear();
    report.extras.saddle_converged = false;
    report.extras.connects = false;
    report.result.status = Status::NotConverged {
        reason: "saddle refinement did not converge".into(),
    };
    send(
        &mut app,
        XtbAction::TsEvent(serial, Event::Done(Ok(Arc::new(report)))),
    );
    let refined = app.tab.doc.science.results.last().unwrap().result.clone();
    assert!(
        app.xtb_ts_linked_pair(&refined)
            .is_some_and(|pair| Arc::ptr_eq(pair[0], &parent))
    );
    app.xtb_show_result(&refined);
    reselect(&mut app, arrow);
    assert!(
        shows(&app, &parent),
        "the card's source, not the older scan"
    );
    app.xtb_show_result(&scan);
    show_path(&mut app);
    assert!(shows(&app, &parent));
}

/// Store a copy of the arrow's first search again, as a later run.
fn add_search(app: &mut App, edit: impl FnOnce(&mut CalcResult)) -> Arc<CalcResult> {
    let mut stored = app.tab.doc.science.results[0].clone();
    let result = Arc::make_mut(&mut stored.result);
    result.task = CalcTask::TransitionState;
    edit(result);
    let search = stored.result.clone();
    app.tab.doc.science.results.push(stored);
    search
}

fn outdate(result: &mut CalcResult) {
    result
        .run
        .as_mut()
        .and_then(|r| r.transition_state.as_mut())
        .and_then(|s| s.context.as_mut())
        .unwrap()
        .reactant_chemistry = "another map".into();
}

#[test]
fn a_newer_outdated_search_does_not_hide_an_older_current_scan_or_search() {
    // Scan, then a search, then a search of a map that was changed and restored.
    let (mut app, arrow) = irc_profile::finished();
    let first = app.tab.doc.science.results[0].result.clone();
    Arc::make_mut(&mut app.tab.doc.science.results[0].result).task = CalcTask::FormingBondScan;
    let search = add_search(&mut app, |_| {});
    add_search(&mut app, outdate);
    assert!(!Arc::ptr_eq(&first, &search));
    reselect(&mut app, arrow);
    assert!(shows(&app, &search), "the newest current path");
    show_path(&mut app);
    assert!(shows(&app, &search));
}

#[test]
fn the_switch_follows_the_cards_arrow_for_a_search_without_a_saved_arrow() {
    let (mut app, arrow) = irc_profile::finished();
    add_scan(&mut app);
    // An older file's search: no saved run details, matched to the arrow by its plan.
    let legacy = {
        let stored = &mut app.tab.doc.science.results[0];
        Arc::make_mut(&mut stored.result).run = None;
        stored.result.clone()
    };
    select(&mut app, arrow);
    assert!(matches!(
        app.xtb_ts_card_display_result(arrow),
        card::ArrowResult::Found(result) if Arc::ptr_eq(result, &legacy)
    ));
    for shown in [
        legacy.clone(),
        app.tab.doc.science.results[1].result.clone(),
    ] {
        app.xtb_show_result(&shown);
        let shown = app.xtb_shown().unwrap();
        assert!(
            app.xtb_path_switch(&shown).is_some(),
            "both sides offer the switch"
        );
    }
}
