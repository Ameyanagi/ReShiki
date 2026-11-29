use super::*;
use wgpu::DeviceType::*;

#[test]
fn no_adapter_or_only_cpu_adapters_use_direct_software_rendering() {
    assert!(software_only([]));
    assert!(software_only([Cpu]));
    assert!(software_only([Cpu, Cpu]));
}

#[test]
fn hardware_adapters_keep_gpu_rendering_available() {
    for device in [IntegratedGpu, DiscreteGpu, VirtualGpu, Other] {
        assert!(!software_only([device]));
        assert!(!software_only([Cpu, device]));
        assert!(!software_only([device, Cpu]));
    }
}

#[test]
fn empty_iced_candidates_are_automatic_but_other_values_are_exact_overrides() {
    for value in [None, Some(""), Some(","), Some(",,,")] {
        assert_eq!(override_backend(value), None);
        assert_eq!(requested_backends(value, None), wgpu::Backends::DX12);
    }
    for value in [
        "wgpu",
        "tiny-skia",
        "tiny_skia",
        "invalid",
        " ",
        "WGPU",
        ",wgpu,",
    ] {
        assert_eq!(override_backend(Some(value)), Some(value));
        assert_eq!(requested_backends(Some(value), None), wgpu::Backends::all());
    }
}

#[test]
fn present_wgpu_values_use_the_wgpu_parser_without_applying_the_dx12_default() {
    for (value, expected) in [
        ("", wgpu::Backends::empty()),
        (",,,", wgpu::Backends::empty()),
        ("invalid", wgpu::Backends::empty()),
        ("dx12", wgpu::Backends::DX12),
        (" D3D12 ", wgpu::Backends::DX12),
        ("vulkan", wgpu::Backends::VULKAN),
        ("gl", wgpu::Backends::GL),
        (
            " Vk, DX12,invalid ",
            wgpu::Backends::VULKAN | wgpu::Backends::DX12,
        ),
    ] {
        for iced_backend in [None, Some(""), Some(",,,"), Some("wgpu"), Some("tiny-skia")] {
            assert_eq!(
                requested_backends(iced_backend, Some(OsStr::new(value))),
                expected
            );
        }
    }
}

#[test]
fn non_unicode_wgpu_value_remains_present_without_defaulting_to_dx12() {
    use std::os::windows::ffi::OsStringExt;

    let value = std::ffi::OsString::from_wide(&[0xd800]);
    assert!(value.to_str().is_none());
    for iced_backend in [None, Some(""), Some(",,,"), Some("wgpu")] {
        assert_eq!(
            requested_backends(iced_backend, Some(&value)),
            wgpu::Backends::all()
        );
    }
    let report = diagnostics_with(None, Some(&value), |backends| {
        assert_eq!(backends, wgpu::Backends::all());
        Vec::new()
    });
    assert!(report["WGPU_BACKEND"].is_null());
    assert_eq!(report["adapter_probe_performed"], true);
}

#[test]
fn software_only_diagnostics_do_not_call_the_adapter_probe() {
    for value in [
        "tiny-skia",
        "tiny_skia",
        ",tiny-skia,,",
        "invalid",
        "WGPU",
        " wgpu",
        "tiny-skia, wgpu",
    ] {
        let report = diagnostics_with(Some(value), Some(OsStr::new("gl")), |_| {
            panic!("software-only diagnostics must not initialize graphics drivers")
        });
        assert_eq!(
            report,
            serde_json::json!({
                "automatic_preference": null,
                "startup_preference": value,
                "ICED_BACKEND": value,
                "WGPU_BACKEND": "gl",
                "adapter_probe_performed": false,
                "requested_wgpu_backends": [],
                "adapters": [],
            })
        );
    }
}

#[test]
fn automatic_and_any_exact_wgpu_candidate_probe_the_requested_backends() {
    for (iced_backend, wgpu_backend, expected, preference) in [
        (None, None, wgpu::Backends::DX12, "tiny-skia"),
        (Some(""), None, wgpu::Backends::DX12, "tiny-skia"),
        (Some(",,,"), None, wgpu::Backends::DX12, "tiny-skia"),
        (Some("wgpu"), None, wgpu::Backends::all(), "wgpu"),
        (
            Some("tiny-skia,wgpu"),
            None,
            wgpu::Backends::all(),
            "tiny-skia,wgpu",
        ),
        (
            Some("invalid,wgpu"),
            None,
            wgpu::Backends::all(),
            "invalid,wgpu",
        ),
        (None, Some("gl"), wgpu::Backends::GL, "tiny-skia"),
        (None, Some(""), wgpu::Backends::empty(), "tiny-skia"),
        (None, Some("invalid"), wgpu::Backends::empty(), "tiny-skia"),
    ] {
        let mut probed = false;
        let report = diagnostics_with(iced_backend, wgpu_backend.map(OsStr::new), |backends| {
            probed = true;
            assert_eq!(backends, expected);
            Vec::new()
        });
        assert!(probed);
        assert_eq!(report["adapter_probe_performed"], true);
        assert_eq!(report["automatic_preference"], "tiny-skia");
        assert_eq!(report["startup_preference"], preference);
        assert_eq!(
            report["ICED_BACKEND"],
            serde_json::json!(override_backend(iced_backend))
        );
        assert_eq!(report["WGPU_BACKEND"], serde_json::json!(wgpu_backend));
        assert_eq!(
            report["requested_wgpu_backends"],
            serde_json::json!(
                expected
                    .iter_names()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>()
            )
        );
        assert_eq!(report["adapters"], serde_json::json!([]));
    }
}

#[test]
fn diagnostics_report_the_adapter_based_automatic_preference() {
    for (device_type, preference) in [(Cpu, "tiny-skia"), (DiscreteGpu, "wgpu,tiny-skia")] {
        let report = diagnostics_with(None, None, |_| {
            vec![wgpu::AdapterInfo {
                name: "test adapter".into(),
                vendor: 0,
                device: 0,
                device_type,
                driver: "test driver".into(),
                driver_info: "test driver info".into(),
                backend: wgpu::Backend::Dx12,
            }]
        });
        assert_eq!(report["automatic_preference"], preference);
        assert_eq!(report["startup_preference"], preference);
        assert_eq!(
            report["adapters"],
            serde_json::json!([{
                "name": "test adapter",
                "device_type": format!("{device_type:?}"),
                "backend": "Dx12",
                "driver": "test driver",
                "driver_info": "test driver info",
            }])
        );
    }
}

#[tokio::test]
#[ignore = "requires a WGPU adapter"]
async fn a_clipped_mesh_preserves_the_next_mesh_and_the_layer_clip() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::{color, mesh};
    use iced::advanced::renderer::Headless;
    use iced::{Color, Font, Pixels, Rectangle, Size, Transformation};
    use mesh::Renderer as _;

    let mut renderer = iced::Renderer::new(Font::DEFAULT, Pixels(16.), Some("wgpu"))
        .await
        .expect("WGPU renderer");
    let iced::Renderer::Primary(gpu) = &mut renderer else {
        panic!("expected the GPU renderer");
    };
    let size = Size::new(32, 32);
    let canvas = Rectangle::with_size(Size::new(32., 32.));
    let layer = Rectangle {
        x: 8.,
        y: 8.,
        width: 16.,
        height: 16.,
    };
    let square = |clip_bounds, indices| mesh::Mesh::Solid {
        buffers: mesh::Indexed {
            vertices: [[4., 4.], [28., 4.], [4., 28.], [28., 28.]]
                .into_iter()
                .map(|position| mesh::SolidVertex2D {
                    position,
                    color: color::pack(Color::BLACK),
                })
                .collect(),
            indices,
        },
        transformation: Transformation::IDENTITY,
        clip_bounds,
    };
    gpu.reset(canvas);
    gpu.with_layer(layer, |gpu| {
        gpu.draw_mesh(square(
            Rectangle::with_size(Size::new(4., 4.)),
            vec![0, 1, 2],
        ));
        gpu.draw_mesh(square(canvas, vec![0, 1, 2, 2, 1, 3]));
    });
    let pixels = Headless::screenshot(gpu, size, 1., Color::WHITE);
    let pixel = |x: usize, y: usize| {
        let start = (y * size.width as usize + x) * 4;
        &pixels[start..start + 4]
    };
    assert_eq!(pixel(10, 10), [0, 0, 0, 255]);
    assert_eq!(pixel(21, 21), [0, 0, 0, 255]);
    assert_eq!(pixel(6, 6), [255, 255, 255, 255]);
    assert_eq!(pixel(26, 26), [255, 255, 255, 255]);
}

#[tokio::test]
#[ignore = "requires a WGPU adapter"]
async fn panning_and_replacing_a_cached_mesh_preserve_its_pixels() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::{color, mesh};
    use iced::advanced::renderer::Headless;
    use iced::{Color, Font, Pixels, Rectangle, Size, Transformation, Vector};
    use mesh::Renderer as _;

    let mut renderer = iced::Renderer::new(Font::DEFAULT, Pixels(16.), Some("wgpu"))
        .await
        .expect("WGPU renderer");
    let iced::Renderer::Primary(gpu) = &mut renderer else {
        panic!("expected the GPU renderer");
    };
    let bounds = Rectangle::with_size(Size::new(32., 16.));
    let triangle = |color: Color| mesh::Mesh::Solid {
        buffers: mesh::Indexed {
            vertices: [[2., 2.], [12., 2.], [2., 12.]]
                .map(|position| mesh::SolidVertex2D {
                    position,
                    color: color::pack(color),
                })
                .into(),
            indices: vec![0, 1, 2],
        },
        transformation: Transformation::IDENTITY,
        clip_bounds: bounds,
    };
    let mut cache = mesh::Cache::new([triangle(Color::BLACK)].into());
    let mut draw = |cache: &mesh::Cache, dx| {
        gpu.reset(bounds);
        gpu.with_translation(Vector::new(dx, 0.), |gpu| {
            gpu.draw_mesh_cache(cache.clone());
        });
        let pixels = Headless::screenshot(gpu, Size::new(32, 16), 1., Color::WHITE);
        [4, 20].map(|x| pixels.as_chunks::<4>().0[4 * 32 + x])
    };
    let white = [255, 255, 255, 255];
    let black = [0, 0, 0, 255];
    let red = [255, 0, 0, 255];
    assert_eq!(draw(&cache, 0.), [black, white]);
    assert_eq!(draw(&cache, 16.), [white, black]);
    cache.update([triangle(Color::from_rgb(1., 0., 0.))].into());
    assert_eq!(draw(&cache, 16.), [white, red]);
    assert_eq!(draw(&cache, 0.), [red, white]);
}
