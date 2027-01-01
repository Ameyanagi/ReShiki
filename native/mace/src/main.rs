//! Resident MACE-MP-0b3 Medium worker. One fixed, fully periodic system per process.
use llmlip::{
    Cell, LlmlipModel, Mp0bRadialMode, Mp0bRadialPath, PredictionComputeDtype, PredictionOptions,
    PreparedPredictionWorkspace, Structure,
};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    process::ExitCode,
};

type Mat3 = [[f64; 3]; 3];

// llmlip tools/reference/mp0b_mac/check_fast_path.py, MODEL_FILES.
// LlmlipModel::load verifies each of the 64 tensor digests in this manifest.
const MODEL_FILES: [(&str, &str); 3] = [
    (
        "manifest.toml",
        "66a8f8cbe307253008c970b4ed7535d6e7917c19b276c42305b4b6a792087e61",
    ),
    (
        "mace_lite.json",
        "e16f3b0094af40fae28099d64744c2b3dfb560f36c935e57c0ce73a12e514973",
    ),
    (
        "upstream_state_dict_inventory.json",
        "7e1bd177277576c5c6d183387b2da7cabe55996c4327054da041cdbc7f0c13dc",
    ),
];

fn reply(output: &mut impl Write, result: Result<impl serde::Serialize, String>) -> io::Result<()> {
    serde_json::to_writer(&mut *output, &result)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn run(output: &mut impl Write) -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env::args_os().nth(1).ok_or("expected a model directory")?);
    if env::var("LLMLIP_MP0B_REQUIRE_METAL").as_deref() != Ok("1") {
        return Err("launch reshiki-mace through ReShiki with strict Metal enabled".into());
    }
    let mut lines = io::stdin().lock().lines();
    let (species, cell): (Vec<String>, Mat3) =
        serde_json::from_str(&lines.next().ok_or("missing system")??)?;
    if species.is_empty() {
        return Err("expected at least one atom".into());
    }
    for (name, digest) in MODEL_FILES {
        let path = dir.join(name);
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if format!("{:x}", Sha256::digest(bytes)) != digest {
            return Err(
                format!("MACE-MP-0b3 Medium SHA-256 mismatch for {}", path.display()).into(),
            );
        }
    }
    let model = LlmlipModel::load(dir)?;
    let mut workspace = PreparedPredictionWorkspace::new();
    let mut structure = Structure::new(species, Vec::new()).with_cell(Cell::new(cell), [true; 3]);
    let options = PredictionOptions {
        compute_energy: true,
        compute_forces: true,
        compute_stress: true,
        ..PredictionOptions::default()
    };
    reply(output, Ok(()))?;
    for line in lines {
        structure.positions = serde_json::from_str(&line?)?;
        if structure.positions.len() != structure.species.len() {
            return Err("expected one position per atom".into());
        }
        // The strict route checks device completion, shapes and finite results.
        let (prediction, path) = model.predict_with_radial_mode(
            &structure,
            &options,
            PredictionComputeDtype::Float32,
            Some(&mut workspace),
            Mp0bRadialMode::Hermite,
        )?;
        if !matches!(
            path,
            Some(Mp0bRadialPath::Hermite1024 | Mp0bRadialPath::NoEdges)
        ) {
            return Err("unexpected MACE radial path".into());
        }
        reply(
            output,
            Ok((
                prediction.energy.ok_or("missing energy")?,
                prediction.forces.ok_or("missing forces")?,
                prediction.stress.ok_or("missing stress")?,
            )),
        )?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut output = io::BufWriter::new(io::stdout().lock());
    if let Err(error) = run(&mut output) {
        let _ = reply(&mut output, Err::<(), _>(error.to_string()));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
