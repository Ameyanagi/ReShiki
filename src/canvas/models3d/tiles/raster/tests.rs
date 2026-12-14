use super::*;
use resvg::tiny_skia::{BlendMode, PixmapPaint};

#[test]
fn integer_blits_match_tiny_skia_for_copy_opacity_and_label_cutouts() {
    let mut layer = Pixmap::new(9, 2).unwrap();
    let mut background = Pixmap::new(15, 4).unwrap();
    for (i, pixel) in layer
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        *pixel = match i % 4 {
            // Over a clear pixel at half opacity, 0.5 rounds to 0 and
            // 1.5 rounds to 2. A half-up conversion would change the edge.
            0 => [1, 3, 253, 255],
            1 => [0; 4],
            2 => [10, 30, 71, 125],
            _ => [17, 4, 139, 240],
        };
    }
    for (i, pixel) in background
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        if !i.is_multiple_of(3) {
            *pixel = [55, 27, 91, 169];
        }
    }
    for (blend, opacity, blend_mode) in [
        (Blend::Over(0.14), 0.14, BlendMode::SourceOver),
        (Blend::Over(0.5), 0.5, BlendMode::SourceOver),
        (Blend::Over(1.), 1., BlendMode::SourceOver),
        (Blend::DestinationOut, 1., BlendMode::DestinationOut),
    ] {
        let mut actual = background.clone();
        composite(&mut actual.as_mut(), 3, 1, layer.as_ref(), blend);
        let mut expected = background.clone();
        expected.draw_pixmap(
            3,
            1,
            layer.as_ref(),
            &PixmapPaint {
                opacity,
                blend_mode,
                ..PixmapPaint::default()
            },
            Transform::identity(),
            None,
        );
        assert_eq!(
            actual.data(),
            expected.data(),
            "{blend_mode:?} at {opacity}"
        );
    }
}

fn copy_line(i: usize) -> Primitive {
    let y = (i * 23 % 496 + 8) as f32;
    Primitive::Opacity {
        alpha: if i.is_multiple_of(2) { 0.14 } else { 0.65 },
        primitive: Box::new(Primitive::Wire {
            from: World::new(0., y - 14.),
            to: World::new(95., y + 16.),
            width: 5.,
            color: if i.is_multiple_of(3) {
                [200, 30, 100]
            } else {
                [20, 120, 65]
            },
            dash: 0.,
        }),
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn preparing_layers_keeps_the_same_order_and_band_edges_as_reusing_one_scratch_layer() {
    let mut run = (0..127).map(copy_line).collect::<Vec<_>>();
    let mut reference = Pixmap::new(96, 512).unwrap();
    let transform = Transform::from_translate(-0.25, 0.125);
    assert!(paint(&mut reference, &run, transform));
    assert!(reference.pixels().iter().any(|p| p.alpha() != 0));
    // Adding a fully transparent layer crosses the preparation threshold
    // without changing the image. Many of the other lines cross bands.
    let mut extra = copy_line(127);
    if let Primitive::Opacity { alpha, .. } = &mut extra {
        *alpha = 0.;
    }
    run.push(extra);
    let mut prepared = Pixmap::new(96, 512).unwrap();
    assert!(paint(&mut prepared, &run, transform));
    assert_eq!(reference.data(), prepared.data());
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn oversize_transparent_layers_fall_back_before_allocating_them() {
    let line = copy_line(0);
    let full = IntRect::from_xywh(0, 0, 256, 512).unwrap();
    let layers = prepare_layers(
        &[(&line, full); 128],
        Transform::identity(),
        256,
        512,
        512_u32.div_ceil(BANDS),
    )
    .unwrap();
    assert!(layers.is_empty());
}

#[test]
fn unsupported_translucent_shapes_use_the_whole_svg_without_a_painted_prefix() {
    use super::super::ModelImage;
    use reshiki::canvas_theme::CanvasTheme;
    let mut run = (0..128).map(copy_line).collect::<Vec<_>>();
    run.push(Primitive::Opacity {
        alpha: 0.8,
        primitive: Box::new(Primitive::Text {
            position: World::new(12., 53.),
            text: "Zn".into(),
            size: 20.,
            color: [0; 3],
            style: Default::default(),
        }),
    });
    let lo = World::new(0., 0.);
    let hi = World::new(96., 512.);
    let render = |image: ModelImage| {
        let mut image_pixels = Pixmap::new(96, 512).unwrap();
        image
            .paint_region(&mut image_pixels, lo, hi, 1., CanvasTheme::Light)
            .unwrap();
        image_pixels
    };
    let reference = render(ModelImage::new(run.clone(), lo, hi));
    let actual = render(ModelImage::studio(run, lo, hi, 0, 0));
    assert!(reference.pixels().iter().any(|p| p.alpha() > 0));
    assert_eq!(actual.data(), reference.data());
}
