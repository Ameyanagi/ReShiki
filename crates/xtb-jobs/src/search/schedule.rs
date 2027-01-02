//! Allocate batches on the basis of this run alone. The evaluator never sees a
//! database or a reference energy. The same lower envelope drives the live view.
use super::{Candidate, Composition, Options, hull};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Population {
    pub minima: Vec<Candidate>,
    pub spent: usize,
    pub restart: Option<f64>,
    pub yield_fraction: f64,
}
impl Options {
    pub fn total(&self, composition: &Composition) -> Result<usize, String> {
        let max = composition.sizes() * self.max_relaxations_per_size;
        let min = composition.sizes() * self.max_relaxations_per_size.min(self.population);
        let total = self.budget.unwrap_or(max);
        if !(min..=max).contains(&total) {
            return Err(format!(
                "--budget must be {min} to {max} for these cells and population (one full initial batch per cell, up to the per-size limit)"
            ));
        }
        Ok(total)
    }
}

#[derive(Default)]
pub(super) struct Frontier {
    best: BTreeMap<String, ([usize; 3], f64)>,
    floors: BTreeMap<String, f64>,
}
impl Frontier {
    // Record changed floors only. A lower energy in one composition can
    // displace structures at *other* compositions from the hull.
    pub fn update(
        &mut self,
        formula: &str,
        counts: [usize; 3],
        dimensions: usize,
        energy: f64,
    ) -> BTreeMap<String, f64> {
        let mut changes = BTreeMap::new();
        if self
            .best
            .get(formula)
            .is_some_and(|&(_, old)| old <= energy)
        {
            return changes;
        }
        self.best.insert(formula.to_owned(), (counts, energy));
        let points = self.best.values().copied();
        let fraction = |x: [usize; 3]| x[1] as f64 / (x[0] + x[1]) as f64;
        let binary = if dimensions == 2 {
            let Some(h) =
                hull::Hull::build(points.clone().map(|(x, e)| (fraction(x), e)).collect())
            else {
                return changes;
            };
            Some(h)
        } else {
            None
        };
        let ternary = if dimensions == 3 {
            let Some(h) = hull::TernaryHull::build(points.collect()) else {
                return changes;
            };
            Some(h)
        } else {
            None
        };
        for (i, (label, &(x, e))) in self.best.iter().enumerate() {
            let above = if let Some(h) = &binary {
                h.distances(fraction(x), e).1
            } else if let Some(h) = &ternary {
                h.samples[i].distances(e).1
            } else {
                0.
            };
            let floor = e - above;
            if self
                .floors
                .get(label)
                .is_none_or(|old| (floor - old).abs() > 1e-10)
            {
                self.floors.insert(label.clone(), floor);
                changes.insert(label.clone(), floor);
            }
        }
        changes
    }

    pub fn choose(
        &self,
        populations: &[Population],
        labels: &[String],
        options: &Options,
        round: usize,
    ) -> usize {
        let available = populations
            .iter()
            .enumerate()
            .filter(|(_, p)| p.spent < options.max_relaxations_per_size);
        // Reserve one batch in four for exploration, including failed cells.
        if round % 4 == 3 {
            return available.min_by_key(|(_, p)| p.spent).unwrap().0;
        }
        let score = |(i, p): (usize, &Population)| {
            let mut best = f64::INFINITY;
            let mut next = f64::INFINITY;
            for c in &p.minima {
                let e = c.energy_ev_per_atom;
                if e < best {
                    next = best;
                    best = e;
                } else {
                    next = next.min(e);
                }
            }
            // A 50 meV/atom scale weights search priorities only. It is not
            // used for ranking, convergence or a stability classification.
            let near = self
                .floors
                .get(&labels[i])
                .map_or(0., |floor| (-(best - floor).max(0.) / 0.05).exp());
            let competition = if next.is_finite() {
                (-(next - best) / 0.05).exp()
            } else {
                0.
            };
            let exploration = (options.population as f64 / p.spent as f64).sqrt();
            (1. + p.yield_fraction + near * (1. + competition)) * exploration
        };
        available
            .max_by(|&a, &b| score(a).total_cmp(&score(b)).then_with(|| b.0.cmp(&a.0)))
            .unwrap()
            .0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_floors_include_displaced_compounds() {
        let mut f = Frontier::default();
        assert!(f.update("A", [1, 0, 0], 2, 0.).is_empty());
        assert!(f.update("AB", [1, 1, 0], 2, -1.).is_empty());
        assert_eq!(f.update("B", [0, 1, 0], 2, 0.)["AB"], -1.);
        let changed = f.update("AB3", [1, 3, 0], 2, -3.);
        assert_eq!(changed["AB"], -2.);
        assert_eq!(changed.len(), 2);
        assert!(f.update("AB", [1, 1, 0], 2, -0.5).is_empty());
    }
    #[test]
    fn ternary_floor_available_only_after_three_endpoints() {
        let mut f = Frontier::default();
        f.update("A", [1, 0, 0], 3, 0.);
        f.update("B", [0, 1, 0], 3, 0.);
        assert!(f.update("ABC", [1; 3], 3, 1.).is_empty());
        assert_eq!(f.update("C", [0, 0, 1], 3, 0.)["ABC"], 0.);
        let changed = f.update("AB", [1, 1, 0], 3, -3.);
        assert!((changed["ABC"] + 2.).abs() < 1e-9);
    }
    #[test]
    fn budgets_are_bounded_and_reserve_exploration() {
        let mut o = Options {
            population: 4,
            workers: 1,
            max_relaxations_per_size: 16,
            steps: 30,
            seed: 42,
            random_only: false,
            explore: true,
            budget: Some(20),
            grow_to: None,
            restack: false,
            space_groups: false,
            live: false,
        };
        let c = Composition::fixed("Si", &[2, 4, 8]).unwrap();
        assert_eq!(o.total(&c), Ok(20));
        for n in [11, 49] {
            o.budget = Some(n);
            assert!(o.total(&c).is_err());
        }
        let p = |spent, yield_fraction| Population {
            spent,
            yield_fraction,
            ..Population::default()
        };
        let pops = [p(8, 1.), p(4, 0.), p(16, 1.)];
        let labels = vec!["Si".to_owned(); 3];
        let f = Frontier::default();
        assert_eq!(f.choose(&pops, &labels, &o, 0), 0);
        assert_eq!(f.choose(&pops, &labels, &o, 3), 1);
    }
}
