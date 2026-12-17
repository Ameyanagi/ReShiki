//! Surface layers, adsorption sites and periodic clearance for molecular templates.
use super::{
    AdsorbateKind, AdsorbateSite, Lattice, Structure, add3, cross3, dot3, element_info,
    images::images_within, is_metal_element, len3, pair_bond_cutoff, scale3, sub3,
};

use reshiki::materials3d::{self, SurfaceSite, SurfaceSiteKind};
use std::collections::HashSet;

pub(super) struct SlabSurface<'a> {
    pub(super) atoms: Vec<(&'a str, [f64; 3])>,
    pub(super) adsorbates: HashSet<usize>,
    pub(super) gap: Option<SlabGap>,
}

/// Fractional c interval above the same substrate used to enumerate sites.
pub(super) struct SlabGap {
    pub(super) axis: [f64; 3],
    top: f64,
    next_bottom: f64,
}

impl SlabGap {
    /// Match the point to its own substrate image before applying a displacement.
    pub(super) fn headroom(&self, p: [f64; 3]) -> f64 {
        self.next_bottom - self.top - (dot3(p, self.axis) - self.top).rem_euclid(1.)
    }
}

pub(super) fn clearance(left: &str, right: &str, adsorbate: bool) -> f64 {
    let radii = f64::from(element_info(left).1) + f64::from(element_info(right).1);
    if adsorbate {
        (0.85 * radii).max(2.15)
    } else {
        0.72 * radii
    }
}

impl SlabSurface<'_> {
    /// Check proposed adsorbate atom coordinates against existing slab and adsorbate atoms.
    /// Surface chemisorption contacts allow down to `0.72 * (r_i + r_j)`, while lateral
    /// adsorbate-adsorbate contacts require at least `max(2.15 Å, 0.85 * (r_i + r_j))`.
    fn clash(
        &self,
        image: &impl Fn([f64; 3]) -> [f64; 3],
        proposed: impl Iterator<Item = AdsorbateAtomSeed>,
    ) -> Option<(String, f64)> {
        for (el, pos) in proposed {
            for (i, &(element, xyz)) in self.atoms.iter().enumerate() {
                let d = len3(image(sub3(pos, xyz)));
                let min_allowed = clearance(el, element, self.adsorbates.contains(&i));
                if d < min_allowed {
                    return Some((element.to_owned(), d));
                }
            }
        }
        None
    }

    pub(super) fn sites(&self, cell: Lattice, height: f64) -> Vec<SurfaceSite> {
        let (positions, substrate): (Vec<_>, Vec<_>) = self
            .atoms
            .iter()
            .enumerate()
            .map(|(i, &(_, p))| (p, !self.adsorbates.contains(&i)))
            .unzip();
        materials3d::adsorption_sites_on_substrate(&positions, &substrate, cell.vectors, height)
    }

    fn substrate_positions(&self) -> impl Iterator<Item = [f64; 3]> + Clone + '_ {
        self.atoms
            .iter()
            .enumerate()
            .filter_map(|(i, (_, p))| (!self.adsorbates.contains(&i)).then_some(*p))
    }
}

impl Structure {
    // Use one substrate for markers, automatic placement and site clicks.
    // Keep lattice O on ionic slabs. Even one template can outnumber the
    // substrate on a primitive metal surface.
    pub(super) fn slab_surface(&self, cell: Lattice) -> SlabSurface<'_> {
        let mut indices: HashSet<_> = self
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.adsorbate.then_some(i))
            .collect();
        if let Some(exposed) = self.outside_metal_layers(cell) {
            let coordination = self.coordination(self.bonded_images().map(|(b, _)| b));
            // Auto-bond omits K and Cs contacts. Explicit counterions still
            // identify a charged termination as part of the lattice.
            let has_cations = self
                .atoms
                .iter()
                .any(|a| !a.adsorbate && a.charge > 0 && is_metal_element(&a.element));
            // Keep a periodic overlayer in the substrate. A finite molecule
            // can also cross a boundary, so follow the actual image shifts.
            let nonmetal = |i: usize| {
                self.atoms
                    .get(i)
                    .is_some_and(|a| !is_metal_element(&a.element))
            };
            let inferred;
            let (direct, crossing) = if let Some(images) = &self.crossings {
                (&self.bonds, images)
            } else {
                let sites = (0..self.atoms.len()).filter(|&i| nonmetal(i));
                inferred = self.resolve_images(cell, &self.bonds, sites, |_, a| a.xyz, nonmetal);
                (&inferred.0, &inferred.1)
            };
            let links = direct
                .iter()
                .map(|b| (b.a, b.b, [0; 3]))
                .chain(crossing.iter().map(|b| (b.a, b.b, b.image.map(i32::from))))
                .filter(|&(i, j, _)| nonmetal(i) && nonmetal(j));
            for component in materials3d::periodic_components(self.atoms.len(), links) {
                if component.extended {
                    continue;
                }
                let group = component.sites.iter().map(|&(i, _)| i);
                let mut atoms = group
                    .clone()
                    .filter_map(|i| self.atoms.get(i).map(|a| (i, a)));
                if !atoms
                    .clone()
                    .any(|(_, a)| !is_metal_element(&a.element) && exposed(a.xyz))
                {
                    continue;
                }
                // On salts require a complete neutral molecule, keeping
                // lattice oxygen and oxyanions in the substrate.
                let ligand = coordination.ionic_metals.is_empty()
                    && !(has_cations && atoms.clone().any(|(_, a)| a.charge < 0));
                if ligand
                    || (group.len() > 1
                        && atoms.all(|(i, a)| {
                            a.charge == 0
                                && (a.element == "H" || coordination.molecular.contains(&i))
                        }))
                {
                    indices.extend(group);
                }
            }
        }
        let atoms: Vec<_> = self
            .atoms
            .iter()
            .map(|a| (a.element.as_str(), a.xyz))
            .collect();
        let mut surface = SlabSurface {
            atoms,
            adsorbates: indices,
            gap: None,
        };
        // Unwrap the stack around the displayed top substrate image.
        // A whole c shift also preserves lateral shear in tilted cells.
        let Some(origin) = self.slab_gap_origin() else {
            return surface;
        };
        let Some([_, _, normal]) = cell.reciprocal() else {
            return surface;
        };
        let layer = |p| dot3(p, normal) / std::f64::consts::TAU - origin;
        let top = surface
            .substrate_positions()
            .map(layer)
            .max_by(|a, b| a.rem_euclid(1.).total_cmp(&b.rem_euclid(1.)));
        if let Some(top) = top {
            for (_, p) in &mut surface.atoms {
                *p = add3(*p, scale3(cell.vectors[2], top.floor() - layer(*p).floor()));
            }
            // In this unwrapped image the next substrate begins exactly one
            // repeat above the lowest substrate atom, even in a sheared cell.
            let axis = scale3(normal, std::f64::consts::TAU.recip());
            let bottom = surface
                .substrate_positions()
                .map(|p| dot3(p, axis))
                .fold(f64::INFINITY, f64::min);
            surface.gap = Some(SlabGap {
                axis,
                top: top + origin,
                next_bottom: bottom + 1.,
            });
        }
        surface
    }

    /// Choose a free site and orient the template once for preview and placement.
    pub(in super::super) fn resolve_adsorbate_site(
        &self,
        site: AdsorbateSite,
        adsorbate: AdsorbateKind,
        height_ang: f64,
        tilt_deg: f64,
    ) -> Result<([f64; 3], [f64; 3], OrientedAdsorbate), String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        if self.atoms.is_empty() {
            return Err("Slab has no surface atoms.".into());
        }
        let n_hat = cell.surface_normal()?;
        let template = OrientedAdsorbate::new(cell, n_hat, adsorbate, tilt_deg)?;
        let surface = self.slab_surface(cell);
        let image = materials3d::minimum_image_search(Some(cell.vectors));
        let (site_surf, base) = surface.resolve_site(cell, site, height_ang, |base| {
            surface.clash(&image, template.at(base)).is_some()
        })?;
        Ok((site_surf, base, template))
    }
}

impl SlabSurface<'_> {
    pub(super) fn resolve_site(
        &self,
        cell: Lattice,
        site: AdsorbateSite,
        height_ang: f64,
        clashes: impl Fn([f64; 3]) -> bool,
    ) -> Result<([f64; 3], [f64; 3]), String> {
        if !height_ang.is_finite() {
            return Err("Enter a finite height.".into());
        }
        let n_hat = cell.surface_normal()?;
        let h = height_ang.clamp(0.8, 5.0);
        // Find the top substrate layer along the oriented surface normal `n_hat`.
        let substrate = self.substrate_positions();
        let max_h = substrate
            .clone()
            .map(|p| dot3(p, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        let cell_mid = cell.center();
        let lateral_dist_to_mid = |pt: [f64; 3]| -> f64 {
            len3(sub3(
                sub3(pt, scale3(n_hat, dot3(pt, n_hat))),
                sub3(cell_mid, scale3(n_hat, dot3(cell_mid, n_hat))),
            ))
        };
        let site_clashes = |p| clashes(add3(p, scale3(n_hat, h)));

        // Top sites only need a linear scan. Bridge and hollow placement
        // use the same periodic neighbors and centers as the clickable markers.
        let mut ordered: Vec<_> = match site {
            AdsorbateSite::Top => substrate
                .filter(|p| max_h - dot3(*p, n_hat) < materials3d::LAYER_TOLERANCE)
                .collect(),
            AdsorbateSite::Bridge | AdsorbateSite::Hollow => self
                .sites(cell, h)
                .into_iter()
                .filter(|candidate| {
                    matches!(
                        (site, candidate.kind),
                        (AdsorbateSite::Bridge, SurfaceSiteKind::Bridge)
                            | (
                                AdsorbateSite::Hollow,
                                SurfaceSiteKind::HollowFcc
                                    | SurfaceSiteKind::HollowHcp
                                    | SurfaceSiteKind::Hollow4Fold
                            )
                    )
                })
                .map(|candidate| sub3(candidate.position, scale3(n_hat, h)))
                .collect(),
        };
        if ordered.is_empty() {
            return Err(format!(
                "No {} sites found on the surface.",
                site.label().to_ascii_lowercase()
            ));
        }
        ordered.sort_by(|a, b| lateral_dist_to_mid(*a).total_cmp(&lateral_dist_to_mid(*b)));
        let Some(site_surf) = ordered.into_iter().find(|&p| !site_clashes(p)) else {
            return Err(format!(
                "All {} sites are occupied or clash with existing atoms at {h:.2} Å — adjust the height or enlarge the cell.",
                site.label().to_ascii_lowercase()
            ));
        };

        let base = add3(site_surf, scale3(n_hat, h));
        Ok((site_surf, base))
    }
}

impl Structure {
    /// Place a catalysis adsorbate on the top layer of a periodic slab (`Top`, `Bridge`, `Hollow`).
    pub(in super::super) fn place_adsorbate_on_slab(
        &mut self,
        site: AdsorbateSite,
        adsorbate: AdsorbateKind,
        height_ang: f64,
        tilt_deg: f64,
    ) -> Result<Vec<usize>, String> {
        let (_, base, template) =
            self.resolve_adsorbate_site(site, adsorbate, height_ang, tilt_deg)?;
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        Ok(self.insert_adsorbate(cell, base, template))
    }

    /// Place an adsorbate directly at a specific enumerated surface site position & normal.
    pub(in super::super) fn place_adsorbate_at_position(
        &mut self,
        base: [f64; 3],
        normal: [f64; 3],
        adsorbate: AdsorbateKind,
        tilt_deg: f64,
    ) -> Result<Vec<usize>, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        if !base.iter().all(|v| v.is_finite())
            || !normal.iter().all(|v| v.is_finite())
            || !tilt_deg.is_finite()
        {
            return Err("Adsorbate site coordinates and tilt must be finite.".into());
        }
        let n_len = len3(normal);
        let n_hat = if n_len > 1e-8 {
            scale3(normal, 1.0 / n_len)
        } else {
            [0.0, 0.0, 1.0]
        };
        let template = OrientedAdsorbate::new(cell, n_hat, adsorbate, tilt_deg)?;
        let surface = self.slab_surface(cell);
        if let Some((el, dist)) = surface.clash(
            &materials3d::minimum_image_search(Some(cell.vectors)),
            template.at(base),
        ) {
            return Err(format!(
                "Cannot place {} here: clashes with {el} at {dist:.2} Å — raise height or pick another site.",
                adsorbate.label()
            ));
        }

        Ok(self.insert_adsorbate(cell, base, template))
    }

    fn insert_adsorbate(
        &mut self,
        cell: Lattice,
        base: [f64; 3],
        template: OrientedAdsorbate,
    ) -> Vec<usize> {
        let start = self.atoms.len();
        let added = template
            .at(base)
            .map(|(el, pos)| self.add_atom(el, pos, None))
            .collect();
        for atom in self.atoms.iter_mut().skip(start) {
            atom.adsorbate = true;
        }
        for (a, b, order) in template.bonds {
            self.set_bond_order(start + a, start + b, order);
        }
        // Only infer contacts between the template and the surface. Several
        // neighbors can be different images of the same substrate site.
        let (mut contacts, _) = self.detected_bonds(start);
        contacts.retain(|b| b.a < start);
        self.extend_periodic_bonds(cell, &contacts, 0..0);
        added
    }

    /// Only offer a site if the selected template would fit there.
    pub(in super::super) fn enumerated_adsorption_sites(
        &self,
        height_ang: f64,
        kind: AdsorbateKind,
        tilt_deg: f64,
    ) -> Result<Vec<SurfaceSite>, String> {
        let cell = self.cell.ok_or("Enable a periodic slab to show sites.")?;
        if self.atoms.len() > 260 {
            return Err("Show sites supports slabs with up to 260 atoms.".into());
        }
        let normal = cell.surface_normal()?;
        let template = OrientedAdsorbate::new(cell, normal, kind, tilt_deg)?;
        let surface = self.slab_surface(cell);
        let image = materials3d::minimum_image_search(Some(cell.vectors));
        let mut sites = surface.sites(cell, height_ang.clamp(0.8, 5.));
        for site in &mut sites {
            site.occupied = surface.clash(&image, template.at(site.position)).is_some();
        }
        Ok(sites)
    }
}

/// Relative positions are independent of the chosen site. Check copies
/// before searching the surface so moving the anchor cannot hide a clash.
pub(in super::super) struct OrientedAdsorbate {
    offsets: Vec<AdsorbateAtomSeed>,
    bonds: Vec<AdsorbateBondSeed>,
}

pub(super) fn surface_axes(
    cell: Lattice,
    normal: [f64; 3],
    tilt_deg: f64,
    azimuth_deg: f64,
) -> Result<[[f64; 3]; 3], String> {
    let a = cell.vectors[0];
    let tangent = sub3(a, scale3(normal, dot3(a, normal)));
    let length = len3(tangent);
    if length < 1e-8 {
        return Err("The adsorption normal must not be parallel to the first cell vector.".into());
    }
    let t1 = super::rotate_around_axis(
        scale3(tangent, 1. / length),
        normal,
        azimuth_deg.to_radians(),
    );
    let t2 = cross3(normal, t1);
    let (sin, cos) = tilt_deg.clamp(-75., 75.).to_radians().sin_cos();
    let axis_z = add3(scale3(normal, cos), scale3(t1, sin));
    let axis_x = sub3(scale3(t1, cos), scale3(normal, sin));
    Ok([axis_x, t2, axis_z])
}

impl OrientedAdsorbate {
    fn new(
        cell: Lattice,
        normal: [f64; 3],
        kind: AdsorbateKind,
        tilt_deg: f64,
    ) -> Result<Self, String> {
        let reciprocal = cell.reciprocal().ok_or("Degenerate slab surface vectors")?;
        let [axis_x, t2, axis_z] = surface_axes(cell, normal, tilt_deg, 0.)?;
        let (mut offsets, bonds) = adsorbate_template(kind);
        for (_, p) in &mut offsets {
            let [x, y, z] = *p;
            *p = add3(scale3(axis_x, x), add3(scale3(t2, y), scale3(axis_z, z)));
        }
        for (i, &(left, p)) in offsets.iter().enumerate() {
            for &(right, q) in offsets.iter().skip(i) {
                let cutoff = pair_bond_cutoff(left, right);
                if let Some((_, d)) = images_within(cell, reciprocal, sub3(q, p), cutoff)
                    .find(|(image, _)| *image != [0; 3])
                {
                    return Err(format!(
                        "{kind} would touch its periodic copy ({left}–{right} at {d:.2} Å). Change the tilt or bake a larger supercell."
                    ));
                }
            }
        }
        Ok(Self { offsets, bonds })
    }

    fn at(&self, base: [f64; 3]) -> impl Iterator<Item = AdsorbateAtomSeed> + '_ {
        self.offsets.iter().map(move |&(el, p)| (el, add3(base, p)))
    }
}

type AdsorbateAtomSeed = (&'static str, [f64; 3]);
type AdsorbateBondSeed = (usize, usize, u8);

fn adsorbate_template(
    adsorbate: AdsorbateKind,
) -> (Vec<AdsorbateAtomSeed>, Vec<AdsorbateBondSeed>) {
    match adsorbate {
        AdsorbateKind::Co => (
            vec![("C", [0.0, 0.0, 0.0]), ("O", [0.0, 0.0, 1.15])],
            vec![(0, 1, 3)],
        ),
        AdsorbateKind::H2o => (
            vec![
                ("O", [0.0, 0.0, 0.0]),
                ("H", [0.76, 0.0, 0.58]),
                ("H", [-0.76, 0.0, 0.58]),
            ],
            vec![(0, 1, 1), (0, 2, 1)],
        ),
        AdsorbateKind::Oh => (
            vec![("O", [0.0, 0.0, 0.0]), ("H", [0.0, 0.0, 0.97])],
            vec![(0, 1, 1)],
        ),
        AdsorbateKind::O => (vec![("O", [0.0, 0.0, 0.0])], vec![]),
        AdsorbateKind::H => (vec![("H", [0.0, 0.0, 0.0])], vec![]),
        AdsorbateKind::Ooh => (
            vec![
                ("O", [0.0, 0.0, 0.0]),
                ("O", [0.95, 0.0, 1.05]),
                // Point H away from the surface and the neighboring
                // O image in a primitive cell, preserving the O–O–H bend.
                ("H", [0.32, 0.0, 1.79]),
            ],
            vec![(0, 1, 1), (1, 2, 1)],
        ),
        AdsorbateKind::Nh3 => (
            vec![
                ("N", [0.0, 0.0, 0.0]),
                ("H", [0.94, 0.0, 0.38]),
                ("H", [-0.47, 0.81, 0.38]),
                ("H", [-0.47, -0.81, 0.38]),
            ],
            vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
        ),
        AdsorbateKind::Ch3 => (
            vec![
                ("C", [0.0, 0.0, 0.0]),
                ("H", [1.03, 0.0, 0.36]),
                ("H", [-0.51, 0.89, 0.36]),
                ("H", [-0.51, -0.89, 0.36]),
            ],
            vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
        ),
    }
}
