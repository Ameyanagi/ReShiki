use super::super::geometry::Transform;
use super::*;

impl Input<'_> {
    pub(in crate::depict) fn preserve_spiro_rings_with_work(
        &self,
        original: &Fragment,
        repaired: &Fragment,
        bond_length: f64,
        remaining: &mut usize,
    ) -> Result<Fragment, Error> {
        self.with_work(repaired, remaining, |value, session| {
            let tolerance = bond_length * 1e-6;
            let mut shortened_ring = false;
            // Only rings drawn regular before repair qualify.
            'rings: for ring in &self.rings.atoms {
                session.spend(1)?;
                if !original.atoms.contains_key(at(ring, 0)?) {
                    continue;
                }
                let (mut minimum, mut maximum) = (f64::INFINITY, 0.0f64);
                for (i, &a) in ring.iter().enumerate() {
                    session.spend(1)?;
                    let b = *at(ring, (i + 1) % ring.len())?;
                    let length = |fragment: &Fragment| -> Result<f64, Error> {
                        Ok(squared(sub(
                            atom(fragment, a)?.location,
                            atom(fragment, b)?.location,
                        )?)?
                        .sqrt())
                    };
                    if (length(original)? - bond_length).abs() > tolerance {
                        continue 'rings;
                    }
                    let length = length(value)?;
                    minimum = minimum.min(length);
                    maximum = maximum.max(length);
                }
                shortened_ring |= maximum - minimum > tolerance;
            }
            if !shortened_ring {
                // ShortenBonds may shrink the same substituent repeatedly
                // (#1122). Keep the flips and opened angles, restore only
                // affected terminals, then let the path rotate at full length.
                let mut terminals = Vec::new();
                for (&id, end) in &value.atoms {
                    session.spend(1)?;
                    if end.fixed || self.degree(id)? != 1 {
                        continue;
                    }
                    let parent = self.only_neighbor(id)?;
                    // In a two-atom component either end is a terminal.
                    // Restore the bond once, leaving a pinned end in place.
                    if parent < id && self.degree(parent)? == 1 && !atom(value, parent)?.fixed {
                        continue;
                    }
                    let before = sub(
                        atom(original, id)?.location,
                        atom(original, parent)?.location,
                    )?;
                    let length = squared(before)?.sqrt();
                    let pivot = atom(value, parent)?.location;
                    let direction = sub(end.location, pivot)?;
                    let current = squared(direction)?.sqrt();
                    if (length - bond_length).abs() <= tolerance
                        && current > 0.75
                        && current < length - tolerance
                    {
                        terminals.push((id, pivot, scale(direction, length / current)?, current));
                    }
                }
                if terminals.is_empty() {
                    return Ok(());
                }
                // Keep clear terminals at full length. For blocked ones try
                // one native shortening step, then keep their previous length.
                // Start each trial from the same angles so rotations don't add up.
                let mut limits = BTreeMap::new();
                for trial in 0..3 {
                    session.spend(value.atoms.len())?;
                    let mut candidate = value.clone();
                    let mut moved = false;
                    for &(id, pivot, vector, current) in &terminals {
                        let fraction = limits.get(&id).copied().unwrap_or(1.0);
                        if current < fraction * bond_length - tolerance {
                            atom_mut(&mut candidate, id)?.location =
                                add(pivot, scale(vector, fraction)?)?;
                            moved = true;
                        }
                    }
                    if !moved {
                        break;
                    }
                    self.path_angle_expansion(&mut candidate, session)?;
                    let collisions = self.find_in_place(&mut candidate, true, true, session)?;
                    if collisions.is_empty() {
                        *value = candidate;
                        break;
                    }
                    session.spend(collisions.len())?;
                    let limit = if trial == 0 { 0.9 } else { 0.0 };
                    for (a, b) in collisions {
                        limits.insert(a, limit);
                        limits.insert(b, limit);
                    }
                }
                return Ok(());
            }
            let mut spiro = false;
            for &id in original.atoms.keys() {
                session.spend(1)?;
                if self.spiro(id, session)? {
                    spiro = true;
                    break;
                }
            }
            if !spiro {
                return Ok(());
            }
            // ShortenBonds can squash a regular ring to clear a spiro clash
            // (#1112). Rotate the unshortened sides using the existing repair.
            session.spend(original.atoms.len())?;
            let mut candidate = original.clone();
            self.path_angle_expansion(&mut candidate, session)?;
            if self
                .find_in_place(&mut candidate, true, true, session)?
                .is_empty()
            {
                *value = candidate;
            }
            Ok(())
        })
    }

    fn one_side(
        &self,
        start: usize,
        blocked: usize,
        session: &mut Session,
    ) -> Result<Vec<usize>, Error> {
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            session.spend(1)?;
            if !seen.insert(id) {
                continue;
            }
            result.push(id);
            let neighbors = at(&self.neighbors, id)?;
            session.spend(neighbors.len())?;
            for &(neighbor, _) in neighbors.iter().rev() {
                if neighbor != blocked && !seen.contains(&neighbor) {
                    stack.push(neighbor);
                }
            }
        }
        Ok(result)
    }
    fn reflect(value: &mut EmbeddedAtom, first: Point, second: Point) -> Result<(), Error> {
        let mut temp = add(value.location, value.normal)?;
        value.location = geometry::reflect_point(value.location, first, second)?;
        temp = geometry::reflect_point(temp, first, second)?;
        value.normal = sub(temp, value.location)?;
        value.counter_clockwise = !value.counter_clockwise;
        Ok(())
    }
    fn flip_bond(
        &self,
        value: &mut Fragment,
        id: usize,
        flip_end: bool,
        session: &mut Session,
    ) -> Result<(), Error> {
        let bond = at(&self.graph.bonds, id)?;
        if *at(&self.ring_bonds, id)? {
            return Err(Error::Invalid("flip of ring bond"));
        }
        let (begin, end) = if flip_end {
            (bond.a, bond.b)
        } else {
            (bond.b, bond.a)
        };
        atom(value, begin)?;
        atom(value, end)?;
        let end_side = self.one_side(end, begin, session)?;
        session.spend(value.atoms.len() + end_side.len())?;
        let fixed = value.atoms.values().any(|a| a.fixed);
        if fixed {
            for &id in &end_side {
                if atom(value, id)?.fixed {
                    return Ok(());
                }
            }
        }
        let other_count = value
            .atoms
            .len()
            .checked_sub(end_side.len())
            .ok_or(Error::Invalid("fragment omits graph component"))?;
        let end_flip = other_count >= end_side.len();
        let selected = end_side.into_iter().collect::<BTreeSet<_>>();
        let ids = value.atoms.keys().copied().collect::<Vec<_>>();
        for id in ids {
            session.spend(1)?;
            if end_flip ^ !selected.contains(&id) {
                // Native axis endpoints are references into the same map.
                // Reflecting an endpoint can change the axis by roundoff,
                // including before the second reflection of loc + normal.
                let mut temp = add(atom(value, id)?.location, atom(value, id)?.normal)?;
                let location = geometry::reflect_point(
                    atom(value, id)?.location,
                    atom(value, begin)?.location,
                    atom(value, end)?.location,
                )?;
                atom_mut(value, id)?.location = location;
                temp = geometry::reflect_point(
                    temp,
                    atom(value, begin)?.location,
                    atom(value, end)?.location,
                )?;
                let a = atom_mut(value, id)?;
                a.normal = sub(temp, a.location)?;
                a.counter_clockwise = !a.counter_clockwise;
            }
        }
        Ok(())
    }
    fn spiro(&self, id: usize, session: &mut Session) -> Result<bool, Error> {
        let neighbors = at(&self.neighbors, id)?;
        let rings = at(&self.atom_rings, id)?;
        if neighbors.len() != 4 || rings.len() != 2 {
            return Ok(false);
        }
        let first = at(&self.rings.atoms, *at(rings, 0)?)?;
        let second = at(&self.rings.atoms, *at(rings, 1)?)?;
        session.spend(first.len() + second.len())?;
        let a = first.iter().copied().collect::<BTreeSet<_>>();
        let b = second.iter().copied().collect::<BTreeSet<_>>();
        if a.intersection(&b).count() != 1 {
            return Ok(false);
        }
        let (mut na, mut nb) = (0, 0);
        for &(neighbor, _) in neighbors {
            match (a.contains(&neighbor), b.contains(&neighbor)) {
                (true, false) => na += 1,
                (false, true) => nb += 1,
                _ => return Ok(false),
            }
        }
        Ok(na == 2 && nb == 2)
    }
    fn flip_spiro(
        &self,
        value: &mut Fragment,
        id: usize,
        session: &mut Session,
    ) -> Result<(), Error> {
        let ring = at(&self.rings.atoms, *at(at(&self.atom_rings, id)?, 0)?)?;
        session.spend(ring.len())?;
        let selected = ring.iter().copied().collect::<BTreeSet<_>>();
        let neighbors = at(&self.neighbors, id)?
            .iter()
            .filter_map(|&(n, _)| selected.contains(&n).then_some(n))
            .collect::<Vec<_>>();
        if neighbors.len() != 2 {
            return Err(Error::Invalid("spiro ring neighbors"));
        }
        let n1 = *at(&neighbors, 0)?;
        let n2 = *at(&neighbors, 1)?;
        let side = self.one_side(n1, id, session)?;
        let first = atom(value, id)?.location;
        let midpoint = scale(
            add(atom(value, n1)?.location, atom(value, n2)?.location)?,
            0.5,
        )?;
        session.spend(side.len() * 2)?;
        for &id in &side {
            if atom(value, id)?.fixed {
                return Ok(());
            }
        }
        for id in side {
            Self::reflect(atom_mut(value, id)?, first, midpoint)?;
        }
        Ok(())
    }
    fn rotatable(&self, a: usize, b: usize, session: &mut Session) -> Result<Vec<usize>, Error> {
        let path = self.shortest_path(a, b, session)?;
        if path.len() < 4 {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for pair in path
            .iter()
            .skip(1)
            .take(path.len() - 2)
            .copied()
            .collect::<Vec<_>>()
            .windows(2)
        {
            session.spend(1)?;
            let id = self.bond(*at(pair, 0)?, *at(pair, 1)?)?;
            if at(&self.metadata.bonds, id)?.stereo <= 1 && !*at(&self.ring_bonds, id)? {
                result.push(id);
            }
        }
        Ok(result)
    }
    fn try_bonds(
        &self,
        value: &mut Fragment,
        pair: (usize, usize),
        count: usize,
        density: f64,
        done: &mut BTreeMap<usize, usize>,
        session: &mut Session,
    ) -> Result<bool, Error> {
        for id in self.rotatable(pair.0, pair.1, session)? {
            let tries = done.entry(id).or_default();
            if *tries >= MAX_FLIPS {
                continue;
            }
            *tries += 1;
            for end in [true, false] {
                self.flip_bond(value, id, end, session)?;
                let pairs = self.find_in_place(value, true, true, session)?;
                let new_density = Self::density(value)?;
                if pairs.len() < count {
                    done.insert(id, MAX_FLIPS);
                    return Ok(true);
                }
                if pairs.len() == count && new_density < density {
                    return Ok(true);
                }
                // Native rejection reflects again; restoring a snapshot would
                // discard observable rounding in both coordinates and normals.
                self.flip_bond(value, id, end, session)?;
            }
        }
        Ok(false)
    }
    pub(super) fn bond_and_spiro(
        &self,
        value: &mut Fragment,
        session: &mut Session,
    ) -> Result<(), Error> {
        let mut spiros = BTreeSet::new();
        for id in 0..self.graph.atoms.len() {
            session.spend(1)?;
            if self.spiro(id, session)? {
                spiros.insert(id);
            }
        }
        let mut pairs = self.find_in_place(value, true, true, session)?;
        let mut bonds = BTreeMap::new();
        let mut done_spiros = BTreeMap::new();
        for _ in 0..MAX_ITERATIONS {
            let Some(&pair) = pairs.first() else {
                break;
            };
            let count = pairs.len();
            let density = Self::density(value)?;
            if !self.try_bonds(value, pair, count, density, &mut bonds, session)? {
                for id in self.shortest_path(pair.0, pair.1, session)? {
                    if !spiros.contains(&id)
                        || done_spiros.get(&id).copied().unwrap_or(0) >= MAX_FLIPS
                    {
                        continue;
                    }
                    self.flip_spiro(value, id, session)?;
                    let trial = self.find_in_place(value, true, true, session)?;
                    let new_density = Self::density(value)?;
                    if trial.len() < count {
                        done_spiros.insert(id, MAX_FLIPS);
                        break;
                    }
                    if trial.len() == count && new_density < density {
                        *done_spiros.entry(id).or_insert(0) += 1;
                        break;
                    }
                    self.flip_spiro(value, id, session)?;
                }
            }
            pairs = self.find_in_place(value, true, true, session)?;
        }
        Ok(())
    }
    fn degree(&self, id: usize) -> Result<usize, Error> {
        Ok(at(&self.neighbors, id)?.len())
    }
    fn only_neighbor(&self, id: usize) -> Result<usize, Error> {
        let neighbors = at(&self.neighbors, id)?;
        if neighbors.len() != 1 {
            return Err(Error::Invalid("terminal atom needs one neighbor"));
        }
        Ok(at(neighbors, 0)?.0)
    }
    fn closest_neighbor(
        &self,
        source: usize,
        other: usize,
        session: &mut Session,
    ) -> Result<usize, Error> {
        let mut result = 0;
        let mut minimum = 100_000_000;
        for &(neighbor, _) in at(&self.neighbors, other)? {
            session.spend(1)?;
            let distance = self.distance(source, neighbor, session)?;
            if distance < minimum {
                minimum = distance;
                result = neighbor;
            }
        }
        Ok(result)
    }
    pub(super) fn open_angles(
        &self,
        value: &mut Fragment,
        session: &mut Session,
    ) -> Result<(), Error> {
        for (a, b) in self.find_in_place(value, false, true, session)? {
            let (degree_a, degree_b) = (self.degree(a)?, self.degree(b)?);
            let (fixed_a, fixed_b) = (atom(value, a)?.fixed, atom(value, b)?.fixed);
            if (degree_a > 1 || fixed_a) && (degree_b > 1 || fixed_b) {
                continue;
            }
            let (first, second, kind) = if degree_a == 1 && !fixed_a && degree_b == 1 && !fixed_b {
                (self.only_neighbor(a)?, self.only_neighbor(b)?, 1)
            } else if degree_a == 1 && !fixed_a && (degree_b > 1 || fixed_b) {
                let first = self.only_neighbor(a)?;
                (first, self.closest_neighbor(first, b, session)?, 2)
            } else {
                let second = self.only_neighbor(b)?;
                (self.closest_neighbor(second, a, session)?, second, 3)
            };
            let v2 = sub(atom(value, a)?.location, atom(value, first)?.location)?;
            let v1 = sub(atom(value, second)?.location, atom(value, first)?.location)?;
            let mut angle = match kind {
                1 => 0.1222,
                2 => 2.0 * 0.1222,
                _ => -2.0 * 0.1222,
            };
            if cross(v1, v2)? < 0.0 {
                angle *= -1.0;
            }
            // Native constructs both transforms before either atom moves.
            // A terminal pair can use each other's position as the center.
            let first_transform = if kind != 3 {
                Some(Transform::rotate(atom(value, first)?.location, angle)?)
            } else {
                None
            };
            let second_transform = if kind != 2 {
                Some(Transform::rotate(
                    atom(value, second)?.location,
                    if kind == 1 { -angle } else { angle },
                )?)
            } else {
                None
            };
            if let Some(transform) = first_transform {
                let a = atom_mut(value, a)?;
                a.location = transform.apply(a.location)?;
            }
            if let Some(transform) = second_transform {
                let a = atom_mut(value, b)?;
                a.location = transform.apply(a.location)?;
            }
        }
        Ok(())
    }
    fn ring_path(
        &self,
        start: usize,
        session: &mut Session,
    ) -> Result<Vec<(usize, [usize; 2])>, Error> {
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            session.spend(1)?;
            if seen.contains(&id) {
                continue;
            }
            let mut neighbors = Vec::new();
            for &(neighbor, bond) in at(&self.neighbors, id)? {
                session.spend(1)?;
                if *at(&self.ring_bonds, bond)? {
                    neighbors.push(neighbor);
                }
            }
            if neighbors.len() != 2 {
                continue;
            }
            let pair = [*at(&neighbors, 0)?, *at(&neighbors, 1)?];
            seen.insert(id);
            result.push((id, pair));
            for &neighbor in pair.iter().rev() {
                if !seen.contains(&neighbor) {
                    stack.push(neighbor);
                }
            }
        }
        Ok(result)
    }
    fn shorten_terminal(&self, value: &mut Fragment, id: usize) -> Result<(), Error> {
        let neighbor = self.only_neighbor(id)?;
        let relative = scale(
            sub(atom(value, id)?.location, atom(value, neighbor)?.location)?,
            0.9,
        )?;
        if squared(relative)?.sqrt() > 0.75 {
            let location = add(relative, atom(value, neighbor)?.location)?;
            atom_mut(value, id)?.location = location;
        }
        Ok(())
    }
    pub(super) fn shorten_bonds(
        &self,
        value: &mut Fragment,
        session: &mut Session,
    ) -> Result<(), Error> {
        let mut pairs = self.find_in_place(value, false, true, session)?;
        for _ in 0..MAX_ITERATIONS {
            let Some(&(mut a, mut b)) = pairs.first() else {
                break;
            };
            let (fixed_a, mut fixed_b) = (atom(value, a)?.fixed, atom(value, b)?.fixed);
            if fixed_a && fixed_b {
                pairs.remove(0);
                continue;
            }
            let (mut degree_a, mut degree_b) = (self.degree(a)?, self.degree(b)?);
            if fixed_a || (degree_b > degree_a && !fixed_b) {
                std::mem::swap(&mut a, &mut b);
                std::mem::swap(&mut degree_a, &mut degree_b);
                fixed_b = fixed_a;
            }
            let path = self.shortest_path(a, b, session)?;
            if path.is_empty() {
                pairs.remove(0);
                continue;
            }
            let mut open = false;
            for pair in path.windows(2) {
                session.spend(1)?;
                if !*at(&self.ring_bonds, self.bond(*at(pair, 0)?, *at(pair, 1)?)?)? {
                    open = true;
                }
            }
            if open {
                if degree_a == 1 {
                    self.shorten_terminal(value, a)?;
                }
                if degree_b == 1 && !fixed_b {
                    self.shorten_terminal(value, b)?;
                }
            } else {
                let mut path = self.ring_path(a, session)?;
                if path.is_empty() {
                    path = self.ring_path(b, session)?;
                }
                let mut moves = BTreeMap::new();
                for &(id, neighbors) in &path {
                    if atom(value, id)?.fixed {
                        continue;
                    }
                    let [first, second] = neighbors;
                    let midpoint = scale(
                        add(atom(value, first)?.location, atom(value, second)?.location)?,
                        0.5,
                    )?;
                    let movement = scale(
                        normalize(sub(midpoint, atom(value, id)?.location)?)?,
                        COLLISION_THRESHOLD,
                    )?;
                    moves.insert(id, movement);
                }
                for (id, _) in path {
                    let movement = moves.get(&id).copied().unwrap_or_default();
                    let a = atom_mut(value, id)?;
                    a.location = add(a.location, movement)?;
                }
            }
            pairs = self.find_in_place(value, false, true, session)?;
        }
        Ok(())
    }

    fn atoms_on_side(
        &self,
        value: &Fragment,
        center: usize,
        start: usize,
        exclude: usize,
        session: &mut Session,
    ) -> Result<Vec<usize>, Error> {
        let mut result = Vec::new();
        let mut seen = BTreeSet::from([center, exclude]);
        let mut queue = VecDeque::from([start]);
        while let Some(id) = queue.pop_front() {
            session.spend(1)?;
            if !seen.insert(id) {
                continue;
            }
            if value.atoms.contains_key(&id) {
                result.push(id);
            }
            for &(neighbor, _) in at(&self.neighbors, id)? {
                session.spend(1)?;
                if !seen.contains(&neighbor) {
                    queue.push_back(neighbor);
                }
            }
        }
        Ok(result)
    }
    fn open_angle_by_increment(
        &self,
        value: &mut Fragment,
        [previous, center, next]: [usize; 3],
        session: &mut Session,
    ) -> Result<bool, Error> {
        let pivot = atom(value, center)?.location;
        let v1 = sub(atom(value, previous)?.location, pivot)?;
        let v2 = sub(atom(value, next)?.location, pivot)?;
        let side1 = self.atoms_on_side(value, center, previous, next, session)?;
        let side2 = self.atoms_on_side(value, center, next, previous, session)?;
        session.spend(side1.len() + side2.len())?;
        let first = side1.iter().copied().collect::<BTreeSet<_>>();
        // An alternate path around the center would distort a cycle.
        if side2.iter().any(|id| first.contains(id)) {
            return Ok(false);
        }
        let contains_fixed = |side: &[usize]| -> Result<bool, Error> {
            for &id in side {
                if atom(value, id)?.fixed {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        session.spend(side1.len() + side2.len())?;
        let fixed1 = contains_fixed(&side1)?;
        let fixed2 = contains_fixed(&side2)?;
        if fixed1 && fixed2 {
            return Ok(false);
        }
        let rotate_first = fixed2 || (!fixed1 && side1.len() < side2.len());
        let angle_between = |a: Point, b: Point| -> Result<f64, Error> {
            let denominator = number(squared(a)?.sqrt() * squared(b)?.sqrt())?;
            if denominator < 1.0e-8 {
                return Ok(-1.0);
            }
            let cosine = number((a.x * b.x + a.y * b.y) / denominator)?;
            Ok(cosine.clamp(-1.0, 1.0).acos())
        };
        let original = angle_between(v1, v2)?;
        if original < 0.0 {
            return Ok(false);
        }
        for increment in [ANGLE_EXPANSION_INCREMENT, -ANGLE_EXPANSION_INCREMENT] {
            session.spend(1)?;
            let transform = Transform::rotate(pivot, increment)?;
            let moving = atom(value, if rotate_first { previous } else { next })?.location;
            let moved = sub(transform.apply(moving)?, pivot)?;
            if angle_between(moved, if rotate_first { v2 } else { v1 })? > original + 1.0e-8 {
                for &id in if rotate_first { &side1 } else { &side2 } {
                    session.spend(1)?;
                    let a = atom_mut(value, id)?;
                    a.location = transform.apply(a.location)?;
                }
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn path_angle_expansion(
        &self,
        value: &mut Fragment,
        session: &mut Session,
    ) -> Result<(), Error> {
        let canonical = |(a, b): (usize, usize)| (a.min(b), a.max(b));
        // Shortened bonds must not become actionable atom clashes. Resolve
        // atom clashes first so remaining crossings cannot reject an improvement.
        let find = |value: &mut Fragment, session: &mut Session| -> Result<Vec<_>, Error> {
            let mut pairs = self.find_in_place(value, false, false, session)?;
            if pairs.is_empty() {
                pairs = self.find_in_place(value, true, false, session)?;
            }
            Ok(pairs)
        };
        let mut skipped = BTreeSet::new();
        let mut totals = BTreeMap::<_, f64>::new();
        let mut pairs = find(value, session)?;
        let mut pending = VecDeque::from(pairs.clone());
        for _ in 0..MAX_ANGLE_EXPANSION_ITERS {
            session.spend(pairs.len())?;
            let Some(&pair) = pending.front() else {
                break;
            };
            let key = canonical(pair);
            let path = self.shortest_path(pair.0, pair.1, session)?;
            if path.len() < 3 {
                skipped.insert(key);
                pending.pop_front();
                continue;
            }
            let mut expandable = Vec::new();
            for angle in path.windows(3) {
                session.spend(1)?;
                let [previous, center, next] = [*at(angle, 0)?, *at(angle, 1)?, *at(angle, 2)?];
                let mut same_ring = false;
                for &id in at(&self.atom_rings, center)? {
                    let ring = at(&self.rings.atoms, id)?;
                    session.spend(1 + 2 * ring.len())?;
                    if ring.contains(&previous) && ring.contains(&next) {
                        same_ring = true;
                        break;
                    }
                }
                if !same_ring {
                    expandable.push([previous, center, next]);
                }
            }
            if expandable.is_empty() {
                skipped.insert(key);
                pending.pop_front();
                continue;
            }
            session.spend(value.atoms.len())?;
            let saved = value.atoms.values().map(|a| a.location).collect::<Vec<_>>();
            let mut accepted = false;
            let mut any_expanded = false;
            let trial_steps = if self.path_angle_expansion_extra_trials {
                ANGLE_EXPANSION_TRIAL_STEPS
            } else {
                1
            };
            // #632 optionally tries a second whole-path batch before rejecting
            // a temporary increase. With it disabled, use the upstream batch.
            for _ in 0..trial_steps {
                let mut expanded = false;
                for &[previous, center, next] in &expandable {
                    session.spend(1)?;
                    let total = totals.entry((key, center)).or_default();
                    if *total < MAX_ANGLE_EXPANSION
                        && self.open_angle_by_increment(value, [previous, center, next], session)?
                    {
                        *total += ANGLE_EXPANSION_INCREMENT;
                        expanded = true;
                    }
                }
                if !expanded {
                    break;
                }
                any_expanded = true;
                let trial = find(value, session)?;
                if trial.len() <= pairs.len() {
                    pairs = trial;
                    accepted = true;
                    break;
                }
            }
            if !any_expanded {
                skipped.insert(key);
                pending.pop_front();
                continue;
            }
            if !accepted {
                session.spend(value.atoms.len() + totals.len())?;
                for (a, location) in value.atoms.values_mut().zip(saved) {
                    a.location = location;
                }
                totals.retain(|&(pair, _), _| pair != key);
                skipped.insert(key);
                pairs = find(value, session)?;
            }
            // RDKit #9378 filters skipped keys only after recomputing collisions.
            // Early skips remove one entry, so duplicates still consume an
            // iteration from the limit above.
            pending = pairs
                .iter()
                .copied()
                .filter(|&pair| !skipped.contains(&canonical(pair)))
                .collect();
        }
        Ok(())
    }
}
