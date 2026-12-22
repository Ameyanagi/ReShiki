//! Pack the NMR shift index and legacy drawing character tables.
fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let source = "../../data/nmr/index.tsv";
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={source}");
    // Deflate the repeated text and numbers together. Interleaving them
    // with 64 random hex digits per row costs about 55 KB per wasm module.
    let data = std::fs::read_to_string(source).expect("read the NMR index");
    let mut rows = String::new();
    let mut keys = Vec::new();
    for line in data.split_inclusive('\n') {
        if line.starts_with('#') || line.trim().is_empty() {
            rows.push_str(line);
            continue;
        }
        let code = line.split('\t').nth(2).expect("NMR environment code");
        assert_eq!(code.len(), 64);
        for pair in code.as_bytes().as_chunks::<2>().0 {
            keys.push(u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap());
        }
        rows.push_str(&line.replacen(code, "\0", 1));
    }
    std::fs::write(out.join("index.keys"), keys).expect("write NMR keys");
    std::fs::write(
        out.join("index.rows.deflate"),
        miniz_oxide::deflate::compress_to_vec(rows.as_bytes(), 10),
    )
    .expect("write the compressed data");

    // Keep the 256 single-byte mappings. Expand (byte pair, scalar) records
    // into the high half of the code space, using 0xffff for missing pairs.
    // Neighbouring scalars often differ by one, so deltas compress well in
    // the browser download. Restart every 16 entries to bound lookup work.
    for name in ["cp932", "gbk", "cp949", "big5"] {
        let source = format!("src/exchange/charsets/{name}.bin");
        println!("cargo:rerun-if-changed={source}");
        let data = std::fs::read(source).expect("read charset table");
        let (single, pairs) = data.split_at(1024);
        let (records, tail) = pairs.as_chunks::<6>();
        assert!(tail.is_empty());
        let mut points = vec![u16::MAX; 0x8000];
        for &[lo, hi, a, b, c, d] in records {
            let code = u16::from_le_bytes([lo, hi]);
            let point = u32::from_le_bytes([a, b, c, d]);
            assert!(code >= 0x8000 && point < u32::from(u16::MAX));
            points[usize::from(code - 0x8000)] = point as u16;
        }
        let mut packed = single.to_vec();
        for block in points.chunks(16) {
            let mut previous = 0;
            for &point in block {
                packed.extend_from_slice(&point.wrapping_sub(previous).to_le_bytes());
                previous = point;
            }
        }
        std::fs::write(out.join(format!("{name}.delta")), packed).expect("write charset table");
    }
}
