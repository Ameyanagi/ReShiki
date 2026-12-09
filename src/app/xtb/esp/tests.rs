use super::*;
use crate::app::xtb::{View, orbitals::tests as orbitals, palette};
use iced::advanced::{renderer::Headless, widget::operation};
use iced::{Rectangle, Size};
#[cfg(feature = "xtb")]
use iced_runtime::{Action as RuntimeAction, task::into_stream};
use reshiki::models3d::surface::volume::{EspUnits, esp_labels};
#[cfg(feature = "xtb")]
use reshiki::{
    document::{COMPUTED_ESP, Document},
    models3d::{self, surface::volume::Kind},
};

fn summary() -> App {
    let mut app = orbitals::tab_with_orbitals(orbitals::worker_orbitals());
    let _ = app.update(Message::Xtb(super::super::Action::Palette(
        palette::Action::View(View::Summary),
    )));
    app
}

fn stage(app: &mut App) -> u64 {
    let shown = app.xtb_shown().unwrap();
    let task = app.xtb_esp_begin(
        shown.stored.row,
        Arc::clone(&shown.stored.result),
        Arc::clone(shown.frame),
    );
    drop(task);
    app.tab.xtb.esp.as_ref().unwrap().serial
}

fn sample(app: &App) -> Volume {
    let shown = app.xtb_shown().unwrap();
    calculate(
        Path::new("unused"),
        &shown.stored.result,
        shown.frame,
        &Cancel::default(),
        &|_| {},
    )
    .unwrap()
}

#[tokio::test]
async fn gfn_ff_summary_disables_esp_with_a_hint() {
    let mut app = summary();
    let last = app.tab.doc.science.results.last_mut().unwrap();
    let result = Arc::make_mut(&mut last.result);
    let Settings::Xtb(settings) = &mut result.settings else {
        panic!("expected xTB settings");
    };
    settings.method = XtbMethod::GfnFf;
    result.orbitals = None;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = Size::new(350., 900.);
    let view = app.xtb_inspector_palette().unwrap();
    let mut ui = iced_runtime::UserInterface::build(view, size, Default::default(), &mut renderer);
    let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    let button = collect
        .snapshot()
        .nodes
        .iter()
        .find(|node| node.id == "xtb-esp-surface")
        .unwrap();
    assert!(!button.enabled);
    assert_eq!(button.value.as_deref(), Some(GFN_FF_HINT));
}

#[test]
fn completion_checks_the_serial_epoch_and_result() {
    let mut app = summary();
    let volume = sample(&app);
    let before = app.tab.doc.clone();
    let serial = stage(&mut app);
    let _ = app.update(send(Action::Done(serial + 1, Ok(Box::new(volume.clone())))));
    assert_eq!(app.tab.doc, before);
    if super::super::available() {
        assert!(app.tab.xtb.esp.is_some());
    }

    let serial = stage(&mut app);
    app.tab.file_epoch += 1;
    let _ = app.update(send(Action::Done(serial, Ok(Box::new(volume.clone())))));
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.xtb.esp.is_none());

    let serial = stage(&mut app);
    let shown = app.xtb_shown().unwrap();
    let index = shown.index;
    app.tab.doc.science.results[index].result = Arc::new((*shown.stored.result).clone());
    let _ = app.update(send(Action::Done(serial, Ok(Box::new(volume.clone())))));
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.xtb.esp.is_none());

    let serial = stage(&mut app);
    let tab = app.tab.id;
    let cancel = app.tab.xtb.esp.as_ref().unwrap().cancel.clone();
    app.add_tab();
    assert!(cancel.is_cancelled());
    let _ = app.update(Message::Tab(
        tab,
        Box::new(send(Action::Done(serial, Ok(Box::new(volume))))),
    ));
    app.select_tab(0);
    assert_eq!(app.tab.doc, before);
}

#[cfg(feature = "xtb")]
#[tokio::test]
async fn the_summary_job_places_and_removes_a_serialized_surface_in_one_step_each() {
    let mut app = summary();
    let before = app.tab.doc.clone();
    let key = science::result_key(&app.xtb_shown().unwrap().stored.result);
    let frames = app.tab.history.frames();
    let work = app.update(send(Action::Toggle));
    assert!(app.tab.xtb.esp.is_some(), "{}", app.status);
    assert_eq!(app.tab.doc, before);
    let mut work = into_stream(work).unwrap();
    let mut progress = Vec::new();
    while let Some(action) = work.next().await {
        let RuntimeAction::Output(message) = action else {
            continue;
        };
        let completion = if let Message::Tab(_, inner) = &message {
            match &**inner {
                Message::Xtb(super::super::Action::Esp(Action::Progress(_, stage))) => {
                    progress.push(*stage);
                    false
                }
                Message::Xtb(super::super::Action::Esp(Action::Done(..))) => true,
                _ => false,
            }
        } else {
            false
        };
        let next = app.update(message);
        if completion {
            let mut meshes = into_stream(next).unwrap();
            while let Some(action) = meshes.next().await {
                if let RuntimeAction::Output(
                    message @ Message::Cube(crate::app::cube::Action::Built(..)),
                ) = action
                {
                    let _ = app.update(message);
                    break;
                }
            }
        }
    }
    assert!(progress.contains(&Progress::Density));
    assert!(progress.contains(&Progress::Potential(100)));
    assert!(app.tab.xtb.esp.is_none());
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.history.frames(), frames + 1);
    assert_eq!(app.tab.doc.version, COMPUTED_ESP);

    let model = &app.tab.doc.models[0];
    let volume = model.volume.as_ref().unwrap();
    let computed = volume.computed.as_ref().unwrap();
    assert_eq!(computed.result, key);
    assert_eq!(volume.fields[computed.density].data().kind, Kind::Density);
    assert_eq!(
        volume.fields[computed.potential].data().kind,
        Kind::Potential
    );
    assert_eq!(
        volume.placed.unwrap().esp.unwrap().field,
        computed.potential
    );
    assert_eq!(app.xtb_esp_placed(&app.xtb_shown().unwrap()), Some(0));
    assert_eq!(volume.iso_floor(computed.density), Some(ISO / 2.));
    assert_eq!(
        models3d::required_version(&app.tab.doc.models),
        Some(COMPUTED_ESP)
    );

    let bytes = app.tab.doc.file_json().unwrap();
    let reopened = Document::from_native_file(&bytes).unwrap();
    let mut old = reopened.clone();
    old.version = COMPUTED_ESP - 1;
    assert!(
        models3d::validate(&old)
            .unwrap_err()
            .contains("Computed ESP surfaces")
    );
    let mut invalid = reopened.models[0].volume.clone().unwrap();
    invalid.computed.as_mut().unwrap().potential = invalid.fields.len();
    assert!(invalid.validate().is_err());
    let svg = reshiki::scene::svg(&reopened);
    assert!(svg.contains("0 kcal/mol"));

    let _ = app.update(Message::Cube(crate::app::cube::Action::Edit(
        0,
        crate::app::cube::Edit::Iso(ISO / 4.),
    )));
    let volume = app.tab.doc.models[0].volume.clone().unwrap();
    assert_eq!(volume.placed.unwrap().iso, ISO / 2.);
    let frames = app.tab.history.frames();
    let _ = app.update(send(Action::Toggle));
    assert!(app.tab.doc.models[0].volume.is_none());
    assert_eq!(app.tab.history.frames(), frames + 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.status, "Undo Remove ESP surface");
    assert_eq!(app.tab.doc.models[0].volume.as_ref(), Some(&volume));
    let _ = app.update(Message::Redo);
    assert!(app.tab.doc.models[0].volume.is_none());
}

#[test]
fn legends_use_the_field_units_and_cancel_stops_a_job() {
    assert_eq!(
        esp_labels(0.049, EspUnits::KcalPerMol),
        ["−30.7", "0 kcal/mol", "+30.7"]
    );
    assert_eq!(
        esp_labels(0.049, EspUnits::Atomic),
        ["−0.049", "0 a.u.", "+0.049"]
    );

    let mut app = summary();
    stage(&mut app);
    let cancel = app.tab.xtb.esp.as_ref().unwrap().cancel.clone();
    let _ = app.update(send(Action::Cancel));
    assert!(cancel.is_cancelled());
    let shown = app.xtb_shown().unwrap();
    let error = calculate(
        Path::new("unused"),
        &shown.stored.result,
        shown.frame,
        &cancel,
        &|_| {
            panic!("a canceled job made progress");
        },
    )
    .unwrap_err();
    assert_eq!(error, "ESP calculation canceled");
}

#[cfg(feature = "xtb")]
#[test]
#[ignore = "Needs the desktop helper in RESHIKI_INCHI_HELPER and computes a full caffeine ESP"]
fn caffeine_from_real_xtb_levels() {
    use reshiki_xtb_worker::{
        client::{Limits, Session},
        protocol::{Compute, Method, Open, OrbitalOutput, Units},
    };
    let exe = std::env::var_os("RESHIKI_INCHI_HELPER").unwrap();
    let worker = Path::new(&exe);
    let xyz = include_str!("../../../../tests/fixtures/xtb/caffeine.xyz");
    let frame = Arc::new(reshiki::qc_input::parse_xyz(xyz).unwrap());
    let cancel = Cancel::default();
    let limits = Limits::default();
    let (mut session, _) = Session::start(worker, limits, &cancel).unwrap();
    session
        .open(
            &Open {
                numbers: frame.numbers.clone(),
                positions: frame.positions_angstrom.clone(),
                units: Units::Angstrom,
                charge: 0,
                uhf: Some(0),
                method: Method::Gfn2,
                conventions: Default::default(),
                solvent: None,
                scf: Default::default(),
                gfnff: None,
                threads: 1,
                heap_bytes: limits.heap_bytes,
            },
            &cancel,
        )
        .unwrap();
    let computed = session
        .compute(
            &Compute {
                orbitals: OrbitalOutput::Levels,
                ..Compute::default()
            },
            &cancel,
        )
        .unwrap();
    session.close(&cancel).unwrap();

    let app = summary();
    let mut result = (*app.xtb_shown().unwrap().stored.result).clone();
    result.frame = frame.hash();
    result.input_frame = None;
    result.orbitals = computed.orbitals;
    assert!(result.orbitals.as_ref().unwrap().alpha.rows.is_empty());
    let start = std::time::Instant::now();
    let volume = calculate(worker, &result, &frame, &cancel, &|_| {}).unwrap();
    volume.validate().unwrap();
    eprintln!(
        "{} atoms, density {:?}, ESP {:?}, time {:.2?}",
        frame.numbers.len(),
        volume.fields[0].data().lattice.size,
        volume.fields[1].data().lattice.size,
        start.elapsed()
    );
}
