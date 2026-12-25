//! ReShiki Lite on Windows always draws with Tiny Skia and never probes adapters.
//!
//! Iced ignores `ICED_BACKEND` when built with one renderer. Lite must not set it:
//! a full ReShiki started from Lite would inherit it and draw without the GPU.

/// The keys of the full edition's `--graphics-info`, without a probe.
pub fn diagnostics() -> serde_json::Value {
    serde_json::json!({
        "automatic_preference": "tiny-skia",
        "startup_preference": "tiny-skia",
        "ICED_BACKEND": null,
        "WGPU_BACKEND": null,
        "adapter_probe_performed": false,
        "requested_wgpu_backends": [],
        "adapters": [],
    })
}
