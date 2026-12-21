//! ReShiki-cleaned 2D chemical drawings and interactive attachment-position picker for Studio fragments.
use super::{Action, FragmentCategory, control, semibold, studio_hint};
use crate::app::studio3d::structure::{FragmentAttachOption, FragmentKind, Structure};
use crate::app::workspace::muted_text;
use crate::appearance;
use crate::canvas::{Camera, draw_document_with_minimum_stroke, layered};
use iced::advanced::graphics::cache::Cached;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineDash, Path, Stroke};
use iced::widget::{Space, column, container, row, text, tooltip};
use iced::{Alignment, Border, Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};
use reshiki::atom_labels::Carbons;
use reshiki::canvas_theme::CanvasTheme;
use reshiki::document::{Document, Point as World};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

const TILE_HEIGHT: f32 = 46.;
const PICKER_HEIGHT: f32 = 104.;

pub(super) fn picker(
    category: FragmentCategory,
    active: FragmentKind,
    active_site: Option<usize>,
) -> Element<'static, Action> {
    let kinds = FragmentKind::for_category(category);
    let columns = if kinds.len() > 9 { 4 } else { 3 };
    let mut tray = column![
        row![
            text(active.full_label()).size(12).font(semibold()),
            Space::new().width(Length::Fill),
            text("○ Join point")
                .size(11)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::panel_colors(theme).selection_text),
                }),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(5);
    for chunk in kinds.chunks(columns) {
        let mut tiles = row![].spacing(5);
        for &kind in chunk {
            let selected = kind == active;
            let site = if selected { active_site } else { None };
            let button = reshiki::accessibility::button(
                format!("studio3d-fragment-{kind:?}"),
                kind.full_label(),
                column![
                    canvas::Canvas::new(Thumbnail { kind, site })
                        .width(Length::Fill)
                        .height(TILE_HEIGHT),
                    text(kind.label()).size(11.5).width(Length::Fill).center(),
                ]
                .spacing(1),
            )
            .checked(selected)
            .padding([4, 3])
            .width(Length::Fill)
            .style(move |theme, status| {
                let mut style = control(selected)(theme, status);
                if !selected {
                    let colors = appearance::panel_colors(theme);
                    style.background.get_or_insert(colors.raised.into());
                    style.border.color = colors.border;
                }
                style
            })
            .on_press(Action::SelectFragmentKind(kind));
            tiles = tiles.push(studio_hint(
                button,
                kind.full_label(),
                tooltip::Position::Top,
            ));
        }
        for _ in chunk.len()..columns {
            tiles = tiles.push(Space::new().width(Length::Fill));
        }
        tray = tray.push(tiles);
    }

    tray.into()
}

pub(super) fn attach_site_picker(
    active: FragmentKind,
    active_site: Option<usize>,
) -> Option<Element<'static, Action>> {
    let options = active.attach_options();
    if options.len() <= 1 {
        return None;
    }
    let active_label = active.active_site_label(active_site);
    let site_card = container(
        column![
            row![
                text("Join position").size(10.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(active_label)
                    .size(11)
                    .font(semibold())
                    .style(|theme: &Theme| text::Style {
                        color: Some(appearance::panel_colors(theme).selection_text),
                    }),
            ]
            .align_y(Alignment::Center),
            canvas::Canvas::new(AttachPicker {
                kind: active,
                site: active_site,
            })
            .width(Length::Fill)
            .height(PICKER_HEIGHT),
            text("Click a highlighted position on the 2D structure to choose where it joins.")
                .size(10)
                .style(muted_text),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding([6, 8])
    .style(|theme: &Theme| {
        let colors = appearance::panel_colors(theme);
        container::Style {
            background: Some(colors.raised.into()),
            border: Border {
                color: colors.border,
                width: 1.,
                radius: 8.0.into(),
            },
            ..container::Style::default()
        }
    });
    Some(site_card.into())
}

struct CleanedFragment {
    doc: Document,
    /// Mapping from `FragmentPlan` base atom index -> `Document` atom ID.
    atom_ids: Vec<(usize, u64)>,
    /// Ring centroid (η⁵-Cp) or chelate metal site (κ²-Bipy) in cleaned world coordinates.
    centroid: Option<World>,
    /// Cleaned world position for the default `○` attachment point (from ReShiki's own 2D cleaner).
    default_attach: Option<World>,
    /// Default contact base indices when `site == None` (empty if connecting to `centroid`).
    default_contacts: Vec<usize>,
    /// Bond length of the cleaned drawing in world units.
    bond_length: f32,
}

impl CleanedFragment {
    fn atom_world(&self, base_idx: usize) -> Option<World> {
        let id = self.atom_id(base_idx)?;
        self.doc.atom(id).map(|a| a.position)
    }

    fn atom_id(&self, base_idx: usize) -> Option<u64> {
        self.atom_ids
            .iter()
            .find_map(|&(b, id)| (b == base_idx).then_some(id))
    }
}

fn cleaned_fragment(kind: FragmentKind) -> Option<&'static CleanedFragment> {
    static CACHE: OnceLock<HashMap<FragmentKind, CleanedFragment>> = OnceLock::new();
    let map = CACHE.get_or_init(|| {
        let mut entries = HashMap::new();
        for cat in FragmentCategory::ALL {
            for &k in FragmentKind::for_category(cat) {
                entries.insert(k, build_cleaned_fragment(k));
            }
        }
        entries
    });
    map.get(&kind)
}

fn clean_2d_document(doc: &Document, keep_orientation: bool) -> Option<Document> {
    if doc.atoms.len() <= 1 || doc.bonds.is_empty() {
        return Some(doc.clone());
    }
    let options = reshiki::cleanup::Options {
        scope: reshiki::cleanup::Scope::Drawing,
        keep_orientation,
        iupac_orientation: !keep_orientation,
        style_bond_length: true,
        ..Default::default()
    };
    let prepared = reshiki::chemistry::cleanup::prepare(doc, options, &doc.all_ids()).ok()?;
    let layouts = prepared
        .requests()
        .map(|req| {
            reshiki::chemistry::depict::compute(
                &req.molecule.state,
                &vec![None; req.molecule.ids.len()],
                Some(req.fixed),
                reshiki::chemistry::depict::Options {
                    bond_length: req.bond_length,
                    canonical_orientation: req.canonical_orientation,
                    use_ring_templates: req.use_ring_templates,
                    ..Default::default()
                },
            )
            .map(|conformer| conformer.positions)
        })
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(prepared.finish(layouts).ok()?.document)
}

fn refresh_document_hydrogens(doc: &mut Document) {
    let ids: Vec<u64> = doc.atoms.iter().map(|a| a.id).collect();
    for id in ids {
        let no_implicit = doc.atom(id).is_some_and(|a| a.no_implicit);
        if !no_implicit
            && let Some(h) = reshiki::atom_labels::refresh::label_hydrogens(doc, id)
            && let Some(atom) = doc.atom_mut(id)
        {
            atom.label_h = h;
        }
    }
}

fn reflect_across_line(p: World, a: World, b: World) -> World {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        return p;
    }
    let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq;
    let proj_x = a.x + t * dx;
    let proj_y = a.y + t * dy;
    World::new(2. * proj_x - p.x, 2. * proj_y - p.y)
}

fn rotate_doc_by(doc: &mut Document, delta_deg: f32) {
    if delta_deg.abs() < 1e-3 || doc.atoms.is_empty() {
        return;
    }
    let n = doc.atoms.len() as f32;
    let sum = doc.atoms.iter().fold(World::new(0., 0.), |acc, a| {
        acc.offset(a.position.x, a.position.y)
    });
    let center = World::new(sum.x / n, sum.y / n);
    for atom in &mut doc.atoms {
        atom.position = atom.position.turned(center, delta_deg);
    }
}

fn build_cleaned_fragment(kind: FragmentKind) -> CleanedFragment {
    let mut host = Structure::empty();
    let parent = host.add_atom(
        if kind.category() == FragmentCategory::Ligands {
            "Fe"
        } else {
            "C"
        },
        [0.; 3],
        None,
    );
    let plan = host.fragment_plan_with_site(Some(parent), kind, None);

    let mut doc = Document::default();
    let bond_length = doc.drawing_style.bond_length_world;
    let scale = bond_length / 1.45;
    let keep_h = matches!(kind, FragmentKind::Aldehyde);
    let mut atom_ids: Vec<(usize, u64)> = Vec::new();
    let mut by_base: HashMap<usize, u64> = HashMap::new();

    for (base_idx, &(element, xyz)) in plan.atoms.iter().enumerate() {
        if element == "H" && !keep_h {
            continue;
        }
        // Cp lies in the YZ plane in 3D; project its pentagon into XY for 2D cleanup.
        let (x, y) = if kind == FragmentKind::Cp {
            (xyz[1] as f32, -xyz[2] as f32)
        } else {
            (xyz[0] as f32, -xyz[1] as f32)
        };
        let id = doc.add_atom(element, World::new(x * scale, y * scale));
        atom_ids.push((base_idx, id));
        by_base.insert(base_idx, id);
    }

    if kind == FragmentKind::Nitro
        && let (Some(&n_id), Some(&o_id)) = (by_base.get(&0), by_base.get(&2))
    {
        if let Some(n) = doc.atom_mut(n_id) {
            n.charge = 1;
        }
        if let Some(o) = doc.atom_mut(o_id) {
            o.charge = -1;
        }
    }

    for &(a, b, order) in &plan.bonds {
        let (Some(&id_a), Some(&id_b)) = (by_base.get(&a), by_base.get(&b)) else {
            continue;
        };
        let draw_order = if kind == FragmentKind::Cp { 4 } else { order };
        doc.add_bond(id_a, id_b, draw_order, "plain");
    }

    if kind == FragmentKind::Carbonyl {
        for atom in &mut doc.atoms {
            atom.no_implicit = true;
            atom.explicit_h = 0;
            if atom.element == "C" {
                atom.display.carbons = Some(Carbons::All);
            }
        }
    } else if kind == FragmentKind::Ethynyl
        && let Some(&c1) = by_base.get(&1)
        && let Some(atom) = doc.atom_mut(c1)
    {
        atom.display.carbons = Some(Carbons::All);
    } else if kind == FragmentKind::Cp {
        for atom in &mut doc.atoms {
            atom.aromatic = true;
        }
    }

    // Add a temporary attachment placeholder bonded to atom 0 before running ReShiki's 2D cleaner
    // so 2-atom chains (−Et, −OCH₃, −CH=CH₂) get proper 120° zigzags and 3-branched centers
    // (−tBu, −CF₃, PMe₃) get proper 4-way crosses with the join bond cleanly placed.
    let use_attach_placeholder = !matches!(
        kind,
        FragmentKind::Cp
            | FragmentKind::Bipy
            | FragmentKind::Methyl
            | FragmentKind::Hydroxyl
            | FragmentKind::Amino
            | FragmentKind::Water
            | FragmentKind::Ammonia
            | FragmentKind::Carbonyl
            | FragmentKind::Cyano
            | FragmentKind::Ethynyl
    );
    let attach_placeholder_id = if use_attach_placeholder
        && let Some(&id0) = by_base.get(&0)
        && let Some(p0) = doc.atom(id0).map(|a| a.position)
    {
        let dummy = doc.add_atom("C", p0.offset(-bond_length, 0.));
        doc.add_bond(dummy, id0, 1, "plain");
        Some(dummy)
    } else {
        None
    };

    // Run ReShiki's own 2D structure cleaner for every multi-atom fragment.
    let mut doc = clean_2d_document(&doc, false).unwrap_or(doc);

    // Give linear diatomics/triple bonds generous 2D bond length so triple lines stay distinct between labels.
    if matches!(
        kind,
        FragmentKind::Carbonyl | FragmentKind::Cyano | FragmentKind::Ethynyl
    ) && let (Some(&id0), Some(&id1)) = (by_base.get(&0), by_base.get(&1))
    {
        if let Some(a0) = doc.atom_mut(id0) {
            a0.position = World::new(0., 0.);
        }
        if let Some(a1) = doc.atom_mut(id1) {
            a1.position = World::new(bond_length * 1.15, 0.);
        }
    }

    // 2,2'-Bipyridine must be in its cis chelating conformation (both N atoms on the same side
    // of the C2–C2' bond). If ReShiki's IUPAC cleaner drew it trans, reflect ring 2 across C2–C2'.
    if kind == FragmentKind::Bipy
        && let (Some(&n0_id), Some(&c5_id), Some(&n6_id), Some(&c11_id)) = (
            by_base.get(&0),
            by_base.get(&5),
            by_base.get(&6),
            by_base.get(&11),
        )
        && let (Some(p_n0), Some(p_c5), Some(p_n6), Some(p_c11)) = (
            doc.atom(n0_id).map(|a| a.position),
            doc.atom(c5_id).map(|a| a.position),
            doc.atom(n6_id).map(|a| a.position),
            doc.atom(c11_id).map(|a| a.position),
        )
    {
        let bx = p_c11.x - p_c5.x;
        let by = p_c11.y - p_c5.y;
        let cross0 = bx * (p_n0.y - p_c5.y) - by * (p_n0.x - p_c5.x);
        let cross6 = bx * (p_n6.y - p_c5.y) - by * (p_n6.x - p_c5.x);
        if cross0 * cross6 < 0. {
            for base_i in 6..12 {
                if let Some(&id) = by_base.get(&base_i)
                    && let Some(atom) = doc.atom_mut(id)
                {
                    atom.position = reflect_across_line(atom.position, p_c5, p_c11);
                }
            }
        }
        // Orient the cis N,N' pocket cleanly downward toward the metal ○ site.
        if let (Some(n0), Some(n6), Some(c5), Some(c11)) = (
            doc.atom(n0_id).map(|a| a.position),
            doc.atom(n6_id).map(|a| a.position),
            doc.atom(c5_id).map(|a| a.position),
            doc.atom(c11_id).map(|a| a.position),
        ) {
            let n_mid = World::new((n0.x + n6.x) * 0.5, (n0.y + n6.y) * 0.5);
            let c_mid = World::new((c5.x + c11.x) * 0.5, (c5.y + c11.y) * 0.5);
            let current = (n_mid.y - c_mid.y).atan2(n_mid.x - c_mid.x);
            let desired = std::f32::consts::FRAC_PI_2;
            rotate_doc_by(&mut doc, (desired - current).to_degrees());
        }
    }

    // For non-fused single-site fragments, orient the cleaned attachment bond cleanly to the left (180°).
    if !matches!(
        kind,
        FragmentKind::Bipy | FragmentKind::Cp | FragmentKind::Naphthyl | FragmentKind::Indolyl
    ) && let Some(dummy_id) = attach_placeholder_id
        && let Some(&id0) = by_base.get(&0)
        && let (Some(p_dummy), Some(p0)) = (
            doc.atom(dummy_id).map(|a| a.position),
            doc.atom(id0).map(|a| a.position),
        )
    {
        let current = (p_dummy.y - p0.y).atan2(p_dummy.x - p0.x);
        let desired = std::f32::consts::PI;
        rotate_doc_by(&mut doc, (desired - current).to_degrees());
    }

    // Record the cleaned attachment position and remove the temporary placeholder atom/bond.
    let default_attach = attach_placeholder_id.and_then(|dummy_id| {
        let p_dummy = doc.atom(dummy_id).map(|a| a.position)?;
        let p0 = by_base
            .get(&0)
            .and_then(|&id| doc.atom(id))
            .map(|a| a.position)?;
        doc.bonds.retain(|b| b.a != dummy_id && b.b != dummy_id);
        doc.atoms.retain(|a| a.id != dummy_id);
        let dx = p_dummy.x - p0.x;
        let dy = p_dummy.y - p0.y;
        let len = dx.hypot(dy).max(1e-4);
        let stub = bond_length * 0.88;
        Some(p0.offset(dx / len * stub, dy / len * stub))
    });

    // Populate ReShiki implicit hydrogen counts (H₂O, NH₃, OH, NH, etc.) on every atom.
    refresh_document_hydrogens(&mut doc);

    let centroid = match kind {
        FragmentKind::Cp => {
            let n = doc.atoms.len().max(1) as f32;
            let sum = doc.atoms.iter().fold(World::new(0., 0.), |acc, a| {
                acc.offset(a.position.x, a.position.y)
            });
            Some(World::new(sum.x / n, sum.y / n))
        }
        FragmentKind::Bipy => {
            let n0 = by_base
                .get(&0)
                .and_then(|&id| doc.atom(id))
                .map(|a| a.position);
            let n6 = by_base
                .get(&6)
                .and_then(|&id| doc.atom(id))
                .map(|a| a.position);
            n0.zip(n6)
                .map(|(a, b)| World::new((a.x + b.x) * 0.5, a.y.max(b.y) + bond_length * 0.92))
        }
        _ => None,
    };

    let default_contacts = match kind {
        FragmentKind::Cp => Vec::new(),
        FragmentKind::Bipy => vec![0, 6],
        _ => vec![0],
    };

    CleanedFragment {
        doc,
        atom_ids,
        centroid,
        default_attach,
        default_contacts,
        bond_length,
    }
}

fn covalent_target_valence(element: &str, charge: i32) -> i32 {
    match (element, charge) {
        ("C" | "Si", 0) => 4,
        ("N" | "P", 0) => 3,
        ("N" | "P", 1) => 4,
        ("O" | "S", 0) => 2,
        ("O" | "S", -1) => 1,
        ("B", 0) => 3,
        ("F" | "Cl" | "Br" | "I" | "H", 0) => 1,
        _ => 0,
    }
}

fn bond_order_sum_in_doc(doc: &Document, atom_id: u64) -> i32 {
    doc.bonds
        .iter()
        .filter(|b| b.a == atom_id || b.b == atom_id)
        .map(|b| match b.order {
            2 => 2,
            3 => 3,
            4 | 7 => 1,
            o => i32::from(o.max(1)),
        })
        .sum()
}

fn prepared_document(
    base: &CleanedFragment,
    kind: FragmentKind,
    site: Option<usize>,
    dark: bool,
) -> Document {
    let mut doc = base.doc.clone();
    doc.canvas_theme = if dark {
        CanvasTheme::Dark
    } else {
        CanvasTheme::Light
    };

    // For covalent attachment sites, reduce the open site's implicit hydrogen count by 1
    // so ReShiki's own label engine renders −CH₃, −OH, −NH₂, N1-indolyl (N vs NH), −OCHO, etc.
    let neutral_donor = match kind {
        FragmentKind::Water
        | FragmentKind::Ammonia
        | FragmentKind::Carbonyl
        | FragmentKind::PMe3 => true,
        FragmentKind::Cp => site.is_none(),
        FragmentKind::Bipy => site.is_none() || matches!(site, Some(0 | 6)),
        _ => false,
    };

    if !neutral_donor {
        let attach_base = site.unwrap_or(0);
        if let Some(atom_id) = base.atom_id(attach_base) {
            let bo = bond_order_sum_in_doc(&doc, atom_id);
            let is_aromatic_ring = doc
                .bonds
                .iter()
                .any(|b| (b.a == atom_id || b.b == atom_id) && matches!(b.order, 4 | 7));
            if let Some(atom) = doc.atom_mut(atom_id) {
                let target = covalent_target_valence(&atom.element, atom.charge);
                let aromatic_bonus = i32::from(is_aromatic_ring);
                let remaining = (target - bo - aromatic_bonus - 1).max(0) as u32;
                atom.no_implicit = true;
                atom.explicit_h = remaining;
                atom.label_h = remaining;
                // Keep Carboxyl@O or Acetyl@CH2 carbonyl C labeled clearly with its aldehyde H.
                if matches!(kind, FragmentKind::Carboxyl | FragmentKind::Acetyl)
                    && site.is_some()
                    && let Some(c0_id) = base.atom_id(0)
                    && let Some(c0) = doc.atom_mut(c0_id)
                {
                    c0.display.carbons = Some(Carbons::All);
                }
            }
        }
    }

    doc
}

/// Bisect the widest angular gap between bonds on `atom_id` so the `○--` attachment stub
/// never overlaps an existing bond (even on symmetric 3-coordinate sites like `PMe₃`, `tBu`, `CF₃`).
fn outward_world_dir(doc: &Document, atom_id: u64) -> [f32; 2] {
    let Some(atom) = doc.atom(atom_id) else {
        return [-1., 0.];
    };
    let p = atom.position;
    let mut angles: Vec<f32> = Vec::new();
    for bond in &doc.bonds {
        let other = if bond.a == atom_id {
            Some(bond.b)
        } else if bond.b == atom_id {
            Some(bond.a)
        } else {
            None
        };
        if let Some(nb_id) = other
            && let Some(nb) = doc.atom(nb_id)
        {
            let dx = nb.position.x - p.x;
            let dy = nb.position.y - p.y;
            if dx.hypot(dy) > 1e-4 {
                angles.push(dy.atan2(dx));
            }
        }
    }
    if angles.is_empty() {
        return [-1., 0.];
    }
    if let &[only] = angles.as_slice() {
        let opposite = only + std::f32::consts::PI;
        return [opposite.cos(), opposite.sin()];
    }
    angles.sort_by(f32::total_cmp);
    let tau = std::f32::consts::TAU;
    let mut best_gap = -1.0_f32;
    let mut best_mid = std::f32::consts::PI;
    for i in 0..angles.len() {
        let a = angles.get(i).copied().unwrap_or(0.);
        let b = if i + 1 < angles.len() {
            angles.get(i + 1).copied().unwrap_or(0.)
        } else {
            angles.first().copied().unwrap_or(0.) + tau
        };
        let gap = b - a;
        if gap > best_gap {
            best_gap = gap;
            best_mid = a + gap * 0.5;
        }
    }
    [best_mid.cos(), best_mid.sin()]
}

#[derive(Clone, Copy)]
struct Hotspot {
    option: FragmentAttachOption,
    world: World,
    selected: bool,
    is_centroid_attachment: bool,
}

struct FragmentScene {
    doc: Document,
    camera: Camera,
    attachment: World,
    contacts: Vec<World>,
    hotspots: Vec<Hotspot>,
}

impl FragmentScene {
    fn new(
        kind: FragmentKind,
        site: Option<usize>,
        bounds: Rectangle,
        dark: bool,
        interactive: bool,
    ) -> Option<Self> {
        let base = cleaned_fragment(kind)?;
        let doc = prepared_document(base, kind, site, dark);
        let options = kind.attach_options();
        let active_opt = options
            .iter()
            .find(|o| o.site == site)
            .or_else(|| options.first())
            .copied()
            .unwrap_or(FragmentAttachOption {
                site: None,
                label: "Default",
                hotspot_atom: Some(0),
            });

        let stub_len = base.bond_length * if interactive { 0.90 } else { 0.85 };
        let (attachment, contacts): (World, Vec<World>) = if let Some(site_base) = active_opt.site
            && let Some(atom_id) = base.atom_id(site_base)
            && let Some(pos) = doc.atom(atom_id).map(|a| a.position)
        {
            let dir = outward_world_dir(&doc, atom_id);
            (pos.offset(dir[0] * stub_len, dir[1] * stub_len), vec![pos])
        } else if base.default_contacts.is_empty()
            && let Some(center) = base.centroid
        {
            // η⁵-Cp: place ○ cleanly outside to the left of the pentagon so it never touches a ring vertex.
            (center.offset(-base.bond_length * 1.55, 0.), vec![center])
        } else if kind == FragmentKind::Bipy
            && let Some(metal_site) = base.centroid
        {
            let contacts: Vec<World> = base
                .default_contacts
                .iter()
                .filter_map(|&b| base.atom_world(b))
                .collect();
            (metal_site, contacts)
        } else {
            let contact_base = base.default_contacts.first().copied().unwrap_or(0);
            if let Some(atom_id) = base.atom_id(contact_base)
                && let Some(pos) = doc.atom(atom_id).map(|a| a.position)
            {
                let attach = base.default_attach.unwrap_or_else(|| {
                    let dir = outward_world_dir(&doc, atom_id);
                    pos.offset(dir[0] * stub_len, dir[1] * stub_len)
                });
                (attach, vec![pos])
            } else {
                (World::new(-stub_len, 0.), vec![World::new(0., 0.)])
            }
        };

        let (mut lo, mut hi) = reshiki::scene::bounds(&reshiki::scene::primitives(&doc));
        let pad = base.bond_length * 0.28;
        lo.x = lo.x.min(attachment.x - pad);
        lo.y = lo.y.min(attachment.y - pad);
        hi.x = hi.x.max(attachment.x + pad);
        hi.y = hi.y.max(attachment.y + pad);
        for &c in &contacts {
            lo.x = lo.x.min(c.x - pad);
            lo.y = lo.y.min(c.y - pad);
            hi.x = hi.x.max(c.x + pad);
            hi.y = hi.y.max(c.y + pad);
        }

        let margin = if interactive { 12.0 } else { 4.5 };
        let max_zoom = if interactive { 0.80 } else { 0.56 };
        let avail_w = (bounds.width - 2. * margin).max(1.);
        let avail_h = (bounds.height - 2. * margin).max(1.);
        let zoom = (avail_w / (hi.x - lo.x).max(24.))
            .min(avail_h / (hi.y - lo.y).max(20.))
            .min(max_zoom);
        let camera = Camera {
            center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
            zoom,
        };

        let hotspots = options
            .iter()
            .filter_map(|&opt| {
                let (world, is_centroid_attachment) = match opt.hotspot_atom {
                    Some(b) => (base.atom_world(b)?, false),
                    None => (base.centroid?, kind == FragmentKind::Bipy),
                };
                Some(Hotspot {
                    option: opt,
                    world,
                    selected: opt.site == active_opt.site,
                    is_centroid_attachment,
                })
            })
            .collect();

        Some(Self {
            doc,
            camera,
            attachment,
            contacts,
            hotspots,
        })
    }

    fn hit_hotspot(&self, cursor: Point, bounds: Rectangle) -> Option<usize> {
        self.hotspots
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let p = self.camera.screen(h.world, bounds);
                let d = cursor.distance(p);
                (d <= 14.0).then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn draw(
        &self,
        renderer: &Renderer,
        bounds: Rectangle,
        dark: bool,
        accent: Color,
        interactive: bool,
        hovered: Option<usize>,
    ) -> Vec<Geometry> {
        let mut layers = Vec::new();

        // 1. Background interactive hotspot rings (subtle, behind crisp ReShiki structure).
        if interactive {
            let mut under = Frame::new(renderer, bounds.size());
            for (i, h) in self.hotspots.iter().enumerate() {
                let pos = self.camera.screen(h.world, bounds);
                let is_hovered = hovered == Some(i);
                if h.selected {
                    // For Bipy κ²-N,N', the ○ attachment circle sits directly at `pos`;
                    // draw only a soft halo so we never double-ring ○.
                    under.fill(&Path::circle(pos, 8.5), Color { a: 0.22, ..accent });
                    if !h.is_centroid_attachment {
                        under.stroke(
                            &Path::circle(pos, 5.8),
                            Stroke::default().with_color(accent).with_width(1.6),
                        );
                    }
                } else if is_hovered {
                    under.fill(&Path::circle(pos, 8.0), Color { a: 0.18, ..accent });
                    under.stroke(
                        &Path::circle(pos, 6.2),
                        Stroke::default()
                            .with_color(Color { a: 0.85, ..accent })
                            .with_width(1.4),
                    );
                } else {
                    under.fill(&Path::circle(pos, 3.8), Color { a: 0.14, ..accent });
                    under.stroke(
                        &Path::circle(pos, 3.8),
                        Stroke::default()
                            .with_color(Color { a: 0.50, ..accent })
                            .with_width(1.0),
                    );
                }
            }
            layers.push(under.into_geometry());
        }

        // 2. Accent dashed join bond(s) and ○ marker.
        let mut attach_frame = Frame::new(renderer, bounds.size());
        let attach_pt = self.camera.screen(self.attachment, bounds);
        let circle_r = if interactive { 4.2 } else { 3.0 };
        let connector = Stroke {
            line_dash: LineDash {
                segments: &[2.6, 2.4],
                offset: 0,
            },
            ..Stroke::default()
                .with_color(accent)
                .with_width(if interactive { 1.75 } else { 1.45 })
                .with_line_cap(LineCap::Round)
        };
        for &target_world in &self.contacts {
            let target = self.camera.screen(target_world, bounds);
            let d = target - attach_pt;
            let len = d.x.hypot(d.y);
            if len > circle_r + 1.5 {
                let u = d * (1. / len);
                let start = attach_pt + u * (circle_r + 0.8);
                // Leave breathing room before an atom label when connecting to a labeled heteroatom.
                let label_atom = self
                    .doc
                    .atoms
                    .iter()
                    .find(|a| a.position.distance(target_world) < 1.0);
                let trim = match label_atom {
                    Some(a)
                        if a.element != "C"
                            || a.display.carbons == Some(Carbons::All)
                            || self.doc.bonds.is_empty() =>
                    {
                        let wide = a.label_h > 0 || a.explicit_h > 0;
                        if interactive {
                            if wide { 10.5 } else { 7.5 }
                        } else if wide {
                            8.5
                        } else {
                            6.0
                        }
                    }
                    _ => 0.,
                };
                let end = if len > circle_r + trim + 2. {
                    target - u * trim
                } else {
                    target
                };
                attach_frame.stroke(&Path::line(start, end), connector);
            }
        }
        attach_frame.stroke(
            &Path::circle(attach_pt, circle_r),
            Stroke::default()
                .with_color(accent)
                .with_width(if interactive { 1.8 } else { 1.5 }),
        );
        layers.push(attach_frame.into_geometry());

        // 3. Genuine ReShiki 2D scene rendered through the exact same path as the main paper.
        let canvas_theme = if dark {
            CanvasTheme::Dark
        } else {
            CanvasTheme::Light
        };
        let mut doc_frame = layered::Frame::new(renderer, bounds.size()).with_canvas(canvas_theme);
        let min_stroke = if interactive { 1.25 } else { 1.05 };
        draw_document_with_minimum_stroke(
            &mut doc_frame,
            &self.doc,
            self.camera,
            bounds,
            min_stroke,
        );
        layers.extend(doc_frame.finish());

        layers
    }
}

struct Thumbnail {
    kind: FragmentKind,
    site: Option<usize>,
}

type ThumbKey = (FragmentKind, Option<usize>, bool, Color, u32, u32, usize);
type CachedGeometry = <Geometry as iced::advanced::graphics::cache::Cached>::Cache;

#[derive(Default)]
struct ThumbState {
    cached: RefCell<Option<(ThumbKey, Vec<CachedGeometry>)>>,
}

impl canvas::Program<Action> for Thumbnail {
    type State = ThumbState;

    fn draw(
        &self,
        state: &ThumbState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let dark = appearance::is_dark(theme);
        let accent = theme.palette().primary;
        let key: ThumbKey = (
            self.kind,
            self.site,
            dark,
            accent,
            bounds.width.to_bits(),
            bounds.height.to_bits(),
            reshiki::style::font_generation(),
        );
        if let Some((cached_key, cached)) = state.cached.borrow().as_ref()
            && *cached_key == key
        {
            return cached.iter().map(Cached::load).collect();
        }
        let Some(scene) = FragmentScene::new(self.kind, self.site, bounds, dark, false) else {
            return Vec::new();
        };
        let geom = scene.draw(renderer, bounds, dark, accent, false, None);
        let stored: Vec<CachedGeometry> = geom
            .into_iter()
            .map(|g| g.cache(iced::advanced::graphics::cache::Group::unique(), None))
            .collect();
        let out = stored.iter().map(Cached::load).collect();
        *state.cached.borrow_mut() = Some((key, stored));
        out
    }
}

struct AttachPicker {
    kind: FragmentKind,
    site: Option<usize>,
}

#[derive(Default)]
struct PickerState {
    hovered: Option<usize>,
}

impl canvas::Program<Action> for AttachPicker {
    type State = PickerState;

    fn update(
        &self,
        state: &mut PickerState,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        let scene = FragmentScene::new(self.kind, self.site, bounds, false, true)?;
        let hit = cursor
            .position_in(bounds)
            .and_then(|pos| scene.hit_hotspot(pos, bounds));
        match event {
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.hovered != hit {
                    state.hovered = hit;
                    return Some(canvas::Action::request_redraw());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered.take().is_some() {
                    return Some(canvas::Action::request_redraw());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let idx = hit?;
                let opt = scene.hotspots.get(idx)?.option;
                Some(canvas::Action::publish(Action::SetFragmentAttachSite(opt.site)).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &PickerState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let dark = appearance::is_dark(theme);
        let accent = theme.palette().primary;
        let Some(scene) = FragmentScene::new(self.kind, self.site, bounds, dark, true) else {
            return Vec::new();
        };
        scene.draw(renderer, bounds, dark, accent, true, state.hovered)
    }

    fn mouse_interaction(
        &self,
        state: &PickerState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.hovered.is_some()
            || cursor.position_in(bounds).is_some_and(|pos| {
                FragmentScene::new(self.kind, self.site, bounds, false, true)
                    .and_then(|s| s.hit_hotspot(pos, bounds))
                    .is_some()
            })
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Size;

    #[test]
    fn all_reshiki_cleaned_2d_fragments_fit_narrow_tiles_with_clear_attachment() {
        let tile = Rectangle::with_size(Size::new(68., TILE_HEIGHT));
        for category in FragmentCategory::ALL {
            for &kind in FragmentKind::for_category(category) {
                for opt in kind.attach_options() {
                    let scene =
                        FragmentScene::new(kind, opt.site, tile, false, false).expect("scene");
                    let attach = scene.camera.screen(scene.attachment, tile);
                    let inside = |p: Point, r: f32| {
                        (r..=tile.width - r).contains(&p.x) && (r..=tile.height - r).contains(&p.y)
                    };
                    assert!(
                        inside(attach, 1.5),
                        "{kind:?} site {:?}: attachment {attach:?} outside tile",
                        opt.site
                    );
                    assert!(!scene.contacts.is_empty(), "{kind:?}");
                    assert!(!scene.doc.atoms.is_empty(), "{kind:?}");
                    for atom in &scene.doc.atoms {
                        let p = scene.camera.screen(atom.position, tile);
                        assert!(
                            inside(p, 1.0),
                            "{kind:?} site {:?}: atom {} at {p:?} outside tile",
                            opt.site,
                            atom.element
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ligands_preserve_implicit_hydrogens_and_cis_bipyridine_geometry() {
        let base_h2o = cleaned_fragment(FragmentKind::Water).expect("water");
        assert_eq!(base_h2o.doc.atoms[0].label_h, 2, "Water must display H₂O");
        let base_nh3 = cleaned_fragment(FragmentKind::Ammonia).expect("ammonia");
        assert_eq!(base_nh3.doc.atoms[0].label_h, 3, "Ammonia must display NH₃");

        let base_bipy = cleaned_fragment(FragmentKind::Bipy).expect("bipy");
        let n0 = base_bipy.atom_world(0).expect("N0");
        let n6 = base_bipy.atom_world(6).expect("N6");
        let c5 = base_bipy.atom_world(5).expect("C2");
        let c11 = base_bipy.atom_world(11).expect("C2'");
        // Both N atoms must sit on the same (cis, downward) side of the C2–C2' bond!
        let c_mid_y = (c5.y + c11.y) * 0.5;
        assert!(
            n0.y > c_mid_y && n6.y > c_mid_y,
            "2,2'-Bipyridine must be cis with both N atoms facing downward: n0={n0:?}, n6={n6:?}, c_mid_y={c_mid_y}"
        );
        let metal = base_bipy.centroid.expect("metal chelate site");
        assert!(
            metal.y > n0.y && metal.y > n6.y,
            "Bipy metal site {metal:?} must sit clearly below both N atoms ({n0:?}, {n6:?})"
        );
    }

    #[test]
    fn interactive_attachment_picker_hits_all_distinct_regioisomer_sites() {
        let rect = Rectangle::with_size(Size::new(260., PICKER_HEIGHT));
        for kind in [
            FragmentKind::Pyridyl,
            FragmentKind::Naphthyl,
            FragmentKind::Indolyl,
            FragmentKind::Carboxyl,
            FragmentKind::Cp,
            FragmentKind::Bipy,
        ] {
            let scene = FragmentScene::new(kind, None, rect, false, true).expect("scene");
            assert!(
                scene.hotspots.len() > 1,
                "{kind:?} should offer multiple attachment hotspots"
            );
            for (i, h) in scene.hotspots.iter().enumerate() {
                let p = scene.camera.screen(h.world, rect);
                assert_eq!(
                    scene.hit_hotspot(p, rect),
                    Some(i),
                    "{kind:?} hotspot {i} ({}) should be clickable",
                    h.option.label
                );
            }
        }
    }
}
