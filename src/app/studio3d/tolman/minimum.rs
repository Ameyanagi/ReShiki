//! Search ligand torsions while keeping the P–X framework and cone axis fixed.
use super::super::structure::{bfs_component, rotate_around_axis};
use super::{Axis, Point3, Site, Structure, add3, cross3, dot3, len3, norm3, sub3};

// This is a geometric clash screen, independent of the unscaled radii
// used to measure the angle. Existing short contacts may not get shorter.
pub(in super::super) const CLEARANCE: f64 = 0.85;
const EPS: f64 = 1e-10;

fn separated(a: &Site, b: &Site) -> bool {
    let v = sub3(a.center, b.center);
    let d2 = dot3(v, v);
    if d2 + EPS >= (CLEARANCE * (a.radius + b.radius)).powi(2) {
        return true;
    }
    let input = sub3(a.input, b.input);
    d2 + EPS >= dot3(input, input)
}

fn compatible(a: &[Site], b: &[Site]) -> bool {
    a.iter().all(|i| b.iter().all(|j| separated(i, j)))
}

struct Rotor {
    // Indices within one arm. The near end of its first bond is P.
    near: Option<usize>,
    far: usize,
    moving: Vec<bool>,
}

impl Rotor {
    fn axis(&self, p: Site, sites: &[Site]) -> Option<(Point3, Point3)> {
        let origin = sites.get(self.far)?.center;
        let start = self.near.and_then(|i| sites.get(i)).copied().unwrap_or(p);
        let axis = norm3(sub3(origin, start.center));
        Some((origin, axis))
    }

    fn moves_sites(&self, p: Site, sites: &[Site]) -> bool {
        let Some((origin, axis)) = self.axis(p, sites) else {
            return false;
        };
        sites
            .iter()
            .zip(&self.moving)
            .any(|(atom, &moving)| moving && len3(cross3(axis, sub3(atom.center, origin))) > 1e-8)
    }
}

struct Rotors {
    root: Option<Rotor>,
    inner: Vec<Rotor>,
}

fn rotors(s: &Structure, graph: &[Vec<usize>], p: Site, sites: &[Site]) -> Rotors {
    let first = Rotor {
        near: None,
        far: 0,
        moving: (0..sites.len()).map(|i| i != 0).collect(),
    };
    let root = first.moves_sites(p, sites).then_some(first);
    let mut inner = Vec::new();
    for (bond, _) in s.bonded_images() {
        if bond.order != 1 {
            continue;
        }
        let index = |id| sites.iter().position(|site| site.id == id);
        let (Some(a), Some(b)) = (index(bond.a), index(bond.b)) else {
            continue;
        };
        // Sites were visited from P outwards. For a bridge the first
        // endpoint visited must be on the P side, regardless of bond order
        // in the input file. Keep entire rings together.
        let (near, far) = (a.min(b), a.max(b));
        let (Some(start), Some(end)) = (sites.get(near), sites.get(far)) else {
            continue;
        };
        if graph
            .get(end.id)
            .is_none_or(|neighbors| neighbors.len() < 2)
        {
            continue;
        }
        let distal = bfs_component(graph, end.id, Some((start.id, end.id)));
        if distal.contains(&start.id) {
            continue;
        }
        let rotor = Rotor {
            near: Some(near),
            far,
            moving: sites
                .iter()
                .map(|site| site.id != end.id && distal.contains(&site.id))
                .collect(),
        };
        if rotor.moves_sites(p, sites) {
            inner.push(rotor);
        }
    }
    // Resolve terminal groups before their parent torsions.
    inner.sort_by_key(|r| r.moving.iter().filter(|&&moves| moves).count());
    Rotors { root, inner }
}

struct Candidate {
    trial: i32,
    angle: f64,
    sites: Vec<Site>,
}

#[derive(Clone, Copy)]
struct Grid {
    step: f64,
    steps: i32,
}

fn samples(
    frame: Axis,
    p: Site,
    sites: &[Site],
    rotor: Option<&Rotor>,
    grid: Grid,
) -> Vec<Candidate> {
    let mut poses = Vec::new();
    let hinge = rotor.and_then(|r| r.axis(p, sites).map(|(o, u)| (r, o, u)));
    let steps = if hinge.is_some() { grid.steps } else { 1 };
    // Try 0, +1, -1, +2, -2 ... so ties retain the input orientation.
    for i in 0..steps {
        let mut moved = sites.to_vec();
        if i > 0
            && let Some((rotor, origin, axis)) = hinge
        {
            let offset = if i % 2 == 0 { -(i / 2) } else { (i + 1) / 2 };
            let angle = f64::from(offset) * grid.step;
            for (site, &moving) in moved.iter_mut().zip(&rotor.moving) {
                if moving {
                    site.center = add3(
                        origin,
                        rotate_around_axis(sub3(site.center, origin), axis, angle),
                    );
                }
            }
        }
        if let Ok((_, angle)) = frame.widest(&moved) {
            poses.push(Candidate {
                trial: i,
                angle,
                sites: moved,
            });
        }
    }
    poses.sort_by(|a, b| a.angle.total_cmp(&b.angle));
    poses
}

impl Axis {
    fn score(self, arms: &[Vec<Site>; 3]) -> Result<f64, &'static str> {
        arms.iter()
            .try_fold(0., |sum, arm| Ok(sum + self.widest(arm)?.1))
    }
}

// The smallest independent half-angles often put different arms on top
// of each other. Match all three together, with pairwise compatibility
// computed only for pairs whose combined angle can improve the result.
fn joint(
    frame: Axis,
    p: Site,
    arms: &mut [Vec<Site>; 3],
    rotors: &[Rotors; 3],
    grid: Grid,
) -> Result<(), &'static str> {
    let [a, b, c] = arms;
    let [ar, br, cr] = rotors;
    let a = samples(frame, p, a, ar.root.as_ref(), grid);
    let b = samples(frame, p, b, br.root.as_ref(), grid);
    let c = samples(frame, p, c, cr.root.as_ref(), grid);
    let (Some(first_a), Some(first_b), Some(first_c)) = (a.first(), b.first(), c.first()) else {
        return Ok(());
    };
    let mut best = frame.score(arms)?;
    if first_a.angle + first_b.angle + first_c.angle + EPS >= best {
        return Ok(());
    }
    // If the three independent minima fit together, no combination can
    // improve on them beyond coordinate precision. Prefer the shortest
    // rotation on each arm (positive first for ± ties). A clash falls
    // through to the full, strictly sorted search, including all ties.
    let nearest = [&a, &b, &c].map(|poses| {
        let limit = poses.first()?.angle + super::ANGULAR_TIE;
        poses
            .iter()
            .take_while(|p| p.angle <= limit)
            .min_by_key(|p| p.trial)
    });
    if let [Some(x), Some(y), Some(z)] = nearest
        && compatible(&x.sites, &y.sites)
        && compatible(&x.sites, &z.sites)
        && compatible(&y.sites, &z.sites)
    {
        if x.angle + y.angle + z.angle + EPS < best {
            *arms = [x, y, z].map(|pose| pose.sites.clone());
        }
        return Ok(());
    }
    let mut selected = None;
    let mut bc = vec![None; b.len()];
    for left in &a {
        if left.angle + first_b.angle + first_c.angle + EPS >= best {
            break;
        }
        // All three lists are sorted by increasing half-angle. Prune
        // candidates that cannot help even with the best remaining arm.
        let eligible: Vec<_> = c
            .iter()
            .enumerate()
            .take_while(|(_, z)| left.angle + first_b.angle + z.angle + EPS < best)
            .filter(|(_, z)| compatible(&left.sites, &z.sites))
            .collect();
        let Some(&(_, first)) = eligible.first() else {
            continue;
        };
        for (right, mask) in b.iter().zip(&mut bc) {
            let pair = left.angle + right.angle;
            if pair + first.angle + EPS >= best {
                break;
            }
            if !compatible(&left.sites, &right.sites) {
                continue;
            }
            let matches = mask.get_or_insert_with(|| {
                c.iter()
                    .map(|z| compatible(&right.sites, &z.sites))
                    .collect::<Vec<_>>()
            });
            if let Some(&(_, last)) = eligible
                .iter()
                .take_while(|(_, z)| pair + z.angle + EPS < best)
                .find(|(k, _)| matches.get(*k) == Some(&true))
            {
                best = pair + last.angle;
                selected = Some([left, right, last]);
            }
        }
    }
    if let Some(poses) = selected {
        *arms = poses.map(|pose| pose.sites.clone());
    }
    Ok(())
}

pub(super) fn search(
    s: &Structure,
    graph: &[Vec<usize>],
    p: Site,
    frame: Axis,
    arms: &mut [Vec<Site>; 3],
) -> Result<usize, &'static str> {
    // The search runs once per geometry in the Analyze cache, including
    // on the web. Bound the pair work before generating trial coordinates.
    let count = arms.iter().map(Vec::len).sum::<usize>();
    let steps = match count {
        ..=24 => 360,
        25..=60 => 120,
        61..=120 => 60,
        121..=240 => 24,
        _ => {
            return Err(
                "Minimum cone supports up to 240 substituent atoms. Use Current geometry for this ligand.",
            );
        }
    };
    let rotors = arms.each_ref().map(|sites| rotors(s, graph, p, sites));
    let torsions = rotors
        .iter()
        .map(|r| usize::from(r.root.is_some()) + r.inner.len())
        .sum();
    if torsions == 0 {
        return Ok(0);
    }

    // Changing the initial grid can lead into a different minimum when
    // the inner bonds turn. Keep the better result from both starting grids.
    let alternative = match count {
        ..=60 => 72,
        61..=120 => 36,
        _ => 0,
    };
    let mut second =
        (alternative > 0 && rotors.iter().any(|r| !r.inner.is_empty())).then(|| arms.clone());
    refine(frame, p, arms, &rotors, steps)?;
    if let Some(other) = &mut second {
        refine(frame, p, other, &rotors, alternative)?;
        if frame.score(other)? + EPS < frame.score(arms)? {
            std::mem::swap(arms, other);
        }
    }
    Ok(torsions)
}

fn refine(
    frame: Axis,
    p: Site,
    arms: &mut [Vec<Site>; 3],
    rotors: &[Rotors; 3],
    steps: i32,
) -> Result<(), &'static str> {
    let mut grid = Grid {
        step: std::f64::consts::TAU / f64::from(steps),
        steps,
    };
    for _ in 0..5 {
        joint(frame, p, arms, rotors, grid)?;
        if grid.steps > 72 {
            grid = Grid {
                step: 5_f64.to_radians(),
                steps: 72,
            };
        }
        for (i, set) in rotors.iter().enumerate() {
            for rotor in &set.inner {
                let Some(arm) = arms.get(i) else { continue };
                let (contact, current) = frame.widest(arm)?;
                // A stationary limiting atom bounds every trial from below.
                if !arm
                    .iter()
                    .zip(&rotor.moving)
                    .any(|(site, &moves)| moves && site.id == contact.id)
                {
                    continue;
                }
                let choices = samples(frame, p, arm, Some(rotor), grid);
                let better = choices
                    .into_iter()
                    .take_while(|c| c.angle + EPS < current)
                    .find(|c| {
                        // P, the other arms, and the fixed side of this cut.
                        // All 1–2 and 1–3 distances are invariant by construction.
                        c.sites.iter().zip(&rotor.moving).all(|(site, &moves)| {
                            !moves
                                || (separated(site, &p)
                                    && c.sites.iter().zip(&rotor.moving).all(
                                        |(other, &also_moves)| also_moves || separated(site, other),
                                    )
                                    && arms.iter().enumerate().all(|(j, other)| {
                                        i == j || other.iter().all(|x| separated(site, x))
                                    }))
                        })
                    });
                if let Some(chosen) = better
                    && let Some(arm) = arms.get_mut(i)
                {
                    *arm = chosen.sites;
                }
            }
        }
        grid = Grid {
            step: grid.step / 5.,
            steps: 11,
        };
    }
    Ok(())
}
