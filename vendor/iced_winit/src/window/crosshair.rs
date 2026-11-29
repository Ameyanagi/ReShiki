use winit::event_loop::ActiveEventLoop;
use winit::window::CustomCursor;

// A native cursor follows the mouse independently of canvas redraws. Dark
// arms with a light outline remain visible across paper, bonds and labels.
pub(crate) fn drawing_crosshair(
    event_loop: &ActiveEventLoop,
    scale_factor: f64,
) -> CustomCursor {
    let scale = scale_factor.clamp(1.0, 8.0);
    let arm = (8.0 * scale).round() as u16;
    let gap = (2.5 * scale).round() as u16;
    let half_stroke = (scale / 1.5).floor() as u16;
    let outline = (0.75 * scale).round() as u16;
    let center = arm + outline;
    let size = center * 2 + 1;
    let mut rgba = Vec::with_capacity(usize::from(size).pow(2) * 4);
    for y in 0..size {
        for x in 0..size {
            let dx = x.abs_diff(center);
            let dy = y.abs_diff(center);
            let along = dx.max(dy);
            let across = dx.min(dy);
            let color = if (gap..=arm).contains(&along) && across <= half_stroke
            {
                [16, 16, 16, 255]
            } else if along >= gap - outline && across <= half_stroke + outline
            {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            };
            rgba.extend_from_slice(&color);
        }
    }
    let source = CustomCursor::from_rgba(rgba, size, size, center, center)
        .expect("square crosshair with a centered hotspot");
    event_loop.create_custom_cursor(source)
}
