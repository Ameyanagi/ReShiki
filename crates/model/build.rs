//! Pack the bundled drawing resources in the order used by the editor.
use std::{fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let pack = |name: &str, bytes: &[u8]| {
        fs::write(
            out.join(name),
            miniz_oxide::deflate::compress_to_vec(bytes, 10),
        )
        .expect("write the compressed data");
    };
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/templates.json");
    pack(
        "templates.json.deflate",
        &fs::read("../../assets/templates.json").unwrap(),
    );

    // Consecutive sizes of the same piece share most of their artwork. Keep
    // them in one stream, separated by a byte that cannot occur in JSON.
    println!("cargo:rerun-if-changed=src/equipment/builtin.txt");
    let mut pieces = Vec::new();
    for id in include_str!("src/equipment/builtin.txt").lines() {
        let name = id.strip_prefix("reshiki/").expect("built-in piece ID");
        let path = format!("../../assets/pieces/{name}.reshiki-piece");
        println!("cargo:rerun-if-changed={path}");
        pieces.extend(fs::read_to_string(&path).expect(&path).as_bytes());
        pieces.push(0);
    }
    if cfg!(feature = "compressed-assets") {
        pack("pieces.deflate", &pieces);
        for style in ["Regular", "Bold", "Italic", "BoldItalic"] {
            let path = format!("fonts/LiberationSans-{style}.ttf");
            println!("cargo:rerun-if-changed={path}");
            pack(
                &format!("{style}.ttf.deflate"),
                &fs::read(&path).expect(&path),
            );
        }
    } else {
        fs::write(out.join("pieces"), pieces).expect("write the equipment catalogue");
    }
}
