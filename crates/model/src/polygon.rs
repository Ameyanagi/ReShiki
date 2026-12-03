//! Closed-polygon helpers shared by scene ink, rear opacity and label clearance.
use crate::document::Point;

/// Twice the signed area relative to the first vertex, in f64.
pub(crate) fn signed_area(points: &[Point]) -> f64 {
    let Some(origin) = points.first() else {
        return 0.;
    };
    closed_edges(points)
        .map(|(a, b)| {
            (f64::from(a.x) - f64::from(origin.x)) * (f64::from(b.y) - f64::from(origin.y))
                - (f64::from(a.y) - f64::from(origin.y)) * (f64::from(b.x) - f64::from(origin.x))
        })
        .sum()
}

/// Each edge of a closed contour, last vertex back to the first; empty for an empty slice.
pub(crate) fn closed_edges<T: Copy>(points: &[T]) -> impl Iterator<Item = (T, T)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(points.len())
}

fn last_turn(stack: &[(Point, u64)], p: Point) -> Option<f64> {
    let mut tail = stack.iter().rev();
    let b = tail.next()?.0;
    let a = tail.next()?.0;
    Some(
        (f64::from(b.x) - f64::from(a.x)) * (f64::from(p.y) - f64::from(a.y))
            - (f64::from(b.y) - f64::from(a.y)) * (f64::from(p.x) - f64::from(a.x)),
    )
}
/// Convex hull of projected points, retaining the vertex IDs.
pub(crate) fn convex_hull(points: &mut [(Point, u64)]) -> Vec<(Point, u64)> {
    points.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.0.y.total_cmp(&b.0.y)));
    let mut low: Vec<(Point, u64)> = vec![];
    let mut high: Vec<(Point, u64)> = vec![];
    for &p in points.iter() {
        while last_turn(&low, p.0).is_some_and(|turn| turn <= 0.) {
            low.pop();
        }
        low.push(p);
    }
    for &p in points.iter().rev() {
        while last_turn(&high, p.0).is_some_and(|turn| turn <= 0.) {
            high.pop();
        }
        high.push(p);
    }
    low.pop();
    high.pop();
    low.extend(high);
    low
}

#[cfg(test)]
mod tests;
