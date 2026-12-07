//! A compact energy axis that omits empty intervals while keeping one vertical scale.
use super::{MoDiagram, axis_step, shown_levels};

const MIN_GAP_EV: f64 = 40.;

/// An empty interval between two labelled ticks.
pub(super) struct Break {
    pub lo: f64,
    pub hi: f64,
}

pub(super) struct BrokenAxis {
    pub ticks: Vec<f64>,
    pub unit: f64,
    pub breaks: Vec<Break>,
    step: f64,
}

impl BrokenAxis {
    pub fn new(mo: &MoDiagram) -> Option<Self> {
        // Use exactly the energies that are drawn, including whole degenerate
        // groups and both spins. The frontier and its gap bracket stay intact.
        let shown = mo.columns.iter().filter_map(|column| {
            column
                .energies_ev
                .get(shown_levels(column, mo.below, mo.above))
        });
        let (lo, hi) = shown
            .clone()
            .filter_map(|levels| levels.first().zip(levels.last()))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (&a, &b)| {
                (lo.min(a), hi.max(b))
            });
        // Skip sorting on ordinary frontier diagrams.
        if hi - lo <= MIN_GAP_EV {
            return None;
        }
        let largest = lo.abs().max(hi.abs());
        let unit = if largest > 1e100 { largest } else { 1. };
        let mut energies: Vec<_> = shown.flatten().map(|energy| energy / unit).collect();
        energies.sort_by(f64::total_cmp);
        let (start, end) = (lo / unit, hi / unit);
        // Break only across gaps that dominate the displayed energy window.
        let min_gap = (MIN_GAP_EV / unit).max((end - start) / 5.);
        let frontier = mo
            .columns
            .iter()
            .flat_map(|c| {
                [c.homo(), c.lumo()]
                    .into_iter()
                    .flatten()
                    .filter_map(|i| c.energies_ev.get(i))
            })
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], e| {
                [lo.min(*e / unit), hi.max(*e / unit)]
            });
        let gaps: Vec<_> = energies
            .iter()
            .copied()
            .zip(energies.iter().copied().skip(1))
            .filter(|&(lo, hi)| hi - lo > min_gap && (hi <= frontier[0] || lo >= frontier[1]))
            .collect();
        let smallest_gap = gaps
            .iter()
            .map(|&(lo, hi)| hi - lo)
            .min_by(f64::total_cmp)?;
        let visible_span = (end - start) - gaps.iter().map(|&(lo, hi)| hi - lo).sum::<f64>();
        let target = (visible_span / 4.)
            .min(smallest_gap / 8.)
            .max(0.2 / unit)
            .max(largest / unit * f64::EPSILON * 4.);
        // Leave room to round each side to a tick without entering the next band.
        let (step, _) = axis_step(target);
        if step > smallest_gap / 4. {
            return None;
        }

        let lower = std::iter::once(start).chain(gaps.iter().map(|&(_, hi)| hi));
        let upper = gaps.iter().map(|&(lo, _)| lo).chain(std::iter::once(end));
        let mut ticks = Vec::new();
        let mut breaks = Vec::new();
        for (lo, hi) in lower.zip(upper) {
            let first = (lo / step).floor();
            // An isolated level still gets an interval to show the scale.
            let last = (hi / step).ceil().max(first + 1.);
            if let Some(&previous) = ticks.last() {
                breaks.push(Break {
                    lo: previous,
                    hi: first * step,
                });
            }
            ticks.extend((0..=(last - first) as usize).map(|i| (first + i as f64) * step));
        }
        Some(Self {
            ticks,
            unit,
            breaks,
            step,
        })
    }

    pub fn display(&self, energy: f64) -> f64 {
        // Use a gap wide enough for the marks and label. Everywhere outside it
        // we subtract a constant, so both sides keep the same eV per length.
        let cut: f64 = self
            .breaks
            .iter()
            .take_while(|gap| energy >= gap.hi)
            .map(|gap| gap.hi - gap.lo - self.step * 1.4)
            .sum();
        energy - cut
    }

    pub fn minimum_height(&self, em: f32, span: f64) -> f32 {
        (span / self.step) as f32 * em * 1.45
    }
}
