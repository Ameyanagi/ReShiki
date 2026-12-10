use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "macos" || env::var("CARGO_FEATURE_ENGINE").is_err() {
        return;
    }

    if env::var("CARGO_FEATURE_ACCELERATE").is_ok() {
        println!("cargo:rustc-link-lib=framework=Accelerate");
    }

    if env::var("CARGO_FEATURE_METAL").is_ok() {
        println!("cargo:rerun-if-changed=src/metal_bridge.m");
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
        let obj = out_dir.join("metal_bridge.o");
        let lib = out_dir.join("liborb_metal_bridge.a");

        let mut cmd = Command::new("xcrun");
        cmd.args(["clang", "-c", "-O3", "-fobjc-arc"]);
        if let Ok(arch) = env::var("CARGO_CFG_TARGET_ARCH") {
            let clang_arch = match arch.as_str() {
                "aarch64" => Some("arm64"),
                "x86_64" => Some("x86_64"),
                _ => None,
            };
            if let Some(a) = clang_arch {
                cmd.args(["-arch", a]);
            }
        }
        if let Ok(deploy) = env::var("MACOSX_DEPLOYMENT_TARGET")
            && !deploy.trim().is_empty()
        {
            cmd.arg(format!("-mmacosx-version-min={}", deploy.trim()));
        }
        let status = cmd
            .args(["src/metal_bridge.m", "-o", obj.to_str().unwrap()])
            .status()
            .expect("failed to invoke xcrun clang for metal_bridge.m");
        assert!(status.success(), "clang failed to compile metal_bridge.m");

        let status = Command::new("xcrun")
            .args(["ar", "rcs", lib.to_str().unwrap(), obj.to_str().unwrap()])
            .status()
            .expect("failed to invoke xcrun ar");
        assert!(
            status.success(),
            "ar failed to archive liborb_metal_bridge.a"
        );

        println!("cargo:rustc-link-search=native={}", out_dir.display());
        println!("cargo:rustc-link-lib=static=orb_metal_bridge");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=Metal");
        println!("cargo:rustc-link-lib=framework=MetalPerformanceShaders");
    }
}
