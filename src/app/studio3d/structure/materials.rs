//! Periodic cell construction, Miller slabs, adsorption and crystal modifications.
use super::{
    AdsorbateKind, AdsorbateSite, Atom3, Bond3, ImageBond, Lattice, MAX_STUDIO_ATOMS, Preset,
    SolventKind, Structure, add3, atom, clean_element, cross3, dot3, element_info, len3,
    lookup_atomic_number, rotate_around_axis, scale3, sub3,
};

impl Structure {
    /// Exact primitive interplanar spacing `d_hkl` in Ångström for Miller indices `(h, k, l)`.
    pub(in super::super) fn miller_d_spacing(&self, h: i32, k: i32, l: i32) -> Option<f64> {
        let cell = self.cell?;
        let g = gcd_i64(gcd_i64(i64::from(h), i64::from(k)), i64::from(l));
        if g == 0 {
            return None;
        }
        let (hr, kr, lr) = (i64::from(h) / g, i64::from(k) / g, i64::from(l) / g);
        let recip = cell.reciprocal()?;
        let n_vec = add3(
            scale3(recip[0], hr as f64),
            add3(scale3(recip[1], kr as f64), scale3(recip[2], lr as f64)),
        );
        let n_len = len3(n_vec);
        (n_len > 1e-9).then_some(std::f64::consts::TAU / n_len)
    }

    pub(in super::super) fn bake_supercell(&mut self, repeat: [u8; 3]) -> Result<usize, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic unit cell before baking a supercell.".into());
        };
        let r = repeat.map(|v| v.clamp(1, 6));
        let factor = usize::from(r[0]) * usize::from(r[1]) * usize::from(r[2]);
        if factor <= 1 {
            return Err("Set supercell repeats above 1×1×1 to bake.".into());
        }
        let target_count = self.atoms.len().saturating_mul(factor);
        if target_count > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Supercell would have {target_count} atoms (limit {MAX_STUDIO_ATOMS})."
            ));
        }
        // Resolve any inferred images once in the original lattice. Guessing
        // neighbors after replication would lose bond orders and manual edits.
        self.store_periodic_bonds();
        let mut new_atoms = Vec::with_capacity(target_count);
        let mut bonds = Vec::with_capacity(self.bonds.len() * factor);
        let mut crossings = Vec::new();
        let [nx, ny, nz] = r.map(i32::from);
        for ix in 0..nx {
            for iy in 0..ny {
                for iz in 0..nz {
                    let offset = new_atoms.len();
                    let shift = cell.cartesian([ix, iy, iz].map(f64::from));
                    for atom in &self.atoms {
                        new_atoms.push(Atom3 {
                            xyz: add3(atom.xyz, shift),
                            source: if offset == 0 { atom.source } else { None },
                            ..atom.clone()
                        });
                    }
                    bonds.extend(self.bonds.iter().map(|bond| Bond3 {
                        a: offset + bond.a,
                        b: offset + bond.b,
                        order: bond.order,
                    }));
                    for edge in self.crossings.iter().flatten() {
                        // The remainder locates the partner in this supercell.
                        // The quotient identifies its image, also for negative shifts.
                        let [dx, dy, dz] = edge.image.map(i32::from);
                        let (x, y, z) = (ix + dx, iy + dy, iz + dz);
                        let copy =
                            (x.rem_euclid(nx) * ny + y.rem_euclid(ny)) * nz + z.rem_euclid(nz);
                        let image =
                            [x.div_euclid(nx), y.div_euclid(ny), z.div_euclid(nz)].map(|v| v as i8);
                        let a = offset + edge.a;
                        let b = copy as usize * self.atoms.len() + edge.b;
                        if image == [0; 3] {
                            bonds.push(Bond3::normalized(a, b, edge.order));
                        } else {
                            crossings.push(ImageBond {
                                a,
                                b,
                                image,
                                order: edge.order,
                            });
                        }
                    }
                }
            }
        }
        self.atoms = new_atoms;
        self.bonds = bonds;
        self.crossings = Some(crossings);
        self.display_formula = None;
        self.cell = Some(cell.scaled(r));
        let mut note = format!(
            "Baked {}×{}×{} supercell ({} atoms).",
            r[0],
            r[1],
            r[2],
            self.atoms.len()
        );
        if !self.constraints.is_empty() {
            note.push_str(" Internal constraints apply to the original cell only.");
        }
        self.notes.push(note);
        Ok(self.atoms.len())
    }

    /// Lattice-compatible Miller-index `(h k l)` slab cleaver using an exact unimodular
    /// integer surface basis `(v1, v2, u3)` so lateral seams tile cleanly for any `(h, k, l)`.
    pub(in super::super) fn cleave_miller_slab(
        &mut self,
        h: i32,
        k: i32,
        l: i32,
        layers: u8,
        vacuum_angstrom: f64,
    ) -> Result<usize, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic crystal cell before cleaving a surface slab.".into());
        };
        let g_all = gcd_i64(gcd_i64(i64::from(h), i64::from(k)), i64::from(l));
        if g_all == 0 {
            return Err("Miller indices (h, k, l) cannot all be zero.".into());
        }
        let (hr, kr, lr) = (
            i64::from(h) / g_all,
            i64::from(k) / g_all,
            i64::from(l) / g_all,
        );
        let recip = cell
            .reciprocal()
            .ok_or_else(|| "Degenerate unit cell.".to_owned())?;
        let n_vec = add3(
            scale3(recip[0], hr as f64),
            add3(scale3(recip[1], kr as f64), scale3(recip[2], lr as f64)),
        );
        let n_len = len3(n_vec);
        if n_len < 1e-6 {
            return Err("Invalid Miller plane normal.".into());
        }
        let n_hat = scale3(n_vec, 1.0 / n_len);
        let d_hkl = std::f64::consts::TAU / n_len;
        if !d_hkl.is_finite() || d_hkl < 1e-4 {
            return Err("Interplanar spacing is too small to cleave.".into());
        }
        let n_layers = layers.clamp(1, 12);
        let slab_thick = d_hkl * f64::from(n_layers);
        let vac = vacuum_angstrom.clamp(4.0, 30.0);

        // Construct unimodular integer triple (v1, v2, u3) where v1 and v2 span the (h k l)
        // plane and u3 advances by exactly one primitive d_hkl step along the surface normal.
        let (iv1, iv2, iu3) = miller_plane_unimodular_basis(hr, kr, lr)?;
        let raw_t1 = cell.cartesian([iv1[0] as f64, iv1[1] as f64, iv1[2] as f64]);
        let raw_t2 = cell.cartesian([iv2[0] as f64, iv2[1] as f64, iv2[2] as f64]);
        let u3_cart = cell.cartesian([iu3[0] as f64, iu3[1] as f64, iu3[2] as f64]);
        let (t1, mut t2) = gauss_reduce_2d(raw_t1, raw_t2);
        if len3(cross3(t1, t2)) < 1e-6 * len3(t1) * len3(t2) {
            return Err("Degenerate surface spanning basis.".into());
        }

        // Ensure right-handed frame with surface normal pointing +z.
        if dot3(cross3(t1, t2), n_hat) < 0.0 {
            t2 = scale3(t2, -1.0);
        }

        // Orthonormal display basis: e_x along t1, e_z along n_hat, e_y = e_z × e_x.
        let ex = scale3(t1, 1.0 / len3(t1).max(1e-6));
        let ez = n_hat;
        let ey = cross3(ez, ex);
        let a_vec = [dot3(t1, ex), dot3(t1, ey), 0.0];
        let b_vec = [dot3(t2, ex), dot3(t2, ey), 0.0];
        let c_vec = [0.0, 0.0, slab_thick + vac];
        let new_cell = Lattice {
            vectors: [a_vec, b_vec, c_vec],
        };

        // Enumerate exact periodic images along u3 (since det([v1, v2, u3]) = ±1, every bulk
        // lattice translation decomposes uniquely into in-plane repeats plus n3 * u3).
        let z_eps = (d_hkl * 1e-3).min(1e-3);
        let dup_tol = (d_hkl * 0.25).clamp(1e-3, 0.35);
        let mut slab_atoms: Vec<Atom3> = Vec::new();
        for atom in &self.atoms {
            let layer_f = dot3(atom.xyz, ez) / d_hkl;
            let n3_start = (-layer_f).floor() as i64 - 1;
            let n3_end = (f64::from(n_layers) - layer_f).ceil() as i64 + 1;
            for n3 in n3_start..=n3_end {
                let p = add3(atom.xyz, scale3(u3_cart, n3 as f64));
                let local = [dot3(p, ex), dot3(p, ey), dot3(p, ez)];
                if local[2] < -z_eps || local[2] >= slab_thick - z_eps {
                    continue;
                }
                let Some(mut frac) = new_cell.fractional(local) else {
                    continue;
                };
                frac[0] = frac[0].rem_euclid(1.0);
                frac[1] = frac[1].rem_euclid(1.0);
                let cart_xy = new_cell.cartesian([frac[0], frac[1], 0.0]);
                let z_rel = local[2].max(0.0);
                let candidate = [cart_xy[0], cart_xy[1], z_rel + vac * 0.5];
                let dup = slab_atoms
                    .iter()
                    .any(|a| len3(new_cell.minimum_image(a.xyz, candidate)) < dup_tol);
                if !dup {
                    if slab_atoms.len() >= MAX_STUDIO_ATOMS {
                        return Err(format!(
                            "Cleaved slab exceeds the {MAX_STUDIO_ATOMS}-atom limit; reduce layers or bulk cell size."
                        ));
                    }
                    slab_atoms.push(Atom3 {
                        xyz: candidate,
                        source: None,
                        frozen: z_rel < d_hkl - z_eps,
                        ..atom.clone()
                    });
                }
            }
        }
        if slab_atoms.is_empty() {
            return Err("No atoms landed inside that slab slice — try increasing layers.".into());
        }
        // Replication, deduplication and the new vacuum gap break bulk site mappings.
        if !self.constraints.is_empty() {
            self.constraints.clear();
            self.notes.push(
                "Cleared internal freezes and scans because cleaving changed the slab sites."
                    .into(),
            );
        }
        self.atoms = slab_atoms;
        self.display_formula = None;
        self.cell = Some(new_cell);
        self.slab = true;
        self.space_group = Some(format!("({hr}{kr}{lr}) slab"));
        self.name = format!("{} ({hr}{kr}{lr}) slab", self.formula_unicode());
        self.detect_bonds();
        Ok(self.atoms.len())
    }

    pub(in super::super) fn add_vacuum_slab(
        &mut self,
        axis: usize,
        vacuum_angstrom: f64,
    ) -> Result<(), String> {
        let Some(mut cell) = self.cell else {
            return Err("Enable a periodic unit cell to add vacuum.".into());
        };
        if !vacuum_angstrom.is_finite() || vacuum_angstrom <= 0.0 {
            return Err("Vacuum thickness must be positive.".into());
        }
        let reciprocal = cell.reciprocal().ok_or("Degenerate unit cell.")?;
        let (&normal, vector) = reciprocal
            .get(axis)
            .zip(cell.vectors.get_mut(axis))
            .ok_or("Invalid lattice axis.")?;
        let extension = scale3(normal, vacuum_angstrom / len3(normal));
        self.store_periodic_bonds();
        // A wrapped slab can have internal bonds across the old c face.
        // Move the cut to the vacuum before deciding which images to drop.
        if axis == 2
            && let Some(origin) = self.slab_gap_origin()
        {
            let coords: Vec<_> = self
                .atoms
                .iter()
                .map(|a| {
                    let z = dot3(a.xyz, normal) / std::f64::consts::TAU;
                    let shift = (z - origin).rem_euclid(1.) - z;
                    add3(a.xyz, scale3(*vector, shift))
                })
                .collect();
            self.apply_frame(&coords, None);
        }
        if let Some(images) = &mut self.crossings {
            images.retain(|edge| edge.image.get(axis) == Some(&0));
        }
        *vector = add3(*vector, extension);
        let shift = scale3(extension, 0.5);
        for atom in &mut self.atoms {
            atom.xyz = add3(atom.xyz, shift);
        }
        self.cell = Some(cell);
        self.slab |= axis == 2;
        Ok(())
    }

    pub(in super::super) fn center_in_cell_or_origin(&mut self) {
        if self.atoms.is_empty() {
            return;
        }
        let n = self.atoms.len() as f64;
        let mean = self.atoms.iter().fold([0.0; 3], |acc, a| add3(acc, a.xyz));
        let centroid = scale3(mean, 1.0 / n);
        let target = self.cell.map_or([0.0; 3], |c| c.center());
        let shift = sub3(target, centroid);
        for atom in &mut self.atoms {
            atom.xyz = add3(atom.xyz, shift);
        }
    }

    pub(in super::super) fn enable_default_cell(&mut self) {
        if self.cell.is_some() {
            return;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for atom in &self.atoms {
            lo = [
                lo[0].min(atom.xyz[0]),
                lo[1].min(atom.xyz[1]),
                lo[2].min(atom.xyz[2]),
            ];
            hi = [
                hi[0].max(atom.xyz[0]),
                hi[1].max(atom.xyz[1]),
                hi[2].max(atom.xyz[2]),
            ];
        }
        let span = if self.atoms.is_empty() {
            [10.0; 3]
        } else {
            [
                (hi[0] - lo[0] + 6.0).max(8.0),
                (hi[1] - lo[1] + 6.0).max(8.0),
                (hi[2] - lo[2] + 6.0).max(8.0),
            ]
        };
        self.cell = Some(Lattice {
            vectors: [
                [span[0], 0.0, 0.0],
                [0.0, span[1], 0.0],
                [0.0, 0.0, span[2]],
            ],
        });
        self.space_group = Some("P1".into());
        self.center_in_cell_or_origin();
    }

    // Match the automatic placement convention for light adsorbates.
    fn substrate_positions(surface: &[(&str, [f64; 3])]) -> impl Iterator<Item = [f64; 3]> + Clone {
        let all_light = surface.iter().all(|(el, _)| super::is_template_element(el));
        surface
            .iter()
            .filter(move |(el, _)| all_light || !super::is_template_element(el))
            .map(|(_, p)| *p)
    }

    /// Read the slab as one continuous stack, with the exposed surface
    /// in its displayed image. Move by whole c vectors, including their
    /// in-plane component for a tilted cell. Never move the source atoms.
    pub(super) fn surface_atoms(&self, cell: Lattice) -> Vec<(&str, [f64; 3])> {
        let mut atoms: Vec<_> = self
            .atoms
            .iter()
            .map(|a| (a.element.as_str(), a.xyz))
            .collect();
        let Some(origin) = self.slab_gap_origin() else {
            return atoms;
        };
        let Some([_, _, normal]) = cell.reciprocal() else {
            return atoms;
        };
        let layer = |p| dot3(p, normal) / std::f64::consts::TAU - origin;
        let top = Self::substrate_positions(&atoms)
            .map(layer)
            .max_by(|a, b| a.rem_euclid(1.).total_cmp(&b.rem_euclid(1.)));
        if let Some(top) = top {
            for (_, p) in &mut atoms {
                *p = add3(*p, scale3(cell.vectors[2], top.floor() - layer(*p).floor()));
            }
        }
        atoms
    }

    /// Resolve the best unoccupied, clash-free `(surface_anchor, adsorbate_base, frame_axes)`
    /// for a given adsorbate species, height, and tilt on a periodic slab.
    /// Returns an error if every candidate site collides with existing atoms or adsorbates.
    #[allow(clippy::type_complexity)]
    pub(in super::super) fn resolve_adsorbate_site(
        &self,
        site: AdsorbateSite,
        adsorbate: AdsorbateKind,
        height_ang: f64,
        tilt_deg: f64,
    ) -> Result<([f64; 3], [f64; 3], [[f64; 3]; 3]), String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        if self.atoms.is_empty() {
            return Err("Slab has no surface atoms.".into());
        }
        let n_hat = cell.surface_normal()?;
        let va = cell.vectors[0];
        let a_len = len3(va);
        let t1 = if a_len > 1e-6 {
            let proj = sub3(va, scale3(n_hat, dot3(va, n_hat)));
            let pl = len3(proj);
            if pl > 1e-6 {
                scale3(proj, 1.0 / pl)
            } else {
                [1.0, 0.0, 0.0]
            }
        } else {
            [1.0, 0.0, 0.0]
        };
        let t2 = cross3(n_hat, t1);

        let h = height_ang.clamp(0.8, 5.0);
        // Find top heavy-atom surface layer along the oriented surface normal `n_hat`.
        let surface = self.surface_atoms(cell);
        let substrate = Self::substrate_positions(&surface);
        let max_h = substrate
            .clone()
            .map(|p| dot3(p, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        let top_atoms: Vec<_> = substrate
            .filter(|p| max_h - dot3(*p, n_hat) <= 0.65)
            .collect();
        if top_atoms.is_empty() {
            return Err("Could not detect top surface layer.".into());
        }

        let (local_atoms, _) = adsorbate_template(adsorbate);
        let cell_mid = cell.center();
        let lateral_dist_to_mid = |pt: [f64; 3]| -> f64 {
            len3(sub3(
                sub3(pt, scale3(n_hat, dot3(pt, n_hat))),
                sub3(cell_mid, scale3(n_hat, dot3(cell_mid, n_hat))),
            ))
        };
        let site_clashes = |pt: [f64; 3]| -> bool {
            let base = add3(pt, scale3(n_hat, h));
            let proposed = propose_adsorbate_atoms(base, [t1, t2, n_hat], &local_atoms, tilt_deg);
            Self::adsorbate_clash(&surface, &cell, n_hat, max_h, &proposed).is_some()
        };

        let mut sorted_top = top_atoms.clone();
        sorted_top.sort_by(|a, b| lateral_dist_to_mid(*a).total_cmp(&lateral_dist_to_mid(*b)));

        let candidates: Vec<[f64; 3]> = match site {
            AdsorbateSite::Top => sorted_top,
            AdsorbateSite::Bridge => {
                let mut cands: Vec<[f64; 3]> = Vec::new();
                for &anchor in &sorted_top {
                    let mut min_d = f64::INFINITY;
                    let mut nbs: Vec<([f64; 3], f64)> = Vec::new();
                    for &p in &top_atoms {
                        for ix in -1..=1 {
                            for iy in -1..=1 {
                                let shift = cell.cartesian([f64::from(ix), f64::from(iy), 0.0]);
                                let cand = add3(p, shift);
                                let d = len3(sub3(cand, anchor));
                                if d > 0.5 && d < 5.0 {
                                    min_d = min_d.min(d);
                                    nbs.push((cand, d));
                                }
                            }
                        }
                    }
                    let cutoff = min_d * 1.15;
                    for (cand, d) in nbs {
                        if d <= cutoff {
                            let mid = scale3(add3(anchor, cand), 0.5);
                            if !cands
                                .iter()
                                .any(|&c| len3(cell.minimum_image(c, mid)) < 0.35)
                            {
                                cands.push(mid);
                            }
                        }
                    }
                }
                if cands.is_empty() {
                    return Err(
                        "Bridge site requires at least one neighboring surface atom within 5 Å."
                            .into(),
                    );
                }
                cands
            }
            AdsorbateSite::Hollow => {
                let mut cands: Vec<[f64; 3]> = Vec::new();
                for &anchor in &sorted_top {
                    let mut nbs: Vec<([f64; 3], f64)> = Vec::new();
                    for &p in &top_atoms {
                        for ix in -1..=1 {
                            for iy in -1..=1 {
                                let shift = cell.cartesian([f64::from(ix), f64::from(iy), 0.0]);
                                let cand = add3(p, shift);
                                let d = len3(sub3(cand, anchor));
                                if d > 0.5 && d < 5.0 {
                                    nbs.push((cand, d));
                                }
                            }
                        }
                    }
                    nbs.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let max_edge = nbs.first().map_or(5.0, |&(_, d0)| d0 * 1.35);
                    for i in 0..nbs.len().min(8) {
                        let Some(&(p1, d1)) = nbs.get(i) else {
                            continue;
                        };
                        if d1 > max_edge {
                            break;
                        }
                        for j in (i + 1)..nbs.len().min(8) {
                            let Some(&(p2, d2)) = nbs.get(j) else {
                                continue;
                            };
                            if d2 > max_edge {
                                break;
                            }
                            let d12 = len3(sub3(p2, p1));
                            let area2 = len3(cross3(sub3(p1, anchor), sub3(p2, anchor)));
                            // Require a genuine non-collinear nearest-neighbor triangle.
                            if d12 <= max_edge && area2 > 0.35 * d1 * d2 {
                                let cen = scale3(add3(anchor, add3(p1, p2)), 1.0 / 3.0);
                                if !cands
                                    .iter()
                                    .any(|&c| len3(cell.minimum_image(c, cen)) < 0.35)
                                {
                                    cands.push(cen);
                                }
                            }
                        }
                    }
                }
                if cands.is_empty() {
                    return Err(
                        "Hollow site requires a non-collinear nearest-neighbor surface triangle."
                            .into(),
                    );
                }
                cands
            }
        };

        let mut ordered = candidates;
        ordered.sort_by(|a, b| lateral_dist_to_mid(*a).total_cmp(&lateral_dist_to_mid(*b)));
        let Some(site_surf) = ordered.into_iter().find(|&p| !site_clashes(p)) else {
            return Err(format!(
                "All {} sites are occupied or clash with existing atoms at {h:.2} Å — expand the supercell or raise height.",
                site.label().to_ascii_lowercase()
            ));
        };

        let base = add3(site_surf, scale3(n_hat, h));
        Ok((site_surf, base, [t1, t2, n_hat]))
    }

    /// Check proposed adsorbate atom coordinates against existing slab and adsorbate atoms.
    /// Surface chemisorption contacts allow down to `0.72 * (r_i + r_j)`, while lateral
    /// adsorbate-adsorbate contacts above the top metal plane require at least `max(2.15 Å, 0.85 * (r_i + r_j))`.
    fn adsorbate_clash(
        surface: &[(&str, [f64; 3])],
        cell: &Lattice,
        n_hat: [f64; 3],
        max_surface_h: f64,
        proposed: &[(&'static str, [f64; 3])],
    ) -> Option<(String, f64)> {
        for &(el, pos) in proposed {
            let ri = f64::from(element_info(el).1);
            for &(element, xyz) in surface {
                let rj = f64::from(element_info(element).1);
                let d = len3(cell.minimum_image(xyz, pos));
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
        let (_, base, axes) = self.resolve_adsorbate_site(site, adsorbate, height_ang, tilt_deg)?;
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        let (local_atoms, local_bonds) = adsorbate_template(adsorbate);
        let proposed = propose_adsorbate_atoms(base, axes, &local_atoms, tilt_deg);

        Ok(self.insert_adsorbate(cell, proposed, local_bonds))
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
        let mut t1 = sub3(cell.vectors[0], scale3(n_hat, dot3(cell.vectors[0], n_hat)));
        let t1_len = len3(t1);
        t1 = if t1_len > 1e-8 {
            scale3(t1, 1.0 / t1_len)
        } else {
            [1.0, 0.0, 0.0]
        };
        let t2 = cross3(n_hat, t1);
        let (local_atoms, local_bonds) = adsorbate_template(adsorbate);
        let proposed = propose_adsorbate_atoms(base, [t1, t2, n_hat], &local_atoms, tilt_deg);
        if proposed
            .iter()
            .any(|(_, p)| !p.iter().all(|v| v.is_finite()))
        {
            return Err("Proposed adsorbate has non-finite coordinates.".into());
        }
        let surface = self.surface_atoms(cell);
        let ref_surface_h = Self::substrate_positions(&surface)
            .map(|p| dot3(p, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        if let Some((el, dist)) =
            Self::adsorbate_clash(&surface, &cell, n_hat, ref_surface_h, &proposed)
        {
            return Err(format!(
                "Cannot place {} here: clashes with {el} at {dist:.2} Å — raise height or pick another site.",
                adsorbate.label()
            ));
        }

        Ok(self.insert_adsorbate(cell, proposed, local_bonds))
    }

    fn insert_adsorbate(
        &mut self,
        cell: Lattice,
        proposed: Vec<AdsorbateAtomSeed>,
        local_bonds: Vec<AdsorbateBondSeed>,
    ) -> Vec<usize> {
        let start = self.atoms.len();
        let added = proposed
            .into_iter()
            .map(|(el, pos)| self.add_atom(el, pos, None))
            .collect();
        for atom in self.atoms.iter_mut().skip(start) {
            atom.adsorbate = true;
        }
        for (a, b, order) in local_bonds {
            self.set_bond_order(start + a, start + b, order);
        }
        // Only infer contacts between the template and the surface. Several
        // neighbors can be different images of the same substrate site.
        let (mut contacts, _) = self.detected_bonds(start);
        contacts.retain(|b| b.a < start);
        self.extend_periodic_bonds(cell, &contacts, 0..0);
        added
    }

    /// Enumerate surface Top / Bridge / Hollow adsorption sites on a periodic slab.
    pub(in super::super) fn enumerated_adsorption_sites(
        &self,
        height_ang: f64,
    ) -> Vec<reshiki::materials3d::SurfaceSite> {
        let Some(cell) = self.cell else {
            return Vec::new();
        };
        if !self.is_slab() || self.atoms.len() > 260 {
            return Vec::new();
        }
        let (elements, positions): (Vec<_>, Vec<_>) = self.surface_atoms(cell).into_iter().unzip();
        // On a primitive metal surface even one adsorbate can outnumber
        // the substrate. Use the same light-atom convention as placement.
        // Preserve lattice oxygen on ionic substrates.
        let adsorbates: Vec<_> = if self.has_metals()
            && self
                .ionic_metals(self.bonded_images().map(|(b, _)| b))
                .is_empty()
        {
            elements
                .iter()
                .enumerate()
                .filter_map(|(i, &el)| super::is_template_element(el).then_some(i))
                .collect()
        } else {
            self.surface_co(cell)
                .into_iter()
                .flat_map(|b| [b.a, b.b])
                .chain(
                    self.atoms
                        .iter()
                        .enumerate()
                        .filter_map(|(i, a)| a.adsorbate.then_some(i)),
                )
                .collect()
        };
        reshiki::materials3d::enumerate_adsorption_sites(
            &elements,
            &positions,
            &adsorbates,
            cell.vectors,
            height_ang.clamp(0.8, 5.),
        )
    }

    /// Detected crystal system (`Cubic`, `Hexagonal`, etc.) from lattice metric symmetry.
    pub(in super::super) fn crystal_system(&self) -> Option<&'static str> {
        let cell = self.cell?;
        Some(reshiki::materials3d::detect_crystal_system(
            cell.vectors,
            0.05,
            0.5,
        ))
    }

    /// Apply Minkowski lattice reduction (`det(U) = +1`) and wrap atoms into the reduced cell.
    /// For slabs, reduces only the in-plane `(a, b)` basis so the vacuum vector `c` stays untouched.
    /// Preserves the existing bond graph and authored bond orders (e.g. C≡O).
    pub(in super::super) fn reduce_cell_minkowski(&mut self) -> Result<&'static str, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic unit cell before reducing.".into());
        };
        let (reduced, _) = if self.is_slab() {
            reshiki::materials3d::reduce_slab_in_plane(cell.vectors)
        } else {
            reshiki::materials3d::reduce_cell_minkowski(cell.vectors)
        };
        self.wrap_into_cell(Lattice { vectors: reduced })?;
        Ok(reshiki::materials3d::detect_crystal_system(
            reduced, 0.05, 0.5,
        ))
    }

    fn prepare_interface_top(top_preset: Preset) -> Result<Structure, String> {
        let mut top = Structure::preset(top_preset);
        if top.cell.is_none() {
            return Err("Select a periodic crystal or slab as the top layer.".into());
        }
        if !top.is_slab() {
            top.cleave_miller_slab(0, 0, 1, 2, 10.0)?;
        }
        Ok(top)
    }

    /// Preview compatibility and best strain % for stacking `top_preset` onto this slab.
    pub(in super::super) fn preview_interface_with(
        &self,
        top_preset: Preset,
    ) -> Option<reshiki::materials3d::InterfaceMatchPreview> {
        let bottom_cell = self.cell?;
        let top = Self::prepare_interface_top(top_preset).ok()?;
        let top_cell = top.cell?;
        reshiki::materials3d::preview_interface_match(
            bottom_cell.vectors,
            self.atoms.len(),
            top_cell.vectors,
            top.atoms.len(),
            3,
            8.0,
        )
    }

    /// Stack a strain-matched top slab onto this periodic slab to create a heterojunction interface.
    pub(in super::super) fn build_interface_with(
        &self,
        top_preset: Preset,
        gap_ang: f64,
    ) -> Result<(Structure, f64, [u8; 2], [u8; 2]), String> {
        let Some(bottom_cell) = self.cell else {
            return Err("Interface stacking requires an active periodic slab.".into());
        };
        let top = Self::prepare_interface_top(top_preset)?;
        let Some(top_cell) = top.cell else {
            return Err("Top structure has no periodic cell.".into());
        };
        let bottom_atoms = self.surface_atoms(bottom_cell);
        let top_atoms = top.surface_atoms(top_cell);
        let iface = reshiki::materials3d::build_interface_slab(
            bottom_cell.vectors,
            &bottom_atoms,
            top_cell.vectors,
            &top_atoms,
            gap_ang.clamp(1.2, 6.0),
            12.0,
            3,
            8.0,
        )?;
        let mut atoms = Vec::with_capacity(iface.atoms.len());
        for a in iface.atoms {
            let source = if a.from_top {
                top.atoms.get(a.source_index)
            } else {
                self.atoms.get(a.source_index)
            };
            let mut a3 = source.cloned().unwrap_or_else(|| atom(&a.element, a.xyz));
            a3.xyz = a.xyz;
            // Preserve existing frozen flags on top; keep bottom substrate frozen unless already set.
            if !a.from_top {
                a3.frozen = true;
            }
            atoms.push(a3);
        }
        let mut out = Structure {
            name: format!("{} / {}", self.name, top.name),
            display_formula: None,
            space_group: Some("Interface".into()),
            atoms,
            bonds: Vec::new(),
            cell: Some(Lattice {
                vectors: iface.cell,
            }),
            notes: vec![format!(
                "Heterojunction interface ({}×{} bottom / {}×{} top · strain {:.2}% · bottom substrate frozen)",
                iface.bottom_repeat[0],
                iface.bottom_repeat[1],
                iface.top_repeat[0],
                iface.top_repeat[1],
                iface.strain_percent
            )],
            crossings: None,
            slab: true,
            constraints: Vec::new(),
        };
        out.detect_bonds();
        Ok((
            out,
            iface.strain_percent,
            iface.bottom_repeat,
            iface.top_repeat,
        ))
    }

    /// Substitutional doping: replace `count` maximally-spaced atoms of `from_el` with `to_el`.
    pub(in super::super) fn substitute_doping(
        &mut self,
        from_el: &str,
        to_el: &str,
        count: usize,
    ) -> Result<usize, String> {
        let from_clean = clean_element(from_el);
        let to_clean = clean_element(to_el);
        if lookup_atomic_number(&to_clean).is_none() {
            return Err(format!("Unknown dopant element `{to_el}`"));
        }
        let candidates: Vec<usize> = self
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (a.element == from_clean).then_some(i))
            .collect();
        if candidates.is_empty() {
            return Err(format!("No `{from_clean}` atoms in structure"));
        }
        let target = count.clamp(1, candidates.len());
        // Greedy farthest-point selection so dopants distribute evenly across the cell.
        let mut chosen = Vec::with_capacity(target);
        if let Some(&first) = candidates.first() {
            chosen.push(first);
        }
        while chosen.len() < target {
            let next = candidates
                .iter()
                .copied()
                .filter(|c| !chosen.contains(c))
                .max_by(|&a, &b| {
                    let min_d = |idx: usize| -> f64 {
                        let pa = self.atoms.get(idx).map_or([0.0; 3], |x| x.xyz);
                        chosen
                            .iter()
                            .map(|&ch| {
                                let pb = self.atoms.get(ch).map_or([0.0; 3], |x| x.xyz);
                                match self.cell {
                                    Some(cell) => len3(cell.minimum_image(pa, pb)),
                                    None => len3(sub3(pa, pb)),
                                }
                            })
                            .fold(f64::INFINITY, f64::min)
                    };
                    min_d(a).total_cmp(&min_d(b))
                });
            match next {
                Some(idx) => chosen.push(idx),
                None => break,
            }
        }
        self.substitute_atoms(&chosen, &to_clean);
        self.space_group = Some("P1 (doped)".into());
        Ok(chosen.len())
    }

    /// Create a point vacancy by removing 1 atom of `element` (preferring an atom near cell center).
    pub(in super::super) fn create_vacancy(&mut self, element: &str) -> Result<usize, String> {
        let sym = clean_element(element);
        let center = self.center_of_mass();
        let target = self
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| a.element == sym)
            .min_by(|(_, a), (_, b)| {
                len3(sub3(a.xyz, center)).total_cmp(&len3(sub3(b.xyz, center)))
            })
            .map(|(i, _)| i);
        let Some(idx) = target else {
            return Err(format!("No `{sym}` atoms available for vacancy"));
        };
        self.delete_atoms(&[idx]);
        self.space_group = Some("P1 (vacancy)".into());
        Ok(idx)
    }

    /// Insert an interstitial atom at the largest interstitial void in the periodic unit cell.
    pub(in super::super) fn insert_interstitial(&mut self, element: &str) -> Result<usize, String> {
        let sym = clean_element(element);
        if lookup_atomic_number(&sym).is_none() {
            return Err(format!("Unknown interstitial element `{element}`"));
        }
        let Some(cell) = self.cell else {
            return Err("Enable a periodic unit cell before inserting an interstitial.".into());
        };
        if self.atoms.len() >= MAX_STUDIO_ATOMS {
            return Err(format!("Structure reached {MAX_STUDIO_ATOMS}-atom limit."));
        }
        let grid = 8_usize;
        let mut best_pos = cell.center();
        let mut best_dist = -1.0_f64;
        for ix in 0..grid {
            for iy in 0..grid {
                for iz in 0..grid {
                    let frac = [
                        (ix as f64 + 0.5) / (grid as f64),
                        (iy as f64 + 0.5) / (grid as f64),
                        (iz as f64 + 0.5) / (grid as f64),
                    ];
                    let pos = cell.cartesian(frac);
                    let min_d = self
                        .atoms
                        .iter()
                        .map(|a| len3(cell.minimum_image(a.xyz, pos)))
                        .fold(f64::INFINITY, f64::min);
                    if min_d > best_dist {
                        best_dist = min_d;
                        best_pos = pos;
                    }
                }
            }
        }
        let idx = self.add_atom(&sym, best_pos, None);
        let (pairs, ionic) = self.detected_bonds(idx);
        self.extend_periodic_bonds(
            cell,
            &pairs,
            std::iter::once(idx).filter(|i| !ionic.contains(i)),
        );
        self.space_group = Some("P1 (interstitial)".into());
        Ok(idx)
    }

    /// Pack `count` solvent molecules cleanly inside the periodic cell without steric clashes.
    pub(in super::super) fn pack_solvent(
        &mut self,
        solvent: SolventKind,
        count: usize,
    ) -> Result<usize, String> {
        if self.cell.is_none() {
            self.enable_default_cell();
        }
        let Some(cell) = self.cell else {
            return Err("Could not create periodic box.".into());
        };
        type AtomSeed = (&'static str, [f64; 3]);
        type BondSeed = (usize, usize, u8);
        let template: (&[AtomSeed], &[BondSeed]) = match solvent {
            SolventKind::Water => (
                &[
                    ("O", [0.0, 0.0, 0.0]),
                    ("H", [0.76, 0.58, 0.0]),
                    ("H", [-0.76, 0.58, 0.0]),
                ],
                &[(0, 1, 1), (0, 2, 1)],
            ),
            SolventKind::Methanol => (
                &[
                    ("C", [-0.71, 0.0, 0.0]),
                    ("O", [0.71, 0.0, 0.0]),
                    ("H", [1.05, 0.89, 0.0]),
                    ("H", [-1.07, 1.03, 0.0]),
                    ("H", [-1.07, -0.51, 0.89]),
                    ("H", [-1.07, -0.51, -0.89]),
                ],
                &[(0, 1, 1), (1, 2, 1), (0, 3, 1), (0, 4, 1), (0, 5, 1)],
            ),
            SolventKind::Acetonitrile => (
                &[
                    ("C", [-1.46, 0.0, 0.0]),
                    ("C", [0.0, 0.0, 0.0]),
                    ("N", [1.16, 0.0, 0.0]),
                    ("H", [-1.83, 1.03, 0.0]),
                    ("H", [-1.83, -0.51, 0.89]),
                    ("H", [-1.83, -0.51, -0.89]),
                ],
                &[(0, 1, 1), (1, 2, 3), (0, 3, 1), (0, 4, 1), (0, 5, 1)],
            ),
            SolventKind::Co2 => (
                &[
                    ("C", [0.0, 0.0, 0.0]),
                    ("O", [1.16, 0.0, 0.0]),
                    ("O", [-1.16, 0.0, 0.0]),
                ],
                &[(0, 1, 2), (0, 2, 2)],
            ),
        };
        let n_per_mol = template.0.len();
        let target = count.clamp(1, 64);
        if self.atoms.len() + target * n_per_mol > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Packing exceeds the {MAX_STUDIO_ATOMS}-atom limit."
            ));
        }
        // Deterministic Van der Corput / Halton low-discrepancy sequence for clean box filling.
        let halton = |mut i: usize, base: usize| -> f64 {
            let mut f = 1.0_f64;
            let mut r = 0.0_f64;
            while i > 0 {
                f /= base as f64;
                r += f * ((i % base) as f64);
                i /= base;
            }
            r
        };

        let mut placed = 0_usize;
        let max_trials = target * 40;
        for trial in 1..=max_trials {
            if placed >= target {
                break;
            }
            let frac = [halton(trial, 2), halton(trial, 3), halton(trial, 5)];
            let origin = cell.cartesian(frac);
            let yaw = halton(trial, 7) * std::f64::consts::TAU;
            let pitch = (halton(trial, 11) - 0.5) * std::f64::consts::PI;
            let candidate_pos: Vec<[f64; 3]> = template
                .0
                .iter()
                .map(|(_, loc)| {
                    let r1 = rotate_around_axis(*loc, [0.0, 0.0, 1.0], yaw);
                    let r2 = rotate_around_axis(r1, [0.0, 1.0, 0.0], pitch);
                    add3(origin, r2)
                })
                .collect();
            let clash = candidate_pos.iter().any(|&p| {
                self.atoms
                    .iter()
                    .any(|a| len3(cell.minimum_image(a.xyz, p)) < 2.05)
            });
            if !clash {
                let base_idx = self.atoms.len();
                for ((el, _), pos) in template.0.iter().zip(candidate_pos) {
                    self.add_atom(el, pos, None);
                }
                for &(a, b, order) in template.1 {
                    self.set_bond_order(base_idx + a, base_idx + b, order);
                }
                placed += 1;
            }
        }
        if placed == 0 {
            return Err("No clash-free room left in unit cell (enlarge cell first).".into());
        }
        self.space_group = Some("P1".into());
        Ok(placed)
    }

    /// Compute the convex polygon where Miller plane `(h k l)` slices the unit cell box
    /// (for live translucent crystallographic plane preview in the 3D viewport).
    pub(in super::super) fn miller_plane_polygon(
        &self,
        h: i32,
        k: i32,
        l: i32,
    ) -> Option<Vec<[f64; 3]>> {
        let cell = self.cell?;
        if h == 0 && k == 0 && l == 0 {
            return None;
        }
        // Plane in fractional coordinates: h*u + k*v + l*w = d, passing through the cell center (0.5, 0.5, 0.5).
        let (hf, kf, lf) = (f64::from(h), f64::from(k), f64::from(l));
        let d = 0.5 * (hf + kf + lf);
        let corners = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
        ];
        let edges: [(usize, usize); 12] = [
            (0, 1),
            (0, 2),
            (1, 3),
            (2, 3),
            (4, 5),
            (4, 6),
            (5, 7),
            (6, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let eval = |p: [f64; 3]| hf * p[0] + kf * p[1] + lf * p[2] - d;
        let mut pts: Vec<[f64; 3]> = Vec::new();
        for (i, j) in edges {
            let (Some(&a), Some(&b)) = (corners.get(i), corners.get(j)) else {
                continue;
            };
            let va = eval(a);
            let vb = eval(b);
            let hit = if va.abs() < 1e-8 && vb.abs() < 1e-8 {
                continue;
            } else if va.abs() < 1e-8 {
                Some(a)
            } else if vb.abs() < 1e-8 {
                Some(b)
            } else if (va < 0.0 && vb > 0.0) || (va > 0.0 && vb < 0.0) {
                let t = va / (va - vb);
                Some([
                    a[0] + t * (b[0] - a[0]),
                    a[1] + t * (b[1] - a[1]),
                    a[2] + t * (b[2] - a[2]),
                ])
            } else {
                None
            };
            if let Some(frac) = hit {
                let cart = cell.cartesian(frac);
                if !pts.iter().any(|&p| len3(sub3(p, cart)) < 1e-4) {
                    pts.push(cart);
                }
            }
        }
        if pts.len() < 3 {
            return None;
        }
        let n = pts.len() as f64;
        let centroid = scale3(pts.iter().fold([0.0; 3], |acc, &p| add3(acc, p)), 1.0 / n);
        let recip = cell.reciprocal()?;
        let normal_raw = add3(
            scale3(recip[0], hf),
            add3(scale3(recip[1], kf), scale3(recip[2], lf)),
        );
        let normal = scale3(normal_raw, 1.0 / len3(normal_raw).max(1e-9));
        let ref_v = if normal[2].abs() < 0.85 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let u_raw = cross3(normal, ref_v);
        let u_ax = scale3(u_raw, 1.0 / len3(u_raw).max(1e-9));
        let v_ax = cross3(normal, u_ax);
        pts.sort_by(|&a, &b| {
            let ra = sub3(a, centroid);
            let rb = sub3(b, centroid);
            let aa = dot3(ra, v_ax).atan2(dot3(ra, u_ax));
            let ab = dot3(rb, v_ax).atan2(dot3(rb, u_ax));
            aa.total_cmp(&ab)
        });
        Some(pts)
    }
}

fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn ext_gcd_i64(a: i64, b: i64) -> (i64, i64, i64) {
    if b == 0 {
        (a.abs(), if a < 0 { -1 } else { 1 }, 0)
    } else {
        let (g, x1, y1) = ext_gcd_i64(b, a % b);
        (g, y1, x1 - (a / b) * y1)
    }
}

type UnimodularBasis = ([i64; 3], [i64; 3], [i64; 3]);

/// Unimodular integer triple `(v1, v2, u3)` for coprime `(h, k, l)`:
/// `v1` and `v2` span `h*u + k*v + l*w = 0`, and `h*u3[0] + k*u3[1] + l*u3[2] = 1`.
fn miller_plane_unimodular_basis(h: i64, k: i64, l: i64) -> Result<UnimodularBasis, String> {
    let g_all = gcd_i64(gcd_i64(h, k), l);
    if g_all == 0 {
        return Err("Miller indices cannot all be zero.".into());
    }
    let (h, k, l) = (h / g_all, k / g_all, l / g_all);
    match (h != 0, k != 0, l != 0) {
        (false, false, false) => Err("Miller indices cannot all be zero.".into()),
        (true, false, false) => Ok(([0, 1, 0], [0, 0, 1], [h, 0, 0])),
        (false, true, false) => Ok(([1, 0, 0], [0, 0, 1], [0, k, 0])),
        (false, false, true) => Ok(([1, 0, 0], [0, 1, 0], [0, 0, l])),
        (true, true, false) => {
            let (g, x, y) = ext_gcd_i64(h, k);
            Ok(([-k / g, h / g, 0], [0, 0, 1], [x, y, 0]))
        }
        (true, false, true) => {
            let (g, x, z) = ext_gcd_i64(h, l);
            Ok(([-l / g, 0, h / g], [0, 1, 0], [x, 0, z]))
        }
        (false, true, true) => {
            let (g, y, z) = ext_gcd_i64(k, l);
            Ok(([1, 0, 0], [0, -l / g, k / g], [0, y, z]))
        }
        (true, true, true) => {
            let (g, x, y) = ext_gcd_i64(h, k);
            let (_, p, q) = ext_gcd_i64(g, l);
            let v1 = [-k / g, h / g, 0];
            let v2 = [-l * x, -l * y, g];
            let u3 = [x * p, y * p, q];
            Ok((v1, v2, u3))
        }
    }
}

/// 2D Gauss lattice reduction: finds the shortest, most orthogonal spanning pair in the plane.
fn gauss_reduce_2d(mut a: [f64; 3], mut b: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    for _ in 0..24 {
        if dot3(b, b) < dot3(a, a) {
            std::mem::swap(&mut a, &mut b);
        }
        let aa = dot3(a, a);
        if aa < 1e-12 {
            break;
        }
        let mu = (dot3(a, b) / aa).round();
        if mu.abs() < 0.5 {
            break;
        }
        b = sub3(b, scale3(a, mu));
    }
    (a, b)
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

fn propose_adsorbate_atoms(
    base: [f64; 3],
    [t1, t2, n_hat]: [[f64; 3]; 3],
    local_atoms: &[AdsorbateAtomSeed],
    tilt_deg: f64,
) -> Vec<AdsorbateAtomSeed> {
    let tilt_rad = tilt_deg.clamp(-75.0, 75.0).to_radians();
    let axis_z = add3(scale3(n_hat, tilt_rad.cos()), scale3(t1, tilt_rad.sin()));
    let axis_x = sub3(scale3(t1, tilt_rad.cos()), scale3(n_hat, tilt_rad.sin()));
    let axis_y = t2;
    local_atoms
        .iter()
        .map(|&(el, loc)| {
            let pos = add3(
                base,
                add3(
                    scale3(axis_x, loc[0]),
                    add3(scale3(axis_y, loc[1]), scale3(axis_z, loc[2])),
                ),
            );
            (el, pos)
        })
        .collect()
}
