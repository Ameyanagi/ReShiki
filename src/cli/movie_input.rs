//! Full IRC geometries and their optimized reactant energy for movie export.
use super::io::read_input;
use crate::{
    document::Document,
    path_orbitals::{irc::Sidecar, saved},
    qcdata::{IrcPath, Solvent, XtbConventions, XtbMethod, XtbSettings},
    xtb_data::ts,
};
use reshiki_optimize::ANGSTROM_PER_BOHR;
use serde::Deserialize;
use std::path::Path;

#[derive(Debug)]
pub(super) struct MovieInput {
    pub(super) path: IrcPath,
    pub(super) forming: Vec<[usize; 2]>,
    pub(super) breaking: Vec<[usize; 2]>,
    pub(super) reactant_hartree: f64,
    pub(super) warnings: Vec<String>,
}

// Read the portion of the TS report needed to match it to this IRC. Ignore
// the other properties, including the full path and Hessian diagnostics.
#[derive(Deserialize)]
struct Report {
    schema_version: u32,
    verified: bool,
    status: String,
    failure_reason: Option<String>,
    settings: Run,
    energies: Energies,
    structures: Structures,
}

#[derive(Deserialize)]
struct Run {
    method: String,
    conventions: XtbConventions,
    solvent: Option<Solvent>,
    charge: i32,
    uhf: u32,
    form: Vec<[usize; 2]>,
    #[serde(rename = "break")]
    break_: Vec<[usize; 2]>,
}

#[derive(Deserialize)]
struct Energies {
    method: String,
    units: String,
    reactant: Option<f64>,
    ts: Option<f64>,
    candidate: Option<f64>,
}

#[derive(Deserialize)]
struct Structures {
    method: String,
    position_units: String,
    numbers: Vec<u8>,
    ts: Option<Vec<f64>>,
    candidate: Option<Vec<f64>>,
}

impl MovieInput {
    /// The index, when given, is into all saved results, including non-TS tasks.
    pub(super) fn read(from: &Path, result: Option<usize>, orbitals: bool) -> Result<Self, String> {
        let (mut input, settings) = if from.is_dir() {
            if result.is_some() {
                return Err("--result is only for .rsk input".into());
            }
            Self::directory(from)?
        } else {
            let bytes = read_input(Some(from), crate::qcread::MAX_FILE_BYTES)?;
            let doc = Document::from_native_file(&bytes)
                .map_err(|error| format!("cannot open {}: {error}", from.display()))?;
            Self::saved(&doc, result)?
        };
        if input.path.steps() < 2 || !input.path.forming_distances_angstrom.is_empty() {
            return Err("a movie needs a traced IRC with at least two frames".into());
        }
        let mut pairs = std::collections::HashSet::new();
        for &[i, j] in input.forming.iter().chain(&input.breaking) {
            if i == j || !pairs.insert((i.min(j), i.max(j))) {
                return Err("invalid or repeated bond change in the IRC".into());
            }
        }
        if orbitals {
            input.warnings.extend(input.path.orbitals.warning());
            saved::compute(
                &mut input.path,
                &settings,
                &input.forming,
                &input.breaking,
                &Default::default(),
                |_, _| {},
            )?;
            input.warnings.extend(
                input
                    .path
                    .orbitals
                    .get()
                    .and_then(|d| d.ibo_warning.clone()),
            );
        }
        Ok(input)
    }

    fn saved(doc: &Document, index: Option<usize>) -> Result<(Self, XtbSettings), String> {
        let selected = saved::select(doc, index)?;
        if !selected.path.has_frames() {
            return Err(
                "missing IRC frames, save the search with Keep full results enabled".into(),
            );
        }
        let reactant_hartree = ts::optimized_reactant_energy(&selected.stored.result)
            .ok_or("missing optimized reactant energy for the saved search")?;
        Ok((
            Self {
                path: selected.path.clone(),
                forming: selected.search.forming_bonds.clone(),
                breaking: selected.search.breaking_bonds.clone(),
                reactant_hartree,
                warnings: selected.warnings,
            },
            selected.settings.clone(),
        ))
    }

    fn directory(dir: &Path) -> Result<(Self, XtbSettings), String> {
        let read = |name: &str| read_input(Some(&dir.join(name)), crate::qcread::MAX_FILE_BYTES);
        let sidecar = Sidecar::read(&read("irc-path.json")?)?;
        let report: Report = serde_json::from_slice(&read("report.json")?)
            .map_err(|error| format!("invalid report.json: {error}"))?;
        let Sidecar {
            verified,
            settings,
            form,
            break_,
            path,
            ..
        } = sidecar;
        let method = match settings.method {
            XtbMethod::Gfn2Xtb => "gfn2",
            XtbMethod::GXtb => "gxtb",
            _ => return Err("unsupported IRC method".into()),
        };
        let Report {
            settings: run,
            energies,
            structures,
            ..
        } = report;
        let (positions, energy) = if verified {
            (structures.ts, energies.ts)
        } else {
            (structures.candidate, energies.candidate)
        };
        let saddle = path
            .frame(path.ts_index)
            .ok_or("missing IRC saddle geometry")?;
        // Match the actual saddle, not only the atom list. The two files may
        // describe different searches of the same molecule.
        let same_saddle = positions.is_some_and(|positions| {
            positions.len() == saddle.numbers.len() * 3
                && positions
                    .iter()
                    .zip(saddle.positions_angstrom.iter().flatten())
                    .all(|(p, x)| (p * ANGSTROM_PER_BOHR - x).abs() < 1e-8)
        });
        // With no explicit changes, ts infers the pairs for the sidecar only.
        let inferred = run.form.is_empty() && run.break_.is_empty();
        if report.schema_version != 2
            || report.verified != verified
            || report.status != (if verified { "ok" } else { "failed" })
            || run.method != method
            || energies.method != method
            || structures.method != method
            || run.conventions != settings.conventions
            || run.solvent != settings.solvent
            || run.charge != saddle.charge
            || run.uhf != saddle.multiplicity - 1
            || (!inferred && (run.form != form || run.break_ != break_))
            || energies.units != "hartree"
            || energy != path.trajectory.energies_hartree.get(path.ts_index).copied()
            || structures.position_units != "bohr"
            || structures.numbers != saddle.numbers
            || !same_saddle
        {
            return Err("report.json does not match irc-path.json for this search".into());
        }
        let reactant_hartree = energies
            .reactant
            .ok_or("missing optimized reactant energy in report.json")?;
        let mut warnings = Vec::new();
        if !verified {
            warnings.push(match report.failure_reason {
                Some(reason) => format!("unverified transition-state candidate: {reason}"),
                None => "unverified transition-state candidate".into(),
            });
        }
        let zero_based =
            |pairs: Vec<[usize; 2]>| pairs.into_iter().map(|[i, j]| [i - 1, j - 1]).collect();
        Ok((
            Self {
                path,
                forming: zero_based(form),
                breaking: zero_based(break_),
                reactant_hartree,
                warnings,
            },
            settings,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qcdata::walsh::IboStatus;
    use serde_json::{Value, json};
    use std::{fs, path::PathBuf};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates/io/tests/fixtures/orbital-scene")
            .join(name)
    }

    #[test]
    fn full_save_reuses_the_stored_orbitals_and_zero_based_pairs() {
        let movie = MovieInput::read(&fixture("claisen-path.rsk"), Some(0), true).unwrap();
        assert_eq!((movie.path.steps(), movie.path.ts_index), (121, 60));
        assert!(movie.path.frame(120).is_some());
        assert_eq!(movie.forming, [[0, 5]]);
        assert_eq!(movie.breaking, [[2, 3]]);
        assert_eq!(movie.reactant_hartree, -18.775407402534462);
        assert!(movie.warnings.iter().any(|s| s.contains("standalone")));
        let diagram = movie.path.orbitals.get().unwrap();
        assert!(diagram.has_coefficients());
        assert_eq!(diagram.ibo_status(), IboStatus::Complete);
    }

    #[test]
    fn saved_search_needs_an_unambiguous_fresh_full_path() {
        let error = MovieInput::read(&fixture("diels-alder-ts.rsk"), None, false).unwrap_err();
        assert!(error.contains("Keep full results"), "{error}");
        let error = MovieInput::read(&fixture("butadiene.rsk"), None, false).unwrap_err();
        assert!(error.contains("no saved transition-state IRC"), "{error}");

        let bytes = fs::read(fixture("claisen-path.rsk")).unwrap();
        let mut doc = Document::from_native_file(&bytes).unwrap();
        doc.science.results.push(doc.science.results[0].clone());
        assert!(
            MovieInput::saved(&doc, None)
                .unwrap_err()
                .contains("zero-based result")
        );
        let second = std::sync::Arc::make_mut(&mut doc.science.results[1].result);
        let search = second
            .run
            .as_mut()
            .unwrap()
            .transition_state
            .as_mut()
            .unwrap();
        search.endpoint_energies_hartree = Some([-18.7755, -18.785]);
        search.saddle_converged = false;
        let (movie, _) = MovieInput::saved(&doc, Some(1)).unwrap();
        assert_eq!(movie.reactant_hartree, -18.7755);
        assert!(movie.warnings.iter().any(|s| s.contains("unverified")));
        assert!(MovieInput::saved(&doc, Some(2)).is_err());
        doc.science.attachments[0].baseline.clear();
        assert!(
            MovieInput::saved(&doc, Some(0))
                .unwrap_err()
                .contains("stale")
        );
    }

    #[test]
    fn directory_matches_the_candidate_and_uses_the_optimized_reactant() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path();
        let bytes = fs::read(fixture("claisen-path.rsk")).unwrap();
        let doc = Document::from_native_file(&bytes).unwrap();
        let (mut input, settings) = MovieInput::saved(&doc, None).unwrap();
        input.path.orbitals = Default::default();
        let path = input.path;
        let frame = path.frame(path.ts_index).unwrap();
        let positions: Vec<_> = frame
            .positions_angstrom
            .iter()
            .flatten()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect();
        let reference = path.trajectory.energies_hartree[0] - 0.005;
        let saddle = path.trajectory.energies_hartree[path.ts_index];
        let mut report = json!({
            "schema_version": 2, "verified": false, "status": "failed",
            "settings": {"method":"gfn2", "conventions":"axtb", "solvent": null,
                         "charge": frame.charge, "uhf": frame.multiplicity - 1, "form": [], "break": []},
            "energies": {"method":"gfn2", "units":"hartree", "reactant":reference, "candidate":saddle},
            "structures": {"method":"gfn2", "numbers":frame.numbers, "position_units":"bohr", "candidate":positions}
        });
        let mut sidecar = Sidecar::new(false, settings, (vec![[1, 6]], vec![[3, 4]]), path);
        let write = |name: &str, bytes| fs::write(from.join(name), bytes).unwrap();
        write("irc-path.json", serde_json::to_vec(&sidecar).unwrap());
        assert!(
            MovieInput::read(from, None, false)
                .unwrap_err()
                .contains("report.json")
        );
        write("report.json", serde_json::to_vec(&report).unwrap());
        let movie = MovieInput::read(from, None, false).unwrap();
        assert_eq!(movie.reactant_hartree, reference);
        assert_eq!(movie.forming, [[0, 5]]);
        assert_eq!(movie.breaking, [[2, 3]]);
        assert_eq!(movie.path.frame(movie.path.ts_index).unwrap(), frame);
        assert!(movie.warnings[0].contains("unverified"));
        assert!(MovieInput::read(from, Some(0), false).is_err());

        sidecar.form.push([6, 1]);
        write("irc-path.json", serde_json::to_vec(&sidecar).unwrap());
        assert!(MovieInput::read(from, None, false).is_err());
        sidecar.form.pop();
        sidecar.verified = true;
        write("irc-path.json", serde_json::to_vec(&sidecar).unwrap());
        assert!(MovieInput::read(from, None, false).is_err());
        report["verified"] = json!(true);
        report["status"] = json!("ok");
        report["energies"]["ts"] = json!(saddle);
        report["structures"]["ts"] = json!(positions);
        write("report.json", serde_json::to_vec(&report).unwrap());
        assert!(
            MovieInput::read(from, None, false)
                .unwrap()
                .warnings
                .is_empty()
        );

        for (field, value) in [
            ("/energies/reactant", Value::Null),
            ("/energies/ts", json!(saddle + 0.001)),
            ("/settings/method", json!("gxtb")),
            ("/structures/ts/0", json!(positions[0] + 0.01)),
            ("/settings/form", json!([[1, 2]])),
        ] {
            let mut stale = report.clone();
            *stale.pointer_mut(field).unwrap() = value;
            write("report.json", serde_json::to_vec(&stale).unwrap());
            assert!(MovieInput::read(from, None, false).is_err(), "{field}");
        }
    }
}
