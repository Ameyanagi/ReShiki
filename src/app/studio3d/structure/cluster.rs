//! Detached, rigid Studio structures and their placement on slab sites.
use super::{
    AdsorbateSite, Atom3, Bond3, GroupSource, InternalConstraint, Lattice, MAX_STUDIO_ATOMS,
    Structure, add3,
    adsorption::{SlabSurface, clearance, surface_axes},
    dot3, len3, pair_bond_cutoff, scale3, sub3,
};
use reshiki::materials3d::{self, SurfaceSite};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct SurfaceCluster {
    pub atoms: Vec<Atom3>,
    pub bonds: Vec<Bond3>,
    pub constraints: Vec<InternalConstraint>,
}

impl Structure {
    /// Empty selection copies the whole structure. Keep only bonds and constraints
    /// internal to the selected atoms. Leave open ends uncapped on the copy.
    pub(in super::super) fn copy_surface_cluster(
        &self,
        selected: &[usize],
    ) -> Result<SurfaceCluster, String> {
        self.clone().into_surface_cluster(selected)
    }

    pub(in super::super) fn into_surface_cluster(
        self,
        selected: &[usize],
    ) -> Result<SurfaceCluster, String> {
        if self.atoms.is_empty() || selected.iter().any(|&i| i >= self.atoms.len()) {
            return Err("Choose atoms in the current structure to copy.".into());
        }
        let mut copy = self;
        copy.store_periodic_bonds();
        if !selected.is_empty() {
            let keep: HashSet<_> = selected.iter().copied().collect();
            let remove = (0..copy.atoms.len())
                .filter(|i| !keep.contains(i))
                .collect::<Vec<_>>();
            copy.delete_atoms(&remove);
        }
        if copy.cell.is_some() {
            copy.remove_cell().map_err(|_| "This network repeats across the cell. Select a finite cluster or use Extract shell first.")?;
        }
        copy.validate_elements()?;
        for atom in &mut copy.atoms {
            if atom.group_source == Some(GroupSource::MarkedDrawing) {
                return Err(
                    "Generate a 3D model in the drawing before copying marked stereochemistry."
                        .into(),
                );
            }
            atom.source = None;
            atom.was_drawn_hydrogen = false;
            atom.drawing_input = None;
            atom.group_source = atom.drawing_seed().then_some(GroupSource::Drawing);
            atom.adsorbate = false;
        }
        Ok(SurfaceCluster {
            atoms: copy.atoms,
            bonds: copy.bonds,
            constraints: copy.constraints,
        })
    }

    /// Append the exact copied graph without inferring contacts across the interface.
    pub(in super::super) fn insert_cluster(
        &mut self,
        cluster: &SurfaceCluster,
        positions: Vec<[f64; 3]>,
        adsorbate: bool,
    ) -> Result<Vec<usize>, String> {
        let start = self.atoms.len();
        if positions.is_empty()
            || positions.len() != cluster.atoms.len()
            || !positions.iter().flatten().all(|v| v.is_finite())
        {
            return Err("Each copied atom needs a finite position.".into());
        }
        if start + positions.len() > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Adding the cluster would exceed {MAX_STUDIO_ATOMS} atoms."
            ));
        }
        self.store_periodic_bonds();
        self.display_formula = None;
        self.atoms.extend(
            cluster
                .atoms
                .iter()
                .zip(positions)
                .map(|(atom, xyz)| Atom3 {
                    xyz,
                    adsorbate,
                    ..atom.clone()
                }),
        );
        self.bonds.extend(
            cluster
                .bonds
                .iter()
                .map(|b| Bond3::normalized(start + b.a, start + b.b, b.order)),
        );
        self.constraints
            .extend(cluster.constraints.iter().map(|c| InternalConstraint {
                atoms: c.atoms.iter().map(|&i| start + i).collect(),
                scan: c.scan,
            }));
        Ok((start..self.atoms.len()).collect())
    }

    pub(in super::super) fn cluster_sites(
        &self,
        cluster: &SurfaceCluster,
        height: f64,
        tilt: f64,
        azimuth: f64,
    ) -> Result<Vec<SurfaceSite>, String> {
        if !height.is_finite() {
            return Err("Enter a finite height.".into());
        }
        if self.atoms.len() > 260 {
            return Err("Show sites supports slabs with up to 260 atoms.".into());
        }
        let pose = self.orient_cluster(cluster, tilt, azimuth)?;
        let mut sites = pose.surface.sites(pose.cell, height.clamp(0.8, 5.));
        for site in &mut sites {
            site.occupied = pose.check_position(site.position).is_err();
        }
        Ok(sites)
    }

    pub(in super::super) fn resolve_cluster_site(
        &self,
        site: AdsorbateSite,
        cluster: &SurfaceCluster,
        height: f64,
        tilt: f64,
        azimuth: f64,
    ) -> Result<([f64; 3], [f64; 3]), String> {
        let pose = self.orient_cluster(cluster, tilt, azimuth)?;
        pose.surface.resolve_site(pose.cell, site, height, |base| {
            pose.check_position(base).is_err()
        })
    }

    /// The marker's base already includes the requested height above the substrate.
    pub(in super::super) fn cluster_positions(
        &self,
        cluster: &SurfaceCluster,
        base: [f64; 3],
        tilt: f64,
        azimuth: f64,
    ) -> Result<Vec<[f64; 3]>, String> {
        if !base.iter().all(|v| v.is_finite()) {
            return Err("The placement position must be finite.".into());
        }
        let pose = self.orient_cluster(cluster, tilt, azimuth)?;
        pose.check_position(base)?;
        Ok(pose.offsets.into_iter().map(|p| add3(base, p)).collect())
    }

    pub(in super::super) fn place_cluster_at_position(
        &mut self,
        cluster: &SurfaceCluster,
        base: [f64; 3],
        tilt: f64,
        azimuth: f64,
    ) -> Result<Vec<usize>, String> {
        let positions = self.cluster_positions(cluster, base, tilt, azimuth)?;
        self.insert_cluster(cluster, positions, true)
    }

    pub(in super::super) fn adsorbate_group(&self, selected: &[usize]) -> bool {
        selected.len() > 1
            && selected
                .iter()
                .all(|&i| self.atoms.get(i).is_some_and(|a| a.adsorbate))
    }

    /// Returns false for ordinary edits that should use the general contact rules.
    /// A nanoparticle need not have bonds, so use the explicit adsorbate marks.
    // Both structures have the same atom order and only positions have changed.
    #[allow(clippy::indexing_slicing)]
    pub(in super::super) fn check_adsorbate_motion(
        &self,
        next: &Self,
        selected: &[usize],
        rotated: bool,
    ) -> Result<bool, String> {
        let Some(cell) = self.cell.filter(|_| self.adsorbate_group(selected)) else {
            return Ok(false);
        };
        let moving: HashSet<_> = selected.iter().copied().collect();
        // Editing part of a molecule is different from moving the entire adsorbate.
        // A bond to the substrate (e.g. Pt–CO) does not split the group.
        if self.bonded_images().any(|(bond, _)| {
            self.atoms[bond.a].adsorbate
                && self.atoms[bond.b].adsorbate
                && moving.contains(&bond.a) != moving.contains(&bond.b)
        }) {
            return Ok(false);
        }
        let surface = self.slab_surface(cell);
        // A group can pass through a hollow without touching a substrate atom.
        // Only guard groups starting in the vacuum, so an existing crossing
        // can be corrected. Keep the displacement unwrapped even for large steps.
        if let Some(gap) = &surface.gap
            && selected
                .iter()
                .all(|&i| gap.headroom(self.atoms[i].xyz) > 0.)
            && selected.iter().any(|&i| {
                let p = self.atoms[i].xyz;
                dot3(sub3(next.atoms[i].xyz, p), gap.axis) >= gap.headroom(p)
            })
        {
            return Err("The group would reach the next slab. Move less or add vacuum.".into());
        }
        let grid = ContactGrid::new(
            cell,
            &surface,
            selected
                .iter()
                .map(|&i| (&self.atoms[i], next.atoms[i].xyz)),
        )?;
        for (i, atom) in self.atoms.iter().enumerate() {
            let internal = moving.contains(&i);
            if internal && !rotated {
                continue;
            }
            let adsorbate = surface.adsorbates.contains(&i);
            if grid.touches(next.atoms[i].xyz, |other, image, d| {
                let close = if internal {
                    d <= pair_bond_cutoff(&atom.element, &other.element)
                } else {
                    d < clearance(&atom.element, &other.element, adsorbate)
                };
                // Compare the same translated pair, not the nearest copy. This
                // skips invariant intragroup bonds even across a cell face and
                // lets the user back out of an existing contact.
                close
                    && d + 1e-8 < len3(sub3(sub3(atom.xyz, other.xyz), grid.cell.cartesian(image)))
            }) {
                return Err(if internal {
                    "The group would touch its periodic copy. Rotate less or use a larger cell."
                        .into()
                } else {
                    format!(
                        "The group would overlap atom #{}. Try a smaller change.",
                        i + 1
                    )
                });
            }
        }
        Ok(true)
    }

    fn orient_cluster<'a>(
        &'a self,
        cluster: &'a SurfaceCluster,
        tilt: f64,
        azimuth: f64,
    ) -> Result<ClusterPose<'a>, String> {
        let cell = self
            .cell
            .filter(|_| self.is_slab())
            .ok_or("Select a slab with vacuum before placing a cluster.")?;
        if cluster.atoms.is_empty() || self.atoms.len() + cluster.atoms.len() > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Choose a cluster that fits within {MAX_STUDIO_ATOMS} total atoms."
            ));
        }
        if !tilt.is_finite() || !azimuth.is_finite() {
            return Err("Enter finite tilt and azimuth angles.".into());
        }
        let normal = cell.surface_normal()?;
        let [x, y, z] = surface_axes(cell, normal, tilt, azimuth)?;
        // Centre the footprint laterally, then lift the lowest atom to the
        // requested height. Rotate about the centroid without wrapping atoms.
        let centroid = scale3(
            cluster
                .atoms
                .iter()
                .fold([0.; 3], |sum, a| add3(sum, a.xyz)),
            1. / cluster.atoms.len() as f64,
        );
        let mut offsets: Vec<_> = cluster
            .atoms
            .iter()
            .map(|atom| {
                let [u, v, w] = sub3(atom.xyz, centroid);
                add3(scale3(x, u), add3(scale3(y, v), scale3(z, w)))
            })
            .collect();
        let bottom = offsets
            .iter()
            .map(|&p| dot3(p, normal))
            .fold(f64::INFINITY, f64::min);
        for p in &mut offsets {
            *p = sub3(*p, scale3(normal, bottom));
        }

        // Index the oriented cluster once. Each candidate marker then only
        // translates the slab queries, even for a large unbonded nanoparticle.
        let surface = self.slab_surface(cell);
        let grid = ContactGrid::new(
            cell,
            &surface,
            cluster.atoms.iter().zip(offsets.iter().copied()),
        )?;
        for (atom, &p) in cluster.atoms.iter().zip(&offsets) {
            if grid.touches(p, |other, image, d| {
                image != [0.; 3] && d <= pair_bond_cutoff(&atom.element, &other.element)
            }) {
                return Err(
                    "The cluster touches its periodic copy. Rotate it or bake a larger supercell."
                        .into(),
                );
            }
        }
        let gap = surface
            .gap
            .as_ref()
            .ok_or("Select a slab with a substrate and vacuum.")?;
        let rise = offsets
            .iter()
            .map(|&p| dot3(p, gap.axis))
            .fold(0., f64::max);
        Ok(ClusterPose {
            rise,
            cell,
            surface,
            offsets,
            grid,
        })
    }
}

struct ClusterPose<'a> {
    rise: f64,
    cell: Lattice,
    surface: SlabSurface<'a>,
    offsets: Vec<[f64; 3]>,
    grid: ContactGrid<'a>,
}

impl ClusterPose<'_> {
    fn check_position(&self, base: [f64; 3]) -> Result<(), &'static str> {
        if self
            .surface
            .gap
            .as_ref()
            .is_some_and(|gap| self.rise >= gap.headroom(base))
        {
            return Err("The cluster reaches the next slab. Lower the height or add vacuum.");
        }
        if self
            .surface
            .atoms
            .iter()
            .enumerate()
            .any(|(i, &(element, p))| {
                let adsorbate = self.surface.adsorbates.contains(&i);
                self.grid.touches(sub3(p, base), |other, _, d| {
                    d < clearance(element, &other.element, adsorbate)
                })
            })
        {
            return Err(
                "The cluster clashes with existing atoms. Raise the height or choose another site.",
            );
        }
        Ok(())
    }
}

struct Site<'a> {
    atom: &'a Atom3,
    wrapped: [f64; 3],
    image: [i32; 3],
}

/// Reciprocal axes bound the projection of a contact sphere on each fractional
/// coordinate. Keep the original image to skip only intracluster contacts.
struct ContactGrid<'a> {
    cell: Lattice,
    axes: [[f64; 3]; 3],
    shape: [i32; 3],
    reach: f64,
    buckets: HashMap<[i32; 3], Vec<Site<'a>>>,
}

// Bin, shape and reciprocal basis are all three-component arrays.
#[allow(clippy::indexing_slicing)]
impl<'a> ContactGrid<'a> {
    fn new(
        cell: Lattice,
        surface: &SlabSurface<'_>,
        sites: impl Iterator<Item = (&'a Atom3, [f64; 3])> + Clone,
    ) -> Result<Self, String> {
        let elements: HashSet<_> = sites.clone().map(|(a, _)| a.element.as_str()).collect();
        let mut reach: f64 = 0.;
        for &left in &elements {
            for &right in &elements {
                reach = reach.max(pair_bond_cutoff(left, right));
            }
            for &(right, _) in &surface.atoms {
                reach = reach.max(clearance(left, right, true));
            }
        }
        let cell = Lattice {
            vectors: materials3d::reduce_cell_minkowski(cell.vectors).0,
        };
        let dual = cell
            .reciprocal()
            .ok_or("Degenerate slab surface vectors")?
            .map(|v| scale3(v, std::f64::consts::TAU.recip()));
        let shape = dual.map(|v| (len3(v) * reach).recip().floor().max(1.) as i32);
        let axes = [0, 1, 2].map(|i| scale3(dual[i], f64::from(shape[i])));
        let mut grid = Self {
            cell,
            axes,
            shape,
            reach,
            buckets: HashMap::new(),
        };
        for (atom, p) in sites {
            let bin = axes.map(|axis| dot3(p, axis).floor() as i32);
            let (key, image) = grid.split(bin);
            grid.buckets.entry(key).or_default().push(Site {
                atom,
                wrapped: sub3(p, cell.cartesian(image.map(f64::from))),
                image,
            });
        }
        Ok(grid)
    }

    fn split(&self, bin: [i32; 3]) -> ([i32; 3], [i32; 3]) {
        let key = [0, 1, 2].map(|i| bin[i].rem_euclid(self.shape[i]));
        let image = [0, 1, 2].map(|i| bin[i].div_euclid(self.shape[i]));
        (key, image)
    }

    fn touches(&self, p: [f64; 3], contact: impl Fn(&Atom3, [f64; 3], f64) -> bool) -> bool {
        let [xs, ys, zs] = self.axes.map(|axis| {
            let x = dot3(p, axis);
            let radius = len3(axis) * self.reach;
            (x - radius).floor() as i32..=(x + radius).floor() as i32
        });
        for x in xs {
            for y in ys.clone() {
                for z in zs.clone() {
                    let (key, image) = self.split([x, y, z]);
                    let Some(sites) = self.buckets.get(&key) else {
                        continue;
                    };
                    let query = sub3(p, self.cell.cartesian(image.map(f64::from)));
                    for site in sites {
                        let d = len3(sub3(query, site.wrapped));
                        if d <= self.reach
                            && contact(
                                site.atom,
                                sub3(image.map(f64::from), site.image.map(f64::from)),
                                d,
                            )
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
