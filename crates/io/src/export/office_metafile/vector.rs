//! EMF paths for opaque 2D drawings. All geometry, including glyph outlines
//! and expanded strokes, is expressed in hundredths of a millimetre.

use super::dwords;
use resvg::{
    tiny_skia::{self, PathSegment, Point, Transform},
    usvg,
};

pub(super) fn encode(tree: &usvg::Tree, frame_pt: [f32; 2]) -> Option<Vec<u8>> {
    if !frame_pt.iter().all(|v| (0.1..=2880.).contains(v)) {
        return None;
    }
    let [x, y] = frame_pt;
    let (width, height) = (tree.size().width(), tree.size().height());
    if (x * height - y * width).abs() > 0.0001 * x * height {
        return None;
    }
    let [cx, cy] = frame_pt.map(|v| (f64::from(v) * 2540. / 72.).round() as u32);
    let bounds = [0, 0, cx - 1, cy - 1];
    let mut out = Writer {
        bytes: Vec::new(),
        records: 1,
        bounds,
    };
    // One reusable brush plus reserved handle zero. An isotropic reference
    // device with 100 pixels per mm makes the frame independent of display DPI.
    dwords(&mut out.bytes, &[1, 88]);
    dwords(&mut out.bytes, &bounds);
    dwords(&mut out.bytes, &[0, 0, cx, cy, 0x464d_4520, 0x10000, 0, 0]);
    dwords(&mut out.bytes, &[2, 0, 0, 0, 10000, 10000, 100, 100]);
    out.record(30, &[0, 0, cx, cy])?; // intersect with the root viewport
    out.group(
        tree.root(),
        Transform::from_scale(cx as f32 / width, cy as f32 / height),
        0,
    )?;
    if out.records == 2 {
        return None;
    }
    out.record(14, &[0, 16, 20])?;
    let len = out.bytes.len() as u32;
    out.bytes
        .get_mut(48..52)?
        .copy_from_slice(&len.to_le_bytes());
    out.bytes
        .get_mut(52..56)?
        .copy_from_slice(&out.records.to_le_bytes());
    Some(out.bytes)
}

struct Writer {
    bytes: Vec<u8>,
    records: u32,
    bounds: [u32; 4],
}

impl Writer {
    fn record(&mut self, kind: u32, args: &[u32]) -> Option<()> {
        // Same record limit as crates/metafile. At most 52 bytes per record
        // here, so the output also stays comfortably within 16 MiB.
        if self.records >= 100_000 {
            return None;
        }
        self.records += 1;
        dwords(&mut self.bytes, &[kind, 8 + 4 * args.len() as u32]);
        dwords(&mut self.bytes, args);
        Some(())
    }

    fn group(&mut self, group: &usvg::Group, parent: Transform, depth: usize) -> Option<()> {
        // should_isolate covers clipping, masks, filters, blending and opacity.
        if depth > 64 || group.should_isolate() {
            return None;
        }
        // Cached absolute transforms of flattened text omit the outer viewBox.
        let ts = parent.pre_concat(group.transform());
        for node in group.children() {
            match node {
                usvg::Node::Image(_) => return None,
                usvg::Node::Group(g) => self.group(g, ts, depth + 1)?,
                usvg::Node::Text(t) => self.group(t.flattened(), ts, depth + 1)?,
                usvg::Node::Path(p) if p.is_visible() => {
                    let stroke_first = p.paint_order() == usvg::PaintOrder::StrokeAndFill;
                    for stroke in [stroke_first, !stroke_first] {
                        if stroke {
                            let Some(s) = p.stroke() else { continue };
                            // Bound stroker workspace. Tiny-skia's path stroke
                            // ignores dash patterns unless expanded separately.
                            if p.data().len() > 4096 || s.dasharray().is_some() {
                                return None;
                            }
                            let scale = tiny_skia::PathStroker::compute_resolution_scale(&ts);
                            let outline = p.data().stroke(&s.to_tiny_skia(), scale)?;
                            self.fill(
                                outline,
                                ts,
                                s.paint(),
                                s.opacity(),
                                usvg::FillRule::NonZero,
                            )?;
                        } else if let Some(f) = p.fill() {
                            if p.data().len() > 100_000 {
                                return None;
                            }
                            self.fill(p.data().clone(), ts, f.paint(), f.opacity(), f.rule())?;
                        }
                    }
                }
                usvg::Node::Path(_) => {}
            }
        }
        Some(())
    }

    fn fill(
        &mut self,
        data: tiny_skia::Path,
        transform: Transform,
        paint: &usvg::Paint,
        opacity: usvg::Opacity,
        rule: usvg::FillRule,
    ) -> Option<()> {
        let usvg::Paint::Color(c) = paint else {
            return None;
        };
        if opacity.get() != 1. {
            return None;
        }
        let data = data.transform(transform)?;
        let color = u32::from_le_bytes([c.red, c.green, c.blue, 0]);
        self.record(39, &[1, 0, color, 0])?; // CREATEBRUSHINDIRECT, BS_SOLID
        self.record(37, &[1])?;
        let mode = match rule {
            usvg::FillRule::EvenOdd => 1,
            usvg::FillRule::NonZero => 2,
        };
        self.record(19, &[mode])?; // SETPOLYFILLMODE
        self.record(59, &[])?; // BEGINPATH
        let xy = |p: Point| [p.x.round() as i32 as u32, p.y.round() as i32 as u32];
        let cubic = |out: &mut Self, a, b, p| {
            let [l, t, r, d] = out.bounds;
            let [ax, ay] = xy(a);
            let [bx, by] = xy(b);
            let [px, py] = xy(p);
            out.record(5, &[l, t, r, d, 3, ax, ay, bx, by, px, py])
        };
        let mut start = Point::zero();
        let mut at = start;
        for segment in data.segments() {
            at = match segment {
                PathSegment::MoveTo(p) => {
                    self.record(27, &xy(p))?;
                    start = p;
                    p
                }
                PathSegment::LineTo(p) => {
                    self.record(54, &xy(p))?;
                    p
                }
                PathSegment::QuadTo(q, end) => {
                    // Elevate a quadratic exactly before rounding its controls.
                    let control = |p: Point| p + (q - p) * Point::from_xy(2. / 3., 2. / 3.);
                    cubic(self, control(at), control(end), end)?;
                    end
                }
                PathSegment::CubicTo(a, b, end) => {
                    cubic(self, a, b, end)?;
                    end
                }
                PathSegment::Close => {
                    self.record(61, &[])?;
                    start
                }
            };
        }
        self.record(60, &[])?; // ENDPATH
        let bounds = self.bounds;
        self.record(62, &bounds)?; // FILLPATH
        self.record(37, &[0x8000_0000])?; // stock WHITE_BRUSH
        self.record(40, &[1]) // DELETEOBJECT
    }
}

#[cfg(test)]
mod tests {
    use super::super::vector;
    use resvg::usvg;

    fn scene(body: &str) -> usvg::Tree {
        crate::export::parse_svg(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="10 20 100 50">{body}</svg>"#)).unwrap()
    }

    fn records(body: &str) -> Vec<Vec<u32>> {
        let bytes = vector(&scene(body), [72., 36.]).unwrap();
        let frame = crate::pictures::emf_dimensions(&bytes).unwrap();
        assert_eq!([frame.width_pt, frame.height_pt], [72., 36.]);
        let mut result = Vec::new();
        let mut tail = bytes.as_slice();
        while !tail.is_empty() {
            let size = u32::from_le_bytes(tail[4..8].try_into().unwrap()) as usize;
            let (record, rest) = tail.split_at(size);
            result.push(
                record
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(u32::from_le_bytes)
                    .collect::<Vec<_>>(),
            );
            tail = rest;
        }
        assert_eq!(&result[0][6..10], &[0, 0, 2540, 1270]);
        assert!(result.iter().all(|r| r[0] != 81));
        result
    }

    #[test]
    fn nested_viewbox_curve_and_brush_order() {
        let r = records(
            r##"<g transform="translate(10 20)"><g transform="scale(2)"><path d="M5 5 Q20 20 35 5 Z" fill="#112233" fill-rule="evenodd" stroke="red" stroke-width="1" paint-order="stroke fill"/></g></g>"##,
        );
        let brushes: Vec<_> = r.iter().filter(|v| v[0] == 39).map(|v| v[4]).collect();
        assert_eq!(brushes, [0xff, 0x332211]);
        assert!(r.iter().any(|v| v == &[19, 12, 1]));
        assert!(r.iter().any(|v| v == &[27, 16, 254, 254]));
        assert!(
            r.iter()
                .any(|v| v[0] == 5 && v[6..] == [3, 762, 762, 1270, 762, 1778, 254])
        );
        assert_eq!(r.iter().filter(|v| v[0] == 62).count(), 2);
        assert_eq!(r.iter().filter(|v| v[0] == 40).count(), 2);
    }

    #[test]
    fn expands_stroke_in_local_space_before_nonuniform_scale() {
        let r = records(
            r#"<path transform="translate(10 20) scale(2 1)" d="M10 10H30" fill="none" stroke="blue" stroke-width="4"/>"#,
        );
        let mut corners: Vec<_> = r
            .iter()
            .filter(|v| matches!(v[0], 27 | 54))
            .map(|v| [v[2], v[3]])
            .collect();
        corners.sort();
        corners.dedup();
        assert_eq!(corners, [[508, 203], [508, 305], [1524, 203], [1524, 305]]);
    }

    #[test]
    fn flattened_label_inherits_viewbox_and_translation() {
        let r = records(
            r#"<g transform="translate(50 30)"><text x="0" y="10" font-family="Liberation Sans" font-size="10">O</text></g>"#,
        );
        assert!(r.iter().any(|v| v[0] == 5));
        let starts: Vec<_> = r.iter().filter(|v| v[0] == 27).collect();
        assert!(starts.len() >= 2); // outer glyph and counter
        assert!(
            starts
                .iter()
                .all(|v| (1016..=1270).contains(&v[2]) && (254..=534).contains(&v[3]))
        );
    }

    #[test]
    fn ordinary_molecule_stays_vector_in_its_placed_frame() {
        use crate::{
            document::{Document, Point},
            scene,
        };
        let mut doc = Document::default();
        let a = doc.add_atom("C", Point::new(20., 40.));
        let b = doc.add_atom("C", Point::new(50., 25.));
        let c = doc.add_atom("O", Point::new(80., 40.));
        doc.add_bond(a, b, 1, "plain");
        doc.add_bond(b, c, 1, "plain");
        let frame = [144., 72.];
        let svg = scene::svg_in_frame(&doc, scene::vector_primitives(&doc), Some([255; 3]), frame);
        let tree = crate::export::parse_svg(svg).unwrap();
        let bytes = vector(&tree, frame).unwrap();
        let size = crate::pictures::emf_dimensions(&bytes).unwrap();
        assert_eq!([size.width_pt, size.height_pt], frame);
        assert!(vector(&tree, [72., 72.]).is_none());
    }

    #[test]
    fn unsupported_content_discards_the_entire_preview() {
        for suffix in [
            r#"<rect width="10" height="20" fill-opacity=".5"/>"#,
            r#"<g opacity=".8"><circle r="10"/></g>"#,
            r#"<defs><mask id="m"><rect width="10" height="10" fill="white"/></mask></defs><circle r="10" mask="url(#m)"/>"#,
            r#"<defs><clipPath id="c"><rect width="4" height="4"/></clipPath></defs><circle r="10" clip-path="url(#c)"/>"#,
            r#"<defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><circle r="10" fill="url(#g)"/>"#,
            r#"<path d="M10 20L40 50" stroke="red" stroke-dasharray="1 1"/>"#,
            r#"<image width="10" height="10" href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2ZkAAAAASUVORK5CYII="/>"#,
        ] {
            let tree = scene(&format!(r#"<rect width="100" height="100"/>{suffix}"#));
            assert!(vector(&tree, [72., 36.]).is_none(), "{suffix}");
        }
    }
}
