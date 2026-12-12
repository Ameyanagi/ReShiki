//! Surface layers, adsorption sites and periodic clearance for molecular templates.
use super::{
    AdsorbateKind, AdsorbateSite, Lattice, Structure, add3, bfs_component, cross3, dot3,
    element_info, images::images_within, is_metal_element, len3, pair_bond_cutoff, scale3, sub3,
};

use reshiki::materials3d::{self, SurfaceSite, SurfaceSiteKind};
use std::collections::HashSet;

pub(super) struct SlabSurface<'a> {
    pub(super) atoms: Vec<(&'a str, [f64; 3])>,
    pub(super) adsorbates: HashSet<usize>,
}

impl SlabSurface<'_> {
    fn sites(&self, cell: Lattice, height: f64) -> Vec<SurfaceSite> {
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
            let metallic = coordination.ionic_metals.is_empty();
            // On metals an exposed ligand can include elements beyond the
            // template palette. On salts, require a complete neutral molecule
            // so lattice oxygen and oxyanions remain part of the substrate.
            let graph = self.nonmetal_adjacency(self.adjacency());
            let mut seen = HashSet::new();
            for (i, atom) in self.atoms.iter().enumerate() {
                if is_metal_element(&atom.element) || seen.contains(&i) || !exposed(atom.xyz) {
                    continue;
                }
                let group = bfs_component(&graph, i, None);
                seen.extend(group.iter().copied());
                if metallic
                    || (group.len() > 1
                        && group.iter().all(|&j| {
                            self.atoms.get(j).is_some_and(|a| {
                                a.charge == 0
                                    && (a.element == "H" || coordination.molecular.contains(&j))
                            })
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
        let h = height_ang.clamp(0.8, 5.0);
        // Find the top substrate layer along the oriented surface normal `n_hat`.
        let surface = self.slab_surface(cell);
        let substrate = surface.substrate_positions();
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
        let image = materials3d::minimum_image_search(Some(cell.vectors));
        let site_clashes = |pt: [f64; 3]| -> bool {
            let base = add3(pt, scale3(n_hat, h));
            Self::adsorbate_clash(&surface.atoms, &image, n_hat, max_h, template.at(base)).is_some()
        };

        // Top sites only need a linear scan. Bridge and hollow placement
        // use the same periodic neighbors and centers as the clickable markers.
        let mut ordered: Vec<_> = match site {
            AdsorbateSite::Top => substrate
                .filter(|p| max_h - dot3(*p, n_hat) < materials3d::LAYER_TOLERANCE)
                .collect(),
            AdsorbateSite::Bridge | AdsorbateSite::Hollow => surface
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
                "All {} sites are occupied or clash with existing atoms at {h:.2} Å — expand the supercell or raise height.",
                site.label().to_ascii_lowercase()
            ));
        };

        let base = add3(site_surf, scale3(n_hat, h));
        Ok((site_surf, base, template))
    }

    /// Check proposed adsorbate atom coordinates against existing slab and adsorbate atoms.
    /// Surface chemisorption contacts allow down to `0.72 * (r_i + r_j)`, while lateral
    /// adsorbate-adsorbate contacts above the top metal plane require at least `max(2.15 Å, 0.85 * (r_i + r_j))`.
    fn adsorbate_clash(
        surface: &[(&str, [f64; 3])],
        image: &impl Fn([f64; 3]) -> [f64; 3],
        n_hat: [f64; 3],
        max_surface_h: f64,
        proposed: impl Iterator<Item = AdsorbateAtomSeed>,
    ) -> Option<(String, f64)> {
        for (el, pos) in proposed {
            let ri = f64::from(element_info(el).1);
            for &(element, xyz) in surface {
                let rj = f64::from(element_info(element).1);
                let d = len3(image(sub3(pos, xyz)));
                let is_upper_adsorbate =
                    dot3(xyz, n_hat) > max_surface_h + Self::SURFACE_TOLERANCE_ANG;
                let min_allowed = if is_upper_adsorbate {
                    (0.85 * (ri + rj)).max(2.15)
                } else {
                    0.72 * (ri + rj)
                };
                if d < min_allowed {
                    return Some((element.to_owned(), d));
                }
            }
        }
        None
    }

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
        let ref_surface_h = surface
            .substrate_positions()
            .map(|p| dot3(p, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        if let Some((el, dist)) = Self::adsorbate_clash(
            &surface.atoms,
            &materials3d::minimum_image_search(Some(cell.vectors)),
            n_hat,
            ref_surface_h,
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
        let max_h = surface
            .substrate_positions()
            .map(|p| dot3(p, normal))
            .fold(f64::NEG_INFINITY, f64::max);
        let image = materials3d::minimum_image_search(Some(cell.vectors));
        let mut sites = surface.sites(cell, height_ang.clamp(0.8, 5.));
        for site in &mut sites {
            site.occupied = Self::adsorbate_clash(
                &surface.atoms,
                &image,
                normal,
                max_h,
                template.at(site.position),
            )
            .is_some();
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

impl OrientedAdsorbate {
    fn new(
        cell: Lattice,
        normal: [f64; 3],
        kind: AdsorbateKind,
        tilt_deg: f64,
    ) -> Result<Self, String> {
        let reciprocal = cell.reciprocal().ok_or("Degenerate slab surface vectors")?;
        let a = cell.vectors[0];
        let tangent = sub3(a, scale3(normal, dot3(a, normal)));
        let length = len3(tangent);
        if length < 1e-8 {
            return Err(
                "The adsorption normal must not be parallel to the first cell vector.".into(),
            );
        }
        let t1 = scale3(tangent, 1. / length);
        let t2 = cross3(normal, t1);
        let (sin, cos) = tilt_deg.clamp(-75., 75.).to_radians().sin_cos();
        let axis_z = add3(scale3(normal, cos), scale3(t1, sin));
        let axis_x = sub3(scale3(t1, cos), scale3(normal, sin));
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
