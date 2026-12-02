//! Opt-in rendering of a real GFN2-xTB orbital correlation diagram for the Claisen IRC.
use super::*;
use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
use iced::widget::canvas::Program;
use reshiki::qcdata::{IrcEndpoint, IrcRelaxedEnd, Trajectory};

fn claisen() -> IrcPath {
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

async fn render(chart: &Chart, size: Size, file: &std::path::Path) {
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
    for layer in chart.draw(
        &ChartState::default(),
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
        &[[0, 5], [2, 3]],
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
            plot.describe(id),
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
            .find(|&id| (plot.occupancy_word(id) == "occupied") == occupied)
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
}
