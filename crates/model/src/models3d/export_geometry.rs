//! Static molecular solids shared by the 3D file exporters.
//!
//! Coordinates and radii are in ångström, in the current view's right-handed
//! frame: x right, y up and z toward the viewer. Page placement, zoom,
//! perspective, depth shading, labels, overlays, orbital surfaces and crystal
//! repetitions are not part of the exported molecular geometry.

use super::{
    BLACK, Document, Look, MAX_ATOMS, MAX_COORDINATE, Model3d, Style, crystal, element_color,
    float, heavy_center, length, mix, reach, rgb, rotate, sticks, sub, wire_width,
};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub balls: Vec<Ball>,
    pub bonds: Vec<Stick>,
    /// The short sticks of each bond drawn dashed, partial or past bonding
    /// reach. STL leaves them out: they would print as loose pieces.
    pub dashes: Vec<Stick>,
    pub ellipsoids: Vec<Ellipsoid>,
    /// The model's material finish; lighting is supplied by the 3D viewer.
    pub glossy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ball {
    /// Source point index before visibility and style filtering.
    pub atom: usize,
    pub center: [f32; 3],
    pub radius: f32,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stick {
    /// Source point indices in start-to-end order.
    pub atoms: [usize; 2],
    pub start: [f32; 3],
    pub end: [f32; 3],
    /// The element-color seam, midway between the endpoint surfaces in ORTEP.
    pub middle: [f32; 3],
    pub radius: f32,
    pub start_color: [u8; 3],
    pub end_color: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipsoid {
    pub center: [f32; 3],
    /// Orthogonal radius vectors, including probability and current view
    /// rotation. These are columns of a right-handed unit-sphere transform.
    pub axes: [[f32; 3]; 3],
    pub color: [u8; 3],
    /// Anisotropic ADPs carry the renderer's principal-section decorations.
    pub anisotropic: bool,
}

/// Ångström per dash and gap of a dashed bond.
const DASH_PERIOD: f32 = 0.3;
/// Dashes per bond at most; a longer bond gets longer dashes.
const MAX_DASHES: usize = 64;

/// Extract the stored conformer's visible atoms and bonds without recalculating
/// chemistry. Frozen generated elements and bonds take precedence over live
/// drawing edits; legacy models use their linked drawing chemistry.
///
/// Stick uses spheres at joints to make continuous rounded 3D sticks. Wireframe
/// uses the renderer's line width at the opening fitted frame size, with twice
/// the cylinder radius for isolated atom dots. Resizing the frame on the page
/// does not change these radii. ORTEP uses the same displacement tensors and
/// probability as the renderer, with fixed 0.18 Å balls wherever no thermal
/// ellipsoid is drawn. Dashed bonds are left out, as STL leaves them.
pub fn geometry(doc: &Document, model: &Model3d) -> Result<Geometry, String> {
    build(doc, model, false)
}

/// [`geometry`] with each dashed bond as short sticks, for GLB.
pub fn glb_geometry(doc: &Document, model: &Model3d) -> Result<Geometry, String> {
    build(doc, model, true)
}

fn build(doc: &Document, model: &Model3d, dashed: bool) -> Result<Geometry, String> {
    let ids: HashSet<_> = model.atoms.iter().map(|atom| atom.id).collect();
    if model.atoms.is_empty()
        || model.atoms.len() > MAX_ATOMS
        || model.hydrogens.len() > model.atoms.len().saturating_mul(4)
        || ids.len() != model.atoms.len()
        || model.hydrogens.iter().any(|h| !ids.contains(&h.parent))
        || !crystal::valid(model.cell.as_ref(), &model.sites, &ids)
    {
        return Err("Invalid 3D model geometry".into());
    }
    let points = model
        .points(doc)
        .ok_or("The 3D model's atom elements are unavailable")?;
    if points.iter().any(|(symbol, point)| {
        symbol.is_empty()
            || symbol.len() > 64
            || symbol.chars().any(char::is_control)
            || point
                .iter()
                .any(|v| !v.is_finite() || v.abs() > MAX_COORDINATE)
    }) {
        return Err("Invalid 3D model atom data".into());
    }
    let bonds = model.geometry_bonds(doc);
    if bonds.len() > MAX_ATOMS * 8
        || bonds
            .iter()
            .any(|[a, b]| a == b || *a >= model.atoms.len() || *b >= model.atoms.len())
    {
        return Err("Invalid 3D model bonds".into());
    }
    let norm = model
        .rotation
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm < 1e-6 {
        return Err("Invalid 3D model rotation".into());
    }
    let rotation = model.rotation.map(|v| (f64::from(v) / norm) as f32);
    let mut shown = model.shown(doc);
    let molecule_only = model.molecule_only && model.cell.is_some();
    if molecule_only {
        let selected = crystal::molecule_atoms(doc, model, model.include_solvent);
        for (show, id) in shown.iter_mut().zip(
            model
                .atoms
                .iter()
                .map(|a| a.id)
                .chain(model.hydrogens.iter().map(|h| h.parent)),
        ) {
            *show &= selected.contains(&id);
        }
    }
    let drawn: Vec<_> = points
        .iter()
        .zip(&shown)
        .filter_map(|(point, shown)| shown.then_some(*point))
        .collect();
    if drawn.is_empty() {
        return Err("The 3D model has no visible atoms to export".into());
    }
    let center = if molecule_only {
        heavy_center(&drawn)
    } else {
        model.center(&points)
    };
    let rotated: Vec<_> = points
        .iter()
        .map(|(_, point)| rotate(rotation, sub(*point, center)))
        .collect();
    let thermal: Vec<_> = model
        .thermal_ellipsoids(&points)
        .into_iter()
        .map(|ellipsoid| ellipsoid.map(|e| e.rotated(rotation)))
        .collect();
    let colors: Vec<_> = points
        .iter()
        .map(|(symbol, _)| {
            let color = element_color(doc, symbol);
            if model.style == Style::Wireframe {
                rgb(mix(
                    float(color),
                    BLACK,
                    if *symbol == "C" { 0.35 } else { 0.1 },
                ))
            } else {
                color
            }
        })
        .collect();
    let radius = if model.style == Style::Wireframe {
        let fitted = model.fitted_size(doc);
        let reach = reach(&drawn, center, model.style).max(if molecule_only {
            0.
        } else {
            model.cell_reach(doc, center)
        });
        wire_width(fitted) / (2. * 0.44 * fitted / reach)
    } else {
        model.style.bond_radius()
    };
    if model.style == Style::Wireframe && (!radius.is_finite() || radius <= 0.) {
        return Err("Invalid 3D model wire width".into());
    }
    let bonds: Vec<_> = sticks(doc, model, &shown)
        .ok_or("Invalid 3D model hydrogen parent")?
        .into_iter()
        // A coincident pair has no cylinder axis; its atom balls still export.
        .filter_map(|(a, b)| {
            let (start, end) = (*rotated.get(a)?, *rotated.get(b)?);
            let d = sub(end, start);
            let distance = length(d);
            if distance <= 1e-6 {
                return None;
            }
            let mut middle = super::zip3(start, end, |a, b| (a + b) / 2.);
            if model.style == Style::Ellipsoids {
                let direction = d.map(|v| v / distance);
                let surface_radius = |i: usize| {
                    thermal
                        .get(i)
                        .and_then(Option::as_ref)
                        .map_or(0.18, |e| e.radius_along(direction))
                };
                let (rs, re) = (surface_radius(a), surface_radius(b));
                if rs + re >= distance {
                    return None;
                }
                middle = super::zip3(start, direction, |p, v| p + v * (distance + rs - re) / 2.);
            }
            Some((a, b, middle))
        })
        .collect();
    let bonded: HashSet<_> = bonds.iter().flat_map(|&(a, b, _)| [a, b]).collect();
    let balls = points
        .iter()
        .zip(&rotated)
        .zip(&colors)
        .zip(&shown)
        .enumerate()
        .filter_map(|(i, ((((symbol, _), &center), &color), &shown))| {
            if !shown
                || model.style == Style::Wireframe && bonded.contains(&i)
                || thermal.get(i).is_some_and(Option::is_some)
            {
                return None;
            }
            Some(Ball {
                atom: i,
                center,
                radius: if model.style == Style::Wireframe {
                    2. * radius
                } else {
                    model.style.atom_radius(symbol)
                },
                color,
            })
        })
        .collect();
    let ellipsoids = thermal
        .iter()
        .zip(&rotated)
        .zip(&colors)
        .zip(&shown)
        .filter_map(|(((ellipsoid, &center), &color), &shown)| {
            let ellipsoid = ellipsoid.as_ref().filter(|_| shown)?;
            let [a, b, mut c] = ellipsoid.axes;
            let [bx, by, bz] = b.map(f64::from);
            let [cx, cy, cz] = c.map(f64::from);
            let cross = [by * cz - bz * cy, bz * cx - bx * cz, bx * cy - by * cx];
            if a.into_iter()
                .zip(cross)
                .map(|(a, b)| f64::from(a) * b)
                .sum::<f64>()
                < 0.
            {
                c = c.map(|v| -v);
            }
            Some(Ellipsoid {
                center,
                axes: [a, b, c],
                color,
                anisotropic: ellipsoid.anisotropic,
            })
        })
        .collect();
    let bonds = bonds
        .into_iter()
        .filter_map(|(a, b, middle)| {
            Some(Stick {
                atoms: [a, b],
                start: *rotated.get(a)?,
                end: *rotated.get(b)?,
                middle,
                radius,
                start_color: *colors.get(a)?,
                end_color: *colors.get(b)?,
            })
        })
        .collect();
    let dashes = if !dashed || model.style == Style::SpaceFilling {
        vec![]
    } else {
        model
            .loose_bonds(doc)
            .into_iter()
            .filter(|&[a, b]| shown.get(a) == Some(&true) && shown.get(b) == Some(&true))
            .filter_map(|[a, b]| {
                let (start, end) = (*rotated.get(a)?, *rotated.get(b)?);
                let (color_a, color_b) = (*colors.get(a)?, *colors.get(b)?);
                // Coincident atoms have no axis to draw along.
                let span = length(sub(end, start));
                if span < 1e-3 {
                    return None;
                }
                let count = (span / DASH_PERIOD).round().clamp(1., MAX_DASHES as f32);
                let at = move |t: f32| super::zip3(start, end, |s, e| s + (e - s) * t);
                // Each dash takes 60% of its period, in its nearer atom's color.
                Some((0..count as usize).map(move |i| {
                    let (from, to) = ((i as f32 + 0.2) / count, (i as f32 + 0.8) / count);
                    let color = if from + to > 1. { color_b } else { color_a };
                    Stick {
                        atoms: [a, b],
                        start: at(from),
                        end: at(to),
                        middle: at((from + to) / 2.),
                        radius,
                        start_color: color,
                        end_color: color,
                    }
                }))
            })
            .flatten()
            .collect()
    };
    Ok(Geometry {
        balls,
        bonds,
        dashes,
        ellipsoids,
        glossy: model.look == Look::Glossy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        canvas_theme::ColorTheme,
        document::Point,
        models3d::{Adp, Cell, ForceField, Hydrogen, Hydrogens, Placed, Probability, Site, View},
    };

    fn molecule() -> (Document, Model3d) {
        let mut doc = Document::default();
        let c = doc.add_atom("C", Point::new(0., 0.));
        let o = doc.add_atom("O", Point::new(36., 0.));
        doc.add_bond(c, o, 1, "plain");
        let mut model = Model3d::new(
            &doc,
            vec![
                Placed {
                    id: c,
                    xyz: [2., 3., 4.],
                },
                Placed {
                    id: o,
                    xyz: [4., 3., 4.],
                },
            ],
            vec![
                Hydrogen {
                    parent: c,
                    xyz: [1., 3., 4.],
                },
                Hydrogen {
                    parent: o,
                    xyz: [5., 3., 4.],
                },
            ],
            ForceField::Mmff94s,
        );
        model.rotation = [1., 0., 0., 0.];
        (doc, model)
    }

    #[test]
    fn frozen_chemistry_hydrogens_and_normalized_view_match_the_model() {
        let (mut doc, mut model) = molecule();
        let o = doc.atoms[1].id;
        doc.atoms.retain(|a| a.id != o);
        doc.bonds.clear();
        model.show_hydrogens = Hydrogens::Polar;
        let q = std::f32::consts::FRAC_1_SQRT_2 * 2.;
        model.rotation = [q, 0., 0., q];
        let geometry = geometry(&doc, &model).unwrap();
        assert_eq!(geometry.balls.len(), 3);
        assert_eq!(geometry.bonds.len(), 2);
        let expected = [[0., -1., 0.], [0., 1., 0.], [0., 2., 0.]];
        for (ball, expected) in geometry.balls.iter().zip(expected) {
            for (value, expected) in ball.center.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-5);
            }
        }
        assert_eq!(geometry.balls[1].color, element_color(&doc, "O"));
        assert_eq!(geometry.bonds[0].end_color, element_color(&doc, "O"));
        assert_eq!(geometry.bonds[1].start_color, element_color(&doc, "O"));
    }

    #[test]
    fn legacy_live_atom_ids_and_theme_colors_still_export() {
        let (mut doc, model) = molecule();
        // Older saved models use live drawing IDs and have no frozen chemistry.
        let mut legacy = model.with_cell(&doc, None, vec![]);
        assert!(legacy.generated.is_none());
        legacy.rotation = [1., 0., 0., 0.];
        legacy.linked_atoms.clear();
        legacy.show_hydrogens = Hydrogens::None;
        // An opened file's bond draws as a stick only at a covalent length.
        legacy.atoms[0].xyz = [2.3, 3., 4.];
        legacy.atoms[1].xyz = [3.7, 3., 4.];
        doc.color_theme = ColorTheme::Publication;
        let geometry = geometry(&doc, &legacy).unwrap();
        assert_eq!(geometry.balls.len(), 2);
        assert_eq!(geometry.bonds.len(), 1);
        let expected = [-0.7, 0., 0.];
        for (value, expected) in geometry.balls[0].center.iter().zip(expected) {
            assert!((value - expected).abs() < 1e-5);
        }
        assert_eq!(geometry.balls[1].color, element_color(&doc, "O"));
    }

    /// A partial bond exports as short sticks, each in its nearer atom's
    /// color, not as one stick.
    #[test]
    fn a_dashed_bond_exports_as_short_sticks() {
        let (mut doc, model) = molecule();
        let mut legacy = model.with_cell(&doc, None, vec![]);
        legacy.rotation = [1., 0., 0., 0.];
        legacy.linked_atoms.clear();
        legacy.show_hydrogens = Hydrogens::None;
        legacy.atoms[0].xyz = [2.3, 3., 4.];
        legacy.atoms[1].xyz = [3.7, 3., 4.];
        doc.bonds[0].display = "dashed".into();
        assert!(
            geometry(&doc, &legacy).unwrap().dashes.is_empty(),
            "STL has none"
        );
        let geometry = glb_geometry(&doc, &legacy).unwrap();
        assert!(geometry.bonds.is_empty());
        let dashes = &geometry.dashes;
        assert_eq!(dashes.len(), 5, "1.4 Å at 0.3 Å a dash");
        assert!(
            dashes.windows(2).all(|d| d[0].end[0] < d[1].start[0]),
            "gaps"
        );
        assert_eq!(dashes[0].start_color, element_color(&doc, "C"));
        assert_eq!(dashes[4].end_color, element_color(&doc, "O"));
        assert!(dashes[0].start[0] > -0.7 && dashes[4].end[0] < 0.7);

        // Coincident atoms give no dash; a 100 Å bond, at most 64.
        legacy.atoms[1].xyz = legacy.atoms[0].xyz;
        assert!(glb_geometry(&doc, &legacy).unwrap().dashes.is_empty());
        legacy.atoms[1].xyz = [102.3, 3., 4.];
        assert_eq!(
            glb_geometry(&doc, &legacy).unwrap().dashes.len(),
            MAX_DASHES
        );
    }

    #[test]
    fn styles_use_physical_radii_independent_of_page_placement() {
        let (doc, mut model) = molecule();
        model.show_hydrogens = Hydrogens::None;
        let original = geometry(&doc, &model).unwrap();
        model.size *= 3.;
        model.offset = Point::new(500., -300.);
        model.perspective = 1.;
        assert_eq!(original, geometry(&doc, &model).unwrap());
        model.style = Style::Stick;
        let sticks = geometry(&doc, &model).unwrap();
        assert_eq!(sticks.balls[0].radius, super::super::STICK_RADIUS);
        assert_eq!(sticks.bonds[0].radius, super::super::STICK_RADIUS);
        model.style = Style::SpaceFilling;
        let space = geometry(&doc, &model).unwrap();
        assert!(space.bonds.is_empty());
        assert_eq!(space.balls[0].radius, super::super::van_der_waals("C"));
        model.style = Style::Wireframe;
        let wire = geometry(&doc, &model).unwrap();
        let mut canonical = model.clone();
        canonical.size = canonical.fitted_size(&doc);
        let view = View::new(&doc, &canonical).unwrap();
        assert!(wire.balls.is_empty());
        assert!((wire.bonds[0].radius - view.wire / 2. / view.scale).abs() < 1e-6);
        assert_eq!(
            wire.bonds[0].start_color,
            rgb(mix(float(element_color(&doc, "C")), BLACK, 0.35))
        );
        model.atoms[1].xyz = model.atoms[0].xyz;
        let coincident = geometry(&doc, &model).unwrap();
        assert!(coincident.bonds.is_empty());
        assert_eq!(coincident.balls.len(), 2);
        canonical = model.clone();
        canonical.size = canonical.fitted_size(&doc);
        let view = View::new(&doc, &canonical).unwrap();
        assert!((coincident.balls[0].radius - view.wire / view.scale).abs() < 1e-6);
    }

    #[test]
    fn a_single_hydrogen_stays_visible_when_hydrogens_are_hidden() {
        let mut doc = Document::default();
        let h = doc.add_atom("H", Point::default());
        let mut model = Model3d::new(
            &doc,
            vec![Placed {
                id: h,
                xyz: [2., 3., 4.],
            }],
            vec![],
            ForceField::Uff,
        );
        model.show_hydrogens = Hydrogens::None;
        let ball = geometry(&doc, &model).unwrap().balls[0];
        assert_eq!(ball.center, [0.; 3]);
        assert_eq!(ball.radius, model.style.atom_radius("H"));
    }

    #[test]
    fn crystal_visibility_keeps_the_primary_geometry_without_repeats() {
        let (mut doc, model) = molecule();
        let packing = doc.add_atom("O", Point::new(200., 0.));
        let sites = vec![Site {
            id: doc.atoms[0].id,
            label: "C1".into(),
            adp: None,
            asymmetric: true,
        }];
        let mut model = model.with_cell(
            &doc,
            Some(Cell {
                vectors: [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]],
                crossing: vec![],
            }),
            sites,
        );
        model.atoms.push(Placed {
            id: packing,
            xyz: [8., 8., 8.],
        });
        model.linked_atoms.push(packing);
        model.repeat = [2, 2, 2];
        model.rotation = [1., 0., 0., 0.];
        model.molecule_only = true;
        model.show_hydrogens = Hydrogens::None;
        let primary = geometry(&doc, &model).unwrap();
        assert_eq!(primary.balls.len(), 2);
        assert_eq!(primary.balls[0].center, [-1., 0., 0.]);
        model.molecule_only = false;
        let cell = geometry(&doc, &model).unwrap();
        assert_eq!(cell.balls.len(), 3);
        assert_eq!(cell.bonds.len(), 1);
        assert_eq!(cell.balls[0].center, [-8., -7., -6.]);
    }

    #[test]
    fn malformed_geometry_returns_errors() {
        let (doc, model) = molecule();
        let mut bad = model.clone();
        bad.atoms[0].xyz[0] = f32::NAN;
        assert!(geometry(&doc, &bad).is_err());
        bad = model.clone();
        bad.rotation = [0.; 4];
        assert!(geometry(&doc, &bad).is_err());
        bad = model.clone();
        bad.hydrogens[0].parent = u64::MAX;
        assert!(geometry(&doc, &bad).is_err());
        bad = model.clone();
        bad.generated.as_mut().unwrap().bonds.push([0, 100]);
        assert!(geometry(&doc, &bad).is_err());
    }

    #[test]
    fn wireframe_matches_the_opening_renderer_width_and_ignores_page_resize() {
        let (doc, mut model) = molecule();
        model.style = Style::Wireframe;
        let view = View::new(&doc, &model).unwrap();
        let opening = geometry(&doc, &model).unwrap();
        assert!((opening.bonds[0].radius - view.wire / 2. / view.scale).abs() < 1e-6);
        assert!(opening.bonds[0].radius > super::super::WIRE_RADIUS);
        model.size *= 10.;
        model.offset = Point::new(700., -500.);
        model.perspective = 0.;
        assert_eq!(opening, geometry(&doc, &model).unwrap());
        model.look = Look::Glossy;
        assert!(geometry(&doc, &model).unwrap().glossy);
    }

    fn thermal_model() -> (Document, Model3d) {
        let (doc, model) = molecule();
        let sites = vec![
            Site {
                id: doc.atoms[0].id,
                label: "C1".into(),
                adp: Some(Adp::Aniso([0.04, 0.09, 0.16, 0., 0., 0.])),
                asymmetric: true,
            },
            Site {
                id: doc.atoms[1].id,
                label: "O1".into(),
                adp: Some(Adp::Iso(0.09)),
                asymmetric: true,
            },
        ];
        let mut model = model.with_cell(
            &doc,
            Some(Cell {
                vectors: [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]],
                crossing: vec![],
            }),
            sites,
        );
        model.style = Style::Ellipsoids;
        model.molecule_only = true;
        model.rotation = [1., 0., 0., 0.];
        model.perspective = 0.;
        (doc, model)
    }

    #[test]
    fn ortep_preserves_thermal_anisotropy_rotation_probability_and_color_seam() {
        let (doc, mut model) = thermal_model();
        model.show_hydrogens = Hydrogens::None;
        let q = std::f32::consts::FRAC_1_SQRT_2;
        model.rotation = [q, 0., 0., q];
        let exported = geometry(&doc, &model).unwrap();
        assert!(exported.balls.is_empty());
        assert_eq!(exported.ellipsoids.len(), 2);
        let carbon = exported.ellipsoids[0];
        let k = Probability::Fifty.scale();
        let expected = [[0., 0.2 * k, 0.], [-0.3 * k, 0., 0.], [0., 0., 0.4 * k]];
        for (axis, expected) in carbon.axes.iter().zip(expected) {
            for (&value, expected) in axis.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-5);
            }
        }
        assert!(carbon.anisotropic);
        assert!(!exported.ellipsoids[1].anisotropic);
        assert_eq!(carbon.color, element_color(&doc, "C"));
        let view = View::new(&doc, &model).unwrap();
        assert_eq!(carbon.center, view.rotated[0]);
        let bond = exported.bonds[0];
        assert_eq!(bond.start, view.rotated[0]);
        assert_eq!(bond.end, view.rotated[1]);
        assert_eq!(bond.radius, super::super::BOND_RADIUS);
        assert!(
            view.project(bond.middle)
                .0
                .distance(view.half_bond(0, 1).unwrap().1)
                < 1e-5
        );
        model.probability = Probability::Ninety;
        model.size *= 4.;
        let larger = geometry(&doc, &model).unwrap();
        for (before, after) in carbon.axes.iter().zip(larger.ellipsoids[0].axes) {
            assert!(
                (length(after) / length(*before) - Probability::Ninety.scale() / k).abs() < 1e-5
            );
        }
        assert_eq!(carbon.center, larger.ellipsoids[0].center);
        model.atoms[1].xyz = model.atoms[0].xyz.map(|v| v + 0.05);
        assert!(geometry(&doc, &model).unwrap().bonds.is_empty());
    }

    #[test]
    fn ortep_uses_fixed_balls_for_hydrogens_and_missing_or_invalid_adps() {
        let (doc, mut model) = thermal_model();
        let with_hydrogens = geometry(&doc, &model).unwrap();
        assert_eq!(with_hydrogens.ellipsoids.len(), 2);
        assert_eq!(with_hydrogens.balls.len(), 2);
        assert!(with_hydrogens.balls.iter().all(|ball| ball.radius == 0.18));
        model.sites[0].adp = Some(Adp::Aniso([-0.1, 0.1, 0.1, 0., 0., 0.]));
        model.sites[1].adp = None;
        let fixed = geometry(&doc, &model).unwrap();
        assert!(fixed.ellipsoids.is_empty());
        assert_eq!(fixed.balls.len(), 4);
        assert!(fixed.balls.iter().all(|ball| ball.radius == 0.18));
        model.probability = Probability::Ninety;
        assert_eq!(fixed, geometry(&doc, &model).unwrap());
    }
}
