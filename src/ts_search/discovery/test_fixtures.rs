//! Shared fixtures for ordinary and limited single-arrow searches.

use super::super::test_fixtures::completion;
use super::*;

pub fn ordinary_single_arrow() -> Report {
    let (launch, mut done) = completion();
    done.endpoint_thermo = Some(
        endpoint_thermochemistry(&launch.frame, &done.report, &done.masses, |_, _| {
            let mut minimum = completion().1.checked.unwrap();
            minimum.vibrations.as_mut().unwrap().frequencies_cm1 = vec![300.];
            Ok(minimum)
        })
        .unwrap(),
    );
    for branch in done.report.irc.as_mut().unwrap() {
        branch.end.positions[5] += 0.15;
        branch.path = vec![branch.end.clone()];
    }
    let (events_tx, events) = std::sync::mpsc::channel();
    let tx: Arc<Progress> = Arc::new(move |event| {
        if let Some(event) = event {
            events_tx.send(event).unwrap();
        }
        ControlFlow::Continue(())
    });
    let mut request = request();
    request.free_energy = true;
    let result = finish_search(
        &launch,
        &request,
        done,
        ThermoScope::Endpoints,
        &mut [],
        &Cancel::default(),
        &tx,
    )
    .unwrap();
    assert!(
        events.try_recv().is_err(),
        "ordinary IRC started path discovery"
    );
    result
}

pub(super) fn request() -> Request {
    Request {
        level: super::super::Level::gas(qcdata::XtbMethod::Gfn2Xtb),
        mlip: None,
        free_energy: false,
        drawings: Default::default(),
        plan: TsPlan {
            start: Side::Reactant,
            start_atoms: vec![20, 90],
            mapped: Vec::new(),
            mapped_hydrogens: Vec::new(),
            dihydrogen: None,
            form: Vec::new(),
            break_: Vec::new(),
            hydrogen_moves: Vec::new(),
            shape: (1, 1),
            drawn_charges: (0, 0),
            atoms: 2,
        },
        images: 5,
        placed_hydrogens: Vec::new(),
    }
}

pub(super) struct TestEngine<'a> {
    pub(super) report: TsReport,
    pub(super) frame: &'a Frame,
    pub(super) references: References<'a>,
}
impl discovery::Backend for TestEngine<'_> {
    type Verification = ();
    fn drawn_species(&self, minimum: &ts::Minimum) -> Option<usize> {
        self.references.identify(self.frame, minimum)
    }
    fn relax(&mut self, seed: &ts::Minimum) -> Result<Option<ts::Minimum>, ts::TsError> {
        Ok(Some(seed.clone()))
    }
    fn canonicalize(&mut self, seed: &ts::Minimum) -> Result<Option<ts::Minimum>, ts::TsError> {
        Ok(Some(seed.clone()))
    }
    fn search(
        &mut self,
        left: &ts::Minimum,
        right: &ts::Minimum,
    ) -> Result<(TsReport, ()), ts::TsError> {
        let mut report = self.report.clone();
        report.reactant = left.clone();
        report.product = right.clone();
        for (branch, end) in report.irc.as_mut().unwrap().iter_mut().zip([left, right]) {
            branch.end = end.clone();
            branch.path = vec![end.clone()];
        }
        Ok((report, ()))
    }
}

pub fn limited_single_arrow(limit: usize) -> Report {
    let (launch, done) = completion();
    let frame = Frame {
        numbers: vec![1, 1, 1],
        ..(*launch.frame).clone()
    };
    let point = |x, y, energy| ts::Minimum {
        positions: vec![0., 0., 0., x, 0., 0., y, 0., 0.],
        energy,
    };
    let mut initial = done.report.clone();
    initial.reactant = point(1.4, 8., -3.);
    initial.product = point(6.6, 8., -2.);
    initial.ts = point(3., 8., -1.);
    initial.path = vec![
        initial.reactant.clone(),
        initial.ts.clone(),
        initial.product.clone(),
    ];
    let branches = initial.irc.as_mut().unwrap();
    branches[0].end = initial.reactant.clone();
    branches[1].end = point(4., 8., -2.5);
    branches[1].reached = ts::Reached::Other;
    for branch in branches {
        branch.path = vec![branch.end.clone()];
    }
    initial.connects = false;
    assert!(follows_single_irc(&frame, &mut initial));
    let mut engine = TestEngine {
        report: initial.clone(),
        frame: &frame,
        references: Default::default(),
    };
    let found = discovery::discover(
        &frame.numbers,
        (initial, ()),
        &discovery::Options {
            accept_endpoint_conformers: true,
            max_searches: limit,
            ..Default::default()
        },
        &mut engine,
    )
    .unwrap();
    assert_eq!(found.order, [0, 2, 1]);
    assert_eq!(found.edges.len(), limit);
    let mut report = complete(&launch, done).unwrap();
    apply_discovery_verification(&mut report, &found);
    report
}
