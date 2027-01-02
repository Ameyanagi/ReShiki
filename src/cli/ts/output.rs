//! Transition-state table and optional machine-readable outputs.

use reshiki_optimize::{
    ANGSTROM_PER_BOHR,
    ts::{IrcBranch, Minimum, Reached},
};
use std::fmt::Write as _;

use super::geometry::symbol;

fn xyz(text: &mut String, numbers: &[u8], positions: &[f64], comment: &str, annotation: &str) {
    let _ = writeln!(text, "{}\n{comment}{annotation}", numbers.len());
    for (&number, &[x, y, z]) in numbers.iter().zip(positions.as_chunks::<3>().0) {
        let [x, y, z] = [x, y, z].map(|coordinate| coordinate * ANGSTROM_PER_BOHR);
        let _ = writeln!(text, "{:<2} {x:.10} {y:.10} {z:.10}", symbol(number));
    }
}

fn energy_comment(label: &str, energy: f64) -> String {
    if energy.is_finite() {
        format!("{label} E={energy:.8} Eh")
    } else {
        label.to_owned()
    }
}

fn path_xyz(
    numbers: &[u8],
    path: &[Minimum],
    temperatures_k: &[Option<f64>],
    annotation: &str,
) -> String {
    let mut text = String::new();
    for (i, point) in path.iter().enumerate() {
        let mut comment = energy_comment(&format!("image {}", i + 1), point.energy);
        if let Some(Some(temperature)) = temperatures_k.get(i) {
            let _ = write!(comment, " etemp={temperature}K");
        }
        xyz(&mut text, numbers, &point.positions, &comment, annotation);
    }
    text
}

fn irc_xyz(
    numbers: &[u8],
    ts: &Minimum,
    branches: &[IrcBranch; 2],
    center: &str,
    annotation: &str,
) -> String {
    let mut text = String::new();
    let [plus, minus] = branches;
    let ((left, left_mode), (right, right_mode)) =
        if (plus.reached, minus.reached) == (Reached::Reactant, Reached::Product) {
            ((plus, "+mode"), (minus, "-mode"))
        } else {
            ((minus, "-mode"), (plus, "+mode"))
        };
    let mut frame = |point: &Minimum, label| {
        xyz(
            &mut text,
            numbers,
            &point.positions,
            &format!("{label} E={:.8} Eh", point.energy),
            annotation,
        );
    };
    // Keep every traced point and the TS within the reader's frame limit.
    // Relaxed endpoints are separate minima, so omit both together when the
    // complete trajectory leaves no room for them.
    let include_relaxed_ends =
        left.path.len() + right.path.len() + 3 <= reshiki_io::qcdata::MAX_FRAMES;
    if include_relaxed_ends {
        frame(&left.end, left_mode);
    }
    for point in left.path.iter().rev() {
        frame(point, left_mode);
    }
    frame(ts, center);
    for point in &right.path {
        frame(point, right_mode);
    }
    if include_relaxed_ends {
        frame(&right.end, right_mode);
    }
    text
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
mod report {
    use super::*;
    use crate::cli::{args::Ts, host::CliError, io, ts_solvent};
    use reshiki_io::{qc_input::write_orca_hess, qcdata::Frame};
    use reshiki_optimize::ts::{
        Event, IMAGINARY_CM1, ReactiveStart, SaddleReason, TsError, TsReport,
    };
    use reshiki_xtb_worker::protocol::{Engine, Method};
    use serde_json::json;
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
    };

    use crate::cli::ts::{geometry::MovingHydrogen, worker::HessianAnalysis};
    use crate::xtb_pool::{ScfSummary, ScfTrace};

    fn xyz_annotation(command: &Ts, verification: &str) -> String {
        let mut text = format!(
            " method={} verification={verification}",
            command.method_key()
        );
        if let Some(solvent) = command.solvent() {
            let _ = write!(text, " {}={}", ts_solvent::key(solvent.model), solvent.name);
        }
        text
    }

    const OUTPUTS: [&str; 11] = [
        "reactant.xyz",
        "product.xyz",
        "ts.xyz",
        "candidate.xyz",
        "path.xyz",
        "irc.xyz",
        "candidate-irc.xyz",
        "ts.hess",
        "candidate.hess",
        "report.json",
        "irc-path.json",
    ];

    fn resolve_destination(path: &Path) -> std::io::Result<PathBuf> {
        // Resolve existing symlinks and retain missing components, since the
        // output directory and its files may all be new.
        match path.canonicalize() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(parent) = path.parent() else {
                    return Err(error);
                };
                let mut resolved = resolve_destination(parent)?;
                if let Some(name) = path.file_name() {
                    resolved.push(name);
                } else {
                    // `absolute` and `Path` iteration omit redundant dots and
                    // separators. The remaining component is `..`.
                    resolved.pop();
                }
                match resolved.canonicalize() {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(resolved),
                    result => result,
                }
            }
            result => result,
        }
    }

    fn resolve(path: &Path) -> Result<PathBuf, String> {
        std::path::absolute(path)
            .and_then(|path| resolve_destination(&path))
            .map_err(|error| format!("cannot resolve {}: {error}", path.display()))
    }

    pub(in crate::cli::ts) fn check_destinations(command: &Ts) -> Result<(), String> {
        let vacant = |path: &Path| match fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("cannot inspect {}: {error}", path.display())),
            Ok(_) => Err(format!("{} already exists", path.display())),
        };
        if let Some(dir) = &command.out_dir {
            let targets = OUTPUTS.map(|name| dir.join(name));
            if let Some(json) = &command.json {
                let json = resolve(json)?;
                let report = resolve(&dir.join("report.json"))?;
                for target in
                    std::iter::once(dir.as_path()).chain(targets.iter().map(PathBuf::as_path))
                {
                    if json != resolve(target)? || json == report {
                        continue;
                    }
                    return Err(format!(
                        "--json and --out-dir both target {}",
                        target.display()
                    ));
                }
            }
            for target in targets {
                vacant(&target)?;
            }
        }
        if let Some(path) = &command.json {
            vacant(path)?;
        }
        Ok(())
    }

    fn write_report(command: &Ts, report: serde_json::Value) -> Result<(), String> {
        let mut text = report.to_string();
        text.push('\n');
        let mut written = None;
        if let Some(dir) = &command.out_dir {
            let path = dir.join("report.json");
            io::write_output(&path, text.as_bytes(), false)?;
            written = Some(resolve(&path)?);
        }
        if let Some(path) = &command.json
            && written != Some(resolve(path)?)
        {
            io::write_output(path, text.as_bytes(), false)?;
        }
        Ok(())
    }

    pub(in crate::cli::ts) struct PartialRun {
        stage: &'static str,
        pub numbers: Vec<u8>,
        pub scf: ScfTrace,
        pub exporting: bool,
        image_index: Option<usize>,
        endpoints: [EndpointSnapshot; 2],
        band: Vec<Minimum>,
        band_temperatures_k: Vec<Option<f64>>,
        iteration: Option<usize>,
        rejected_saddle: bool,
    }

    #[derive(Default)]
    struct EndpointSnapshot {
        point: Option<Minimum>,
        relaxed: bool,
        electronic_temperature_k: Option<f64>,
    }

    impl Default for PartialRun {
        fn default() -> Self {
            Self {
                stage: "input",
                numbers: Vec::new(),
                scf: ScfTrace::default(),
                exporting: false,
                image_index: None,
                endpoints: Default::default(),
                band: Vec::new(),
                band_temperatures_k: Vec::new(),
                iteration: None,
                rejected_saddle: false,
            }
        }
    }

    impl PartialRun {
        pub fn enter(&mut self, stage: &'static str) {
            self.stage = stage;
            self.scf.enter(stage);
        }

        pub fn search_error(&mut self, command: &Ts, error: TsError) -> CliError {
            if let TsError::Image { index, .. } = &error {
                self.image_index = Some(*index);
            }
            self.rejected_saddle = matches!(error, TsError::InvalidSaddle(_));
            let reason = match &error {
                TsError::CollapsedEndpoints { .. } if command.target_method() != Method::Gxtb => {
                    format!("{error}. Try --keep-endpoints or a different starting complex.")
                }
                TsError::CollapsedEndpoints { .. } if command.refine.is_some() => {
                    format!("target-method {error}. Try a different starting complex.")
                }
                TsError::CollapsedEndpoints { .. } => {
                    format!("{error}. Try a different starting complex.")
                }
                _ => error.to_string(),
            };
            CliError::Failed(reason)
        }

        pub fn save_endpoints(&mut self, positions: [Option<Vec<f64>>; 2], relaxed: [bool; 2]) {
            for ((snapshot, positions), relaxed) in
                self.endpoints.iter_mut().zip(positions).zip(relaxed)
            {
                snapshot.point = positions.map(|positions| Minimum {
                    positions,
                    energy: f64::NAN,
                });
                snapshot.relaxed = relaxed;
            }
        }

        pub fn endpoints_relaxed(&self) -> [bool; 2] {
            self.endpoints.each_ref().map(|endpoint| endpoint.relaxed)
        }

        fn endpoint_temperatures(&self) -> [Option<f64>; 2] {
            self.endpoints
                .each_ref()
                .map(|endpoint| endpoint.electronic_temperature_k)
        }

        pub fn path_temperatures(&self, points: usize) -> Vec<Option<f64>> {
            if self.band_temperatures_k.len() == points {
                return self.band_temperatures_k.clone();
            }
            let mut temperatures = vec![None; points];
            if let [reactant, .., product] = temperatures.as_mut_slice() {
                [*reactant, *product] = self.endpoint_temperatures();
            }
            temperatures
        }

        pub fn observe(&mut self, event: Event<'_>, save_band: bool) {
            match event {
                Event::Stage(stage) => self.enter(stage.key()),
                Event::PreparedEndpoint {
                    product,
                    minimum,
                    relaxed,
                    electronic_temperature_k,
                } => {
                    let [reactant, product_endpoint] = &mut self.endpoints;
                    let endpoint = if product { product_endpoint } else { reactant };
                    endpoint.point = Some(minimum.clone());
                    endpoint.relaxed |= relaxed;
                    endpoint.electronic_temperature_k = electronic_temperature_k;
                }
                Event::Band {
                    iteration,
                    positions,
                    energies,
                    electronic_temperatures_k,
                } if save_band => {
                    self.iteration = Some(iteration);
                    self.band = positions
                        .iter()
                        .cloned()
                        .zip(energies.iter().copied())
                        .map(|(positions, energy)| Minimum { positions, energy })
                        .collect();
                    self.band_temperatures_k = electronic_temperatures_k.to_vec();
                    let endpoint_temperatures = self.endpoint_temperatures();
                    if let [reactant, .., product] = self.band_temperatures_k.as_mut_slice() {
                        [*reactant, *product] = endpoint_temperatures;
                    }
                }
                _ => {}
            }
        }

        pub fn write_failure(&self, command: &Ts, reason: &str) -> Result<(), String> {
            if command.out_dir.is_none() && command.json.is_none() {
                return Ok(());
            }
            let candidate = self
                .rejected_saddle
                .then(|| {
                    self.band
                        .iter()
                        .enumerate()
                        .skip(1)
                        .take(self.band.len().saturating_sub(2))
                        .filter(|(_, point)| point.energy.is_finite())
                        .max_by(|(_, a), (_, b)| a.energy.total_cmp(&b.energy))
                })
                .flatten();
            if let Some(dir) = &command.out_dir {
                fs::create_dir_all(dir)
                    .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
                let annotation = xyz_annotation(command, "failed");
                for (snapshot, name) in self.endpoints.iter().zip(["reactant", "product"]) {
                    if let Some(point) = &snapshot.point {
                        let mut text = String::new();
                        let comment = energy_comment(name, point.energy);
                        xyz(
                            &mut text,
                            &self.numbers,
                            &point.positions,
                            &comment,
                            &annotation,
                        );
                        io::write_output(&dir.join(format!("{name}.xyz")), text.as_bytes(), false)?;
                    }
                }
                if !self.band.is_empty() {
                    let text = path_xyz(
                        &self.numbers,
                        &self.band,
                        &self.band_temperatures_k,
                        &annotation,
                    );
                    io::write_output(&dir.join("path.xyz"), text.as_bytes(), false)?;
                }
                if let Some((image, point)) = candidate {
                    let mut text = String::new();
                    let comment = energy_comment(
                        &format!("Highest interior NEB image {}", image + 1),
                        point.energy,
                    );
                    xyz(
                        &mut text,
                        &self.numbers,
                        &point.positions,
                        &comment,
                        &xyz_annotation(command, "path-seed"),
                    );
                    io::write_output(&dir.join("candidate.xyz"), text.as_bytes(), false)?;
                }
            }
            write_report(
                command,
                json!({
                    "schema_version": 2,
                    "status": "failed",
                    "verified": false,
                    "operation": if command.refine.is_some() { "refine" } else { "search" },
                    "stage": self.stage,
                    "image_index": self.image_index,
                    "failure_reason": reason,
                    "candidate": candidate.map(|(image, point)| json!({
                        "kind": "highest_neb_image",
                        "image": image + 1,
                        "energy_eh": point.energy,
                        "numbers": self.numbers,
                        "positions_bohr": point.positions,
                    })),
                    "endpoints_relaxed": self.endpoints_relaxed(),
                    "settings": {
                        "method": command.method_key(),
                        "mlip": (command.target_method() == Method::Mlip).then(|| json!({
                            "model_id": command.method_key(),
                            "device": command.device,
                            "weights_sha256": reshiki_mlip::find_catalog(command.method_key()).map(|entry| entry.sha256),
                        })),
                        "solvent": command.solvent(),
                        "charge": command.charge,
                        "uhf": command.uhf,
                        "scf": command.ts_scf(),
                    },
                    "neb": {"iteration": self.iteration},
                    "scf_retried_evaluations": self.scf.summary().by_stage,
                    "path_energies_eh": self.band.iter().map(|image| image.energy).collect::<Vec<_>>(),
                    "path_electronic_temperatures_k": self.band_temperatures_k,
                }),
            )
        }
    }

    pub(in crate::cli::ts) struct Summary<'a> {
        pub command: &'a Ts,
        pub numbers: &'a [u8],
        pub masses: &'a [f64],
        pub report: TsReport,
        pub engine: Engine,
        pub mlip: Option<reshiki_io::qcdata::MlipSettings>,
        pub uhf: u32,
        pub worker_check: Result<HessianAnalysis, String>,
        pub iterations: usize,
        pub steps: usize,
        pub evaluations: usize,
        pub seconds: f64,
        pub moving_hydrogens: Vec<MovingHydrogen>,
        pub reactive_start: Option<ReactiveStart>,
        pub source_report: Option<&'a serde_json::Value>,
        pub scf: ScfSummary,
        pub endpoints_relaxed: [bool; 2],
        pub path_temperatures_k: Vec<Option<f64>>,
    }

    fn imaginary(frequencies: &[f64]) -> usize {
        frequencies.iter().filter(|&&f| f < -IMAGINARY_CM1).count()
    }

    fn lowest(frequencies: &[f64]) -> String {
        frequencies
            .first()
            .map_or_else(|| "unavailable".into(), |f| format!("{f:.1} cm-1"))
    }

    fn reached(label: Reached) -> &'static str {
        match label {
            Reached::Reactant => "Reactant",
            Reached::Product => "Product",
            Reached::Other => "another structure",
        }
    }

    fn grouped(value: usize) -> String {
        let digits = value.to_string();
        let mut text = String::new();
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                text.push(',');
            }
            text.push(digit);
        }
        text
    }

    fn skipped_irc_reason(
        converged: bool,
        reason: SaddleReason,
        imaginary: usize,
    ) -> Option<String> {
        if !converged || reason != SaddleReason::Stationary {
            Some(format!("saddle refinement did not converge ({reason})"))
        } else if imaginary != 1 {
            Some(format!(
                "expected one imaginary frequency below -{IMAGINARY_CM1} cm-1, found {imaginary}"
            ))
        } else {
            None
        }
    }

    fn irc_trace_detail([plus, minus]: [(usize, bool, Reached); 2]) -> Option<String> {
        use Reached::{Product, Reactant};
        use reshiki_io::qcdata::IrcEndpoint;

        // Use the same branch order as the saved app path: put the reactant
        // first when identified, otherwise put an identified product last.
        let [negative, positive] = match (plus.2, minus.2) {
            (Reactant, _) => [plus, minus],
            (_, Reactant) | (Product, _) => [minus, plus],
            _ => [plus, minus],
        };
        crate::irc_summary::trace_detail(
            [negative.0, positive.0],
            [negative.1, positive.1],
            [negative.2, positive.2].map(|endpoint| match endpoint {
                Reactant => IrcEndpoint::Reactant,
                Product => IrcEndpoint::Product,
                Reached::Other => IrcEndpoint::Other,
            }),
            true,
        )
    }

    fn retained_irc_trace_detail(source: &serde_json::Value) -> Option<String> {
        let branch = |mode: &str| {
            let branch = source.get("irc")?.get(mode)?;
            // Earlier v2 reports saved the TS, accepted points and relaxed end as energies.
            let steps = match branch.get("steps") {
                Some(steps) => usize::try_from(steps.as_u64()?).ok()?,
                None => branch.get("energies")?.as_array()?.len().checked_sub(2)?,
            };
            let completed = branch.get("completed")?.as_bool()?;
            let reached = match branch.get("reached")?.as_str()? {
                "Reactant" => Reached::Reactant,
                "Product" => Reached::Product,
                "another structure" => Reached::Other,
                _ => return None,
            };
            Some((steps, completed, reached))
        };
        irc_trace_detail([branch("plus")?, branch("minus")?])
    }

    pub(in crate::cli::ts) fn write_retained(
        source: &serde_json::Value,
        command: &Ts,
        out: &mut dyn Write,
    ) -> Result<(), CliError> {
        if let (Some(reactant), Some(product), Some(ts)) = (
            source
                .pointer("/energies/reactant")
                .and_then(serde_json::Value::as_f64),
            source
                .pointer("/energies/product")
                .and_then(serde_json::Value::as_f64),
            source
                .pointer("/energies/ts")
                .and_then(serde_json::Value::as_f64),
        ) {
            let forward = (ts - reactant) * reshiki_optimize::KCAL_PER_HARTREE;
            let reverse = (ts - product) * reshiki_optimize::KCAL_PER_HARTREE;
            let trace = retained_irc_trace_detail(source)
                .map_or_else(String::new, |detail| format!(" · {detail}"));
            // Loading the source has already checked and inherited its solvent.
            let solvent = command.solvent.map_or_else(String::new, |solvent| {
                format!(" · {}", ts_solvent::label(solvent))
            });
            writeln!(out,
                "Retained GFN2-xTB{solvent} · forward {forward:.2} kcal/mol · reverse {reverse:.2} kcal/mol · one imaginary mode in both checks · IRC connects reactant and product{trace}"
            ).map_err(CliError::Stdout)?;
        }
        Ok(())
    }

    impl Summary<'_> {
        fn worker_failure_reason(&self) -> Option<String> {
            match &self.worker_check {
                Err(reason) => Some(format!("worker check failed: {reason}")),
                Ok(analysis) => {
                    let worker = imaginary(&analysis.frequencies_cm1);
                    (worker != self.report.imaginary).then(|| {
                        format!(
                            "engine/worker imaginary frequency counts disagree: engine {}, worker {worker}",
                            self.report.imaginary
                        )
                    })
                }
            }
        }

        pub fn failure_reason(&self) -> Option<String> {
            self.worker_failure_reason()
                .or_else(|| {
                    self.report
                        .irc_error
                        .as_ref()
                        .map(|reason| format!("IRC failed: {reason}"))
                })
                .or_else(|| {
                    let reason = skipped_irc_reason(
                        self.report.saddle_converged,
                        self.report.saddle_reason,
                        self.report.imaginary,
                    )?;
                    let images = self.command.images;
                    let finer = crate::qcdata::finer_ts_images(images);
                    if (!self.report.saddle_converged
                        || self.report.saddle_reason != SaddleReason::Stationary)
                        && self.command.refine.is_none()
                        && self.report.neb_converged
                        && finer > images
                    {
                        return Some(format!("{reason} · try a finer band with --images {finer}"));
                    }
                    Some(reason)
                })
                .or_else(|| {
                    let reached = self
                        .report
                        .irc
                        .as_ref()
                        .map(|[plus, minus]| (plus.reached, minus.reached));
                    (!self.report.connects
                        || !matches!(
                            reached,
                            Some(
                                (Reached::Reactant, Reached::Product)
                                    | (Reached::Product, Reached::Reactant)
                            )
                        ))
                    .then(|| "IRC did not connect the reactant and product".into())
                })
                .or_else(|| self.scf.verification_warning())
        }

        pub fn write_table(&self, out: &mut dyn Write) -> Result<(), CliError> {
            let report = &self.report;
            let failure = self.failure_reason();
            let verified = failure.is_none();
            let irc = match &report.irc {
                Some(branches @ [plus, minus]) => {
                    let mut text = if report.connects {
                        "connects reactant and product".to_owned()
                    } else {
                        format!(
                            "+mode reaches {}, -mode reaches {}",
                            reached(plus.reached),
                            reached(minus.reached)
                        )
                    };
                    if let Some(detail) = irc_trace_detail(
                        branches
                            .each_ref()
                            .map(|branch| (branch.path.len(), branch.completed(), branch.reached)),
                    ) {
                        let _ = write!(text, " · {detail}");
                    }
                    text
                }
                None => match &report.irc_error {
                    Some(reason) => format!("failed: {reason}"),
                    None => skipped_irc_reason(
                        report.saddle_converged,
                        report.saddle_reason,
                        report.imaginary,
                    )
                    .map_or_else(|| "skipped".into(), |reason| format!("skipped ({reason})")),
                },
            };
            let worker_check = match &self.worker_check {
                Ok(analysis) => {
                    let mut text = format!(
                        "worker check: {} · {}",
                        imaginary(&analysis.frequencies_cm1),
                        lowest(&analysis.frequencies_cm1)
                    );
                    if let Some(reason) = self.worker_failure_reason() {
                        let _ = write!(text, " · {reason}");
                    }
                    text
                }
                Err(reason) => format!("worker check failed: {reason}"),
            };
            let neb = if report.neb_converged {
                "converged in"
            } else {
                "unconverged after"
            };
            let saddle = if report.saddle_converged {
                "in"
            } else {
                "unconverged after"
            };
            if let Some(source) = self.source_report {
                write_retained(source, self.command, out)?;
            }
            let barrier = if verified {
                format!(
                    "forward {:.2} kcal/mol · reverse {:.2} kcal/mol",
                    report.forward_barrier_kcal(),
                    report.reverse_barrier_kcal()
                )
            } else if let Some(stage) = self.scf.verification_stage()
                && failure == self.scf.verification_warning()
            {
                format!("unavailable · SCF retry settings used during {stage}")
            } else {
                format!(
                    "unavailable · {} candidate is unverified",
                    self.command.method_label()
                )
            };
            let path = if self.command.refine.is_some() {
                let center = if verified { "TS" } else { "candidate" };
                format!(
                    "R / {center} / P profile · saddle {saddle} {} steps",
                    self.steps
                )
            } else {
                format!(
                    "{} images · NEB {neb} {} iterations · saddle {saddle} {} steps",
                    report.path.len(),
                    self.iterations,
                    self.steps
                )
            };
            let (headline, energy_label) = if verified {
                ("Transition state", "TS")
            } else {
                ("Unverified candidate", "Candidate")
            };
            writeln!(
                out,
                "{headline} · {} · {} {}/{} · charge {} · uhf {}\n\
Reactant      {:.8} Eh\n\
Product       {:.8} Eh\n\
{energy_label:14}{:.8} Eh\n\
Barrier       {barrier}\n\
Imaginary     {} · {} ({worker_check})\n\
IRC           {irc}\n\
Path          {path}\n\
Work          {} gradients · {} Hessians · {:.1} s",
                match self.command.solvent {
                    Some(solvent) => format!(
                        "{} · {}",
                        self.command.method_label(),
                        ts_solvent::label(solvent)
                    ),
                    None => self.command.method_label().into(),
                },
                self.engine.name,
                self.engine.version,
                self.engine.rev,
                self.command.charge,
                self.uhf,
                report.reactant.energy,
                report.product.energy,
                report.ts.energy,
                report.imaginary,
                lowest(&report.frequencies_cm1),
                grouped(self.evaluations),
                grouped(report.hessians + 1),
                self.seconds,
            )
            .map_err(CliError::Stdout)
        }

        pub fn write_files(&self) -> Result<(), String> {
            if let Some(dir) = &self.command.out_dir {
                self.write_structures(dir)?;
            }
            if self.command.out_dir.is_some() || self.command.json.is_some() {
                write_report(self.command, self.json())?;
            }
            Ok(())
        }

        fn write_structures(&self, dir: &Path) -> Result<(), String> {
            let report = &self.report;
            let verified = self.failure_reason().is_none();
            let frame = Frame {
                numbers: self.numbers.to_vec(),
                positions_angstrom: report
                    .ts
                    .positions
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|row| row.map(|coordinate| coordinate * ANGSTROM_PER_BOHR))
                    .collect(),
                isotopes: Vec::new(),
                masses_amu: self.masses.to_vec(),
                charge: self.command.charge,
                multiplicity: self.uhf + 1,
                drawing_atoms: Vec::new(),
            };
            let hessian = self
                .worker_check
                .as_ref()
                .map_or(report.hessian.as_slice(), |analysis| {
                    analysis.hessian.as_slice()
                });
            let hessian = write_orca_hess(&frame, hessian).map_err(|error| error.to_string())?;
            let annotation = xyz_annotation(
                self.command,
                if verified {
                    "verified"
                } else {
                    "unverified-candidate"
                },
            );
            let single = |geometry: &Minimum, comment: String| {
                let mut text = String::new();
                xyz(
                    &mut text,
                    self.numbers,
                    &geometry.positions,
                    &comment,
                    &annotation,
                );
                text
            };
            let imaginary = report
                .frequencies_cm1
                .first()
                .filter(|&&f| f < -IMAGINARY_CM1)
                .map_or_else(|| "none".into(), |f| format!("{f:.1} cm-1"));
            let (filename, center, comment) = if verified {
                (
                    "ts.xyz",
                    "TS",
                    format!("TS E={:.8} Eh imaginary={imaginary}", report.ts.energy),
                )
            } else {
                (
                    "candidate.xyz",
                    "Unverified candidate",
                    energy_comment("Unverified candidate", report.ts.energy),
                )
            };
            let outputs = [
                (
                    "reactant.xyz",
                    single(
                        &report.reactant,
                        energy_comment("Reactant", report.reactant.energy),
                    ),
                ),
                (
                    "product.xyz",
                    single(
                        &report.product,
                        energy_comment("Product", report.product.energy),
                    ),
                ),
                (filename, single(&report.ts, comment)),
                (
                    "path.xyz",
                    path_xyz(
                        self.numbers,
                        &report.path,
                        &self.path_temperatures_k,
                        &annotation,
                    ),
                ),
            ];
            fs::create_dir_all(dir)
                .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
            for (name, text) in outputs {
                io::write_output(&dir.join(name), text.as_bytes(), false)?;
            }
            let hessian_file = if verified {
                "ts.hess"
            } else {
                "candidate.hess"
            };
            io::write_output(&dir.join(hessian_file), hessian.as_bytes(), false)?;
            if let Some(branches) = &report.irc {
                let irc_file = if verified {
                    "irc.xyz"
                } else {
                    "candidate-irc.xyz"
                };
                let text = irc_xyz(self.numbers, &report.ts, branches, center, &annotation);
                io::write_output(&dir.join(irc_file), text.as_bytes(), false)?;
            }
            // The path-orbitals sidecar is only meaningful for an electronic structure method.
            if self.command.target_method() != Method::Mlip
                && let Some(text) = self.irc_path(&frame)?
            {
                io::write_output(&dir.join("irc-path.json"), text.as_bytes(), false)?;
            }
            Ok(())
        }

        /// The IRC as the app keeps it for its Path tab, with the level and bond
        /// changes `path-orbitals` needs: the same path, settings and pairs.
        fn irc_path(&self, frame: &Frame) -> Result<Option<String>, String> {
            let report = &self.report;
            // A refinement's band is the source's GFN2-xTB band, as the app's g-xTB retry.
            let has_neb_band = self.command.refine.is_none()
                && report.path.first() == Some(&report.reactant)
                && report.path.last() == Some(&report.product);
            let Some(path) = crate::path_orbitals::irc::ordered_irc(report, frame, has_neb_band)?
            else {
                return Ok(None);
            };
            let (form, break_) = if self.command.form.is_empty() && self.command.break_.is_empty() {
                let bonds = |positions: &[f64]| {
                    reshiki_optimize::ts::bonds(self.numbers, positions)
                        .map(std::collections::BTreeSet::from_iter)
                        .map_err(|error| error.to_string())
                };
                let (reactant, product) = (
                    bonds(&report.reactant.positions)?,
                    bonds(&report.product.positions)?,
                );
                let one_based =
                    |pairs: std::collections::btree_set::Difference<'_, (usize, usize)>| {
                        pairs.map(|&(i, j)| (i + 1, j + 1)).collect()
                    };
                (
                    one_based(product.difference(&reactant)),
                    one_based(reactant.difference(&product)),
                )
            } else {
                (self.command.form.clone(), self.command.break_.clone())
            };
            let settings = reshiki_io::qcdata::XtbSettings {
                method: self.command.target_method().xtb_method(),
                conventions: reshiki_io::qcdata::XtbConventions::Axtb,
                solvent: self.command.solvent(),
                electronic_temperature_k: None,
                accuracy: None,
                max_iterations: None,
                scf_retries: Vec::new(),
                gfnff: None,
                mlip: None,
                threads: Some(1),
                convergence: None,
                fixed_atoms: Vec::new(),
            };
            let pairs = |pairs: Vec<(usize, usize)>| -> Vec<[usize; 2]> {
                pairs.into_iter().map(|(i, j)| [i, j]).collect()
            };
            let sidecar = crate::path_orbitals::irc::Sidecar::new(
                self.failure_reason().is_none(),
                settings,
                (pairs(form), pairs(break_)),
                path,
            );
            let mut text = serde_json::to_string(&sidecar).map_err(|error| error.to_string())?;
            text.push('\n');
            Ok(Some(text))
        }

        fn json(&self) -> serde_json::Value {
            let report = &self.report;
            let method = self.command.method_key();
            let failure = self.failure_reason();
            let stage = failure.as_ref().map(|_| {
                if self.worker_failure_reason().is_some() {
                    "frequencies"
                } else if !report.saddle_converged {
                    "saddle"
                } else if report.imaginary != 1 {
                    "frequencies"
                } else if failure == self.scf.verification_warning() {
                    self.scf.verification_stage().unwrap_or("irc")
                } else {
                    "irc"
                }
            });
            let [plus, minus] = report.irc_diagnostics();
            let [plus_energies, minus_energies] =
                report.irc.as_ref().map_or([None; 2], |branches| {
                    branches.each_ref().map(|b| Some(b.energies.as_slice()))
                });
            let branch = |trace: reshiki_optimize::ts::IrcTraceDiagnostics,
                          energies: Option<&[f64]>| {
                json!({
                    "method": method,
                    "energy_units": "hartree",
                    "reached": trace.reached.map(reached),
                    "completed": trace.reason == reshiki_optimize::ts::IrcReason::Converged,
                    "stop_reason": trace.reason.to_string(),
                    "steps": trace.steps,
                    "path_length_sqrt_amu_bohr": trace.path_length,
                    "gradient_calls": trace.gradient_calls,
                    "energies": energies,
                })
            };
            json!({
                "schema_version": 2,
                "status": if failure.is_some() { "failed" } else { "ok" },
                "stage": stage,
                "image_index": null,
                "endpoints_relaxed": self.endpoints_relaxed,
                "verified": failure.is_none(),
                "operation": if self.command.refine.is_some() { "refine" } else { "search" },
                "engine": self.engine,
                "settings": {
                    "method": method,
                    "conventions": if self.mlip.is_some() { "orb-fp32" } else { "axtb" },
                    "mlip": self.mlip,
                    "solvent": self.command.solvent(),
                    "charge": self.command.charge,
                    "uhf": self.uhf,
                    "scf": self.command.ts_scf(),
                    "images": self.command.images,
                    "workers": if self.command.refine.is_some() { 1 } else { self.command.workers },
                    "threads_per_worker": self.command.threads_per_worker(),
                    "optimize_endpoints": !self.command.keep_endpoints,
                    "remap_hydrogens": self.command.remap_hydrogens,
                    "form": self.command.form,
                    "break": self.command.break_,
                },
                "energies": {
                    "method": method,
                    "units": "hartree",
                    "reactant": report.reactant.energy,
                    "product": report.product.energy,
                    "ts": failure.is_none().then_some(report.ts.energy),
                    "candidate": failure.is_some().then_some(report.ts.energy),
                },
                "barriers": {
                    "method": method,
                    "units": "kcal/mol",
                    "verified": failure.is_none(),
                    "reason": failure.as_deref(),
                    "forward": failure.is_none().then(|| report.forward_barrier_kcal()),
                    "reverse": failure.is_none().then(|| report.reverse_barrier_kcal()),
                },
                "methods": {
                    "energies": method,
                    "barriers": method,
                    "endpoint_relaxation": method,
                    "saddle": method,
                    "frequencies": method,
                    "worker_frequencies": method,
                    "hessian": method,
                    "irc": method,
                    "path": method,
                    "reactive_start": method,
                    "work": method,
                },
                "structures": {
                    "numbers": self.numbers,
                    "position_units": "bohr",
                    "method": method,
                    "reactant": report.reactant.positions,
                    "product": report.product.positions,
                    "ts": failure.is_none().then_some(&report.ts.positions),
                    "candidate": failure.is_some().then_some(&report.ts.positions),
                },
                "source_result": self.source_report,
                "source_seed": (self.command.from.is_some() && self.source_report.is_none()).then(|| json!({
                    "directory": self.command.from.as_ref().map(|path| path.display().to_string()),
                    "geometry_only": true,
                    "method": null,
                    "verified": false,
                })),
                "frequencies_cm1": report.frequencies_cm1,
                "worker_frequencies_cm1": self.worker_check.as_ref().ok().map(|analysis| &analysis.frequencies_cm1),
                "worker_imaginary_count": self.worker_check.as_ref().ok().map(|analysis| imaginary(&analysis.frequencies_cm1)),
                "worker_check_error": self.worker_failure_reason(),
                "hessian_source": if self.worker_check.is_ok() { "worker" } else { "engine" },
                "imaginary_count": report.imaginary,
                "failure_reason": failure,
                "irc_error": report.irc_error.as_ref().map(ToString::to_string),
                "irc": (plus.is_some() || minus.is_some()).then(|| json!({
                    "method": method,
                    "plus": plus.map(|trace| branch(trace, plus_energies)),
                    "minus": minus.map(|trace| branch(trace, minus_energies)),
                })),
                "connects": report.connects,
                "scf_retried_evaluations": self.scf.by_stage,
                "path_energies_eh": report.path.iter().map(|image| image.energy).collect::<Vec<_>>(),
                "path_electronic_temperatures_k": self.path_temperatures_k,
                "neb": {"method": method, "performed": self.command.refine.is_none(), "converged": report.neb_converged, "iterations": self.iterations},
                "saddle": {
                    "method": method,
                    "converged": report.saddle_converged,
                    "steps": self.steps,
                    "reason": report.saddle_reason.to_string(),
                    "diagnostics": report.saddle_diagnostics,
                },
                "evaluations": self.evaluations,
                "hessians": report.hessians + 1,
                "seconds": self.seconds,
                "moving_hydrogens": self.moving_hydrogens,
                "reactive_start": self.reactive_start.as_ref().map(|fold| json!({
                    "pairs": fold.pairs.iter().map(|&(a, b)| [a + 1, b + 1]).collect::<Vec<_>>(),
                    "before_angstrom": fold.before_angstrom,
                    "after_angstrom": fold.after_angstrom,
                    "energy_change_kcal": fold.energy_change_kcal,
                })),
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn skipped_irc_distinguishes_stationarity_from_imaginary_count() {
            assert_eq!(
                skipped_irc_reason(true, SaddleReason::EnergyCeiling, 1).as_deref(),
                Some("saddle refinement did not converge (energy ceiling exhausted)")
            );
            for count in [0, 2] {
                assert_eq!(
                    skipped_irc_reason(true, SaddleReason::Stationary, count).unwrap(),
                    format!("expected one imaginary frequency below -50 cm-1, found {count}")
                );
            }
            assert_eq!(skipped_irc_reason(true, SaddleReason::Stationary, 1), None);
            // A retained earlier candidate keeps the reason but is not converged.
            assert!(
                skipped_irc_reason(false, SaddleReason::Stationary, 1)
                    .is_some_and(|reason| reason.contains("did not converge"))
            );
        }
    }
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
pub(super) use report::{PartialRun, Summary, check_destinations, write_retained};

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_optimize::ts::IrcReason;

    fn point(energy: f64, z: f64) -> Minimum {
        Minimum {
            energy,
            positions: vec![0., 0., z, 0., 0., z + 2.],
        }
    }

    #[test]
    fn xyz_writers_preserve_atom_order_units_and_trajectory_order() {
        let numbers = [6, 1];
        let reactant = point(-3., 0.);
        let product = point(-2., 4.);
        let ts = point(-1., 2.);
        let plus = IrcBranch {
            energies: vec![-1., -1.5, -3.],
            path: vec![point(-1.5, 1.)],
            end: reactant.clone(),
            reached: Reached::Reactant,
            reason: IrcReason::Converged,
            path_length: 0.15,
            gradient_calls: 5,
        };
        let minus = IrcBranch {
            energies: vec![-1., -1.25, -2.],
            path: vec![point(-1.25, 3.)],
            end: product.clone(),
            reached: Reached::Product,
            reason: IrcReason::Converged,
            path_length: 0.15,
            gradient_calls: 5,
        };
        let path = path_xyz(
            &numbers,
            &[reactant, ts.clone(), product],
            &[Some(300.), Some(1000.), None],
            "",
        );
        assert_eq!(
            path.lines().skip(1).step_by(4).collect::<Vec<_>>(),
            [
                "image 1 E=-3.00000000 Eh etemp=300K",
                "image 2 E=-1.00000000 Eh etemp=1000K",
                "image 3 E=-2.00000000 Eh",
            ]
        );
        let read = crate::cli::calc::xyz(path.as_bytes()).unwrap();
        assert_eq!(read.numbers, numbers);
        assert_eq!(read.positions, [[0., 0., 0.], [0., 0., 1.0583544211]]);
        let branches = [plus, minus];
        let irc = irc_xyz(&numbers, &ts, &branches, "TS", "");
        assert_eq!(
            irc.lines().skip(1).step_by(4).collect::<Vec<_>>(),
            [
                "+mode E=-3.00000000 Eh",
                "+mode E=-1.50000000 Eh",
                "TS E=-1.00000000 Eh",
                "-mode E=-1.25000000 Eh",
                "-mode E=-2.00000000 Eh",
            ]
        );
        let [plus, minus] = branches;
        let unlabelled = [
            IrcBranch {
                reached: Reached::Other,
                ..plus
            },
            IrcBranch {
                reached: Reached::Other,
                ..minus
            },
        ];
        let irc = irc_xyz(&numbers, &ts, &unlabelled, "Unverified candidate", "");
        assert_eq!(irc.lines().nth(1), Some("-mode E=-2.00000000 Eh"));
        assert_eq!(irc.lines().count(), 20);
        assert!(irc.contains("Unverified candidate E=-1.00000000 Eh"));
    }

    #[test]
    fn maximum_irc_xyz_reopens_as_a_complete_multiframe_trajectory() {
        let numbers = [6, 1];
        let ts = point(-1., 0.);
        for (plus_steps, minus_steps, include_ends) in
            [(498, 498, true), (499, 498, true), (499, 499, false)]
        {
            let branch = |steps, direction, reached| IrcBranch {
                energies: Vec::new(),
                path: (1..=steps)
                    .map(|i| point(-1. - i as f64 * 0.001, direction * i as f64 * 0.01))
                    .collect(),
                reason: IrcReason::StepBudget,
                path_length: steps as f64 * 0.01,
                gradient_calls: steps * 4 + 1,
                end: point(-3., direction * 6.),
                reached,
            };
            let branches = [
                branch(plus_steps, -1., Reached::Reactant),
                branch(minus_steps, 1., Reached::Product),
            ];
            let text = irc_xyz(&numbers, &ts, &branches, "TS", "");
            let file = reshiki_io::qcread::read("irc.xyz", text.as_bytes()).unwrap();
            // The neutral/lowest-spin assumption is existing XYZ metadata
            // behavior. In particular, no frames were dropped by the reader.
            assert_eq!(
                file.warnings,
                [
                    "Charge and spin are not recorded in XYZ; assumed neutral and the lowest spin state"
                ]
            );
            let [job] = file.jobs.as_slice() else {
                panic!("expected one XYZ trajectory");
            };
            let [plus, minus] = &branches;
            let expected: Vec<_> = include_ends
                .then_some(&plus.end)
                .into_iter()
                .chain(plus.path.iter().rev())
                .chain([&ts])
                .chain(&minus.path)
                .chain(include_ends.then_some(&minus.end))
                .collect();
            assert_eq!(job.steps.len(), expected.len());
            assert!(job.steps.len() > 1);
            assert!(job.steps.len() <= reshiki_io::qcdata::MAX_FRAMES);
            for (step, point) in job.steps.iter().zip(expected) {
                assert_eq!(step.frame.numbers, numbers);
                assert_eq!(step.frame.charge, 0);
                assert_eq!(step.frame.multiplicity, 2);
                assert!(
                    step.frame
                        .positions_angstrom
                        .iter()
                        .flatten()
                        .zip(&point.positions)
                        .all(|(read, &bohr)| (read - bohr * ANGSTROM_PER_BOHR).abs() < 1e-9)
                );
            }
        }
    }
}
