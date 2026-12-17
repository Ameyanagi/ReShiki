//! Periodic cell construction, Miller slabs and crystal modifications.
use super::{
    Atom3, Bond3, ImageBond, Lattice, MAX_STUDIO_ATOMS, Preset, SolventKind, Structure, add3, atom,
    cross3, dot3, len3, rotate_around_axis, scale3, sub3,
};

// Free-text defect fields must name an entire element. Fragment shorthand
// (including a blank carbon atom) does not apply to these fields.
fn defect_element(raw: &str) -> Result<&'static str, String> {
    let symbol = raw.trim();
    reshiki::chemistry::ELEMENTS
        .iter()
        .skip(1)
        .find(|el| el.symbol.eq_ignore_ascii_case(symbol))
        .map(|el| el.symbol)
        .ok_or_else(|| format!("Enter an element symbol such as C or Pt (received `{symbol}`)"))
}

struct SlabPlacement {
    normal: [f64; 3],
    c: [f64; 3],
    bottom: f64,
    // None when the cut would separate a marked molecule.
    vacuum: Option<f64>,
    // Whole lattice translations needed to rejoin layers across the c face.
    copies: Vec<f64>,
}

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
        let minimum_image = reshiki::materials3d::minimum_image_search(Some(new_cell.vectors));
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
                // The vacuum gap exceeds dup_tol, so a periodic image cannot
                // bridge two distinct heights through the top of the slab.
                let dup = slab_atoms.iter().any(|a| {
                    (a.xyz[2] - candidate[2]).abs() < dup_tol
                        && len3(minimum_image(sub3(candidate, a.xyz))) < dup_tol
                });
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
        let mut expanded = self.clone();
        expanded.store_periodic_bonds();
        // A wrapped slab can have internal bonds across the old c face.
        // Move the cut to the vacuum before deciding which images to drop.
        if axis == 2
            && let Some(origin) = expanded.slab_gap_origin()
        {
            let coords: Vec<_> = expanded
                .atoms
                .iter()
                .map(|a| {
                    let z = dot3(a.xyz, normal) / std::f64::consts::TAU;
                    let shift = (z - origin).rem_euclid(1.) - z;
                    add3(a.xyz, scale3(*vector, shift))
                })
                .collect();
            expanded.apply_frame(&coords, None);
        }
        if let Some(images) = &mut expanded.crossings {
            // Check after rejoining the stack: a wrapped molecule may have
            // crossed the old cell face without crossing the proposed cut.
            let marked = |i: usize| expanded.atoms.get(i).is_some_and(|a| a.adsorbate);
            if images
                .iter()
                .any(|edge| edge.image.get(axis) != Some(&0) && marked(edge.a) && marked(edge.b))
            {
                return Err(
                    "Adding vacuum would split an adsorbate. Move it closer to the surface first."
                        .into(),
                );
            }
            images.retain(|edge| edge.image.get(axis) == Some(&0));
        }
        *vector = add3(*vector, extension);
        let shift = scale3(extension, 0.5);
        for atom in &mut expanded.atoms {
            atom.xyz = add3(atom.xyz, shift);
        }
        expanded.cell = Some(cell);
        expanded.slab |= axis == 2;
        *self = expanded;
        Ok(())
    }

    // Cut above the whole stack. Keep the bottom layer's in-plane
    // location and bring the rest of the stack into its image, including CO
    // and other adsorbates. In a sheared cell each copy needs the full c vector.
    fn slab_placement(&self) -> Option<SlabPlacement> {
        let cell = self.cell?;
        let cut = self.slab_gap_origin()?;
        let normal = cell.surface_normal().ok()?;
        let c = cell.vectors[2];
        let height = dot3(c, normal);
        let layer = |atom: &Atom3| dot3(atom.xyz, normal) / height - cut;
        let first = self
            .atoms
            .iter()
            .min_by(|a, b| layer(a).rem_euclid(1.).total_cmp(&layer(b).rem_euclid(1.)))?;
        let origin = layer(first).floor();
        let bottom = dot3(first.xyz, normal);
        let mut top = bottom;
        let mut copies = Vec::with_capacity(self.atoms.len());
        for atom in &self.atoms {
            let copy = origin - layer(atom).floor();
            copies.push(copy);
            top = top.max(dot3(atom.xyz, normal) + copy * height);
        }
        // An image translates the second endpoint relative to the first.
        // Their planned c shifts must reproduce that translation. A crossing
        // at the old face is fine if this cut rejoins the molecule.
        let mut split = false;
        if self.atoms.iter().any(|a| a.adsorbate) {
            let marked = |i: usize| self.atoms.get(i).is_some_and(|a| a.adsorbate);
            let inferred;
            let (direct, images) = if let Some(images) = &self.crossings {
                (&self.bonds, images)
            } else {
                let sites = (0..self.atoms.len()).filter(|&i| marked(i));
                inferred = self.resolve_images(cell, &self.bonds, sites, |_, a| a.xyz, marked);
                (&inferred.0, &inferred.1)
            };
            split = direct
                .iter()
                .map(|b| (b.a, b.b, 0))
                .chain(images.iter().map(|b| (b.a, b.b, b.image[2])))
                .any(|(a, b, image)| {
                    marked(a)
                        && marked(b)
                        && copies
                            .get(a)
                            .zip(copies.get(b))
                            .is_some_and(|(x, y)| y - x != f64::from(image))
                });
        }
        Some(SlabPlacement {
            normal,
            c,
            bottom,
            vacuum: (!split).then_some(height - (top - bottom)),
            copies,
        })
    }

    pub(in super::super) const SPLIT_ADSORBATE: &'static str =
        "Positioning would split an adsorbate. Move it closer to the surface first.";

    /// Total free height and, for an intact stack inside the cell, the gap below it (Å).
    /// A blocked cut has no usable clearance, but still belongs to a slab.
    pub(in super::super) fn slab_vacuum(&self) -> Option<(f64, Option<f64>)> {
        let layout = self.slab_placement()?;
        let Some(vacuum) = layout.vacuum else {
            // Keep the slab controls available without advertising a gap
            // that runs through an adsorbate.
            return Some((0., None));
        };
        let inside = layout.copies.iter().all(|&n| n == 0.)
            && (-1e-9..=vacuum + 1e-9).contains(&layout.bottom);
        Some((vacuum, inside.then(|| layout.bottom.clamp(0., vacuum))))
    }

    pub(in super::super) fn checked_slab_gap(vacuum: f64, below: f64) -> Result<f64, String> {
        if !(0.0..=vacuum + 1e-9).contains(&below) {
            // The suggested upper limit should itself be accepted when typed.
            let maximum = ((vacuum + 1e-9) * 1000.).floor() / 1000.;
            return Err(format!(
                "Enter a bottom gap from 0 to {maximum:.3} Å, or add more vacuum."
            ));
        }
        Ok(below.min(vacuum))
    }

    /// Translate the slab normal to a–b. None splits the vacuum evenly between
    /// the two faces. Return the resulting gaps below and above the atoms in Å.
    pub(in super::super) fn position_slab(
        &mut self,
        bottom_gap: Option<f64>,
    ) -> Result<(f64, f64), String> {
        let layout = self
            .slab_placement()
            .ok_or("Create a slab or add vacuum along c before positioning it.")?;
        let vacuum = layout.vacuum.ok_or(Self::SPLIT_ADSORBATE)?;
        let below = bottom_gap.unwrap_or(vacuum * 0.5);
        let below = Self::checked_slab_gap(vacuum, below)?;
        let delta = below - layout.bottom;
        let shift = scale3(layout.normal, delta);
        if layout.copies.iter().any(|&n| n != 0.) {
            let coords: Vec<_> = self
                .atoms
                .iter()
                .zip(layout.copies)
                .map(|(atom, n)| add3(add3(atom.xyz, scale3(layout.c, n)), shift))
                .collect();
            // Follow each stored bond through the change of image. Re-detecting
            // bonds here would lose edited orders and extra periodic neighbors.
            let mut moved = self.clone();
            moved.store_periodic_bonds();
            moved.apply_frame(&coords, None);
            moved.validate_bond_images(false)?;
            *self = moved;
        } else if delta.abs() > 1e-9 {
            for atom in &mut self.atoms {
                atom.xyz = add3(atom.xyz, shift);
            }
        }
        Ok((below, vacuum - below))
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
        let bottom_atoms = self.slab_surface(bottom_cell).atoms;
        let top_atoms = top.slab_surface(top_cell).atoms;
        let iface = reshiki::materials3d::build_interface_slab(
            bottom_cell.vectors,
            &bottom_atoms,
            top_cell.vectors,
            &top_atoms,
            gap_ang,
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
        let from_clean = defect_element(from_el)?;
        let to_clean = defect_element(to_el)?;
        if from_clean == to_clean {
            return Err("Choose a different dopant element".into());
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
        if count > candidates.len() {
            return Err(format!(
                "Only {} {from_clean} sites are available for doping",
                candidates.len()
            ));
        }
        // Greedy farthest-point selection so dopants distribute evenly across the cell.
        let mut chosen = Vec::with_capacity(count);
        if let Some(&first) = candidates.first() {
            chosen.push(first);
        }
        while chosen.len() < count {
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
        self.substitute_atoms(&chosen, to_clean);
        self.space_group = Some("P1 (doped)".into());
        Ok(chosen.len())
    }

    /// Create a point vacancy by removing 1 atom of `element` (preferring an atom near cell center).
    pub(in super::super) fn create_vacancy(&mut self, element: &str) -> Result<usize, String> {
        let sym = defect_element(element)?;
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
        let sym = defect_element(element)?;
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
        let idx = self.add_atom(sym, best_pos, None);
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
        if self.atoms.len() + count * n_per_mol > MAX_STUDIO_ATOMS {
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
        let max_trials = count * 40;
        for trial in 1..=max_trials {
            if placed >= count {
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

impl Structure {
    /// Removes overlapping / duplicate atoms within `tol_ang` (using PBC minimum-image distance when periodic).
    pub(in super::super) fn remove_duplicate_atoms(&mut self, tol_ang: f64) -> usize {
        let tol = tol_ang.clamp(0.01, 2.0);
        let tol2 = tol * tol;
        let mic = reshiki::materials3d::minimum_image_search(self.cell.map(|c| c.vectors));
        let mut keep = vec![true; self.atoms.len()];
        for i in 0..self.atoms.len() {
            if !keep.get(i).copied().unwrap_or(false) {
                continue;
            }
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            for j in (i + 1)..self.atoms.len() {
                if !keep.get(j).copied().unwrap_or(false) {
                    continue;
                }
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                let d = mic(sub3(aj.xyz, ai.xyz));
                if dot3(d, d) <= tol2
                    && let Some(slot) = keep.get_mut(j)
                {
                    *slot = false;
                }
            }
        }
        let mut remap = vec![None; self.atoms.len()];
        let mut new_atoms = Vec::with_capacity(self.atoms.len());
        let mut removed = 0_usize;
        for (old_idx, atom) in self.atoms.iter().enumerate() {
            if keep.get(old_idx).copied().unwrap_or(false) {
                if let Some(slot) = remap.get_mut(old_idx) {
                    *slot = Some(new_atoms.len());
                }
                new_atoms.push(atom.clone());
            } else {
                removed += 1;
            }
        }
        if removed == 0 {
            return 0;
        }
        self.atoms = new_atoms;
        self.display_formula = None;
        let mut seen = std::collections::HashSet::new();
        let mut new_bonds = Vec::new();
        for b in &self.bonds {
            if let (Some(na), Some(nb)) = (
                remap.get(b.a).copied().flatten(),
                remap.get(b.b).copied().flatten(),
            ) && na != nb
            {
                let key = if na < nb { (na, nb) } else { (nb, na) };
                if seen.insert(key) {
                    new_bonds.push(Bond3 {
                        a: na,
                        b: nb,
                        order: b.order,
                    });
                }
            }
        }
        self.bonds = new_bonds;
        if let Some(crossings) = self.crossings.take() {
            let mut seen_cross = std::collections::HashSet::new();
            let mut new_crossings = Vec::with_capacity(crossings.len());
            for edge in crossings {
                if let (Some(na), Some(nb)) = (
                    remap.get(edge.a).copied().flatten(),
                    remap.get(edge.b).copied().flatten(),
                ) {
                    if na == nb && edge.image == [0; 3] {
                        continue;
                    }
                    let (a, b, img) = if na <= nb {
                        (na, nb, edge.image)
                    } else {
                        (nb, na, edge.image.map(i8::wrapping_neg))
                    };
                    if seen_cross.insert((a, b, img)) {
                        new_crossings.push(ImageBond {
                            a,
                            b,
                            order: edge.order,
                            image: img,
                        });
                    }
                }
            }
            self.crossings = Some(new_crossings);
        }
        // Remap internal freezes and scans; drop any constraint touching a removed atom.
        let before_constraints = self.constraints.len();
        self.constraints.retain_mut(|c| {
            let mut mapped = Vec::with_capacity(c.atoms.len());
            for &idx in &c.atoms {
                let Some(new_idx) = remap.get(idx).copied().flatten() else {
                    return false;
                };
                mapped.push(new_idx);
            }
            c.atoms = mapped;
            true
        });
        if self.constraints.len() < before_constraints {
            self.notes.push(
                "Removed internal freezes or scans that referenced deleted duplicate atoms.".into(),
            );
        }
        removed
    }

    /// Applies homogeneous lattice strain (percentages) and in-plane shear γ_ab (%)
    /// to both the unit cell and fractional atomic coordinates.
    pub(in super::super) fn apply_cell_strain(
        &mut self,
        eps_a_pct: f64,
        eps_b_pct: f64,
        eps_c_pct: f64,
        shear_ab_pct: f64,
    ) -> Result<(), String> {
        let Some(old_cell) = self.cell else {
            return Err("Enable a periodic unit cell before applying strain.".into());
        };
        if !eps_a_pct.is_finite()
            || !eps_b_pct.is_finite()
            || !eps_c_pct.is_finite()
            || !shear_ab_pct.is_finite()
        {
            return Err("Strain values must be finite numbers.".into());
        }
        let fa = 1.0 + (eps_a_pct / 100.0).clamp(-0.5, 1.0);
        let fb = 1.0 + (eps_b_pct / 100.0).clamp(-0.5, 1.0);
        let fc = 1.0 + (eps_c_pct / 100.0).clamp(-0.5, 1.0);
        let sh = (shear_ab_pct / 100.0).clamp(-0.4, 0.4);

        let fracs: Vec<[f64; 3]> = self
            .atoms
            .iter()
            .map(|a| old_cell.fractional(a.xyz).unwrap_or([0.0; 3]))
            .collect();

        // Apply deformation gradient F = [[fa, sh, 0], [0, fb, 0], [0, 0, fc]] to lattice vectors.
        let deform = |v: [f64; 3]| -> [f64; 3] { [fa * v[0] + sh * v[1], fb * v[1], fc * v[2]] };
        let new_cell = Lattice {
            vectors: [
                deform(old_cell.vectors[0]),
                deform(old_cell.vectors[1]),
                deform(old_cell.vectors[2]),
            ],
        };
        let vol = new_cell.volume();
        if !vol.is_finite() || vol < 1e-4 {
            return Err("Strain produced a degenerate unit cell.".into());
        }
        self.cell = Some(new_cell);
        for (atom, frac) in self.atoms.iter_mut().zip(fracs) {
            atom.xyz = new_cell.cartesian(frac);
        }
        // Homogeneous strain preserves fractional coordinates, bond orders, and periodic crossings.
        Ok(())
    }

    /// Transforms a hexagonal / trigonal cell (`a ≈ b`, `α ≈ β ≈ 90°`, `γ ≈ 120° or 60°`)
    /// into an orthogonal √3 × 1 orthorhombic cell (2× volume, exact integer lattice transform).
    pub(in super::super) fn hexagonal_to_orthorhombic(&mut self) -> Result<usize, String> {
        let Some(old_cell) = self.cell else {
            return Err("Enable a periodic unit cell first.".into());
        };
        let [a, b, _c, al, be, gamma] = old_cell.parameters();
        if (a - b).abs() > 0.05 * a.max(b) || (al - 90.0).abs() > 3.0 || (be - 90.0).abs() > 3.0 {
            return Err(format!(
                "Expected a hexagonal cell (a ≈ b, α = β ≈ 90°; got a={a:.2}, b={b:.2}, α={al:.1}°, β={be:.1}°)."
            ));
        }
        let mat: [[i32; 3]; 3] = if (gamma - 120.0).abs() <= 3.0 {
            [[1, 0, 0], [1, 2, 0], [0, 0, 1]]
        } else if (gamma - 60.0).abs() <= 3.0 {
            [[1, 0, 0], [-1, 2, 0], [0, 0, 1]]
        } else {
            return Err(format!(
                "Expected a hexagonal cell with γ ≈ 120° or 60° (current γ = {gamma:.1}°)."
            ));
        };
        // Preview resulting cell angles before mutating.
        let [va, vb, vc] = old_cell.vectors;
        let comb = |row: [i32; 3]| -> [f64; 3] {
            add3(
                add3(scale3(va, f64::from(row[0])), scale3(vb, f64::from(row[1]))),
                scale3(vc, f64::from(row[2])),
            )
        };
        let preview = Lattice {
            vectors: [comb(mat[0]), comb(mat[1]), comb(mat[2])],
        };
        let [_, _, _, nal, nbe, nga] = preview.parameters();
        if (nal - 90.0).abs() > 3.0 || (nbe - 90.0).abs() > 3.0 || (nga - 90.0).abs() > 3.0 {
            return Err(format!(
                "Resulting cell is not orthorhombic (α={nal:.1}°, β={nbe:.1}°, γ={nga:.1}°)."
            ));
        }
        self.transform_cell_integer(mat)?;
        self.space_group = Some("Orthorhombic".into());
        Ok(self.atoms.len())
    }

    /// Detects Bravais centering translations (`F`, `I`, `C`, `A`, `B`) using a unified
    /// physical distance tolerance and converts a conventional centered cell into its primitive cell.
    pub(in super::super) fn convert_to_primitive_cell(&mut self) -> Result<&'static str, String> {
        let Some(old_cell) = self.cell else {
            return Err("Enable a periodic unit cell first.".into());
        };
        let tol_ang = 0.25_f64;
        let tol2 = tol_ang * tol_ang;
        let mic = reshiki::materials3d::minimum_image_search(Some(old_cell.vectors));
        let has_shift = |shift_frac: [f64; 3]| -> bool {
            let shift_xyz = old_cell.cartesian(shift_frac);
            self.atoms.iter().all(|a| {
                let target = add3(a.xyz, shift_xyz);
                self.atoms.iter().any(|b| {
                    if b.element != a.element {
                        return false;
                    }
                    let d = mic(sub3(b.xyz, target));
                    dot3(d, d) <= tol2
                })
            })
        };

        let [va, vb, vc] = old_cell.vectors;
        let (label, factor, new_vecs) = if has_shift([0.0, 0.5, 0.5])
            && has_shift([0.5, 0.0, 0.5])
            && has_shift([0.5, 0.5, 0.0])
        {
            (
                "FCC → Primitive (¼ volume)",
                4_usize,
                [
                    scale3(add3(vb, vc), 0.5),
                    scale3(add3(va, vc), 0.5),
                    scale3(add3(va, vb), 0.5),
                ],
            )
        } else if has_shift([0.5, 0.5, 0.5]) {
            (
                "BCC → Primitive (½ volume)",
                2_usize,
                [
                    scale3(add3(sub3(vb, va), vc), 0.5),
                    scale3(add3(sub3(va, vb), vc), 0.5),
                    scale3(sub3(add3(va, vb), vc), 0.5),
                ],
            )
        } else if has_shift([0.5, 0.5, 0.0]) {
            (
                "C-centered → Primitive (½ volume)",
                2_usize,
                [scale3(sub3(va, vb), 0.5), scale3(add3(va, vb), 0.5), vc],
            )
        } else if has_shift([0.0, 0.5, 0.5]) {
            (
                "A-centered → Primitive (½ volume)",
                2_usize,
                [va, scale3(sub3(vb, vc), 0.5), scale3(add3(vb, vc), 0.5)],
            )
        } else if has_shift([0.5, 0.0, 0.5]) {
            (
                "B-centered → Primitive (½ volume)",
                2_usize,
                [scale3(sub3(va, vc), 0.5), vb, scale3(add3(va, vc), 0.5)],
            )
        } else {
            return Err(
                "Cell is already primitive (no Bravais centering translation found).".into(),
            );
        };

        if !self.atoms.len().is_multiple_of(factor) {
            return Err("Atom count is incompatible with detected Bravais centering.".into());
        }
        let expected_atoms = self.atoms.len() / factor;
        let new_cell = Lattice { vectors: new_vecs };
        let mut candidate = self.clone();
        candidate.cell = Some(new_cell);
        for atom in &mut candidate.atoms {
            if let Some(f) = new_cell.fractional(atom.xyz) {
                let wrapped = f.map(|x| {
                    let w = x.rem_euclid(1.0);
                    if w > 0.999_5 { 0.0 } else { w }
                });
                atom.xyz = new_cell.cartesian(wrapped);
            }
        }
        let _ = candidate.remove_duplicate_atoms(tol_ang);
        if candidate.atoms.len() != expected_atoms {
            return Err(format!(
                "Centering reduction expected {expected_atoms} atoms but found {}; keeping original cell.",
                candidate.atoms.len()
            ));
        }

        if !candidate.constraints.is_empty() {
            candidate.constraints.clear();
            candidate.notes.push(
                "Cleared internal freezes and scans because primitive cell reduction changed sites."
                    .into(),
            );
        }
        candidate.crossings = None;
        candidate.display_formula = None;
        candidate.detect_bonds();
        candidate.space_group = Some("Primitive".into());
        *self = candidate;
        Ok(label)
    }

    /// Converts standard primitive FCC (α=β=γ≈60°) or BCC (α=β=γ≈109.47°) cells
    /// back into their orthogonal conventional cubic cells.
    pub(in super::super) fn convert_to_conventional_cell(
        &mut self,
    ) -> Result<&'static str, String> {
        let Some(old_cell) = self.cell else {
            return Err("Enable a periodic unit cell first.".into());
        };
        let [a, b, c, al, be, ga] = old_cell.parameters();
        let equal_len = (a - b).abs() < 0.08 * a && (b - c).abs() < 0.08 * b;
        if equal_len
            && (al - 60.0).abs() < 3.0
            && (be - 60.0).abs() < 3.0
            && (ga - 60.0).abs() < 3.0
        {
            self.transform_cell_integer([[-1, 1, 1], [1, -1, 1], [1, 1, -1]])?;
            self.space_group = Some("Conventional FCC".into());
            return Ok("Primitive → Conventional FCC (4× volume)");
        }
        if equal_len
            && (al - 109.47).abs() < 3.0
            && (be - 109.47).abs() < 3.0
            && (ga - 109.47).abs() < 3.0
        {
            self.transform_cell_integer([[0, 1, 1], [1, 0, 1], [1, 1, 0]])?;
            self.space_group = Some("Conventional BCC".into());
            return Ok("Primitive → Conventional BCC (2× volume)");
        }
        Err("Cell is already conventional or not a recognized FCC/BCC primitive basis.".into())
    }

    /// Integer supercell transformation `A' = M · A` populating all unique image atoms.
    fn transform_cell_integer(&mut self, mat: [[i32; 3]; 3]) -> Result<(), String> {
        let Some(old_cell) = self.cell else {
            return Err("No periodic cell active.".into());
        };
        let [va, vb, vc] = old_cell.vectors;
        let comb = |row: [i32; 3]| -> [f64; 3] {
            add3(
                add3(scale3(va, f64::from(row[0])), scale3(vb, f64::from(row[1]))),
                scale3(vc, f64::from(row[2])),
            )
        };
        let new_cell = Lattice {
            vectors: [comb(mat[0]), comb(mat[1]), comb(mat[2])],
        };
        if new_cell.volume() < 1e-4 {
            return Err("Integer cell transform produced zero volume.".into());
        }
        let det = (mat[0][0] * (mat[1][1] * mat[2][2] - mat[1][2] * mat[2][1])
            - mat[0][1] * (mat[1][0] * mat[2][2] - mat[1][2] * mat[2][0])
            + mat[0][2] * (mat[1][0] * mat[2][1] - mat[1][1] * mat[2][0]))
            .unsigned_abs() as usize;
        if det == 0 {
            return Err("Integer cell transform has zero determinant.".into());
        }
        let expected_atoms = self.atoms.len().saturating_mul(det);
        if expected_atoms > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Cell conversion ({expected_atoms} atoms) exceeds the {MAX_STUDIO_ATOMS}-atom limit."
            ));
        }
        // Wrap all input atoms into [0, 1) under old_cell so moved atoms are never dropped.
        let wrapped_atoms: Vec<Atom3> = self
            .atoms
            .iter()
            .map(|atom| {
                let mut a = atom.clone();
                if let Some(f) = old_cell.fractional(a.xyz) {
                    a.xyz = old_cell.cartesian(f.map(|x| x.rem_euclid(1.0)));
                }
                a
            })
            .collect();
        let max_span = mat
            .iter()
            .flatten()
            .map(|v| v.abs())
            .max()
            .unwrap_or(1)
            .clamp(1, 3)
            + 1;
        let mut new_atoms = Vec::with_capacity(expected_atoms);
        for ix in -max_span..=max_span {
            for iy in -max_span..=max_span {
                for iz in -max_span..=max_span {
                    let shift = add3(
                        add3(scale3(va, f64::from(ix)), scale3(vb, f64::from(iy))),
                        scale3(vc, f64::from(iz)),
                    );
                    for atom in &wrapped_atoms {
                        let p = add3(atom.xyz, shift);
                        if let Some(f) = new_cell.fractional(p)
                            && f.iter().all(|&x| (-1e-4..1.0 - 1e-4).contains(&x))
                        {
                            let mut cloned = atom.clone();
                            cloned.xyz = new_cell.cartesian(f.map(|x| x.clamp(0.0, 1.0)));
                            cloned.source = None;
                            new_atoms.push(cloned);
                        }
                    }
                }
            }
        }
        if new_atoms.is_empty() {
            return Err("Cell transform produced no atoms.".into());
        }
        self.atoms = new_atoms;
        self.cell = Some(new_cell);
        self.bonds.clear();
        self.crossings = None;
        self.display_formula = None;
        if !self.constraints.is_empty() {
            self.constraints.clear();
            self.notes.push(
                "Cleared internal freezes and scans because cell conversion changed sites.".into(),
            );
        }
        let _ = self.remove_duplicate_atoms(0.20);
        // Always rebuild bonds even when deduplication removed zero atoms.
        self.detect_bonds();
        Ok(())
    }

    /// Extracts a spherical cluster of radius `radius_a` around `center_xyz` (expanding
    /// periodic images when a cell is present). When `keep_whole_molecules` is true, any
    /// finite molecule with at least one atom inside the sphere is kept intact without
    /// severing authored bonds, regardless of molecular length.
    pub(in super::super) fn extract_spherical_shell(
        &mut self,
        center_xyz: [f64; 3],
        radius_a: f64,
        keep_whole_molecules: bool,
    ) -> Result<usize, String> {
        if self.atoms.is_empty() {
            return Err("No atoms available to extract.".into());
        }
        if !radius_a.is_finite() {
            return Err("Shell radius must be a finite number.".into());
        }
        let r = radius_a.clamp(1.5, 25.0);
        let n_orig = self.atoms.len();

        // Build full periodic adjacency from authored bonds (falling back to distance detection
        // only when the structure has no bonds yet), preserving bond orders and image shifts.
        let has_any_bonds = !self.bonds.is_empty()
            || self
                .crossings
                .as_ref()
                .is_some_and(|edges| !edges.is_empty());
        let fallback_clone = (!has_any_bonds && n_orig >= 2).then(|| {
            let mut copy = self.clone();
            copy.detect_bonds();
            copy
        });
        let bond_source: &Structure = fallback_clone.as_ref().unwrap_or(self);

        let mut adj: Vec<Vec<(usize, [i32; 3], u8)>> = vec![Vec::new(); n_orig];
        let nearest = self.cell.map(Self::nearest_image_search);
        for (bond, explicit_image) in bond_source.bonded_images() {
            let Some(a_atom) = bond_source.atoms.get(bond.a) else {
                continue;
            };
            let Some(b_atom) = bond_source.atoms.get(bond.b) else {
                continue;
            };
            let img_i8 = if let Some(img) = explicit_image {
                img
            } else if let Some(search) = nearest.as_ref() {
                search(a_atom.xyz, b_atom.xyz)
            } else {
                [0; 3]
            };
            let shift = [
                i32::from(img_i8[0]),
                i32::from(img_i8[1]),
                i32::from(img_i8[2]),
            ];
            let neg_shift = [-shift[0], -shift[1], -shift[2]];
            if let Some(list) = adj.get_mut(bond.a) {
                list.push((bond.b, shift, bond.order));
            }
            if let Some(list) = adj.get_mut(bond.b) {
                list.push((bond.a, neg_shift, bond.order));
            }
        }

        let atom_world = |idx: usize, shift: [i32; 3]| -> [f64; 3] {
            let base = self.atoms.get(idx).map_or([0.0; 3], |a| a.xyz);
            if let Some(cell) = self.cell {
                let [va, vb, vc] = cell.vectors;
                add3(
                    base,
                    add3(
                        add3(
                            scale3(va, f64::from(shift[0])),
                            scale3(vb, f64::from(shift[1])),
                        ),
                        scale3(vc, f64::from(shift[2])),
                    ),
                )
            } else {
                base
            }
        };

        // Find all seed (atom_idx, cell_shift) instances strictly inside the sphere of radius `r`,
        // computing exact periodic loop bounds from perpendicular cell heights.
        let mut seeds: Vec<(usize, [i32; 3])> = Vec::new();
        if let Some(cell) = self.cell {
            let [va, vb, vc] = cell.vectors;
            let vol = cell.volume();
            if !vol.is_finite() || vol < 1e-6 {
                return Err("Cannot extract shell from a degenerate unit cell.".into());
            }
            let h_a = vol / len3(cross3(vb, vc)).max(1e-9);
            let h_b = vol / len3(cross3(vc, va)).max(1e-9);
            let h_c = vol / len3(cross3(va, vb)).max(1e-9);
            let center_f = cell.fractional(center_xyz).unwrap_or([0.0; 3]);
            let mut min_f = [f64::INFINITY; 3];
            let mut max_f = [f64::NEG_INFINITY; 3];
            for atom in &self.atoms {
                let f = cell.fractional(atom.xyz).unwrap_or([0.0; 3]);
                for ((lo_v, hi_v), fv) in min_f.iter_mut().zip(&mut max_f).zip(f) {
                    *lo_v = lo_v.min(fv);
                    *hi_v = hi_v.max(fv);
                }
            }
            let hs = [h_a, h_b, h_c];
            let mut lo = [0_i32; 3];
            let mut hi = [0_i32; 3];
            for (((((lo_i, hi_i), &h), &cf), &mn), &mx) in lo
                .iter_mut()
                .zip(&mut hi)
                .zip(&hs)
                .zip(&center_f)
                .zip(&min_f)
                .zip(&max_f)
            {
                let margin = (r / h) + 1e-3;
                *lo_i = (cf - margin - mx).floor() as i32;
                *hi_i = (cf + margin - mn).ceil() as i32;
            }
            let total_cells = i64::from(hi[0] - lo[0] + 1)
                .saturating_mul(i64::from(hi[1] - lo[1] + 1))
                .saturating_mul(i64::from(hi[2] - lo[2] + 1));
            if total_cells > 60_000 {
                return Err(format!(
                    "Requested {r:.1} Å shell spans too many periodic cells ({total_cells}). Use a smaller radius."
                ));
            }
            for ix in lo[0]..=hi[0] {
                for iy in lo[1]..=hi[1] {
                    for iz in lo[2]..=hi[2] {
                        let shift = [ix, iy, iz];
                        for idx in 0..n_orig {
                            let p = atom_world(idx, shift);
                            if len3(sub3(p, center_xyz)) <= r {
                                if seeds.len() >= MAX_STUDIO_ATOMS {
                                    return Err(format!(
                                        "Extracted shell exceeds the {MAX_STUDIO_ATOMS}-atom limit. Use a smaller radius."
                                    ));
                                }
                                seeds.push((idx, shift));
                            }
                        }
                    }
                }
            }
        } else {
            for idx in 0..n_orig {
                let p = atom_world(idx, [0, 0, 0]);
                if len3(sub3(p, center_xyz)) <= r {
                    seeds.push((idx, [0, 0, 0]));
                }
            }
        }

        if seeds.is_empty() {
            return Err(format!(
                "No atoms found within {r:.1} Å of the selected center."
            ));
        }

        let mut kept_instances: Vec<(usize, [i32; 3])> = Vec::new();
        let mut kept_index: std::collections::HashMap<(usize, [i32; 3]), usize> =
            std::collections::HashMap::new();

        if keep_whole_molecules {
            let seed_set: std::collections::HashSet<(usize, [i32; 3])> =
                seeds.iter().copied().collect();
            let mut globally_handled: std::collections::HashSet<(usize, [i32; 3])> =
                std::collections::HashSet::new();
            for &seed in &seeds {
                if globally_handled.contains(&seed) {
                    continue;
                }
                // BFS on the original periodic bond graph from this seed. If the component loops
                // back to the same atom index in a different unit cell, it is an infinite covalent
                // crystal/polymer network — keep only its in-sphere atoms instead of expanding forever.
                let mut comp: Vec<(usize, [i32; 3])> = Vec::new();
                let mut comp_visited: std::collections::HashSet<(usize, [i32; 3])> =
                    std::collections::HashSet::new();
                let mut seen_atom_shift: std::collections::HashMap<usize, [i32; 3]> =
                    std::collections::HashMap::new();
                let mut q = std::collections::VecDeque::new();
                comp_visited.insert(seed);
                seen_atom_shift.insert(seed.0, seed.1);
                q.push_back(seed);
                let mut is_infinite_periodic = false;
                while let Some((u, su)) = q.pop_front() {
                    comp.push((u, su));
                    if comp.len() > MAX_STUDIO_ATOMS {
                        is_infinite_periodic = true;
                        break;
                    }
                    if let Some(nbs) = adj.get(u) {
                        for &(v, eshift, _) in nbs {
                            let sv = [su[0] + eshift[0], su[1] + eshift[1], su[2] + eshift[2]];
                            if let Some(&prev_s) = seen_atom_shift.get(&v)
                                && prev_s != sv
                            {
                                is_infinite_periodic = true;
                                break;
                            }
                            if comp_visited.insert((v, sv)) {
                                seen_atom_shift.insert(v, sv);
                                q.push_back((v, sv));
                            }
                        }
                    }
                    if is_infinite_periodic {
                        break;
                    }
                }
                if is_infinite_periodic {
                    // Keep every seed in this infinite network without cutting finite molecules.
                    if kept_index.insert(seed, kept_instances.len()).is_none() {
                        kept_instances.push(seed);
                    }
                    globally_handled.insert(seed);
                } else {
                    for inst in comp {
                        globally_handled.insert(inst);
                        if kept_index.insert(inst, kept_instances.len()).is_none() {
                            kept_instances.push(inst);
                        }
                    }
                }
            }
            // Also guarantee every in-sphere seed is present.
            for inst in seed_set {
                if kept_index.insert(inst, kept_instances.len()).is_none() {
                    kept_instances.push(inst);
                }
            }
        } else {
            for inst in seeds {
                if kept_index.insert(inst, kept_instances.len()).is_none() {
                    kept_instances.push(inst);
                }
            }
        }

        if kept_instances.len() > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Extracted shell ({} atoms) exceeds the {MAX_STUDIO_ATOMS}-atom limit.",
                kept_instances.len()
            ));
        }

        let mut extracted: Vec<Atom3> = Vec::with_capacity(kept_instances.len());
        for &(orig_idx, shift) in &kept_instances {
            let Some(orig) = self.atoms.get(orig_idx) else {
                continue;
            };
            let mut a = orig.clone();
            a.xyz = sub3(atom_world(orig_idx, shift), center_xyz);
            a.source = None;
            extracted.push(a);
        }

        // Preserve authored bond orders between all kept atom instances.
        let mut seen_bonds: std::collections::HashSet<(usize, usize)> =
            std::collections::HashSet::new();
        let mut new_bonds: Vec<Bond3> = Vec::new();
        for (&(u, su), &new_u) in &kept_index {
            if let Some(nbs) = adj.get(u) {
                for &(v, eshift, order) in nbs {
                    let sv = [su[0] + eshift[0], su[1] + eshift[1], su[2] + eshift[2]];
                    if let Some(&new_v) = kept_index.get(&(v, sv))
                        && new_u != new_v
                    {
                        let key = if new_u < new_v {
                            (new_u, new_v)
                        } else {
                            (new_v, new_u)
                        };
                        if seen_bonds.insert(key) {
                            new_bonds.push(Bond3 {
                                a: key.0,
                                b: key.1,
                                order,
                            });
                        }
                    }
                }
            }
        }

        let count = extracted.len();
        self.atoms = extracted;
        self.cell = None;
        self.space_group = None;
        self.display_formula = None;
        self.bonds = new_bonds;
        self.crossings = None;
        if !self.constraints.is_empty() {
            self.constraints.clear();
            self.notes.push(
                "Cleared internal freezes and scans because spherical shell extraction changed sites."
                    .into(),
            );
        }
        self.name = format!("{} (R={r:.1} Å shell)", self.name);
        Ok(count)
    }
}
