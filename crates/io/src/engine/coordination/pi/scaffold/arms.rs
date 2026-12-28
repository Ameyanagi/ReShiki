//! Fit each ligand as a single rigid group. A terminal arm points
//! away from its metal. A linker spans the axis between two metals.
use super::super::super::{
    Ligand, branches, chelate, cp, ligand_positions, monodentate, moved, rigid,
};
use super::{Document, Neighbors, Point, Positions, Site, heading, polar};
use crate::{attachments::cp::CpRing, scene::PiContact};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::{PI, TAU},
};

// Two different ends of a ligand bind to different metals. Draw the
// ligand once, with the donor pair on the x axis, before fitting the core.
pub struct Link {
    pub(super) end: u64,
    pub(super) shape: Positions,
    pub(super) gap: f32,
    pub(super) bent: bool,
}

impl Link {
    // Depth behind the donor line after aligning the two endpoints.
    pub(super) fn overhang(&self) -> f32 {
        let depth = self.shape.values().map(|p| -p.y).fold(0., f32::max);
        if depth < 0.0001 { 0. } else { depth }
    }

    pub(super) fn new(doc: &Document, atoms: &HashSet<u64>, start: u64, end: u64) -> Option<Self> {
        // A two-atom linker has no internal vertex. Only a triple bond
        // calls for a straight M–X–Y–M axis.
        if atoms.len() == 2 {
            let bent = doc.bond_between(start, end)?.1.order != 3;
            let half = if bent { 0.68 } else { 0.825 };
            return Some(Self {
                end,
                shape: Positions::from([
                    (start, Point::new(-half, 0.)),
                    (end, Point::new(half, 0.)),
                ]),
                gap: if bent { 3.65 } else { 5.35 },
                bent,
            });
        }
        let part = rigid::fragment(doc, atoms);
        let mol = super::molecular::prepare(&part).ok()?;
        let labelled = |id| {
            part.atom(id)
                .is_some_and(|a| crate::atom_labels::visible(a, &part))
        };
        let step = if part.bonds.iter().any(|b| labelled(b.a) && labelled(b.b)) {
            1.55
        } else {
            1.1
        };
        let mut shape = ligand_positions(&mol, step, false, None)?;
        let (a, b) = (*shape.get(&start)?, *shape.get(&end)?);
        let mid = a.lerp(b, 0.5);
        let angle = -heading(a, b).to_degrees();
        let radius = a.distance(b) / 2.;
        // Put the bulk of a bridge on the positive side of its donor
        // axis. The metal edge will turn this side away from the core.
        let mut side = 0.;
        for atom in &part.atoms {
            let p = shape.get_mut(&atom.id)?;
            *p = p.turned(mid, angle).offset(-mid.x, -mid.y);
            side += p.y;
        }
        if side < -0.0001 {
            for p in shape.values_mut() {
                p.y = -p.y;
            }
        }
        Some(Self {
            end,
            shape,
            gap: 2. * radius + 3.7,
            bent: false,
        })
    }
}

pub(super) struct Arm {
    shape: Positions,
    width: f32,
    reach: f32,
}

pub(super) fn connected(adj: &Neighbors, donor: u64) -> HashSet<u64> {
    let mut atoms = HashSet::new();
    let mut todo = vec![donor];
    while let Some(i) = todo.pop() {
        if atoms.insert(i) {
            todo.extend(adj.get(&i).into_iter().flatten().map(|e| e.0));
        }
    }
    atoms
}

pub(super) fn collect(
    doc: &Document,
    site: &Site,
    adj: &Neighbors,
    faces: &[CpRing],
    contacts: &[PiContact],
    ranks: &HashMap<u64, u32>,
) -> Option<Vec<Arm>> {
    let length = doc.drawing_style.bond_length_world;
    let zero = Point::default();
    let current: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let mut remaining = site.terminal.clone();
    remaining.sort_by_key(|id| ranks.get(id));
    let mut arms = Vec::new();
    for face in faces.iter().filter(|f| f.metal == site.id) {
        if !face.ring.iter().all(|id| remaining.contains(id)) {
            return None;
        }
        remaining.retain(|id| !face.ring.contains(id));
        let slots = cp::substituent_slots(&face.substituents, 0, 1)?;
        let ring = cp::projected_ring(zero, 0., length);
        let mut shape = Positions::new();
        for ((carbon, branch), slot) in face.ring.into_iter().zip(&face.substituents).zip(slots) {
            let &(p, dir) = ring.get(slot)?;
            shape.insert(carbon, p);
            if let Some(&root) = branch.first() {
                let from = *current.get(&root)?;
                let axis = heading(*current.get(&carbon)?, from);
                let atoms = branch.iter().copied().collect();
                shape.extend(moved(
                    &current,
                    &atoms,
                    from,
                    dir - axis,
                    polar(p, length, dir),
                )?);
            }
        }
        arms.push(Arm::new(shape, length, 1.9));
    }
    // Partition by covalent connectivity before counting contacts. A
    // diene has two painted sites, but it still moves as a single ligand.
    while let Some(&donor) = remaining.first() {
        let atoms = connected(adj, donor);
        let donors: Vec<_> = remaining
            .iter()
            .copied()
            .filter(|id| atoms.contains(id))
            .collect();
        remaining.retain(|id| !atoms.contains(id));
        let ligand = Ligand { atoms, donors };
        let sites: Vec<_> = contacts
            .iter()
            .filter(|c| c.metal == site.id && c.donors.iter().any(|id| ligand.atoms.contains(id)))
            .collect();
        let (shape, reach) = match (sites.as_slice(), ligand.donors.as_slice()) {
            ([], [_]) => {
                let axis = cp::branch_axis(doc, donor, &ligand.atoms).unwrap_or(0.);
                let pivot = polar(*current.get(&donor)?, -length, axis);
                let mut shape = monodentate(doc, &ligand, &current, pivot, 0., 0.)?;
                let bend = matches!(doc.atom(donor)?.element.as_str(), "S" | "O")
                    && adj.get(&donor).is_some_and(|n| n.len() == 1);
                for p in shape.values_mut() {
                    *p = p.offset(-pivot.x, -pivot.y);
                    if bend {
                        *p = p.turned(zero, 55.);
                    }
                }
                (shape, 2.)
            }
            ([], &[a, b]) => {
                let metal = doc.atom(site.id)?;
                let mut shape = chelate(doc, metal, &ligand, [a, b], 0., PI / 5., 2. * length)?;
                for p in shape.values_mut() {
                    *p = p.offset(-metal.position.x - 1.6 * length, -metal.position.y);
                }
                (shape, 1.6)
            }
            ([_, _], donors) if sites.iter().all(|c| c.donors.len() == 2) => {
                let shape =
                    super::super::diene(doc, adj, donors, Point::new(-1.75 * length, 0.), 0.)?;
                (shape, 1.75)
            }
            ([contact], donors) if contact.donors.len() == donors.len() => {
                let donors = &contact.donors;
                if contact.cyclic {
                    let mut shape =
                        super::super::arene::project(donors, adj, &current, zero, 1., length)?;
                    let mut reach = 0.;
                    for id in donors {
                        reach += shape.get(id)?.y / length / donors.len() as f32;
                    }
                    for p in shape.values_mut() {
                        *p = Point::new(p.y - reach * length, -p.x);
                    }
                    (shape, reach)
                } else {
                    (
                        super::super::open_chain(doc, adj, donors, |x, y| {
                            Point::new((x - 1.75) * length, y * length)
                        })?,
                        1.75,
                    )
                }
            }
            _ => return None,
        };
        arms.push(Arm::new(shape, length, reach));
    }
    arms.sort_by(|a, b| b.width.total_cmp(&a.width));
    Some(arms)
}

impl Arm {
    // A bridge substituent is anchored at the shared donor. Precompute
    // all its pendant atoms once and rotate the whole group with the donor.
    pub(super) fn bridge(doc: &Document, adj: &Neighbors, donor: u64) -> Option<Self> {
        let length = doc.drawing_style.bond_length_world;
        let neighbors = adj.get(&donor)?;
        let angles: &[f32] = match neighbors.len() {
            1 => &[0.],
            2 => &[-PI / 3., PI / 3.],
            3 => &[-PI / 2., 0., PI / 2.],
            _ => return None,
        };
        let links = adj
            .iter()
            .map(|(&id, ns)| (id, ns.iter().map(|e| e.0).collect()))
            .collect();
        let current = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
        let span = if matches!(neighbors.as_slice(), [(_, 3)]) {
            1.5
        } else {
            1.
        };
        let mut shape = branches::spread(
            &links,
            &current,
            donor,
            Point::default(),
            span * length,
            angles,
            None,
        )?;
        shape.remove(&donor);
        Some(Self::new(shape, length, 0.))
    }

    pub(super) fn extent(&self) -> f32 {
        self.shape.values().map(|p| p.x).fold(0., f32::max)
    }

    pub(super) fn atoms(&self) -> impl Iterator<Item = u64> + '_ {
        self.shape.keys().copied()
    }

    pub(super) fn draw(&self, points: &mut Positions, to: Point, angle: f32) -> Option<()> {
        for (&id, p) in &self.shape {
            let q = p.turned(Point::default(), angle.to_degrees());
            points
                .insert(id, to.offset(q.x, q.y))
                .is_none()
                .then_some(())?;
        }
        Some(())
    }

    fn new(mut shape: Positions, length: f32, reach: f32) -> Self {
        let mut half = 0.34_f32;
        for p in shape.values_mut() {
            p.x /= length;
            p.y /= length;
            half = half.max((p.y.abs() + 0.38).atan2(p.x + reach));
        }
        Self {
            shape,
            width: 2. * half.min(PI / 2.),
            reach,
        }
    }
}

// Distribute whole footprints among the free angular intervals. At an
// interior vertex of a chain both sides are available. On a cycle keep
// the centre free for the bridges.
pub(super) fn place(
    points: &mut Positions,
    origin: Point,
    mut rays: Vec<f32>,
    outside: Option<f32>,
    arms: &[Arm],
    spread: f32,
    reverse: bool,
) -> Option<()> {
    if arms.is_empty() {
        return Some(());
    }
    rays.sort_by(f32::total_cmp);
    let mut gaps = Vec::new();
    for (&a, &b) in rays.iter().zip(rays.iter().cycle().skip(1)) {
        let width = if rays.len() == 1 {
            TAU
        } else {
            (b - a).rem_euclid(TAU)
        };
        if outside.is_some_and(|dir| (dir - a).rem_euclid(TAU) > width) || width < 0.5 {
            continue;
        }
        gaps.push((a, width, Vec::<&Arm>::new(), 0.0_f32));
    }
    for arm in arms {
        let score = |g: &(f32, f32, Vec<&Arm>, f32)| g.1 / (g.3 + arm.width);
        let best = gaps
            .iter_mut()
            .max_by(|a, b| score(a).total_cmp(&score(b)))?;
        best.2.push(arm);
        best.3 += arm.width;
    }
    for (start, width, mut group, occupied) in gaps {
        if group.is_empty() {
            continue;
        }
        // The two largest arms are separated by the smaller ones.
        if group.len() > 2 {
            group.get_mut(1..)?.reverse();
        }
        if reverse {
            group.reverse();
        }
        let n = group.len() as f32;
        // A fan spanning the whole circle can fold long groups over
        // the next metal. Leave a corridor for its own terminal ligands.
        // A single off-axis bridge can point the whole fan at the
        // neighbouring metal. Centre a crowded fan on the outside axis
        // while keeping its two edges within the available sector.
        let (start, width) = if n > 2.
            && let Some(axis) = outside
        {
            let side = (axis - start).rem_euclid(TAU);
            let half = side.min(width - side);
            if half >= PI * 0.55 {
                (axis - half, 2. * half)
            } else {
                (start, width)
            }
        } else {
            (start, width)
        };
        let width_used = width.min(4.24 + width / (n + 1.));
        let space = (width_used / (n + 1.)).min(PI * 2. / 3.);
        let extra = (width_used - space - occupied) / n;
        let mut turn = start + (width - occupied - extra * n) * 0.5;
        for arm in group {
            let sector = arm.width + extra;
            let angle = turn + sector / 2.;
            turn += sector;
            let to = polar(origin, arm.reach * spread, angle);
            arm.draw(points, to, angle)?;
        }
    }
    Some(())
}
