//! Shared colors and placement geometry for editor overlays.

use iced::{Color, Point, Rectangle};

/// Editor accent teal.
pub(crate) const ACCENT: Color = Color::from_rgb8(19, 135, 116);
/// The blue-violet reserved for the designated key object's selection marks,
/// distinct from the teal [`ACCENT`] and legible on a white canvas.
pub(crate) const KEY: Color = Color::from_rgb8(104, 66, 190);
/// Soft accent fill for handles and notices.
pub(crate) const ACCENT_TINT: Color = Color::from_rgb8(225, 242, 237);
/// The status bar's error red, for the atom a failed 3D build names.
pub(crate) const PROBLEM: Color = Color::from_rgb8(168, 52, 47);
/// Darker accent for strong marks, such as the ring around the picked arrow
/// source.
pub(crate) const ACCENT_STRONG: Color = Color::from_rgb8(19, 105, 89);

pub(super) fn padded(rect: Rectangle, amount: f32) -> Rectangle {
    Rectangle {
        x: rect.x - amount,
        y: rect.y - amount,
        width: rect.width + amount * 2.,
        height: rect.height + amount * 2.,
    }
}

pub(super) fn nearest_point(rect: Rectangle, anchor: Point) -> Point {
    Point::new(
        anchor.x.clamp(rect.x, rect.x + rect.width),
        anchor.y.clamp(rect.y, rect.y + rect.height),
    )
}

pub(super) fn segment_crosses(rect: Rectangle, a: Point, b: Point) -> bool {
    let mut low = 0_f32;
    let mut high = 1_f32;
    let delta = b - a;
    for (start, direction, min, max) in [
        (a.x, delta.x, rect.x, rect.x + rect.width),
        (a.y, delta.y, rect.y, rect.y + rect.height),
    ] {
        if direction.abs() < f32::EPSILON {
            if start < min || start > max {
                return false;
            }
        } else {
            let first = (min - start) / direction;
            let last = (max - start) / direction;
            low = low.max(first.min(last));
            high = high.min(first.max(last));
            if low > high {
                return false;
            }
        }
    }
    true
}
