//! Static molecular solids shared by the 3D file exporters.
//!
//! Coordinates and radii are in ångström, in the current view's right-handed
//! frame: x right, y up and z toward the viewer. Page placement, zoom,
//! perspective, shading, labels, overlays, orbital surfaces and crystal
//! repetitions are not part of the exported molecular geometry.

use super::{
    BLACK, Document, MAX_ATOMS, MAX_COORDINATE, Model3d, Style, WIRE_RADIUS, crystal, dot,
    element_color, float, heavy_center, mix, rgb, rotate, sticks, sub,
};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub balls: Vec<Ball>,
    pub bonds: Vec<Stick>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ball {
    pub center: [f32; 3],
    pub radius: f32,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stick {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub radius: f32,
    pub start_color: [u8; 3],
    pub end_color: [u8; 3],
}

/// Extract the stored conformer's visible atoms and bonds without recalculating
/// chemistry. Frozen generated elements and bonds take precedence over live
/// drawing edits; legacy models use their linked drawing chemistry.
///
/// Stick uses spheres at joints to make continuous rounded 3D sticks. Wireframe
/// uses 0.02 Å cylinders, with twice that radius for isolated atom dots. These
/// radii stay fixed when the model's frame is resized on the page. Thermal
/// ellipsoids require a different solid representation and return an error.
pub fn geometry(doc: &Document, model: &Model3d) -> Result<Geometry, String> {
    if model.style == Style::Ellipsoids {
        return Err(
            "Thermal ellipsoid export is not supported. Choose Ball & Stick, Stick, Wireframe or Space Filling."
                .into(),
        );
    }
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
    let bonds: Vec<_> = sticks(doc, model, &shown)
        .ok_or("Invalid 3D model hydrogen parent")?
        .into_iter()
        // A coincident pair has no cylinder axis; its atom balls still export.
        .filter(|&(a, b)| {
            rotated.get(a).zip(rotated.get(b)).is_some_and(|(a, b)| {
                let d = sub(*a, *b);
                dot(d, d) > 1e-12
            })
        })
        .collect();
    let bonded: HashSet<_> = bonds.iter().flat_map(|&(a, b)| [a, b]).collect();
    let balls = points
        .iter()
        .zip(&rotated)
        .zip(&colors)
        .zip(&shown)
        .enumerate()
        .filter_map(|(i, ((((symbol, _), &center), &color), &shown))| {
            if !shown || model.style == Style::Wireframe && bonded.contains(&i) {
                return None;
            }
            Some(Ball {
                center,
                radius: if model.style == Style::Wireframe {
                    2. * WIRE_RADIUS
                } else {
                    model.style.atom_radius(symbol)
                },
                color,
            })
        })
        .collect();
    let radius = if model.style == Style::Wireframe {
        WIRE_RADIUS
    } else {
        model.style.bond_radius()
    };
    let bonds = bonds
        .into_iter()
        .filter_map(|(a, b)| {
            Some(Stick {
                start: *rotated.get(a)?,
                end: *rotated.get(b)?,
                radius,
                start_color: *colors.get(a)?,
                end_color: *colors.get(b)?,
            })
        })
        .collect();
    Ok(Geometry { balls, bonds })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        canvas_theme::ColorTheme,
        document::Point,
        models3d::{Cell, ForceField, Hydrogen, Hydrogens, Placed, Site},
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
        doc.color_theme = ColorTheme::Publication;
        let geometry = geometry(&doc, &legacy).unwrap();
        assert_eq!(geometry.balls.len(), 2);
        assert_eq!(geometry.bonds.len(), 1);
        assert_eq!(geometry.balls[0].center, [-1., 0., 0.]);
        assert_eq!(geometry.balls[1].color, element_color(&doc, "O"));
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
        assert!(wire.balls.is_empty());
        assert_eq!(wire.bonds[0].radius, WIRE_RADIUS);
        assert_eq!(
            wire.bonds[0].start_color,
            rgb(mix(float(element_color(&doc, "C")), BLACK, 0.35))
        );
        model.atoms[1].xyz = model.atoms[0].xyz;
        let coincident = geometry(&doc, &model).unwrap();
        assert!(coincident.bonds.is_empty());
        assert_eq!(coincident.balls.len(), 2);
        assert_eq!(coincident.balls[0].radius, 2. * WIRE_RADIUS);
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
    fn malformed_geometry_and_unsupported_ellipsoids_return_errors() {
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
        bad = model;
        bad.style = Style::Ellipsoids;
        assert!(
            geometry(&doc, &bad)
                .unwrap_err()
                .contains("Choose Ball & Stick")
        );
    }
}
