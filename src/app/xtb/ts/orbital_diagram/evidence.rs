//! Opt-in rendering of a real GFN2-xTB orbital correlation diagram for the Claisen IRC.
use super::*;
use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
use iced::widget::canvas::Program;
use reshiki::qcdata::{IrcEndpoint, IrcRelaxedEnd, Trajectory};

pub(in crate::app) fn claisen() -> IrcPath {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/crates/qcdata/tests/fixtures/claisen-irc.json"
    )))
    .unwrap();
    let mut t: Trajectory = serde_json::from_value(fixture["irc"].clone()).unwrap();
    // This legacy fixture includes an extra relaxed minimum at each end.
    let width = t.numbers.len() * 3;
    let last = t.steps() - 1;
    t.positions_angstrom = t.positions_angstrom[width..width * last].to_vec();
    t.energies_hartree = t.energies_hartree[1..last].to_vec();
    IrcPath::new(
        t,
        fixture["ts_index"].as_u64().unwrap() as usize - 1,
        [IrcEndpoint::Reactant, IrcEndpoint::Product],
        [true; 2],
        std::array::from_fn(|_| IrcRelaxedEnd {
            energy_hartree: 0.,
            positions_angstrom: vec![],
        }),
    )
    .unwrap()
}

async fn render<P: Program<Message>>(program: &P, size: Size, file: &std::path::Path)
where
    P::State: Default,
{
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    // Twice the UI scale, as on a Retina display.
    let scale = 2.;
    let bounds = Rectangle::with_size(size);
    let physical = iced::Size::new((size.width * scale) as u32, (size.height * scale) as u32);
    renderer.reset(bounds);
    for layer in program.draw(
        &P::State::default(),
        &renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Unavailable,
    ) {
        renderer.draw_geometry(layer);
    }
    let pixels = Headless::screenshot(&mut renderer, physical, scale, Color::WHITE);
    image::RgbaImage::from_raw(physical.width, physical.height, pixels)
        .unwrap()
        .save(file)
        .unwrap();
}

#[tokio::test]
#[ignore = "real GFN2 worker; set RESHIKI_XTB_EXECUTABLE and RESHIKI_ORBITAL_EVIDENCE_DIR"]
async fn manual_claisen_orbital_diagram_png() {
    let executable = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_XTB_EXECUTABLE").expect("RESHIKI_XTB_EXECUTABLE"),
    );
    let dir = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_ORBITAL_EVIDENCE_DIR").expect("RESHIKI_ORBITAL_EVIDENCE_DIR"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let path = claisen();
    let settings: reshiki::qcdata::XtbSettings =
        serde_json::from_value(serde_json::json!({"method":"gfn2_xtb"})).unwrap();
    let started = std::time::Instant::now();
    // Allyl vinyl ether forms C1–C6 and breaks O3–C4.
    let diagram = reshiki_xtb_jobs::walsh::calculate(
        &executable,
        &path,
        &settings,
        &[[0, 5]],
        &[[2, 3]],
        &reshiki_xtb_worker::client::Cancel::default(),
        |_, _| {},
    )
    .unwrap();
    eprintln!("GFN2 path orbitals: {:?}", started.elapsed());
    path.orbitals.publish(Arc::new(diagram));
    let plot = Plot::new(&path).unwrap();
    let mut ranked: Vec<_> = plot
        .tracks()
        .filter_map(|(id, t)| Some((id, t.character.as_ref()?.score_hartree)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut report = vec![];
    for &(id, score) in &ranked {
        let t = &plot.diagram.tracks[id];
        report.push(format!(
            "{:>8} → {:<8} score {score:.5} Eh · {} · end {:?}",
            plot.frontier_name(0, t.levels[0] as usize),
            plot.frontier_name(plot.samples() - 1, *t.levels.last().unwrap() as usize),
            plot.describe(id, false),
            t.end_character.as_ref().map(|c| (c.kind, &c.name, c.pair)),
        ));
    }
    for i in plot.crossings() {
        report.push(plot.crossing_text(i));
    }
    let report = report.join("\n");
    eprintln!("{report}");
    std::fs::write(dir.join("claisen-tracks.txt"), &report).unwrap();
    // Show the top-ranked occupied and empty orbitals.
    let top = |occupied: bool| {
        ranked
            .iter()
            .map(|&(id, _)| id)
            .find(|&id| (plot.occupancy_word(id, false) == "occupied") == occupied)
    };
    let full = plot.all_range();
    let mut chart = Chart {
        range: full,
        full,
        selected: top(true),
        pinned: top(false),
        cursor: Some(0.),
        frames: vec![],
        stale: false,
        frontier: false,
        light: false,
        correlation: false,
        plot: plot.clone(),
    };
    let size = Size::new(560., 300.);
    render(&chart, size, &dir.join("claisen.png")).await;
    chart.range = plot.frontier_range();
    render(&chart, size, &dir.join("claisen-frontier.png")).await;
    let view = View {
        range: Some(chart.range),
        selected: chart.selected,
        pinned: chart.pinned,
        ..View::default()
    };
    let mut doc = reshiki::document::Document::default();
    figure::build(
        &doc,
        &plot,
        &view,
        ("claisen-evidence".into(), 0),
        reshiki::document::Point::default(),
    )
    .add_to(&mut doc);
    std::fs::write(dir.join("claisen-figure.svg"), reshiki::scene::svg(&doc)).unwrap();
    std::fs::write(
        dir.join("claisen-figure.rsk"),
        serde_json::to_vec_pretty(&doc).unwrap(),
    )
    .unwrap();

    // OC5 3D: every sample of the selected track, thumbnails, and scrub cost.
    let track = view.selected.unwrap();
    let iso = crate::app::xtb::orbitals::ISO;
    let look = reshiki::models3d::surface::Look::default();
    let started = std::time::Instant::now();
    let mut keys = vec![];
    for k in 0..plot.samples() {
        let frame = path
            .orbital_frame(plot.diagram.frames[k].path_index)
            .unwrap();
        let points: Vec<_> = frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect();
        let point = plot.diagram.point(&plot.diagram.tracks[track], k).unwrap();
        let row: Vec<f64> = point
            .coefficients
            .unwrap()
            .iter()
            .map(|&c| f64::from(c))
            .collect();
        let meshes =
            crate::app::xtb::orbitals::compute::meshes(point.basis.unwrap(), &row, &points, iso)
                .unwrap();
        let key = surfaces::key(
            &plot.diagram,
            surfaces::Orbital::Canonical(track),
            k,
            iso,
            &frame,
        )
        .unwrap();
        reshiki::models3d::surface::draw::register_path(key.clone(), meshes.0);
        keys.push((key, frame));
    }
    let meshing = started.elapsed();
    let figure = |key: &str| reshiki::models3d::surface::Figure {
        orbital: reshiki::models3d::surface::OrbitalRef {
            result: key.into(),
            spin: reshiki::qcdata::Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso,
        look,
        snapshot: None,
    };
    let ts_points: Vec<_> = keys[plot.ts]
        .1
        .positions_angstrom
        .iter()
        .map(|p| p.map(|x| x as f32))
        .collect();
    let rotation = reshiki::models3d::initial_rotation(&ts_points);
    let thumbnails = [0, plot.ts, plot.samples() - 1].map(|k| {
        let (key, frame) = &keys[k];
        crate::app::models3d::thumbnail::Thumbnail::with_surface(
            frame,
            &super::super::thumbnails::bonds(frame).unwrap_or_default(),
            &[],
            &[],
            rotation,
            Some(figure(key)),
        )
        .unwrap()
    });
    render(
        &surfaces::Strip {
            thumbnails: std::rc::Rc::new(thumbnails),
            labels: ["R", "TS‡", "P"],
        },
        Size::new(360., 96.),
        &dir.join("claisen-thumbnails.png"),
    )
    .await;
    // Scrubbing: the model's vector scene at each sampled frame, with and without the orbital.
    let mut doc = reshiki::document::Document::default();
    let first = &keys[0].1;
    let atoms: Vec<_> = first
        .numbers
        .iter()
        .zip(&first.positions_angstrom)
        .map(|(&z, xyz)| reshiki::models3d::Placed {
            id: doc.add_atom(
                reshiki::editing::ELEMENTS[usize::from(z) - 1],
                reshiki::document::Point::new(xyz[0] as f32 * 30., xyz[1] as f32 * 30.),
            ),
            xyz: xyz.map(|x| x as f32),
        })
        .collect();
    let mut model = reshiki::models3d::Model3d::new(
        &doc,
        atoms,
        vec![],
        reshiki::models3d::ForceField::Mmff94s,
    );
    model.display = reshiki::models3d::Display::ThreeD;
    model.rotation = rotation;
    doc.models.push(model);
    let mut timing = vec![];
    for (orbital, turning) in [(false, false), (true, false), (true, true)] {
        doc.models[0].turning = turning;
        let mut samples = vec![];
        for round in 0..4 {
            for (key, frame) in &keys {
                let model = &mut doc.models[0];
                for (placed, xyz) in model.atoms.iter_mut().zip(&frame.positions_angstrom) {
                    placed.xyz = xyz.map(|x| x as f32);
                }
                model.surface = orbital.then(|| figure(key));
                let started = std::time::Instant::now();
                std::hint::black_box(reshiki::models3d::primitives(&doc));
                if round > 0 {
                    samples.push(started.elapsed().as_secs_f64() * 1e3);
                }
            }
        }
        samples.sort_by(f64::total_cmp);
        timing.push(format!(
            "SCRUB3D,orbital={orbital},turning={turning},frames={},median_ms {:.3},p95_ms {:.3}",
            samples.len(),
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100]
        ));
    }
    let timing = format!(
        "meshes for {} samples: {meshing:?}\n{}",
        plot.samples(),
        timing.join("\n")
    );
    eprintln!("{timing}");
    std::fs::write(dir.join("claisen-scrub-3d.txt"), timing).unwrap();
}
