//! Release-mode measurement of changing pointer positions through Select and Draw.
use super::*;
use image::ImageEncoder as _;
use reshiki::{
    arrows::{ArrowStyle, Preset},
    document::{Annotation, Arrow as DocumentArrow},
    graphics::{
        Graphic, GraphicKind,
        table::{Border, Cell, Side, Table},
    },
};
use std::cell::Cell as Counter;

thread_local! {
    // Resting-scene translation, figure plan, rigid model fragment,
    // rebuilt molecular fragment, complete live preview.
    pub(in crate::canvas) static DRAG_ROUTES: Counter<[usize; 5]> = const { Counter::new([0; 5]) };
}

#[derive(Clone, Copy, Debug)]
enum AuditKind {
    Small,
    Large,
    Arrow,
    Curly,
    PairArrow,
    BondedLonePair,
    MechanismLonePair,
    MechanismPiBond,
    BondedIntermolecular,
    BondedLeader,
    BondedReaction,
    Multi,
    Text,
    Shape,
    PenPath,
    Panel,
    Leader,
    Icon,
    PathAnimation,
    Group,
    Table,
    TableAgainstInk,
    Tlc,
    Glassware,
    Image,
    Ir,
    Uv,
    Mo,
    LinkedMo,
    Profile,
    LinkedProfile,
    Correlation,
    BallStick,
    Cube,
    MoleculeAndMo,
    AtomByIr,
    AtomAgainstIr,
    IrWithTable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Whole,
    Atom,
    AtomSubset,
    ArrowEnd,
    ArrowControl,
    PathNode,
    AnchorAtom,
    Caption,
    SourceAtom,
    Member,
    ModelView,
    ModelMolecule,
}

struct Probe {
    ids: Vec<u64>,
    point: World,
    mode: Mode,
    x_direction: f32,
    free_atoms: bool,
}

impl Probe {
    fn new(ids: Vec<u64>, point: World, mode: Mode) -> Self {
        Self {
            ids,
            point,
            mode,
            x_direction: 1.,
            free_atoms: false,
        }
    }

    fn edit_gesture(&self) -> Gesture {
        let id = self.ids[0];
        match self.mode {
            Mode::ArrowEnd | Mode::ArrowControl => Gesture::ArrowHandle {
                id,
                index: if self.mode == Mode::ArrowEnd { 1 } else { 3 },
                free: false,
                grab: World::default(),
            },
            Mode::PathNode => Gesture::PathPoint(crate::canvas::pen::PointDrag {
                id,
                index: 0,
                node: true,
                free: false,
                pressed: self.point,
                original: self.point,
            }),
            Mode::ModelView => Gesture::MoveModelView {
                start: self.point,
                id,
            },
            _ => Gesture::Move {
                start: self.point,
                ids: self.ids.clone(),
                clicked: vec![id],
            },
        }
    }
}

fn molecule(doc: &mut Document, at: World, large: bool) -> Vec<u64> {
    let n = if large { 200 } else { 8 };
    let columns = if large { 20 } else { 8 };
    let mut ids = Vec::new();
    for i in 0..n {
        let row = i / columns;
        let col = if row % 2 == 0 {
            i % columns
        } else {
            columns - 1 - i % columns
        };
        let position = at.offset(28. * col as f32, 34. * row as f32 + 7. * (col % 2) as f32);
        let element = if i % 7 == 0 {
            "O"
        } else if i % 11 == 0 {
            "N"
        } else {
            "C"
        };
        let id = doc.add_atom(element, position);
        if let Some(&previous) = ids.last() {
            doc.add_bond(previous, id, 1, "plain");
        }
        ids.push(id);
    }
    ids
}

fn caption(doc: &mut Document, position: World, text: &str) -> u64 {
    let id = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        id,
        position,
        text: text.into(),
        angle: 0.,
        format: Default::default(),
    });
    id
}

fn carbonyl(doc: &mut Document, at: World) -> [u64; 3] {
    let c = doc.add_atom("C", at);
    let o = doc.add_atom("O", at.offset(20., -52.));
    let methyl = doc.add_atom("C", at.offset(46., 24.));
    doc.add_bond(c, o, 2, "plain");
    doc.add_bond(c, methyl, 1, "plain");
    [c, o, methyl]
}

fn bonded_arrow(doc: &mut Document, at: World, kind: AuditKind) -> (u64, u64) {
    use reshiki::arrow_anchors::{self, Pick};
    use reshiki::scientific::{self, SymbolKind};
    let donor = doc.add_atom("O", at);
    let neighbor = doc.add_atom("C", at.offset(30., 54.));
    doc.add_bond(donor, neighbor, 1, "plain");
    let [c, o, _] = carbonyl(doc, at.offset(132., 20.));
    if !matches!(kind, AuditKind::BondedIntermolecular) {
        doc.add_bond(neighbor, c, 1, "plain");
    }
    let atom = doc.atom_mut(donor).unwrap();
    scientific::attach(atom, SymbolKind::LonePair, World::new(14., -17.)).unwrap();
    let source = Pick::LonePair {
        atom: donor,
        mark: atom.marks.last().unwrap().clone(),
    };
    let target = Pick::Bond {
        a: c,
        b: o,
        fraction: 0.5,
    };
    let arrow = arrow_anchors::create(
        doc,
        &source,
        &target,
        Preset::Curved,
        ArrowStyle::preset(Preset::Curved),
    )
    .unwrap();
    if matches!(
        kind,
        AuditKind::MechanismLonePair | AuditKind::MechanismPiBond
    ) {
        let pi_arrow = arrow_anchors::create(
            doc,
            &target,
            &Pick::Atom(o),
            Preset::Curved,
            ArrowStyle::preset(Preset::Curved),
        )
        .unwrap();
        let atoms = reshiki::molecule_names::component(doc, donor);
        reshiki::compound_numbers::number(doc, &atoms, Default::default()).unwrap();
        if matches!(kind, AuditKind::MechanismPiBond) {
            return (pi_arrow, donor);
        }
    }
    (arrow, donor)
}

fn listed_arrow(doc: &mut Document, at: World) -> u64 {
    use reshiki::reactions::{Participant, Reaction};
    let reactant = carbonyl(doc, at.offset(-130., 0.));
    let product = carbonyl(doc, at.offset(265., 0.));
    let conditions = caption(doc, at.offset(48., -54.), "heat");
    let id = doc.next_id();
    doc.arrows.push(DocumentArrow::new(
        id,
        at,
        at.offset(170., 10.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    let mut reaction = Reaction::new(id);
    let participant = |atoms: [u64; 3]| Participant {
        atoms: atoms.to_vec(),
        coefficient: 1,
    };
    reaction.reactants.push(participant(reactant));
    reaction.products.push(participant(product));
    reaction.annotations.push(conditions);
    doc.reactions.push(reaction);
    id
}

pub(in crate::canvas) fn rectangle(doc: &Document, at: World, width: f32, height: f32) -> Graphic {
    Graphic::dragged(
        doc.next_id(),
        GraphicKind::Rectangle,
        at,
        at.offset(width, height),
        Default::default(),
        Default::default(),
        false,
    )
}

pub(in crate::canvas) fn audit_table(doc: &mut Document, at: World) -> (u64, u64, World) {
    let mut g = rectangle(doc, at, 240., 140.);
    let id = g.id;
    // Reserve the graphic's ID before adding the caption.
    doc.graphics.push(g.clone());
    let text_at = at.offset(54., 46.);
    let text = caption(doc, text_at, "Cell caption");
    let borders = [Side::Top, Side::Right, Side::Bottom, Side::Left]
        .map(|side| Border {
            side,
            width_pt: 0.8,
            color: reshiki::palette::Color::Ink,
            pattern: Default::default(),
        })
        .to_vec();
    g.kind = GraphicKind::Table;
    g.table = Some(Box::new(Table {
        cells: vec![
            Cell {
                id: 1,
                lo: World::default(),
                hi: World::new(0.5, 1.),
                members: vec![text],
                borders: borders.clone(),
            },
            Cell {
                id: 2,
                lo: World::new(0.5, 0.),
                hi: World::new(1., 1.),
                members: vec![],
                borders,
            },
        ],
    }));
    *doc.graphics.last_mut().unwrap() = g;
    (id, text, text_at)
}

fn figure_probe(doc: &Document, target: FigureTarget, mode: Mode) -> Probe {
    let at = target.start(doc);
    let ids = match target {
        FigureTarget::Ir => &doc.groups[0].members,
        FigureTarget::Uv | FigureTarget::Orbital => &doc.groups.last().unwrap().members,
        _ => {
            return Probe::new(
                vec![doc.graphics.iter().find(|g| target.is_plot(g)).unwrap().id],
                at,
                mode,
            );
        }
    };
    let ids = if mode == Mode::Member {
        let id = if target == FigureTarget::Orbital {
            doc.graphics
                .iter()
                .find(|g| g.orbital_path.is_some())
                .unwrap()
                .id
        } else {
            doc.annotations
                .iter()
                .find(|a| {
                    ids.contains(&a.id)
                        && (target == FigureTarget::Ir || a.text == "Wavelength (nm)")
                })
                .unwrap()
                .id
        };
        vec![id]
    } else {
        ids.clone()
    };
    Probe::new(ids, at, mode)
}

fn keep_figure(doc: &mut Document, target: FigureTarget, probe: &Probe) {
    let ids = match target {
        FigureTarget::Ir => &doc.groups[0].members,
        FigureTarget::Uv | FigureTarget::Orbital => &doc.groups.last().unwrap().members,
        _ => &probe.ids,
    }
    .clone();
    doc.groups.retain(|group| group.members == ids);
    doc.annotations.retain(|a| ids.contains(&a.id));
    doc.graphics.retain(|g| ids.contains(&g.id));
    if matches!(target, FigureTarget::Mo | FigureTarget::LinkedMo) {
        // Even a detached MO figure uses its source model as thumbnail geometry.
        doc.models[0].display = reshiki::models3d::Display::TwoD;
        doc.atoms.retain(|a| a.id < 100);
        doc.bonds.retain(|b| b.a < 100 && b.b < 100);
    } else if target == FigureTarget::LinkedProfile {
        doc.models.clear();
        doc.atoms.retain(|a| a.id >= 110);
        doc.bonds.retain(|b| b.a >= 110 && b.b >= 110);
    } else {
        doc.models.clear();
        doc.atoms.clear();
        doc.bonds.clear();
    }
    if target != FigureTarget::LinkedProfile {
        doc.reactions.clear();
        doc.arrows.clear();
    }
}

fn setup(
    kind: AuditKind,
    mode: Mode,
    fixture: &Document,
    orbital: &Document,
    cube: &Document,
    busy: bool,
    without_stationary_model: bool,
) -> (Document, Probe) {
    use AuditKind::*;
    let figure = match kind {
        Ir | AtomByIr | AtomAgainstIr | IrWithTable => Some(FigureTarget::Ir),
        Uv => Some(FigureTarget::Uv),
        Mo | MoleculeAndMo => Some(FigureTarget::Mo),
        LinkedMo => Some(FigureTarget::LinkedMo),
        Profile => Some(FigureTarget::Profile),
        LinkedProfile => Some(FigureTarget::LinkedProfile),
        Correlation => Some(FigureTarget::Orbital),
        _ => None,
    };
    let mut doc = if matches!(kind, Correlation) {
        orbital.clone()
    } else if busy || figure.is_some() {
        fixture.clone()
    } else {
        Document::default()
    };
    if without_stationary_model {
        if matches!(kind, Cube) {
            // Hide the fixture's independent frame but keep its MO thumbnails.
            doc.models[0].display = reshiki::models3d::Display::TwoD;
        } else {
            doc.models.clear();
        }
    }
    if !busy && let Some(target) = figure {
        let probe = figure_probe(&doc, target, Mode::Whole);
        keep_figure(&mut doc, target, &probe);
    }
    let large = if busy || matches!(kind, Large) {
        molecule(&mut doc, World::new(-860., 160.), true)
    } else {
        vec![]
    };
    let at = World::new(1260., -470.);
    let probe = match kind {
        Small | Large | AtomByIr | AtomAgainstIr => {
            let ids = match kind {
                Large => large,
                AtomByIr => molecule(&mut doc, World::new(-305., 585.), false),
                AtomAgainstIr => molecule(&mut doc, World::new(-285., 555.), false),
                _ => molecule(&mut doc, at, false),
            };
            let atom = if matches!(kind, AtomAgainstIr) {
                *ids.last().unwrap()
            } else {
                ids[0]
            };
            let point = doc.atom(atom).unwrap().position;
            let ids = match mode {
                Mode::Atom => vec![atom],
                Mode::AtomSubset => ids[..3].to_vec(),
                _ => ids,
            };
            let mut probe = Probe::new(ids, point, mode);
            if matches!(kind, AtomByIr) {
                probe.x_direction = -1.;
            }
            probe.free_atoms = matches!(kind, AtomByIr | AtomAgainstIr);
            probe
        }
        Arrow | Curly | PairArrow | BondedLonePair | BondedIntermolecular | BondedReaction
        | MechanismLonePair | MechanismPiBond => {
            let (id, anchor) = if matches!(
                kind,
                BondedLonePair | BondedIntermolecular | MechanismLonePair | MechanismPiBond
            ) {
                let (id, atom) = bonded_arrow(&mut doc, at, kind);
                (id, Some(atom))
            } else if matches!(kind, BondedReaction) {
                (listed_arrow(&mut doc, at), None)
            } else if matches!(kind, PairArrow) {
                use reshiki::arrow_anchors::{self, Pick};
                let source = doc.add_atom("O", at);
                let a = doc.add_atom("N", at.offset(125., 10.));
                let b = doc.add_atom("O", at.offset(166., 65.));
                let id = arrow_anchors::create(
                    &mut doc,
                    &Pick::Atom(source),
                    &Pick::Pair { a, b },
                    Preset::Curved,
                    ArrowStyle::preset(Preset::Curved),
                )
                .unwrap();
                (id, Some(a))
            } else {
                let preset = if matches!(kind, Curly) {
                    Preset::Curved
                } else {
                    Preset::Forward
                };
                let id = doc.next_id();
                doc.arrows.push(DocumentArrow::new(
                    id,
                    at,
                    at.offset(170., 10.),
                    preset,
                    ArrowStyle::preset(preset),
                ));
                (id, None)
            };
            let arrow = doc.arrows.iter().find(|a| a.id == id).unwrap();
            match mode {
                Mode::AnchorAtom => {
                    let atom = anchor.unwrap();
                    Probe::new(vec![atom], doc.atom(atom).unwrap().position, mode)
                }
                Mode::ArrowEnd => Probe::new(vec![id], arrow.end, mode),
                Mode::ArrowControl => Probe::new(vec![id], arrow.handles()[3], mode),
                _ => Probe::new(vec![id], arrow.point(0.28), mode),
            }
        }
        Multi => {
            let shape = rectangle(&doc, at, 150., 95.);
            let rectangle = shape.id;
            doc.graphics.push(shape);
            let arrow = doc.next_id();
            doc.arrows.push(DocumentArrow::new(
                arrow,
                at.offset(5., 125.),
                at.offset(100., 125.),
                Preset::Forward,
                ArrowStyle::preset(Preset::Forward),
            ));
            let text = caption(&mut doc, at.offset(0., 155.), "Caption");
            Probe::new(vec![rectangle, arrow, text], at.offset(55., 0.), mode)
        }
        Text => {
            let id = caption(&mut doc, at, "A reaction caption with a formula");
            let corners = doc.annotations.last().unwrap().corners();
            Probe::new(vec![id], corners[0].lerp(corners[2], 0.4), mode)
        }
        Shape | Tlc | Glassware | Image => {
            let (g, point) = match kind {
                Shape => (rectangle(&doc, at, 150., 95.), at.offset(60., 0.)),
                Tlc => (
                    tlc::dragged(
                        doc.next_id(),
                        GraphicKind::TlcPlate,
                        at,
                        at.offset(150., 210.),
                        Default::default(),
                        Default::default(),
                        false,
                    ),
                    at.offset(50., 0.),
                ),
                Glassware => {
                    use reshiki::equipment::{builtin, placed};
                    let definition = builtin::find("reshiki/schlenk-flask-100-15").unwrap();
                    let scale = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
                    let g = placed::graphic(doc.next_id(), definition, at, scale);
                    let (lo, hi) = g.bounds();
                    let hit = (0..=20)
                        .flat_map(|i| (0..=20).map(move |j| (i, j)))
                        .map(|(i, j)| {
                            World::new(
                                lo.x + (hi.x - lo.x) * i as f32 / 20.,
                                lo.y + (hi.y - lo.y) * j as f32 / 20.,
                            )
                        })
                        .filter(|p| g.hit(*p, 2.))
                        .min_by(|p, q| p.distance(at).total_cmp(&q.distance(at)))
                        .unwrap();
                    (g, hit)
                }
                Image => {
                    let mut png = Vec::new();
                    let pixels: Vec<_> =
                        (0..4096).map(|n| ((n / 64) ^ (n % 64)) as u8 * 4).collect();
                    image::codecs::png::PngEncoder::new(&mut png)
                        .write_image(&pixels, 64, 64, image::ExtendedColorType::L8)
                        .unwrap();
                    let picture = reshiki::pictures::Picture::import(&png).unwrap();
                    (picture.graphic(doc.next_id(), at), at)
                }
                _ => unreachable!(),
            };
            let id = g.id;
            doc.graphics.push(g);
            Probe::new(vec![id], point, mode)
        }
        PenPath => {
            use reshiki::graphics::PathCommand::{Line, Move};
            let mut g = rectangle(&doc, at, 130., 100.);
            g.kind = GraphicKind::Path;
            g.path = vec![
                Move(World::default()),
                Line(World::new(1., 0.4)),
                Line(World::new(0.65, 1.)),
            ];
            let point = if mode == Mode::PathNode {
                at
            } else {
                at.offset(42., 16.15)
            };
            let id = g.id;
            doc.graphics.push(g);
            Probe::new(vec![id], point, mode)
        }
        Panel => {
            let mut g = rectangle(&doc, at, 220., 155.);
            g.panel = Some(reshiki::graphics::Panel {
                titles: vec!["Panel A".into()],
                ..Default::default()
            });
            let id = g.id;
            doc.graphics.push(g);
            Probe::new(vec![id], at.offset(54., 0.), mode)
        }
        Leader | BondedLeader => {
            use reshiki::leaders::{self, Target};
            let atom = if matches!(kind, BondedLeader) {
                carbonyl(&mut doc, at)[1]
            } else {
                doc.add_atom("O", at)
            };
            let text = caption(&mut doc, at.offset(160., 65.), "Callout");
            leaders::attach(&mut doc, text, Target::Atom { atom }).unwrap();
            let g = doc.graphics.last().unwrap();
            let point = g.origin.offset(g.axis_x.x * 0.3, g.axis_x.y * 0.3);
            if mode == Mode::Caption {
                let corners = doc.annotations.last().unwrap().corners();
                Probe::new(vec![text], corners[0].lerp(corners[2], 0.4), mode)
            } else if mode == Mode::AnchorAtom {
                Probe::new(vec![atom], doc.atom(atom).unwrap().position, mode)
            } else {
                Probe::new(vec![g.id], point, mode)
            }
        }
        Icon => {
            let icon =
                reshiki::line_icons::Icon::parse("audit", "M 6 6 L 18 18 M 18 6 L 6 18").unwrap();
            let g = Graphic::line_icon(doc.next_id(), icon, at, 75., Default::default());
            let id = g.id;
            doc.graphics.push(g);
            Probe::new(vec![id], at, mode)
        }
        PathAnimation => {
            // Pressed on the frame's edge, where a drag moves the object;
            // inside, a drag turns its model.
            let (placed, id) = super::with_path_animation(&doc, at);
            doc = placed;
            let (lo, hi) = doc.graphics.last().unwrap().frame_box();
            Probe::new(vec![id], World::new(lo.x + 1., (lo.y + hi.y) / 2.), mode)
        }
        Group => {
            let g = rectangle(&doc, at, 150., 95.);
            let id = g.id;
            doc.graphics.push(g);
            let text = caption(&mut doc, at.offset(8., 130.), "Group member");
            let ids = doc.group_selection(&[id, text]).unwrap();
            let point = at.offset(55., 0.);
            Probe::new(
                if mode == Mode::Member { vec![id] } else { ids },
                point,
                mode,
            )
        }
        Table | TableAgainstInk => {
            let (id, text, text_at) = audit_table(&mut doc, at);
            if matches!(kind, TableAgainstInk) {
                let mut cover = rectangle(&doc, text_at.offset(12., -10.), 48., 40.);
                cover.style.fill = Some(reshiki::palette::Color::Custom([50, 120, 160]));
                cover.style.effects.opacity = Some(0.55);
                cover.layer = 2;
                doc.graphics.push(cover);
            }
            if mode == Mode::Member {
                Probe::new(vec![text], text_at, mode)
            } else {
                Probe::new(vec![id, text], at.offset(180., 57.), mode)
            }
        }
        Ir | Uv | Mo | LinkedMo | Profile | LinkedProfile | Correlation => {
            if mode == Mode::SourceAtom {
                let id = if matches!(kind, LinkedMo) { 1 } else { 110 };
                Probe::new(vec![id], doc.atom(id).unwrap().position, mode)
            } else {
                figure_probe(&doc, figure.unwrap(), mode)
            }
        }
        BallStick | Cube => {
            let cube_model = matches!(kind, Cube);
            let index = doc.models.len();
            if busy && !cube_model {
                // The fixture itself already contains the aspirin ball-and-stick.
            } else {
                let mut model = cube.clone();
                if !cube_model {
                    model.models[0].volume = None;
                }
                if busy {
                    let ids = reshiki::editing::append_preserving_layout(&mut doc, &model, at);
                    assert!(!ids.is_empty());
                } else {
                    doc = model;
                }
            }
            let index = if busy && !cube_model { 0 } else { index };
            let model = &doc.models[index];
            assert_eq!(model.volume.is_some(), cube_model);
            let ids = model.linked_ids(&doc);
            let point = if mode == Mode::ModelView {
                reshiki::models3d::frame_origin(&doc, model).unwrap()
            } else {
                doc.atom(ids[0]).unwrap().position
            };
            Probe::new(
                if mode == Mode::Atom {
                    vec![ids[0]]
                } else {
                    ids
                },
                point,
                mode,
            )
        }
        MoleculeAndMo => {
            let mut probe = figure_probe(&doc, FigureTarget::Mo, mode);
            let atoms = if busy {
                large
            } else {
                molecule(&mut doc, at, false)
            };
            probe.ids.extend(atoms);
            // Even the small compound selection is a subset of the document.
            caption(&mut doc, at.offset(35., 200.), "Stationary");
            probe
        }
        IrWithTable => {
            audit_table(&mut doc, at);
            figure_probe(&doc, FigureTarget::Ir, mode)
        }
    };
    (doc, probe)
}

fn take_work() -> [usize; 10] {
    let [scenes, mo, tiles, vectors, legends, cube] = take_figure_work();
    [
        scenes,
        paper::LAYOUT_BUILDS.replace(0),
        super::super::selection::LAYOUT_BUILDS.replace(0),
        mo,
        reshiki::graphics::energy_profile::LAYOUTS.replace(0),
        reshiki::scene::table::PAINT_LAYOUTS.replace(0),
        tiles,
        vectors,
        legends,
        cube,
    ]
}

fn audit_moves(
    renderer: &Renderer,
    doc: &Document,
    probe: &Probe,
    name: &str,
    context: &str,
    guides: bool,
    mut check: impl FnMut([usize; 10], [usize; 5]),
) -> [usize; 10] {
    let (lo, hi) = doc.bounds();
    let bounds = Rectangle::with_size(iced::Size::new(3600., 2500.));
    let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
    canvas.tool = if probe.mode == Mode::PathNode {
        Tool::EditPoints
    } else {
        Tool::Select
    };
    canvas.smart_guides = guides;
    canvas.bond_drawing = canvas.bond_drawing.unconstrained(probe.free_atoms);
    canvas.camera = Camera {
        center: lo.lerp(hi, 0.5),
        zoom: 1.,
    };
    if probe.mode != Mode::ModelView {
        canvas.selected = &probe.ids;
    }

    let mut state = State::default();
    let origin = canvas.camera.screen(probe.point, bounds);
    assert!(bounds.contains(origin), "{name}: press is outside canvas");
    let alt =
        probe.mode == Mode::Member && doc.groups.iter().any(|g| g.members.contains(&probe.ids[0]));
    black_box(canvas.draw(
        &state,
        renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Unavailable,
    ));
    let mut expected = probe.ids.clone();
    expected.sort_unstable();
    let mut actual = None;
    let (start, press_ms) = [
        Vector::ZERO,
        Vector::new(-4., 0.),
        Vector::new(4., 0.),
        Vector::new(0., -4.),
        Vector::new(0., 4.),
        Vector::new(-9., 0.),
        Vector::new(9., 0.),
        Vector::new(0., -9.),
        Vector::new(0., 9.),
    ]
    .into_iter()
    .find_map(|offset| {
        state.end_gesture();
        state.modifiers = if alt {
            iced::keyboard::Modifiers::ALT
        } else {
            Default::default()
        };
        let at = origin + offset;
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        let press = Instant::now();
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::ButtonPressed(mouse::Button::Left),
            at,
        );
        let press_ms = press.elapsed().as_secs_f64() * 1_000.;
        actual = match &state.gesture {
            Some(Gesture::MoveModelView { id, .. })
                if probe.mode == Mode::ModelView && probe.ids.contains(id) =>
            {
                Some(probe.ids.clone())
            }
            Some(Gesture::PathPoint(drag)) if probe.mode == Mode::PathNode && drag.node => {
                Some(vec![drag.id])
            }
            Some(Gesture::ArrowHandle { id, index, .. })
                if matches!(
                    (probe.mode, *index),
                    (Mode::ArrowEnd, 1) | (Mode::ArrowControl, 3)
                ) =>
            {
                Some(vec![*id])
            }
            Some(Gesture::Move { ids, .. })
                if !matches!(
                    probe.mode,
                    Mode::ModelView | Mode::ArrowEnd | Mode::ArrowControl | Mode::PathNode
                ) =>
            {
                Some(ids.clone())
            }
            _ => None,
        };
        actual
            .as_mut()
            .is_some_and(|ids| {
                ids.sort_unstable();
                *ids == expected
            })
            .then_some((at, press_ms))
    })
    .unwrap_or_else(|| {
        panic!(
            "{name}/{context}: press at {:?} expected {expected:?}, found {actual:?}",
            probe.point
        )
    });

    let mut move_and_draw = |step: usize| {
        let at = start
            + Vector::new(
                (12. + step as f32 * 0.74) * probe.x_direction,
                9. + (step % 7) as f32 * 0.9,
            );
        let before = Instant::now();
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        black_box(canvas.draw(
            &state,
            renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(at),
        ));
        (before.elapsed().as_secs_f64() * 1_000., at)
    };

    take_work();
    DRAG_ROUTES.set([0; 5]);
    let candidates = || {
        [
            paper::MOVE_CANDIDATES.get(),
            paper::TRANSLATION_COPIES.get(),
        ]
    };
    let before = candidates();
    let (first_ms, _) = move_and_draw(0);
    let after = candidates();
    let first = take_work();
    let first_routes = DRAG_ROUTES.replace([0; 5]);
    let (second_ms, _) = move_and_draw(1);
    println!("DRAG_START,{name},{context},{press_ms:.6},{first_ms:.6},{second_ms:.6}");
    println!("DRAG_FIRST,{name},{context},{first_ms:.6},{first:?},{first_routes:?}");
    for step in 2..=3 {
        move_and_draw(step);
    }

    let mut last = start;
    take_work();
    DRAG_ROUTES.set([0; 5]);
    let warm_start = candidates();
    let mut moves = Vec::with_capacity(60);
    for step in 4..64 {
        let (elapsed, at) = move_and_draw(step);
        last = at;
        let work = take_work();
        let routes = DRAG_ROUTES.replace([0; 5]);
        check(work, routes);
        moves.push((step, elapsed, work, routes));
    }
    let warm_end = candidates();
    println!(
        "DRAG_CANDIDATE,{name},{context},{},{},{},{}",
        after[0] - before[0],
        after[1] - before[1],
        warm_end[0] - warm_start[0],
        warm_end[1] - warm_start[1],
    );
    let edit = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        last,
    );
    assert!(
        matches!(
            (probe.mode, edit),
            (Mode::ModelView, Some(Edit::MoveModelView(..)))
                | (
                    Mode::ArrowEnd | Mode::ArrowControl,
                    Some(Edit::ArrowHandle(..))
                )
                | (Mode::PathNode, Some(Edit::PathPoint { .. }))
                | (_, Some(Edit::Move(..)))
        ),
        "{name}/{context}: release produced an unexpected edit"
    );
    assert!(
        !state.scene.borrow().retains_edit(),
        "{name}/{context}: release retained an edit plan"
    );
    for (step, elapsed, work, routes) in moves {
        let work = work.map(|n| n.to_string()).join(",");
        let routes = routes.map(|n| n.to_string()).join(",");
        println!("DRAG_MOVE,{name},{context},{step},{elapsed:.6},{work},{routes}");
    }
    first
}

/// A worker mesh or newly loaded font legitimately invalidates the scene.
/// Measure an uninterrupted gesture, including both distinct warm positions.
pub(in crate::canvas) fn in_one_canvas_generation<T>(mut sample: impl FnMut() -> T) -> T {
    let resources = || {
        (
            reshiki::models3d::surface::draw::generation(),
            reshiki::style::font_generation(),
        )
    };
    for _ in 0..32 {
        let before = resources();
        let measured = sample();
        if resources() == before {
            return measured;
        }
    }
    panic!(
        "mesh or font generation changed during all 32 drag samples. The canvas draw itself or another test may be registering meshes or fonts"
    );
}

fn warm_drag_work(
    canvas: &MoleculeCanvas<'_>,
    renderer: &Renderer,
    bounds: Rectangle,
    gesture: impl Fn() -> Gesture,
    steps: [f32; 3],
    mut position: impl FnMut(f32) -> World,
) -> [(f32, [usize; 10], [usize; 5]); 2] {
    in_one_canvas_generation(|| {
        let mut state = State {
            gesture: Some(gesture()),
            ..Default::default()
        };
        let [_, second, third] = steps.map(|dx| {
            let at = canvas.camera.screen(position(dx), bounds);
            state.cursor = Some(at);
            take_work();
            DRAG_ROUTES.set([0; 5]);
            black_box(canvas.draw(
                &state,
                renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(at),
            ));
            (dx, take_work(), DRAG_ROUTES.replace([0; 5]))
        });
        [second, third]
    })
}

fn publish_drag_mesh(pending: &mut bool, at_second_move: bool) {
    if *pending && at_second_move {
        reshiki::models3d::surface::draw::register_path(
            "path:drag-audit-regression".into(),
            Default::default(),
        );
        *pending = false;
    }
}

/// Exercise distinct warm pointer positions, including the editor's selection
/// and guide overlays, on the same crowded drawings as the release audit.
#[tokio::test]
async fn busy_rigid_drags_reuse_scene_and_layouts() {
    use AuditKind::*;
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let fixture = placed_figures();
    let bounds = Rectangle::with_size(iced::Size::new(3600., 2500.));
    let mut failures = vec![];
    let mut publish_mesh = std::env::var_os("RESHIKI_TEST_PUBLISH_DURING_DRAG").is_some();
    for kind in [Arrow, Text, Group, Multi, Large, MoleculeAndMo] {
        let (doc, probe) = setup(kind, Mode::Whole, &fixture, &fixture, &fixture, true, false);
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.smart_guides = true;
        canvas.selected = &probe.ids;
        let (lo, hi) = doc.bounds();
        canvas.camera = Camera {
            center: lo.lerp(hi, 0.5),
            zoom: 1.,
        };
        let steps = [12., 18., 24.];
        let warm = warm_drag_work(
            &canvas,
            &renderer,
            bounds,
            || Gesture::Move {
                start: probe.point,
                ids: probe.ids.clone(),
                clicked: probe.ids.clone(),
            },
            steps,
            |dx| {
                publish_drag_mesh(&mut publish_mesh, matches!(kind, Arrow) && dx == 18.);
                probe.point.offset(dx, 9.)
            },
        );
        for (dx, work, _) in warm {
            if work[..6] != [0; 6] {
                failures.push((kind, dx, work));
            }
        }
    }
    assert!(
        !publish_mesh,
        "the regression must publish on the rigid arrow move"
    );
    assert!(
        failures.is_empty(),
        "scene/layout builds on warm moves: {failures:?}"
    );
}

#[tokio::test]
async fn deforming_a_linked_drawing_retains_unrelated_figures() {
    use reshiki::models3d::Display;
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut doc = placed_figures();
    let at = World::new(1260., -470.);
    let molecule = planar_model(
        &[[0., 0., 0.], [1.39, 0.7, 0.], [2.78, 0., 0.]],
        &[(0, 1, 1), (1, 2, 1)],
        &[],
    );
    reshiki::editing::append_preserving_layout(&mut doc, &molecule, at);
    let linked = doc.models.last().unwrap().linked_ids(&doc);
    let start = doc.atom(linked[0]).unwrap().position;
    let bounds = Rectangle::with_size(iced::Size::new(900., 620.));
    for display in [Display::Both, Display::TwoD] {
        doc.models.last_mut().unwrap().display = display;
        for ids in [&linked[..1], &linked[..2]] {
            let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
            canvas.tool = Tool::Select;
            canvas.bond_drawing = canvas.bond_drawing.unconstrained(true);
            canvas.selected = ids;
            canvas.camera = Camera {
                center: at,
                zoom: 1.,
            };
            let gesture = || Gesture::Move {
                start,
                ids: ids.to_vec(),
                clicked: ids.to_vec(),
            };
            let warm = warm_drag_work(&canvas, &renderer, bounds, gesture, [6., 10., 14.], |dx| {
                start.offset(-dx, 9.)
            });
            for (dx, work, routes) in warm {
                assert_eq!(
                    routes,
                    [0, 0, 0, 1, 0],
                    "{display:?} {ids:?} {dx} work={work:?}"
                );
                assert_eq!(&work[3..6], &[0; 3], "stationary diagrams and tables");
                assert!(
                    work[7] < 125,
                    "only the moving component should rebuild vectors: {work:?}"
                );
            }
            let state = || State {
                gesture: Some(gesture()),
                cursor: Some(canvas.camera.screen(start.offset(-14., 9.), bounds)),
                ..Default::default()
            };
            let local = drag_pixels(&canvas, &state(), &mut renderer, bounds, true);
            let full = drag_pixels(&canvas, &state(), &mut renderer, bounds, false);
            let changed = local
                .as_chunks::<4>()
                .0
                .iter()
                .zip(full.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
                .count();
            assert!(
                changed < 900 * 620 / 1000,
                "{display:?} {ids:?} {changed} pixels"
            );
        }
    }
}

#[tokio::test]
async fn moving_linked_atoms_retains_the_complete_model_between_pointer_events() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let fixture = placed_figures();
    let mut cube = placed_cube_figure();
    for with_volume in [true, false] {
        if !with_volume {
            cube.models[0].volume = None;
        }
        let mut doc = fixture.clone();
        let at = World::new(1260., -470.);
        reshiki::editing::append_preserving_layout(&mut doc, &cube, at);
        let ids = doc.models.last().unwrap().linked_ids(&doc);
        let start = doc.atom(ids[0]).unwrap().position;
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.selected = &ids;
        canvas.camera = Camera {
            center: at,
            zoom: 1.,
        };
        let bounds = Rectangle::with_size(iced::Size::new(900., 620.));
        let gesture = || Gesture::Move {
            start,
            ids: ids.clone(),
            clicked: ids.clone(),
        };
        let warm = warm_drag_work(&canvas, &renderer, bounds, gesture, [12., 18., 24.], |dx| {
            start.offset(dx, 9.)
        });
        for (dx, work, routes) in warm {
            assert_eq!(
                routes,
                [0, 1, 0, 0, 0],
                "volume={with_volume}, dx={dx}, work={work:?}"
            );
            assert_eq!(&work[..6], &[0; 6]);
        }
        let state = State {
            gesture: Some(gesture()),
            cursor: Some(canvas.camera.screen(start.offset(24., 9.), bounds)),
            ..Default::default()
        };
        let retained = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
        let full = drag_pixels(&canvas, &state, &mut renderer, bounds, false);
        let changed = retained
            .as_chunks::<4>()
            .0
            .iter()
            .zip(full.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
            .count();
        assert!(
            changed < 900 * 620 / 1000,
            "volume={with_volume}, {changed} pixels changed"
        );
    }
}

#[tokio::test]
async fn busy_cube_drag_reuses_only_its_frame_until_contact() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let fixture = placed_figures();
    let (mut doc, probe) = setup(
        AuditKind::Cube,
        Mode::ModelView,
        &fixture,
        &fixture,
        &placed_cube_figure(),
        true,
        false,
    );
    assert_eq!(doc.models.len(), 2);
    let contact = reshiki::models3d::frame_origin(&doc, &doc.models[0]).unwrap();
    let id = probe.ids[0];
    let mut cube = doc.clone();
    cube.models.retain(|model| model.contains(id));
    let expected = reshiki::models3d::primitives(&cube);
    for cube_first in [false, true] {
        if cube_first {
            doc.models.reverse();
        }
        // The complete cube travels, including its ESP legend and both
        // captioned panels. Everything else stays in document paint order.
        let (rest, moving) = reshiki::scene::FigureTarget::ModelView(id)
            .layers(&doc, &Default::default())
            .unwrap();
        assert!(moving == expected);
        let mut whole = reshiki::scene::primitives(&doc);
        let start = whole
            .windows(moving.len())
            .position(|w| w == moving.as_slice())
            .unwrap();
        whole.drain(start..start + moving.len());
        assert!(rest == whole);

        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        let (lo, hi) = doc.bounds();
        canvas.camera = Camera {
            center: lo.lerp(hi, 0.5),
            zoom: 1.,
        };
        let warm = warm_drag_work(
            &canvas,
            &renderer,
            Rectangle::with_size(iced::Size::new(3600., 2500.)),
            || probe.edit_gesture(),
            [12., 18., 24.],
            |dx| probe.point.offset(dx, 9.),
        );
        for (dx, work, routes) in warm {
            assert_eq!(routes, [0, 1, 0, 0, 0], "cube_first={cube_first}, dx={dx}");
            assert_eq!(work, [0; 10], "cube_first={cube_first}, dx={dx}");
        }

        // A collision with the other frame restores the ordered painter.
        canvas.camera.center = contact;
        let bounds = Rectangle::with_size(iced::Size::new(640., 480.));
        let state = State {
            gesture: Some(probe.edit_gesture()),
            cursor: Some(canvas.camera.screen(contact, bounds)),
            ..Default::default()
        };
        DRAG_ROUTES.set([0; 5]);
        let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
        assert_eq!(DRAG_ROUTES.get(), [0, 0, 0, 0, 1]);
        assert!(actual == drag_pixels(&canvas, &state, &mut renderer, bounds, false));
    }
}

/// Run the real writers and both audits in one libtest process, even under
/// nextest. Both timed registrations are private to that process.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn drag_audits_share_a_process_with_mesh_publishers() {
    let cases = [
        "canvas::performance::drag_audit::busy_rigid_drags_reuse_scene_and_layouts",
        "canvas::performance::drag_audit::busy_dependent_edits_redraw_only_local_ink",
        "canvas::performance::drag_audit::figure_contacts_keep_unrelated_ink_cached",
        "app::cube::tests::a_placed_panel_reveals_its_legend_when_the_mesh_arrives",
        #[cfg(feature = "xtb")]
        "app::xtb::ts::orbital_diagram::tests::the_selected_orbital_follows_the_path_animation_and_fills_the_thumbnails",
    ];
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(cases)
        .args([
            "--exact",
            "--test-threads=4",
            "--format=pretty",
            "--color=never",
        ])
        .env("RESHIKI_TEST_PUBLISH_DURING_DRAG", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && cases
                .iter()
                .all(|name| stdout.contains(&format!("test {name} ... ok"))),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Compare the actual warm draw with the ink budget of the edited component.
/// The busy fixture also contains two MO and two energy-profile layouts.
#[tokio::test]
async fn busy_dependent_edits_redraw_only_local_ink() {
    use AuditKind::*;
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let fixture = placed_figures();
    let orbital = placed_orbital_diagram();
    let bounds = Rectangle::with_size(iced::Size::new(3600., 2500.));
    let mut failures = vec![];
    let mut publish_mesh = std::env::var_os("RESHIKI_TEST_PUBLISH_DURING_DRAG").is_some();
    for (kind, mode, max_vectors) in [
        (Arrow, Mode::ArrowEnd, 2),
        (Curly, Mode::ArrowControl, 2),
        (PenPath, Mode::PathNode, 1),
        (Group, Mode::Member, 1),
        (Ir, Mode::Member, 1),
        (Uv, Mode::Member, 1),
        (Correlation, Mode::Member, 1),
        (PairArrow, Mode::ArrowEnd, 5),
        (PairArrow, Mode::AnchorAtom, 5),
        (BondedLonePair, Mode::ArrowEnd, 7),
        (BondedLonePair, Mode::ArrowControl, 7),
        (MechanismLonePair, Mode::ArrowEnd, 10),
        (MechanismLonePair, Mode::ArrowControl, 10),
        (MechanismPiBond, Mode::ArrowEnd, 10),
        (MechanismPiBond, Mode::ArrowControl, 10),
        (BondedIntermolecular, Mode::AnchorAtom, 10),
        (BondedLeader, Mode::Caption, 7),
        (BondedReaction, Mode::ArrowEnd, 10),
        (Large, Mode::Atom, 46),
    ] {
        let (doc, probe) = setup(kind, mode, &fixture, &orbital, &fixture, true, false);
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = if mode == Mode::PathNode {
            Tool::EditPoints
        } else {
            Tool::Select
        };
        canvas.smart_guides = false;
        canvas.selected = &probe.ids;
        canvas.camera = Camera {
            center: probe.point,
            zoom: 1.,
        };
        let dy = if matches!(kind, Ir | Uv | Correlation) {
            1100.
        } else {
            9.
        };
        let steps = if mode == Mode::Member {
            [12., 18., 250.]
        } else {
            [12., 18., 24.]
        };
        let warm = warm_drag_work(
            &canvas,
            &renderer,
            bounds,
            || probe.edit_gesture(),
            steps,
            |dx| {
                publish_drag_mesh(
                    &mut publish_mesh,
                    matches!((kind, mode), (BondedLonePair, Mode::ArrowEnd)) && dx == 18.,
                );
                probe.point.offset(dx, dy)
            },
        );
        for (dx, work, routes) in warm {
            if routes[3] != 1 || work[0] != 1 || work[3..7] != [0; 4] || work[7] > max_vectors {
                failures.push((kind, mode, dx, work));
            }
        }
    }
    assert!(
        !publish_mesh,
        "the regression must publish on the bonded-arrow move"
    );
    assert!(failures.is_empty(), "warm edit work: {failures:?}");
}

/// Move one atom through the actual canvas compositor, keeping the same state
/// and renderer geometry for the entire sequence.
fn contact_work<const N: usize>(
    renderer: &mut Renderer,
    doc: &Document,
    id: u64,
    positions: [World; N],
) -> [([usize; 10], [usize; 5]); N] {
    let ids = [id];
    let start = doc.atom(id).unwrap().position;
    let bounds = Rectangle::with_size(iced::Size::new(1600., 1000.));
    let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.smart_guides = false;
    canvas.bond_drawing = canvas.bond_drawing.unconstrained(true);
    canvas.selected = &ids;
    canvas.camera = Camera {
        center: start,
        zoom: 1.,
    };
    let (samples, mut state) = in_one_canvas_generation(|| {
        let mut state = State {
            gesture: Some(Gesture::Move {
                start,
                ids: ids.to_vec(),
                clicked: ids.to_vec(),
            }),
            ..Default::default()
        };
        let samples = positions.map(|p| {
            let at = canvas.camera.screen(p, bounds);
            state.cursor = Some(at);
            take_work();
            DRAG_ROUTES.set([0; 5]);
            black_box(canvas.draw(
                &state,
                renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(at),
            ));
            (take_work(), DRAG_ROUTES.replace([0; 5]))
        });
        (samples, state)
    });
    let at = state.cursor.unwrap();
    let actual = drag_pixels(&canvas, &state, renderer, bounds, true);
    let full = drag_pixels(&canvas, &state, renderer, bounds, false);
    assert!(actual == full, "atom contact must match a full repaint");
    let Some(Edit::Move(moved, dx, dy)) = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        at,
    ) else {
        panic!("expected an atom move on release")
    };
    let mut committed = doc.clone();
    committed.translate(&moved, dx, dy);
    committed.take_out(&moved, World::new(dx, dy));
    canvas.doc = &committed;
    let actual = drag_pixels(&canvas, &state, renderer, bounds, true);
    let fresh = State {
        cursor: Some(at),
        ..Default::default()
    };
    let full = drag_pixels(&canvas, &fresh, renderer, bounds, false);
    assert!(actual == full, "released atom must match a fresh canvas");
    samples
}

#[tokio::test]
async fn figure_contact_of_an_isolated_atom_reuses_the_stationary_drawing() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut doc = placed_figures();
    let axis = doc
        .graphics
        .iter()
        .find(|g| doc.groups[0].members.contains(&g.id) && g.kind == GraphicKind::Line)
        .unwrap();
    let at = axis.origin.offset(axis.axis_x.x * 0.4, axis.axis_x.y * 0.4);
    let id = doc.add_atom("O", at.offset(0., 180.));
    let [clear, enter, warm, leave, reenter] = contact_work(
        &mut renderer,
        &doc,
        id,
        [
            at.offset(0., 150.),
            at,
            at.offset(4., 0.),
            at.offset(5., 150.),
            at.offset(7., 0.),
        ],
    );
    assert_eq!(
        (clear.1[1], leave.1[1]),
        (1, 1),
        "rigid translation in clear space"
    );
    assert_eq!(
        (enter.1[3], warm.1[3], reenter.1[3]),
        (1, 1, 1),
        "local repaint on the IR axis: {enter:?} {warm:?}"
    );
    assert!(warm.0[3..7] == [0; 4] && warm.0[7] < 125, "{warm:?}");
}

#[tokio::test]
async fn figure_contact_switches_reuse_both_stationary_layers() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut doc = placed_figures();
    let start = World::new(3500., -600.);
    let a = doc.add_atom("O", start);
    let b = doc.add_atom("C", start.offset(0., 30.));
    doc.add_bond(a, b, 1, "plain");
    for x in [40., 180.] {
        let mut group = Vec::new();
        for offset in [0., 35.] {
            let mut shape = rectangle(&doc, start.offset(x + offset, -5.), 35., 50.);
            shape.style.fill = Some(reshiki::palette::Color::Ink);
            group.push(shape.id);
            doc.graphics.push(shape);
        }
        doc.group_selection(&group).unwrap();
    }
    // The bond stays in the first group as its oxygen repeatedly enters and
    // leaves the second. Both stationary layers have been drawn after frame two.
    let moves = contact_work(
        &mut renderer,
        &doc,
        a,
        [60., 191., 65., 193., 67., 195.].map(|x| start.offset(x, 5.)),
    );
    for (work, routes) in moves.into_iter().skip(2) {
        assert!(
            routes[3] == 1 && work[0] <= 2 && work[3..7] == [0; 4] && work[7] <= 24,
            "warm contact switch rebuilt stationary ink: {work:?} {routes:?}"
        );
    }
}

#[tokio::test]
async fn figure_contacts_keep_unrelated_ink_cached() {
    use AuditKind::*;
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let fixture = placed_figures();
    let orbital = placed_orbital_diagram();
    let mut failures = Vec::new();
    let mut publish_mesh = std::env::var_os("RESHIKI_TEST_PUBLISH_DURING_DRAG").is_some();
    for (kind, mode) in [
        (Ir, Mode::Member),
        (Uv, Mode::Member),
        (Correlation, Mode::Member),
        (AtomByIr, Mode::Atom),
        (AtomAgainstIr, Mode::Atom),
    ] {
        let (doc, probe) = setup(kind, mode, &fixture, &orbital, &fixture, true, false);
        let missed = in_one_canvas_generation(|| {
            let mut missed = 0;
            audit_moves(
                &renderer,
                &doc,
                &probe,
                "figure contact",
                "busy",
                true,
                |work, route| {
                    publish_drag_mesh(&mut publish_mesh, matches!(kind, Ir));
                    if route[3] != 1 || work[3..7] != [0; 4] || work[7] > 125 {
                        missed += 1;
                    }
                },
            );
            missed
        });
        if missed > 0 {
            failures.push((kind, missed));
        }
    }
    assert!(
        failures.is_empty(),
        "warm moves rebuilding unrelated ink: {failures:?}"
    );
    assert!(
        !publish_mesh,
        "the regression must publish during a warm figure contact"
    );
}

/// Count candidate construction independently of the retained painter.
#[tokio::test]
async fn free_moves_skip_the_full_candidate_solver() {
    use AuditKind::*;
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let fixture = placed_figures();
    for kind in [Large, Arrow, PenPath] {
        let (doc, probe) = setup(kind, Mode::Whole, &fixture, &fixture, &fixture, true, false);
        let (candidates, copies, misses, first) = in_one_canvas_generation(|| {
            paper::MOVE_CANDIDATES.set(0);
            paper::TRANSLATION_COPIES.set(0);
            let mut misses = 0;
            let first = audit_moves(
                &renderer,
                &doc,
                &probe,
                "candidate",
                "busy",
                true,
                |work, route| {
                    if route[1] != 1 || work[..7] != [0; 7] {
                        misses += 1;
                    }
                },
            );
            (
                paper::MOVE_CANDIDATES.get(),
                paper::TRANSLATION_COPIES.get(),
                misses,
                first,
            )
        });
        assert_eq!(
            first[2], 0,
            "{kind:?} rebuilt the selection outline on its first move"
        );
        assert_eq!(misses, 0, "{kind:?} rebuilt a warm paint layer");
        assert_eq!(candidates, 0, "{kind:?} ran the full candidate solver");
        assert_eq!(
            copies, 1,
            "{kind:?} should share one working drawing across moves"
        );
    }
}

#[tokio::test]
async fn linked_mo_contact_reuses_the_retained_layout() {
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let fixture = placed_figures();
    let (mut doc, mut probe) = setup(
        AuditKind::LinkedMo,
        Mode::Whole,
        &fixture,
        &fixture,
        &fixture,
        false,
        false,
    );
    let graphic = &mut doc.graphics[0];
    graphic.axis_x = World::new(796., 0.);
    graphic.axis_y = World::new(0., 522.);
    let (lo, hi) = graphic.frame_box();
    probe.point = lo.lerp(hi, 0.5);
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.selected = &probe.ids;
    canvas.smart_guides = false;
    canvas.camera = Camera {
        center: probe.point,
        zoom: 1.,
    };
    let bounds = Rectangle::with_size(iced::Size::new(2200., 1450.));
    let [(_, _, clear), (_, contact, live)] = warm_drag_work(
        &canvas,
        &renderer,
        bounds,
        || probe.edit_gesture(),
        [12., 24., 90.],
        |dx| probe.point.offset(dx, 9.),
    );
    assert_eq!(clear[1], 1, "clear space uses the retained figure");
    assert_eq!(live[4], 1, "contact uses the ordered full scene");
    assert_eq!(contact[3], 0, "contact reuses the retained MO layout");
}

#[test]
fn full_plot_layouts_follow_their_inputs_across_overlap() {
    use reshiki::graphics::{energy_profile, mo_diagram};
    let measurements = in_one_canvas_generation(|| {
        let mut doc = placed_figures();
        let plots = reshiki::scene::PlotLayouts::default();
        let mi = doc.graphics.iter().position(|g| g.mo.is_some()).unwrap();
        let pi = doc
            .graphics
            .iter()
            .position(|g| g.energy_profile.is_some())
            .unwrap();
        let measure = |doc: &Document| {
            mo_diagram::LAYOUTS.set(0);
            energy_profile::LAYOUTS.set(0);
            let ink = plots.scene(doc);
            let layouts = (mo_diagram::LAYOUTS.get(), energy_profile::LAYOUTS.get());
            let actual = reshiki::scene::svg_of(doc, ink, None);
            let full = reshiki::scene::svg_of(doc, reshiki::scene::primitives(doc), None);
            (layouts, actual == full)
        };
        let mut states = vec![measure(&doc)];
        doc.graphics[mi].origin = doc.graphics[pi].origin;
        states.push(measure(&doc));
        doc.graphics[mi].mo.as_mut().unwrap().molecule = None;
        states.push(measure(&doc));
        doc.graphics[pi].axis_x.x *= 1.1;
        states.push(measure(&doc));
        doc.graphics[mi].mo.as_mut().unwrap().alpha_gap ^= true;
        states.push(measure(&doc));
        doc.drawing_style.line_width_pt *= 1.2;
        states.push(measure(&doc));
        let profile = doc.graphics[pi].id;
        let at = doc.graphics[pi].origin;
        let (table, _, _) = audit_table(&mut doc, at);
        let table = doc.graphics.iter_mut().find(|g| g.id == table).unwrap();
        table.table.as_mut().unwrap().cells[0].members.push(profile);
        states.push(measure(&doc));
        doc.canvas_theme = doc.canvas_theme.toggled();
        states.push(measure(&doc));
        states
    });
    let initial = measurements[0].0;
    assert!(initial.0 > 0 && initial.1 > 0);
    assert_eq!(
        measurements,
        [
            initial,
            (0, 0),
            (0, 0),
            (0, 1),
            (1, 0),
            initial,
            (0, 0),
            (0, initial.1)
        ]
        .map(|layouts| (layouts, true))
    );
}

#[test]
fn plot_layouts_refresh_after_a_font_is_registered() {
    use reshiki::graphics::{energy_profile, mo_diagram};
    let doc = placed_figures();
    let draw = |plots: &reshiki::scene::PlotLayouts| {
        mo_diagram::LAYOUTS.set(0);
        energy_profile::LAYOUTS.set(0);
        plots.scene(&doc);
        (mo_diagram::LAYOUTS.get(), energy_profile::LAYOUTS.get())
    };
    let (plots, cold, warm) = in_one_canvas_generation(|| {
        let plots = reshiki::scene::PlotLayouts::default();
        let cold = draw(&plots);
        let warm = draw(&plots);
        (plots, cold, warm)
    });
    assert!(cold.0 > 0 && cold.1 > 0);
    assert_eq!(warm, (0, 0));
    reshiki::style::add_font(
        include_bytes!("../../../tests/fixtures/font-export-103/cff-static-400.subset.otf")
            .to_vec(),
    )
    .unwrap();
    assert_eq!(draw(&plots), cold);
}

const SOURCE_AND_CELL_EDITS: &[(AuditKind, Mode)] = &[
    (AuditKind::LinkedMo, Mode::SourceAtom),
    (AuditKind::LinkedProfile, Mode::SourceAtom),
    (AuditKind::Table, Mode::Member),
];

#[tokio::test]
async fn linked_sources_and_cell_contents_keep_unrelated_ink_cached() {
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let fixture = placed_figures();
    let mut failures = Vec::new();
    for &(kind, mode) in SOURCE_AND_CELL_EDITS {
        for busy in [false, true] {
            if !busy && matches!(kind, AuditKind::Table) {
                continue;
            }
            let context = if busy { "busy" } else { "solo" };
            let (doc, probe) = setup(kind, mode, &fixture, &fixture, &fixture, busy, false);
            let (first, missed) = in_one_canvas_generation(|| {
                let mut missed = 0;
                let first = audit_moves(
                    &renderer,
                    &doc,
                    &probe,
                    "linked source or cell",
                    context,
                    true,
                    |work, route| {
                        if route[4] != 0 || work[3..6] != [0; 3] || work[7] > 100 {
                            missed += 1;
                        }
                    },
                );
                (first, missed)
            });
            if first[3..6] != [0; 3] || missed != 0 {
                failures.push((kind, mode, context, first, missed));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "source or cell rebuilt unrelated artwork: {failures:?}"
    );
}

#[tokio::test]
async fn linked_source_edit_plan_expires_and_skips_click_and_plain_atom_drags() {
    use iced::keyboard::{Event as KeyEvent, Location, Modifiers, key};

    let mut plain = Document::default();
    let plain_atoms = molecule(&mut plain, World::default(), false);
    let mut cache = cache::SceneCache::default();
    take_work();
    assert!(cache.edit_plan(&plain, plain_atoms[0]).is_none());
    assert!(!cache.retains_edit());
    assert_eq!(
        take_work()[0],
        0,
        "plain atom drag must not build a resting scene for EditPlan"
    );

    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let fixture = placed_figures();
    let (doc, probe) = setup(
        AuditKind::LinkedMo,
        Mode::SourceAtom,
        &fixture,
        &fixture,
        &fixture,
        true,
        false,
    );
    let (lo, hi) = doc.bounds();
    let bounds = Rectangle::with_size(iced::Size::new(3600., 2500.));
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.smart_guides = true;
    canvas.camera = Camera {
        center: lo.lerp(hi, 0.5),
        zoom: 1.,
    };
    canvas.selected = &probe.ids;
    let start = canvas.camera.screen(probe.point, bounds);
    let moved = start + Vector::new(14., 9.);

    let (click_work, first_work, first_routes, second_first_work) =
        in_one_canvas_generation(|| {
            let mut state = State::default();
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Unavailable,
            ));
            assert!(!state.scene.borrow().retains_edit());

            take_work();
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::CursorMoved { position: start },
                start,
            );
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::ButtonPressed(mouse::Button::Left),
                start,
            );
            assert!(matches!(&state.gesture, Some(Gesture::Move { ids, .. }) if ids == &probe.ids));
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(start),
            ));
            let click_work = take_work();
            assert!(!state.scene.borrow().retains_edit());
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::ButtonReleased(mouse::Button::Left),
                start,
            );
            assert!(state.gesture.is_none() && !state.scene.borrow().retains_edit());

            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::ButtonPressed(mouse::Button::Left),
                start,
            );
            take_work();
            DRAG_ROUTES.set([0; 5]);
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::CursorMoved { position: moved },
                moved,
            );
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(moved),
            ));
            let first_work = take_work();
            let first_routes = DRAG_ROUTES.replace([0; 5]);
            assert!(state.scene.borrow().retains_edit());

            let escape = key::Key::Named(key::Named::Escape);
            let cancel = iced::Event::Keyboard(KeyEvent::KeyPressed {
                key: escape.clone(),
                modified_key: escape,
                physical_key: key::Physical::Code(key::Code::Escape),
                location: Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat: false,
            });
            canvas.update(&mut state, &cancel, bounds, mouse::Cursor::Available(moved));
            assert!(state.gesture.is_none() && !state.scene.borrow().retains_edit());

            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::CursorMoved { position: start },
                start,
            );
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::ButtonPressed(mouse::Button::Left),
                start,
            );
            take_work();
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::CursorMoved { position: moved },
                moved,
            );
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(moved),
            ));
            let second_first_work = take_work();
            assert!(state.scene.borrow().retains_edit());

            let mut edited = doc.clone();
            edited.atom_mut(probe.ids[0]).unwrap().position.x += 5.;
            state.scene.borrow_mut().opacity(&edited);
            assert!(!state.scene.borrow().retains_edit());

            (click_work, first_work, first_routes, second_first_work)
        });
    assert_eq!(click_work[0], 0, "click must not rebuild the scene");
    assert_eq!(click_work[3..6], [0; 3], "click must not rebuild plots");
    assert_eq!(first_routes[3], 1, "first move must use the edit fragment");
    assert_eq!(
        first_work[3..6],
        [0; 3],
        "first move must reuse cached resting plots: {first_work:?}"
    );
    assert_eq!(
        second_first_work[3..6],
        [0; 3],
        "post-cancel drag must reuse cached resting plots: {second_first_work:?}"
    );
}

#[tokio::test]
#[ignore = "Isolated and contact cube drag pixel readback requires a wgpu adapter"]
async fn isolated_and_contact_cube_drags_match_full_wgpu() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("wgpu"),
    )
    .await
    .expect("headless wgpu renderer");
    let fixture = placed_figures();
    let cube = placed_cube_figure();
    let bounds = Rectangle::with_size(iced::Size::new(960., 420.));
    let assert_same_pixels = |actual: &[u8], full: &[u8], label: &str| {
        if actual == full {
            return;
        }
        if let Some(dir) = std::env::var_os("RESHIKI_PREVIEW_EVIDENCE") {
            for (tag, bytes) in [("split", actual), ("full", full)] {
                image::save_buffer(
                    std::path::Path::new(&dir).join(format!("{label}-{tag}.png")),
                    bytes,
                    bounds.width as u32,
                    bounds.height as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
        let width = bounds.width as usize;
        let height = bounds.height as usize;
        let mut diff = 0usize;
        let mut max_delta = 0u8;
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        for (i, (a, b)) in actual
            .as_chunks::<4>()
            .0
            .iter()
            .zip(full.as_chunks::<4>().0)
            .enumerate()
        {
            if a != b {
                diff += 1;
                let (x, y) = (i % width, i / width);
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                for (ca, cb) in a.iter().zip(b) {
                    max_delta = max_delta.max(ca.abs_diff(*cb));
                }
            }
        }
        panic!(
            "{label}: {diff} differing pixels (max_delta={max_delta}, box={min_x}/{min_y}-{max_x}/{max_y})"
        );
    };

    for contact in [false, true] {
        for zoom in [1., 1.25] {
            let shifts: &[f32] = if !contact && zoom == 1. {
                &[0., 0.25]
            } else {
                &[0.]
            };
            for &camera_shift in shifts {
                let (mut doc, probe) = setup(
                    AuditKind::Cube,
                    Mode::ModelView,
                    &fixture,
                    &fixture,
                    &cube,
                    false,
                    false,
                );
                if contact {
                    let mut under = rectangle(&doc, probe.point.offset(-40., -40.), 480., 80.);
                    under.style.fill = Some(reshiki::palette::Color::Custom([150, 180, 210]));
                    under.layer = -2;
                    doc.graphics.push(under);
                }
                let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
                canvas.tool = Tool::Select;
                canvas.smart_guides = false;
                canvas.bond_drawing = canvas.bond_drawing.unconstrained(true);
                canvas.camera = Camera {
                    center: probe.point.offset(85. + camera_shift, 0.),
                    zoom,
                };
                canvas.selected = &probe.ids;
                let mut state = State {
                    gesture: Some(probe.edit_gesture()),
                    ..Default::default()
                };
                let mode_name = if contact { "contact" } else { "isolated" };
                for (step, dx) in [16., 360., 28.].into_iter().enumerate() {
                    state.cursor = Some(canvas.camera.screen(probe.point.offset(dx, 8.), bounds));
                    DRAG_ROUTES.set([0; 5]);
                    models3d::TILE_RENDERS.set(0);
                    let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
                    let routes = DRAG_ROUTES.get();
                    if contact {
                        assert_eq!(
                            routes,
                            [0, 0, 0, 0, 1],
                            "{mode_name} cube zoom={zoom} shift={camera_shift} dx={dx}"
                        );
                    } else {
                        assert_eq!(
                            routes,
                            [0, 1, 0, 0, 0],
                            "{mode_name} cube zoom={zoom} shift={camera_shift} dx={dx}"
                        );
                        if step > 0 {
                            assert_eq!(
                                models3d::TILE_RENDERS.get(),
                                0,
                                "warm isolated cube move must reuse cached tiles (zoom={zoom} shift={camera_shift} dx={dx})"
                            );
                        }
                    }
                    let full = drag_pixels(&canvas, &state, &mut renderer, bounds, false);
                    assert_same_pixels(
                        &actual,
                        &full,
                        &format!("cube-{mode_name}-z{zoom}-s{camera_shift}-dx{dx}"),
                    );
                }
                let at = state.cursor.unwrap();
                let Some(Edit::MoveModelView(id, delta)) = figure_event(
                    &canvas,
                    &mut state,
                    bounds,
                    mouse::Event::ButtonReleased(mouse::Button::Left),
                    at,
                ) else {
                    panic!("expected MoveModelView edit on release");
                };
                let mut committed = doc.clone();
                reshiki::models3d::translate(&mut committed, &[id], delta);
                canvas.doc = &committed;
                let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
                let fresh = State {
                    cursor: Some(at),
                    ..Default::default()
                };
                let full = drag_pixels(&canvas, &fresh, &mut renderer, bounds, true);
                assert_same_pixels(
                    &actual,
                    &full,
                    &format!("cube-{mode_name}-z{zoom}-s{camera_shift}-release"),
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "Stationary straddling translucent shape drag pixel readback requires a wgpu adapter"]
async fn stationary_straddling_translucent_shapes_match_full_wgpu() {
    use reshiki::models3d::surface::draw::demo_on_this_thread;

    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("wgpu"),
    )
    .await
    .expect("headless wgpu renderer");
    let fixture = placed_figures();
    let cube = placed_cube_figure();
    let bounds = Rectangle::with_size(iced::Size::new(960., 420.));
    let assert_same_pixels = |actual: &[u8], full: &[u8], label: &str| {
        if actual == full {
            return;
        }
        let width = bounds.width as usize;
        let height = bounds.height as usize;
        let mut diff = 0usize;
        let mut max_delta = 0u8;
        let mut min_x = width;
        let mut max_x = 0usize;
        let mut min_y = height;
        let mut max_y = 0usize;
        for (i, (a, b)) in actual
            .as_chunks::<4>()
            .0
            .iter()
            .zip(full.as_chunks::<4>().0)
            .enumerate()
        {
            if a != b {
                diff += 1;
                let (x, y) = (i % width, i / width);
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                for (ca, cb) in a.iter().zip(b) {
                    max_delta = max_delta.max(ca.abs_diff(*cb));
                }
            }
        }
        panic!(
            "{label}: {diff} differing pixels (max_delta={max_delta}, box={min_x}/{min_y}-{max_x}/{max_y})"
        );
    };
    let add_straddling = |doc: &mut Document, anchor: World| {
        for (offset, layer, color) in [(300., -2, [0, 100, 180]), (325., 2, [200, 90, 0])] {
            let mut g = rectangle(doc, anchor.offset(offset, -70.), 80., 140.);
            g.style.fill = Some(reshiki::palette::Color::Custom(color));
            g.style.effects.opacity = Some(0.55);
            g.layer = layer;
            doc.graphics.push(g);
        }
    };

    // 1. Prior near probe: Cube ModelView with stationary straddling translucent
    // rectangles must keep FigurePlan fast path via band split and match full redraw.
    for zoom in [1., 1.25] {
        let shifts: &[f32] = if zoom == 1. { &[0., 0.25, 0.5] } else { &[0.] };
        for &camera_shift in shifts {
            let (mut doc, probe) = setup(
                AuditKind::Cube,
                Mode::ModelView,
                &fixture,
                &fixture,
                &cube,
                false,
                false,
            );
            add_straddling(&mut doc, probe.point);
            let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
            canvas.tool = Tool::Select;
            canvas.smart_guides = false;
            canvas.bond_drawing = canvas.bond_drawing.unconstrained(true);
            canvas.camera = Camera {
                center: probe.point.offset(85. + camera_shift, 0.),
                zoom,
            };
            canvas.selected = &probe.ids;
            let mut state = State {
                gesture: Some(probe.edit_gesture()),
                ..Default::default()
            };
            for (dx, contact, warm) in [
                (16., false, false),
                (28., false, true),
                (360., true, false),
                (20., false, true),
            ] {
                state.cursor = Some(canvas.camera.screen(probe.point.offset(dx, 8.), bounds));
                DRAG_ROUTES.set([0; 5]);
                models3d::TILE_RENDERS.set(0);
                let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
                let routes = DRAG_ROUTES.get();
                let expected_route = if contact {
                    [0, 0, 0, 0, 1]
                } else {
                    [0, 1, 0, 0, 0]
                };
                assert_eq!(
                    routes, expected_route,
                    "near cube zoom={zoom} shift={camera_shift} dx={dx}"
                );
                if warm {
                    assert_eq!(
                        models3d::TILE_RENDERS.get(),
                        0,
                        "warm near cube move must reuse cached tiles (zoom={zoom} shift={camera_shift} dx={dx})"
                    );
                }
                let full = drag_pixels(&canvas, &state, &mut renderer, bounds, false);
                assert_same_pixels(
                    &actual,
                    &full,
                    &format!("near-cube-z{zoom}-s{camera_shift}-dx{dx}"),
                );
            }
            let at = state.cursor.unwrap();
            let Some(Edit::MoveModelView(id, delta)) = figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::ButtonReleased(mouse::Button::Left),
                at,
            ) else {
                panic!("expected MoveModelView edit on release");
            };
            let mut committed = doc.clone();
            reshiki::models3d::translate(&mut committed, &[id], delta);
            canvas.doc = &committed;
            let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
            let fresh = State {
                cursor: Some(at),
                ..Default::default()
            };
            let full = drag_pixels(&canvas, &fresh, &mut renderer, bounds, true);
            assert_same_pixels(
                &actual,
                &full,
                &format!("near-cube-z{zoom}-s{camera_shift}-release"),
            );
        }
    }

    // 2. Artwork FigurePlan (MO diagram with raster orbital surfaces) with stationary
    // straddling translucent rectangles keeps FigurePlan fast path via band split.
    {
        let (mut doc, probe) = setup(
            AuditKind::Mo,
            Mode::Whole,
            &fixture,
            &fixture,
            &cube,
            false,
            false,
        );
        add_straddling(&mut doc, probe.point);
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.smart_guides = false;
        canvas.camera = Camera {
            center: probe.point.offset(140., 0.),
            zoom: 1.,
        };
        canvas.selected = &probe.ids;
        let mut state = State {
            gesture: Some(probe.edit_gesture()),
            ..Default::default()
        };
        let rect_lo = canvas.camera.screen(probe.point.offset(296., -74.), bounds);
        let rect_hi = canvas.camera.screen(probe.point.offset(409., 74.), bounds);
        let x0 = (rect_lo.x.floor().max(0.) as usize).min(bounds.width as usize);
        let x1 = (rect_hi.x.ceil().max(0.) as usize).min(bounds.width as usize);
        let y0 = (rect_lo.y.floor().max(0.) as usize).min(bounds.height as usize);
        let y1 = (rect_hi.y.ceil().max(0.) as usize).min(bounds.height as usize);
        for (step, dx) in [16., 28.].into_iter().enumerate() {
            state.cursor = Some(canvas.camera.screen(probe.point.offset(dx, 8.), bounds));
            DRAG_ROUTES.set([0; 5]);
            models3d::TILE_RENDERS.set(0);
            let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
            assert_eq!(DRAG_ROUTES.get(), [0, 1, 0, 0, 0], "near MO dx={dx}");
            if step > 0 {
                assert_eq!(models3d::TILE_RENDERS.get(), 0, "warm near MO tiles");
            }
            let full = drag_pixels(&canvas, &state, &mut renderer, bounds, false);
            let width = bounds.width as usize;
            let mut rect_diffs = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let off = (y * width + x) * 4;
                    if actual[off..off + 4] != full[off..off + 4] {
                        rect_diffs += 1;
                    }
                }
            }
            assert_eq!(
                rect_diffs, 0,
                "stationary straddling rectangles differed during MO drag at dx={dx}"
            );
            let changed = actual
                .as_chunks::<4>()
                .0
                .iter()
                .zip(full.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
                .count();
            assert!(changed < 400, "near MO dx={dx}: {changed} changed pixels");
        }
    }

    // 3. Rigid non-figure 3D orbital model with stationary straddling translucent
    // rectangles falls back cleanly to full ordered painter with zero pixel diff.
    {
        struct DemoReset;
        impl Drop for DemoReset {
            fn drop(&mut self) {
                let _ = demo_on_this_thread(None);
            }
        }
        demo_on_this_thread(Some("pi,look=shaded,opacity=50")).unwrap();
        let _reset = DemoReset;
        let mut doc = acene(1);
        let ids = doc.all_ids();
        doc.translate(&ids, -76.34, 0.);
        let (_, hi) = doc.bounds();
        let anchor = doc.atoms[2].position;
        // Place the straddling rectangles 120 world units clear of the 3D model.
        add_straddling(&mut doc, World::new(hi.x - 180., 0.));
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.camera = Camera {
            center: World::new(hi.x + 40., 0.),
            zoom: 1.25,
        };
        canvas.selected = &ids;
        canvas.tool = Tool::Select;
        canvas.smart_guides = false;
        let origin = canvas.camera.screen(anchor, bounds);
        let mut state = State {
            gesture: Some(Gesture::Move {
                start: canvas.camera.world(origin, bounds),
                ids: ids.clone(),
                clicked: ids.clone(),
            }),
            ..Default::default()
        };
        for dx in [12.5, 24.] {
            state.cursor = Some(origin + Vector::new(dx, 0.));
            DRAG_ROUTES.set([0; 5]);
            let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
            assert_eq!(
                DRAG_ROUTES.get(),
                [0, 0, 0, 0, 1],
                "rigid non-figure model with straddling stationary rectangles must fall back (dx={dx})"
            );
            let full = drag_pixels(&canvas, &state, &mut renderer, bounds, false);
            assert_same_pixels(&actual, &full, &format!("near-orbital-dx{dx}"));
        }
    }
}

#[tokio::test]
#[ignore = "Scientific and clipped-cell pixel readback requires a wgpu adapter"]
async fn linked_sources_and_cell_contents_match_full_wgpu() {
    for busy in [false, true] {
        check_edit_pixels(
            "wgpu",
            busy,
            SOURCE_AND_CELL_EDITS
                .iter()
                .copied()
                .chain([(AuditKind::TableAgainstInk, Mode::Member)]),
        )
        .await;
    }
    for busy in [false, true] {
        check_edit_pixels(
            "wgpu",
            busy,
            [(AuditKind::Cube, Mode::ModelView)].into_iter(),
        )
        .await;
    }
}

const BONDED_EDITS: &[(AuditKind, Mode)] = &[
    (AuditKind::BondedLonePair, Mode::ArrowEnd),
    (AuditKind::BondedLonePair, Mode::ArrowControl),
    (AuditKind::MechanismLonePair, Mode::ArrowEnd),
    (AuditKind::MechanismLonePair, Mode::ArrowControl),
    (AuditKind::MechanismPiBond, Mode::ArrowEnd),
    (AuditKind::MechanismPiBond, Mode::ArrowControl),
    (AuditKind::BondedIntermolecular, Mode::AnchorAtom),
    (AuditKind::BondedLeader, Mode::Caption),
    (AuditKind::BondedReaction, Mode::ArrowEnd),
];

/// Exercise the same layer compositor at contact, back in clear space, and
/// after release. The anchored cases also check the committed geometry.
#[tokio::test]
async fn dependent_edit_paint_matches_full_preview_and_release() {
    use AuditKind::*;
    let cases = [
        (Arrow, Mode::ArrowEnd),
        (Curly, Mode::ArrowControl),
        (PairArrow, Mode::AnchorAtom),
        (Leader, Mode::AnchorAtom),
        (PenPath, Mode::PathNode),
        (Group, Mode::Member),
        (Ir, Mode::Member),
        (Uv, Mode::Member),
        (Correlation, Mode::Member),
        (AtomByIr, Mode::Atom),
        (AtomAgainstIr, Mode::Atom),
        (Large, Mode::Atom),
    ];
    check_edit_pixels(
        "tiny-skia",
        false,
        cases
            .iter()
            .chain(BONDED_EDITS)
            .chain(SOURCE_AND_CELL_EDITS)
            .copied(),
    )
    .await;
    check_edit_pixels(
        "tiny-skia",
        true,
        SOURCE_AND_CELL_EDITS
            .iter()
            .copied()
            .chain([(TableAgainstInk, Mode::Member)]),
    )
    .await;
}

#[tokio::test]
#[ignore = "Bonded drag pixel readback requires a wgpu adapter"]
async fn bonded_edit_wgpu_pixels_match_full_preview_and_release() {
    check_edit_pixels("wgpu", false, BONDED_EDITS.iter().copied()).await;
}

#[tokio::test]
#[ignore = "Figure contact pixel readback requires a wgpu adapter"]
async fn figure_contacts_match_full_wgpu() {
    use AuditKind::*;
    check_edit_pixels(
        "wgpu",
        false,
        [
            (Ir, Mode::Member),
            (Uv, Mode::Member),
            (Correlation, Mode::Member),
            (AtomByIr, Mode::Atom),
            (AtomAgainstIr, Mode::Atom),
        ]
        .into_iter(),
    )
    .await;
}

async fn check_edit_pixels(
    backend: &str,
    busy: bool,
    cases: impl Iterator<Item = (AuditKind, Mode)>,
) {
    use AuditKind::*;
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some(backend),
    )
    .await
    .expect("headless renderer");
    let fixture = placed_figures();
    let orbital = placed_orbital_diagram();
    let bounds = Rectangle::with_size(iced::Size::new(960., 420.));
    let cube = std::cell::OnceCell::new();
    for (kind, mode) in cases {
        let model = if matches!(kind, Cube) {
            cube.get_or_init(placed_cube_figure)
        } else {
            &fixture
        };
        let (mut doc, probe) = setup(kind, mode, &fixture, &orbital, model, busy, false);
        if matches!(kind, MechanismLonePair | MechanismPiBond) {
            assert!(
                paper::EditPlan::new(&doc, probe.ids[0]).is_none(),
                "whole scheme"
            );
        }
        if matches!(kind, Arrow) {
            let label = caption(&mut doc, probe.point.offset(-110., -25.), "heat");
            doc.arrow_labels.push(reshiki::arrow_labels::ArrowLabel {
                arrow: probe.ids[0],
                annotation: label,
                side: reshiki::arrow_labels::Side::Above,
                gap: None,
            });
            let old = doc.clone();
            reshiki::arrow_labels::reconcile(&mut doc, &old);
        }
        if matches!(kind, PenPath) {
            doc.graphics[0].path[1] = reshiki::graphics::PathCommand::Cubic(
                World::new(0.1, 0.7),
                World::new(0.6, -0.1),
                World::new(1., 0.4),
            );
        }
        if matches!(kind, Cube) {
            // Keep the cube in contact at both ends of the drag so this
            // exercises the full painter and its plot-layout cache.
            let mut under = rectangle(&doc, probe.point.offset(-40., -40.), 480., 80.);
            under.style.fill = Some(reshiki::palette::Color::Custom([150, 180, 210]));
            under.layer = -2;
            doc.graphics.push(under);
        }
        // Two stationary translucent shapes straddle the edited ink in paint order.
        for (offset, layer, color) in [(300., -2, [0, 100, 180]), (325., 2, [200, 90, 0])] {
            let mut g = rectangle(&doc, probe.point.offset(offset, -70.), 80., 140.);
            g.style.fill = Some(reshiki::palette::Color::Custom(color));
            g.style.effects.opacity = Some(0.55);
            g.layer = layer;
            doc.graphics.push(g);
        }
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = if mode == Mode::PathNode {
            Tool::EditPoints
        } else {
            Tool::Select
        };
        canvas.smart_guides = false;
        canvas.bond_drawing = canvas.bond_drawing.unconstrained(true);
        canvas.camera = Camera {
            center: probe.point.offset(85., 0.),
            zoom: 1.,
        };
        canvas.selected = &probe.ids;
        let mut state = State {
            gesture: Some(probe.edit_gesture()),
            ..Default::default()
        };
        for dx in [16., 360., 28.] {
            state.cursor = Some(canvas.camera.screen(probe.point.offset(dx, 8.), bounds));
            DRAG_ROUTES.set([0; 5]);
            let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
            let routes = DRAG_ROUTES.get();
            if matches!(kind, Cube) {
                assert_eq!(routes[4], 1, "cube in contact at {dx}");
            } else if matches!(kind, Arrow | BondedReaction) {
                assert_eq!(
                    routes[if dx == 360. { 4 } else { 3 }],
                    1,
                    "{kind:?} at {dx}"
                );
            } else if matches!(kind, MechanismLonePair | MechanismPiBond) && dx != 360. {
                assert_eq!(routes[3], 1, "{kind:?} {mode:?} at {dx}");
            }
            let full = drag_pixels(&canvas, &state, &mut renderer, bounds, false);
            if actual != full {
                if let Some(dir) = std::env::var_os("RESHIKI_PREVIEW_EVIDENCE") {
                    for (label, bytes) in [("split", &actual), ("full", &full)] {
                        image::save_buffer(
                            std::path::Path::new(&dir)
                                .join(format!("{kind:?}-{mode:?}-{dx}-{label}.png")),
                            bytes,
                            bounds.width as u32,
                            bounds.height as u32,
                            image::ColorType::Rgba8,
                        )
                        .unwrap();
                    }
                }
                panic!("{kind:?} {mode:?} at {dx}, busy={busy}");
            }
            if busy && matches!(kind, Table | TableAgainstInk) {
                // Tiny-skia can paint identical pixels on either route, so assert the overlap guard used for GPU compositing.
                let route = if matches!(kind, TableAgainstInk) {
                    4
                } else {
                    3
                };
                assert_eq!(routes[route], 1, "{kind:?} paint route at {dx}: {routes:?}");
            }
        }
        let at = state.cursor.unwrap();
        let edit = figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::ButtonReleased(mouse::Button::Left),
            at,
        )
        .unwrap();
        let mut committed = doc.clone();
        match edit {
            Edit::ArrowHandle(id, index, at) => {
                reshiki::arrow_anchors::edit_handle(&mut committed, id, index, at)
            }
            Edit::PathPoint {
                id,
                index,
                point,
                free: false,
            } => {
                committed
                    .graphics
                    .iter_mut()
                    .find(|g| g.id == id)
                    .unwrap()
                    .move_path_point(index, point)
                    .unwrap();
            }
            Edit::MoveModelView(id, delta) => {
                reshiki::models3d::translate(&mut committed, &[id], delta)
            }
            Edit::Move(ids, dx, dy) => {
                committed.translate(&ids, dx, dy);
                committed.take_out(&ids, World::new(dx, dy));
            }
            other => panic!("unexpected release: {other:?}"),
        }
        reshiki::arrow_anchors::reconcile(&mut committed);
        reshiki::arrow_labels::reconcile(&mut committed, &doc);
        if matches!(kind, Leader | BondedLeader) {
            assert_ne!(
                doc.graphics[0].line_ends(),
                committed.graphics[0].line_ends()
            );
        }
        if matches!(kind, Arrow) {
            assert_ne!(
                doc.annotations[0].position,
                committed.annotations[0].position
            );
        }
        if matches!(kind, PairArrow) {
            assert_ne!(doc.arrows[0].end, committed.arrows[0].end);
            assert_ne!(doc.arrows[0].cubic, committed.arrows[0].cubic);
        }
        if matches!(kind, BondedIntermolecular) {
            let (before, after) = (&doc.arrows[0], &committed.arrows[0]);
            assert_ne!(before.start, after.start);
            assert_eq!(
                before.end_anchor.as_ref().unwrap().target,
                after.end_anchor.as_ref().unwrap().target
            );
        }
        if matches!(kind, BondedReaction) {
            assert_ne!(doc.arrows[0].end, committed.arrows[0].end);
            assert_eq!(doc.reactions, committed.reactions);
        }
        canvas.doc = &committed;
        let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
        let fresh = State {
            cursor: Some(at),
            ..Default::default()
        };
        // Release uses the resting painter. A fresh widget rebuilds that whole
        // scene and its geometry, including the same selection layers.
        let full = drag_pixels(&canvas, &fresh, &mut renderer, bounds, true);
        assert!(actual == full, "{kind:?} {mode:?} after release");
        if renderer.name() == "tiny-skia" {
            let full = drag_pixels(&canvas, &fresh, &mut renderer, bounds, false);
            assert!(
                actual == full,
                "{kind:?} against the full preview after release"
            );
        }
    }
}

/// Cross two translucent graphics that straddle the moving one in paint
/// order. Check entry into contact, exit, and the first draw after release.
#[tokio::test]
async fn rigid_drag_preserves_paint_order_through_contact_and_release() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mut doc = Document::default();
    for (x, layer, color) in [
        (0., -1, [220, 32, 60]),
        (-135., 0, [40, 90, 220]),
        (25., 1, [20, 160, 45]),
    ] {
        let mut shape = rectangle(&doc, World::new(x, 0.), 65., 80.);
        shape.layer = layer;
        shape.style.fill = Some(reshiki::palette::Color::Custom(color));
        shape.style.effects.opacity = Some(0.6);
        doc.graphics.push(shape);
    }
    let ids = [doc.graphics[1].id];
    let from = doc.graphics[1].origin.offset(25., 0.);
    let bounds = Rectangle::with_size(iced::Size::new(720., 400.));
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.camera = Camera {
        center: World::default(),
        zoom: 1.,
    };
    canvas.selected = &ids;
    canvas.tool = Tool::Select;
    canvas.smart_guides = false;
    let mut state = State {
        gesture: Some(Gesture::Move {
            start: from,
            ids: ids.to_vec(),
            clicked: ids.to_vec(),
        }),
        ..Default::default()
    };
    for (dx, overlap) in [(16., false), (140., true), (280., false)] {
        let at = canvas.camera.screen(from.offset(dx, 0.), bounds);
        state.cursor = Some(at);
        let reference = State {
            gesture: Some(Gesture::Move {
                start: from,
                ids: ids.to_vec(),
                clicked: ids.to_vec(),
            }),
            cursor: Some(at),
            ..Default::default()
        };
        DRAG_ROUTES.set([0; 5]);
        let retained = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
        let routes = DRAG_ROUTES.get();
        assert_eq!(
            routes[if overlap { 4 } else { 1 }],
            1,
            "dx={dx}: {routes:?}"
        );
        let full = drag_pixels(&canvas, &reference, &mut renderer, bounds, false);
        assert!(retained == full, "paint order at dx={dx}");
    }
    let at = state.cursor.unwrap();
    let edit = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        at,
    );
    let Some(Edit::Move(moved, dx, dy)) = edit else {
        panic!("expected translation")
    };
    assert!(!state.scene.borrow().retains_figure());
    let mut committed = doc.clone();
    committed.translate(&moved, dx, dy);
    canvas.doc = &committed;
    let actual = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
    let fresh = State {
        cursor: state.cursor,
        ..Default::default()
    };
    let full = drag_pixels(&canvas, &fresh, &mut renderer, bounds, false);
    assert!(
        actual == full,
        "committed paint after releasing the gesture"
    );

    // Starting under the foreground can already affect the cached paint.
    // A move into clear space must rebuild this gesture as well.
    let mut touching = doc.clone();
    touching.translate(&ids, 140., 0.);
    canvas.doc = &touching;
    let start = from.offset(140., 0.);
    let at = canvas.camera.screen(start.offset(140., 0.), bounds);
    let overlap = State {
        cursor: Some(at),
        gesture: Some(Gesture::Move {
            start,
            ids: ids.to_vec(),
            clicked: ids.to_vec(),
        }),
        ..Default::default()
    };
    DRAG_ROUTES.set([0; 5]);
    let actual = drag_pixels(&canvas, &overlap, &mut renderer, bounds, true);
    assert_eq!(DRAG_ROUTES.get()[4], 1);
    assert!(actual == drag_pixels(&canvas, &overlap, &mut renderer, bounds, false));
}

/// Check the same fixtures as the timings with actual pixel readback. Interleave
/// a full draw with the retained draw so a cold cache cannot hide a missing tile.
#[tokio::test]
#[ignore = "Drag cache pixels and work counts require a headless renderer"]
async fn drag_cache_pixels_and_work() {
    use AuditKind::{LinkedMo, MoleculeAndMo, Profile, Small, Table};
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    let fixture = placed_figures();
    let bounds = Rectangle::with_size(iced::Size::new(2200., 1450.));
    let mut differing = Vec::new();
    for (kind, mode, busy, no_model) in [
        (Profile, Mode::Whole, false, false),
        (LinkedMo, Mode::Whole, false, false),
        (MoleculeAndMo, Mode::Whole, true, false),
        (Table, Mode::Whole, true, false),
        (Small, Mode::Whole, true, false),
        (Small, Mode::Atom, true, false),
        (Small, Mode::Atom, true, true),
    ] {
        let (doc, probe) = setup(kind, mode, &fixture, &fixture, &fixture, busy, no_model);
        models3d::begin(&Document::default());
        models3d::end();
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.smart_guides = false;
        canvas.camera = Camera {
            center: if busy {
                World::new(500., 50.)
            } else {
                probe.point
            },
            zoom: 1.,
        };
        canvas.selected = &probe.ids;
        let mut retained = State::default();
        let mut reference = State::default();
        let mut cold = State::default();
        for (index, dx) in [16., 24., 32.5, 48.].into_iter().enumerate() {
            for state in [&mut retained, &mut reference, &mut cold] {
                state.gesture = Some(Gesture::Move {
                    start: probe.point,
                    ids: probe.ids.clone(),
                    clicked: probe.ids.clone(),
                });
                state.cursor = Some(canvas.camera.screen(probe.point.offset(dx, 8.), bounds));
            }
            take_work();
            let actual = drag_pixels(&canvas, &retained, &mut renderer, bounds, true);
            let work = take_work();
            if index == 0 {
                assert!(work[6] > 0, "{kind:?}: expected visible raster tiles");
            } else if index >= 2 {
                if mode == Mode::Atom {
                    assert_eq!(&work[..7], &[1, 1, 0, 0, 0, 0, 0], "{kind:?} local edit");
                } else {
                    assert_eq!(&work[..8], &[0; 8], "{kind:?} rigid move");
                }
            }
            if !busy && renderer.name() == "tiny-skia" {
                // Software readback compares RGBA without GPU atlas sampling.
                // This is the same translated plot with every tile rendered anew,
                // as before a thumbnail-only drawing could keep its paper cache.
                models3d::begin(&Document::default());
                models3d::end();
                models3d::TILE_RENDERS.set(0);
                let fresh = drag_pixels(&canvas, &cold, &mut renderer, bounds, true);
                assert!(models3d::TILE_RENDERS.get() > 0);
                assert!(
                    actual == fresh,
                    "{kind:?} warm tiles differ from fresh tiles at {dx}"
                );
            }
            let full = drag_pixels(&canvas, &reference, &mut renderer, bounds, false);
            if busy && !matches!(kind, MoleculeAndMo | Table) {
                let changed = actual
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(full.as_chunks::<4>().0)
                    .filter(|(a, b)| a != b)
                    .count();
                if changed != 0 {
                    let name = format!("{kind:?}-{mode:?}-{no_model}-{dx}");
                    if let Some(dir) = std::env::var_os("RESHIKI_PREVIEW_EVIDENCE") {
                        for (label, rgba) in [("retained", actual), ("full", full)] {
                            image::RgbaImage::from_raw(
                                bounds.width as u32,
                                bounds.height as u32,
                                rgba,
                            )
                            .unwrap()
                            .save(std::path::Path::new(&dir).join(format!("{name}-{label}.png")))
                            .unwrap();
                        }
                    }
                    differing.push((name, changed));
                }
            } else {
                // Original figure drag geometry is tessellated at its resting position.
                // Compare to a fresh full scene with the existing figure-drag tolerance.
                let changed = actual
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(full.as_chunks::<4>().0)
                    .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
                    .count();
                let error: usize = actual
                    .iter()
                    .zip(&full)
                    .map(|(a, b)| usize::from(a.abs_diff(*b)))
                    .sum();
                assert!(
                    changed < 400 && error as f64 / (actual.len() as f64) < 0.1,
                    "{kind:?} at {dx}: {changed} changed pixels, total error {error}"
                );
            }
        }
    }
    // Drag the independent model frame onto the 2D fragment in the busy drawing.
    // The frame offset changes and its ink crosses the chain. Use the full scene.
    let (doc, probe) = setup(
        Small,
        Mode::Whole,
        &fixture,
        &fixture,
        &fixture,
        true,
        false,
    );
    let model = &doc.models[0];
    let start = reshiki::models3d::frame_origin(&doc, model).unwrap();
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.smart_guides = false;
    canvas.camera = Camera {
        center: probe.point,
        zoom: 1.,
    };
    let state = || State {
        gesture: Some(Gesture::MoveModelView {
            id: model.linked_atoms[0],
            start,
        }),
        cursor: Some(canvas.camera.screen(probe.point, bounds)),
        ..Default::default()
    };
    DRAG_ROUTES.set([0; 5]);
    let overlap = drag_pixels(&canvas, &state(), &mut renderer, bounds, true);
    assert_eq!(
        DRAG_ROUTES.get(),
        [0, 0, 0, 0, 1],
        "model crosses the fragment"
    );
    let full = drag_pixels(&canvas, &state(), &mut renderer, bounds, false);
    assert!(overlap == full, "model frame crossing the fragment");
    assert!(
        differing.is_empty(),
        "pixels differing from full preview: {differing:?}"
    );
}

#[tokio::test]
#[ignore = "Opt-in release measurement of real canvas pointer drags"]
async fn manual_drag_audit() {
    use AuditKind::*;
    use Mode::*;
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("DRAG_RENDERER,{}", renderer.name());
    println!(
        "DRAG_COLUMNS,workload,context,step,ms,scene,fragment_layout,selection_layout,mo_layout,profile_layout,table_layout,tile,vector,legend,cube,whole_document,figure_plan,rigid_model,fragment,live"
    );
    let fixture = placed_figures();
    let orbital = placed_orbital_diagram();
    let cube = placed_cube_figure();
    let cases: &[(AuditKind, &[Mode])] = &[
        (Small, &[Whole, Atom, AtomSubset]),
        (Large, &[Whole, Atom, AtomSubset]),
        (Arrow, &[Whole, ArrowEnd]),
        (Curly, &[Whole, ArrowEnd, ArrowControl]),
        (PairArrow, &[Whole, ArrowEnd, AnchorAtom]),
        (BondedLonePair, &[ArrowEnd, ArrowControl]),
        (MechanismLonePair, &[ArrowEnd, ArrowControl]),
        (MechanismPiBond, &[ArrowEnd, ArrowControl]),
        (BondedIntermolecular, &[AnchorAtom]),
        (BondedLeader, &[Caption]),
        (BondedReaction, &[ArrowEnd]),
        (Text, &[Whole]),
        (Multi, &[Whole]),
        (Shape, &[Whole]),
        (PenPath, &[Whole, PathNode]),
        (Panel, &[Whole]),
        (Leader, &[Whole]),
        (Icon, &[Whole]),
        (PathAnimation, &[Whole]),
        (Group, &[Whole, Member]),
        (Table, &[Whole, Member]),
        (Tlc, &[Whole]),
        (Glassware, &[Whole]),
        (Image, &[Whole]),
        (Ir, &[Whole, Member]),
        (Uv, &[Whole, Member]),
        (Mo, &[Whole]),
        (LinkedMo, &[Whole, SourceAtom]),
        (Profile, &[Whole]),
        (LinkedProfile, &[Whole, SourceAtom]),
        (Correlation, &[Whole, Member]),
        (BallStick, &[ModelView, ModelMolecule, Atom]),
        (Cube, &[ModelView, ModelMolecule, Atom]),
        (MoleculeAndMo, &[Whole]),
        (AtomByIr, &[Atom]),
        (AtomAgainstIr, &[Atom]),
        (IrWithTable, &[Whole]),
    ];
    let edit_cache = std::env::var("RESHIKI_DRAG_EDIT_CACHE").as_deref() != Ok("0");
    paper::EDIT_CACHE.set(edit_cache);
    println!("DRAG_EDIT_CACHE,{edit_cache}");
    let filter = std::env::var("RESHIKI_DRAG_FILTER").unwrap_or_default();
    let context_filter = std::env::var("RESHIKI_DRAG_CONTEXT").unwrap_or_default();
    let mut failures = 0;
    for &(kind, modes) in cases {
        for &mode in modes {
            let name = format!("{kind:?}/{mode:?}");
            if !name.contains(&filter) {
                continue;
            }
            for (busy, no_model, guides, context) in [
                (false, false, true, "solo"),
                (true, false, true, "busy"),
                (true, true, true, "busy_no_stationary_model"),
                (true, true, true, "busy_one_shown_model"),
                (true, false, false, "busy_no_guides"),
            ] {
                let included = match context {
                    "busy_no_stationary_model" => {
                        matches!(kind, Small | Large | AtomByIr | AtomAgainstIr)
                    }
                    "busy_one_shown_model" => matches!(kind, Cube) && mode == ModelView,
                    "busy_no_guides" => {
                        matches!(kind, Large | LinkedMo | LinkedProfile | MoleculeAndMo)
                    }
                    _ => true,
                };
                if !included || !context.contains(&context_filter) {
                    continue;
                }
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let (doc, probe) = setup(kind, mode, &fixture, &orbital, &cube, busy, no_model);
                    audit_moves(&renderer, &doc, &probe, &name, context, guides, |_, _| {});
                }))
                .is_err()
                {
                    println!("DRAG_FAILED,{name},{context}");
                    failures += 1;
                }
            }
        }
    }
    paper::EDIT_CACHE.set(true);
    assert_eq!(failures, 0, "one or more audit workloads failed");
}
