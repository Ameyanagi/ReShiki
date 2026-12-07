use super::super::{Session, view};
use crate::appearance::EnergyUnit;
use reshiki::qcdata::XtbMethod::{GXtb, Gfn2Xtb};
use reshiki::ts_search::{Extras, test_fixtures as search};

fn session(extras: Extras) -> Session {
    Session {
        discovered_path: None,
        arrow: 1,
        freshness: Default::default(),
        extras,
    }
}

#[test]
fn scf_retries_only_hide_the_barrier_in_verification_stages() {
    for (stage, reliable) in search::SCF_RETRY_STAGES {
        let report = search::scf_retry(stage);
        assert_eq!(
            view::presentation(&report.result, None).reliable(),
            reliable,
            "{stage}"
        );
    }
}

#[test]
fn barrier_uses_the_refined_search_energy() {
    let report = search::refined_energy();
    let presentation = view::presentation(&report.result, None);
    assert!((presentation.refined_kcal.unwrap() - 1.95 * 627.509_474_063).abs() < 1e-8);
}

#[test]
fn wrong_irc_endpoint_classes_never_present_a_headline_barrier() {
    for reached in search::IRC_ENDPOINT_MISMATCHES {
        let report = search::wrong_irc_endpoints(reached);
        let presentation = view::presentation(&report.result, None);
        assert!(!presentation.reliable(), "{reached:?}");
        assert!(
            !presentation
                .status_line(EnergyUnit::KcalPerMol)
                .contains("kcal/mol"),
            "{reached:?}"
        );
    }
}

#[test]
fn failed_endpoint_relaxation_keeps_all_finished_traces_in_the_log() {
    for (index, failed_label) in [(0, "IRC +mode"), (1, "IRC −mode")] {
        let report = search::endpoint_relaxation_failure(index);
        let session = session(report.extras);
        let log = view::search_log(&report.result, Some(&session), EnergyUnit::default());
        let failed_trace = format!(
            "{failed_label}: endpoint relaxation failed · length cap · accepted steps: 2 · gradient calls: 9"
        );
        assert!(log.contains(&failed_trace), "{log}");
        assert!(
            log.contains("IRC error: endpoint minimization reached its step limit"),
            "{log}"
        );
        if index == 0 {
            assert!(!log.contains("IRC −mode:"), "{log}");
        } else {
            assert!(
                log.contains(
                    "IRC +mode: reactant · converged · accepted steps: 0 · gradient calls: 0"
                ),
                "{log}"
            );
        }
    }
}

#[test]
fn failed_and_wrong_method_checks_never_present_a_barrier() {
    for report in [
        search::target_method(Gfn2Xtb, None),
        search::target_method(GXtb, None),
        search::target_method(GXtb, Some(Gfn2Xtb)),
        search::method_refinement(true),
    ] {
        assert!(!view::presentation(&report.result, None).reliable());
    }
}

#[test]
fn ordinary_single_arrow_has_a_reliable_barrier_with_a_session() {
    let report = search::ordinary_single_arrow();
    let session = session(report.extras);
    assert!(view::presentation(&report.result, Some(&session)).reliable());
}

#[test]
fn limited_discovery_shows_its_outcome_without_a_barrier() {
    for (limit, expected) in [
        (2, "Found an intermediate · path has 2 steps"),
        (
            1,
            "1 verified step · No further step found within the search limit",
        ),
    ] {
        let report = search::limited_single_arrow(limit);
        let session = session(report.extras);
        let presentation = view::presentation(&report.result, Some(&session));
        assert!(
            presentation
                .status_line(EnergyUnit::KcalPerMol)
                .contains(expected),
            "{presentation:?}"
        );
        assert!(!presentation.reliable());
    }
}

#[test]
fn a_retried_intermediate_never_presents_a_refined_barrier() {
    if let Some(report) = search::retried_intermediate() {
        assert!(
            view::presentation(&report.result, None)
                .refined_kcal
                .is_none()
        );
    }
}
