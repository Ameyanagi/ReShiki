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

    /// The marker's base already includes the requested height above the substrate.
    pub(in super::super) fn cluster_positions(
        &self,
        cluster: &SurfaceCluster,
        base: [f64; 3],
        tilt: f64,
        azimuth: f64,
    ) -> Result<Vec<[f64; 3]>, String> {
        self.orient_cluster(cluster, tilt, azimuth)?.positions(base)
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
        !selected.is_empty()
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
            if let Some((other, d)) = grid.contact(next.atoms[i].xyz, |other, image, d| {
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
                    periodic_contact(&atom.element, &other.element, d)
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

    pub(in super::super) fn orient_cluster<'a>(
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
            if let Some((other, d)) = grid.contact(p, |other, image, d| {
                image != [0.; 3] && d <= pair_bond_cutoff(&atom.element, &other.element)
            }) {
                return Err(periodic_contact(&atom.element, &other.element, d));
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

pub(in super::super) struct ClusterPose<'a> {
    rise: f64,
    cell: Lattice,
    surface: SlabSurface<'a>,
    offsets: Vec<[f64; 3]>,
    grid: ContactGrid<'a>,
}

impl ClusterPose<'_> {
    pub(in super::super) fn sites(&self, height: f64) -> Vec<SurfaceSite> {
        // Large slabs still support the named site resolver without showing markers.
        if self.surface.atoms.len() > 260 {
            return Vec::new();
        }
        let mut sites = self.surface.sites(self.cell, height);
        for site in &mut sites {
            site.occupied = self.check_position(site.position).is_err();
        }
        sites
    }

    pub(in super::super) fn resolve_site(
        &self,
        site: AdsorbateSite,
        height: f64,
    ) -> Result<[f64; 3], String> {
        self.surface
            .resolve_site(self.cell, site, height, |base| {
                self.check_position(base).is_err()
            })
            .map(|(_, base)| base)
    }

    pub(in super::super) fn positions(self, base: [f64; 3]) -> Result<Vec<[f64; 3]>, String> {
        if !base.iter().all(|v| v.is_finite()) {
            return Err("The placement position must be finite.".into());
        }
        self.check_position(base)?;
        Ok(self.offsets.into_iter().map(|p| add3(base, p)).collect())
    }

    fn check_position(&self, base: [f64; 3]) -> Result<(), &'static str> {
        let gap = self
            .surface
            .gap
            .as_ref()
            .ok_or("Select a slab with vacuum.")?;
        if self.rise >= gap.headroom(base) {
            return Err("The cluster reaches the next slab. Lower the height or add vacuum.");
        }
        // The cluster spans [0, rise] in fractional c relative to the site.
        // Skip layers outside contact range on both sides of that interval.
        // A lateral translation has zero projection even in a sheared cell.
        let margin = self.grid.surface_reach * len3(gap.axis);
        if self
            .surface
            .atoms
            .iter()
            .enumerate()
            .any(|(i, &(element, p))| {
                let delta = sub3(p, base);
                let height = dot3(delta, gap.axis).rem_euclid(1.);
                if height > self.rise + margin && height < 1. - margin {
                    return false;
                }
                let adsorbate = self.surface.adsorbates.contains(&i);
                self.grid
                    .contact(delta, |other, _, d| {
                        d < clearance(element, &other.element, adsorbate)
                    })
                    .is_some()
            })
        {
            return Err(
                "The cluster clashes with existing atoms. Raise the height or choose another site.",
            );
        }
        Ok(())
    }
}

fn periodic_contact(left: &str, right: &str, distance: f64) -> String {
    let cutoff = pair_bond_cutoff(left, right);
    format!(
        "{left}–{right} to a periodic copy is {distance:.2} Å (cutoff {cutoff:.2} Å). Rotate the group or use a larger cell."
    )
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
    surface_reach: f64,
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
        let mut surface_reach: f64 = 0.;
        for &left in &elements {
            for &right in &elements {
                reach = reach.max(pair_bond_cutoff(left, right));
            }
            for (i, &(right, _)) in surface.atoms.iter().enumerate() {
                surface_reach =
                    surface_reach.max(clearance(left, right, surface.adsorbates.contains(&i)));
            }
        }
        let reach = reach.max(surface_reach);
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
            surface_reach,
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

    fn contact(
        &self,
        p: [f64; 3],
        contact: impl Fn(&Atom3, [f64; 3], f64) -> bool,
    ) -> Option<(&'a Atom3, f64)> {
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
                            return Some((site.atom, d));
                        }
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
