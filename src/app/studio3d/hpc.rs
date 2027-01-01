//! Project Mode Batch Queue & Remote HPC Job Runner (Slurm / PBS / SGE / SSH).

use super::Studio;
use super::compute::ComputeConfig;
use super::input::{GeneratedFile, InputConfig, InputFormat, generate_files};
use super::structure::Structure;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HpcScheduler {
    #[default]
    Slurm,
    Pbs,
    Sge,
    LocalBash,
}

impl HpcScheduler {
    pub(super) const ALL: [Self; 4] = [Self::Slurm, Self::Pbs, Self::Sge, Self::LocalBash];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Slurm => "Slurm",
            Self::Pbs => "PBS",
            Self::Sge => "SGE",
            Self::LocalBash => "Local",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct HpcConfig {
    pub scheduler: HpcScheduler,
    pub ssh_host: String,
    pub remote_dir: String,
    pub partition: String,
    pub walltime: String,
}

impl Default for HpcConfig {
    fn default() -> Self {
        Self {
            scheduler: HpcScheduler::Slurm,
            ssh_host: String::new(),
            remote_dir: "~/reshiki_jobs".into(),
            partition: "compute".into(),
            walltime: "24:00:00".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct HpcJobTarget {
    pub dir: Option<String>,
    pub primary_file: String,
}

#[derive(Debug, Clone)]
pub(super) struct BatchEntry {
    pub name: String,
    pub structure: Structure,
    pub energy_ev: Option<f64>,
    pub rel_kcal: Option<f64>,
    // An empty override means Auto for this particular structure.
    pub charge: String,
    pub multiplicity: String,
}

impl BatchEntry {
    fn files(
        &self,
        index: usize,
        input: &InputConfig,
        compute: &ComputeConfig,
    ) -> Result<Vec<GeneratedFile>, String> {
        // Method, basis and resources are shared across the project.
        let job = InputConfig {
            charge: self.charge.clone(),
            multiplicity: self.multiplicity.clone(),
            ..input.clone()
        };
        generate_files(&self.structure, &job, compute)
            .map_err(|error| format!("Job {} ({}): {error}", index + 1, self.name))
    }
}

fn primary_input(files: &[GeneratedFile]) -> Result<String, String> {
    files
        .first()
        .map(|file| file.name.clone())
        .ok_or_else(|| "No calculation input to submit.".into())
}

impl Studio {
    /// A batch holds separate structures even when Input shows a path.
    fn script_uses_path(&self) -> bool {
        self.batch_queue.is_empty() && self.input_endpoints().is_some()
    }

    pub(super) fn script_target(&self) -> &'static str {
        let queued = !self.batch_queue.is_empty();
        match self.input.format {
            InputFormat::QuantumEspresso if queued => "Batch queue · QE · pw.x",
            InputFormat::QuantumEspresso if self.script_uses_path() => "NEB path · QE · neb.x -inp",
            InputFormat::QuantumEspresso => "Single structure · QE · pw.x",
            InputFormat::Vasp if queued => "Batch queue · VASP",
            InputFormat::Vasp if self.script_uses_path() => "NEB path · VASP",
            InputFormat::Vasp => "Single structure · VASP",
            _ if queued => "Batch queue",
            _ if self.script_uses_path() => "TS / NEB",
            _ => "Single structure",
        }
    }

    pub(super) fn submission_script(&self) -> Result<String, String> {
        let mut jobs = Vec::with_capacity(self.batch_queue.len().max(1));
        if self.batch_queue.is_empty() {
            let files = self.generated_input_files()?;
            jobs.push(HpcJobTarget {
                dir: None,
                primary_file: primary_input(&files)?,
            });
        } else {
            for (i, entry) in self.batch_queue.iter().enumerate() {
                let files = entry.files(i, &self.input, &self.compute)?;
                jobs.push(HpcJobTarget {
                    dir: Some(safe_dir_name(i, &entry.name)),
                    primary_file: primary_input(&files)?,
                });
            }
        }
        Ok(generate_hpc_script(
            &self.hpc,
            &self.input,
            "reshiki_job",
            &jobs,
            self.script_uses_path(),
        ))
    }
}

fn solver_command(format: InputFormat, filename_expr: &str, neb: bool) -> String {
    match format {
        InputFormat::Gaussian => format!("g16 < \"{filename_expr}\" > \"${{base}}.log\""),
        InputFormat::Orca => format!("orca \"{filename_expr}\" > \"${{base}}.out\""),
        InputFormat::Gamess => format!("rungms \"{filename_expr}\" 00 $NCPUS > \"${{base}}.log\""),
        InputFormat::Vasp => "mpirun -np $NCPUS vasp_std > vasp.out".into(),
        // neb.x requires a filename. Unlike pw.x it does not read stdin.
        InputFormat::QuantumEspresso if neb => {
            format!("mpirun -np $NCPUS neb.x -inp \"{filename_expr}\" > \"${{base}}.out\"")
        }
        InputFormat::QuantumEspresso => {
            format!("mpirun -np $NCPUS pw.x < \"{filename_expr}\" > \"${{base}}.out\"")
        }
        InputFormat::Xyz | InputFormat::AseMlip | InputFormat::ExtXyz => {
            format!("echo \"Prepared {filename_expr}\"")
        }
    }
}

pub(super) fn safe_dir_name(index: usize, name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let trimmed = clean.trim_matches('_');
    let stem = if trimmed.is_empty() { "job" } else { trimmed };
    let short: String = stem.chars().take(32).collect();
    format!("{:02}_{short}", index + 1)
}

/// Shell-quotes a single argument with single quotes, escaping embedded single quotes.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Shell-quotes a remote path while preserving leading `~/` home expansion.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) fn quote_remote_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "~" {
        return "~".into();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        format!("~/{}", shell_single_quote(rest))
    } else {
        shell_single_quote(trimmed)
    }
}

/// Generates a scheduler submission script (`submit.sh`) for either a single job or a batch array.
/// Resource limits (`cpus`, `mem_gb`) are derived directly from `InputConfig` so scheduler
/// requests always match the solver's `%nprocshared` / `%mem` / `%pal nprocs` headers.
pub(super) fn generate_hpc_script(
    hpc: &HpcConfig,
    input: &InputConfig,
    job_name: &str,
    jobs: &[HpcJobTarget],
    neb: bool,
) -> String {
    let cpus = input.cores.max(1);
    let mem = input.memory_gb.max(1);
    let part = if hpc.partition.trim().is_empty() {
        "compute"
    } else {
        hpc.partition.trim()
    };
    let wall = if hpc.walltime.trim().is_empty() {
        "24:00:00"
    } else {
        hpc.walltime.trim()
    };
    let is_batch = jobs.len() > 1;
    let count = jobs.len().max(1);

    let mut script = String::from("#!/usr/bin/env bash\n");
    match hpc.scheduler {
        HpcScheduler::Slurm => {
            script.push_str(&format!("#SBATCH --job-name={job_name}\n"));
            script.push_str(&format!("#SBATCH --partition={part}\n"));
            script.push_str(&format!("#SBATCH --cpus-per-task={cpus}\n"));
            script.push_str(&format!("#SBATCH --mem={mem}G\n"));
            script.push_str(&format!("#SBATCH --time={wall}\n"));
            if is_batch {
                script.push_str(&format!("#SBATCH --array=1-{count}\n"));
            }
            script.push_str("\nset -euo pipefail\nexport NCPUS=${SLURM_CPUS_PER_TASK:-");
            script.push_str(&format!("{cpus}}}\n"));
        }
        HpcScheduler::Pbs => {
            script.push_str(&format!("#PBS -N {job_name}\n"));
            script.push_str(&format!("#PBS -q {part}\n"));
            script.push_str(&format!("#PBS -l select=1:ncpus={cpus}:mem={mem}gb\n"));
            script.push_str(&format!("#PBS -l walltime={wall}\n"));
            if is_batch {
                script.push_str(&format!("#PBS -J 1-{count}\n"));
            }
            script.push_str("\nset -euo pipefail\ncd \"$PBS_O_WORKDIR\"\n");
            script.push_str(&format!("export NCPUS={cpus}\n"));
        }
        HpcScheduler::Sge => {
            script.push_str(&format!("#$ -N {job_name}\n"));
            script.push_str(&format!("#$ -q {part}\n"));
            script.push_str(&format!("#$ -pe smp {cpus}\n"));
            script.push_str(&format!("#$ -l h_rt={wall}\n"));
            script.push_str("#$ -cwd\n");
            if is_batch {
                script.push_str(&format!("#$ -t 1-{count}\n"));
            }
            script.push_str("\nset -euo pipefail\n");
            script.push_str(&format!("export NCPUS=${{NSLOTS:-{cpus}}}\n"));
        }
        HpcScheduler::LocalBash => {
            script.push_str("\nset -euo pipefail\n");
            script.push_str(&format!("export NCPUS={cpus}\n"));
        }
    }

    if is_batch {
        let run_cmd = solver_command(input.format, "$file", false);
        script.push_str("\nDIRS=(\n");
        for job in jobs {
            let d = job.dir.as_deref().unwrap_or(".");
            script.push_str(&format!("  \"{d}\"\n"));
        }
        script.push_str(")\nFILES=(\n");
        for job in jobs {
            script.push_str(&format!("  \"{}\"\n", job.primary_file));
        }
        script.push_str(")\n");
        match hpc.scheduler {
            HpcScheduler::Slurm => {
                script.push_str("IDX=$((SLURM_ARRAY_TASK_ID - 1))\n");
                script.push_str("cd \"${DIRS[$IDX]}\"\n");
                script.push_str("file=\"${FILES[$IDX]}\"\n");
                script.push_str(&format!(
                    "base=$(basename \"$file\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
                ));
            }
            HpcScheduler::Pbs => {
                script.push_str("IDX=$((PBS_ARRAY_INDEX - 1))\n");
                script.push_str("cd \"${DIRS[$IDX]}\"\n");
                script.push_str("file=\"${FILES[$IDX]}\"\n");
                script.push_str(&format!(
                    "base=$(basename \"$file\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
                ));
            }
            HpcScheduler::Sge => {
                script.push_str("IDX=$((SGE_TASK_ID - 1))\n");
                script.push_str("cd \"${DIRS[$IDX]}\"\n");
                script.push_str("file=\"${FILES[$IDX]}\"\n");
                script.push_str(&format!(
                    "base=$(basename \"$file\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
                ));
            }
            HpcScheduler::LocalBash => {
                script.push_str(
                    "for i in \"${!DIRS[@]}\"; do\n  d=\"${DIRS[$i]}\"\n  file=\"${FILES[$i]}\"\n  echo \"=== Running $d ($file) ===\"\n  (cd \"$d\"\n",
                );
                script.push_str(&format!(
                    "    base=$(basename \"$file\" | sed 's/\\.[^.]*$//')\n    {run_cmd}\n  )\ndone\n"
                ));
            }
        }
    } else {
        let primary_file = jobs.first().map_or("job.inp", |j| j.primary_file.as_str());
        let run_cmd = solver_command(input.format, primary_file, neb);
        script.push('\n');
        if let Some(dir) = jobs.first().and_then(|j| j.dir.as_deref()) {
            script.push_str(&format!("cd \"{dir}\"\n"));
        }
        script.push_str(&format!(
            "base=$(basename \"{primary_file}\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
        ));
    }

    script
}

/// Exports a full Project Mode batch directory containing per-structure subdirectories
/// and a scheduler submission script (`submit_batch.sh`).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn export_batch_project(
    dir: &Path,
    entries: &[BatchEntry],
    input: &InputConfig,
    compute: &ComputeConfig,
    hpc: &HpcConfig,
) -> Result<usize, String> {
    if entries.is_empty() {
        return Err("Batch queue is empty — add structures before exporting.".into());
    }
    use super::persistence::{check_input_destination, publish_input_files};

    // A folder picker never asks permission to replace individual jobs.
    // Validate the complete project before creating even the first job.
    let script_name = "submit_batch.sh";
    check_input_destination(dir, script_name)?;
    let mut targets = Vec::with_capacity(entries.len());
    let mut jobs = Vec::with_capacity(entries.len());
    for (idx, entry) in entries.iter().enumerate() {
        let sub = safe_dir_name(idx, &entry.name);
        check_input_destination(dir, &sub)?;
        let files = entry.files(idx, input, compute)?;
        let primary_file = primary_input(&files)?;
        jobs.push((dir.join(&sub), files));
        targets.push(HpcJobTarget {
            dir: Some(sub),
            primary_file,
        });
    }

    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create project folder: {e}"))?;
    for (path, files) in jobs {
        std::fs::create_dir(&path)
            .map_err(|e| format!("Could not create {}: {e}", path.display()))?;
        publish_input_files(&path, &files)?;
    }
    let script = generate_hpc_script(hpc, input, "reshiki_batch", &targets, false);
    publish_input_files(dir, &[GeneratedFile::new(script_name, script)])?;
    Ok(entries.len())
}

/// Submits a generated directory to a remote cluster over SSH (`scp -r` + `sbatch`/`qsub`).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ssh_submit_directory(
    local_dir: &Path,
    hpc: &HpcConfig,
    script_name: &str,
) -> Result<String, String> {
    let host = hpc.ssh_host.trim();
    if host.is_empty() {
        return Err("Enter an SSH host (e.g. user@cluster.edu) first.".into());
    }
    let remote_base = if hpc.remote_dir.trim().is_empty() {
        "~/reshiki_jobs"
    } else {
        hpc.remote_dir.trim()
    };
    let folder_name = local_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("reshiki_job");
    let remote_target = format!("{}/{}", remote_base.trim_end_matches('/'), folder_name);
    let quoted_base = quote_remote_path(remote_base);
    let quoted_target = quote_remote_path(&remote_target);
    let quoted_script = shell_single_quote(script_name);

    let mkdir = std::process::Command::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", host])
        .arg(format!("mkdir -p {quoted_base}"))
        .output()
        .map_err(|e| format!("Failed to launch ssh: {e}"))?;
    if !mkdir.status.success() {
        let stderr = String::from_utf8_lossy(&mkdir.stderr);
        return Err(format!("SSH mkdir failed: {}", stderr.trim()));
    }

    let scp_dest = if remote_base.chars().any(char::is_whitespace) {
        format!("{host}:{quoted_base}/")
    } else {
        format!("{host}:{remote_base}/")
    };
    let scp = std::process::Command::new("scp")
        .args(["-r", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
        .arg(local_dir)
        .arg(&scp_dest)
        .output()
        .map_err(|e| format!("Failed to launch scp: {e}"))?;
    if !scp.status.success() {
        let stderr = String::from_utf8_lossy(&scp.stderr);
        return Err(format!("SCP upload failed: {}", stderr.trim()));
    }

    let submit_cmd = match hpc.scheduler {
        HpcScheduler::Slurm => format!("cd {quoted_target} && sbatch {quoted_script}"),
        HpcScheduler::Pbs | HpcScheduler::Sge => {
            format!("cd {quoted_target} && qsub {quoted_script}")
        }
        HpcScheduler::LocalBash => format!("cd {quoted_target} && bash {quoted_script}"),
    };
    let out = std::process::Command::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", host])
        .arg(&submit_cmd)
        .output()
        .map_err(|e| format!("Failed to launch ssh submit: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if out.status.success() {
        Ok(if stdout.is_empty() {
            format!("Submitted to {host}:{remote_target}")
        } else {
            stdout
        })
    } else {
        Err(format!("Remote submit failed: {stderr}"))
    }
}

/// Polls remote HPC queue status via SSH (`squeue -u $USER` or `qstat -u $USER`).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ssh_poll_queue(hpc: &HpcConfig) -> Result<String, String> {
    let host = hpc.ssh_host.trim();
    if host.is_empty() {
        return Err("Enter an SSH host (e.g. user@cluster.edu) first.".into());
    }
    let cmd = match hpc.scheduler {
        HpcScheduler::Slurm => "squeue -u $USER --format=\"%.10i %.14j %.8T %.10M %R\"",
        HpcScheduler::Pbs | HpcScheduler::Sge => "qstat -u $USER",
        HpcScheduler::LocalBash => "ps -u $USER -o pid,etime,comm | head -n 15",
    };
    let out = std::process::Command::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", host, cmd])
        .output()
        .map_err(|e| format!("Failed to launch ssh: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if out.status.success() {
        Ok(if stdout.is_empty() {
            "No active jobs in queue.".into()
        } else {
            stdout
        })
    } else {
        Err(format!("SSH poll failed: {stderr}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::structure::Preset;

    use super::super::{Action, InputField, handle_studio_local_action as act};
    use std::fs;

    fn queued_ethanol() -> Studio {
        let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        act(&mut s, Action::BatchAddCurrent);
        s
    }

    #[test]
    fn batch_keeps_distinct_electronic_states_for_the_same_geometry() {
        let mut s = queued_ethanol();
        s.selection = vec![1];
        let geometry = s.geometry_state_id;
        act(&mut s, Action::InputField(InputField::Charge, "1".into()));
        act(
            &mut s,
            Action::InputField(InputField::Multiplicity, "2".into()),
        );
        act(&mut s, Action::BatchAddCurrent);
        let dir = tempfile::tempdir().unwrap();
        export_batch_project(dir.path(), &s.batch_queue, &s.input, &s.compute, &s.hpc).unwrap();
        for (job, expected) in [("01_Ethanol", "0 1"), ("02_Ethanol", "1 2")] {
            let contents = fs::read_to_string(dir.path().join(job).join("ethanol.gjf")).unwrap();
            assert!(
                contents.lines().any(|line| line.trim() == expected),
                "{job}: {contents}"
            );
        }
        act(&mut s, Action::BatchLoadEntry(0));
        assert!(s.input.charge.is_empty() && s.input.multiplicity.is_empty());
        assert!(
            !s.is_dirty(),
            "the saved input and geometry are current again"
        );
        act(&mut s, Action::Undo);
        assert_eq!(s.input.electronic_state(&s.structure), Ok((1, 2)));
        assert!(s.is_dirty());
        act(&mut s, Action::Redo);
        assert!(!s.is_dirty());
        act(&mut s, Action::BatchLoadEntry(1));
        assert_eq!(s.input.electronic_state(&s.structure), Ok((1, 2)));
        act(
            &mut s,
            Action::InputField(InputField::Basis, "6-31G".into()),
        );
        act(&mut s, Action::Undo);
        assert_eq!(s.input.basis, "6-31G");
        assert_eq!(s.input.electronic_state(&s.structure), Ok((0, 1)));
        assert_eq!(s.geometry_state_id, geometry);
        assert_eq!(s.selection, [1]);
    }

    #[test]
    fn loading_another_molecule_restores_its_queued_spin_and_keeps_shared_resources() {
        let mut s = queued_ethanol();
        s.input.charge = "1".into();
        s.input.multiplicity = "2".into();
        act(&mut s, Action::BatchAddCurrent);
        act(&mut s, Action::LoadPreset(Preset::Caffeine));
        s.input.cores = 4;
        act(&mut s, Action::BatchAddCurrent);
        act(&mut s, Action::BatchLoadEntry(1));
        assert_eq!(s.structure.name, "Ethanol");
        assert_eq!(s.input.electronic_state(&s.structure), Ok((1, 2)));
        assert_eq!(s.input.cores, 4);
        act(&mut s, Action::Undo);
        assert_eq!(s.structure.name, "Caffeine");
        assert!(s.input.charge.is_empty() && s.input.multiplicity.is_empty());
        // A partially typed value in the active tab does not belong to any queued job.
        s.input.charge = "-".into();
        assert!(s.submission_script().is_ok());
        let staging = tempfile::tempdir().unwrap();
        let project = staging.path().join("batch");
        export_batch_project(&project, &s.batch_queue, &s.input, &s.compute, &s.hpc).unwrap();
        let ion = fs::read_to_string(project.join("02_Ethanol/ethanol.gjf")).unwrap();
        let neutral = fs::read_to_string(project.join("03_Caffeine/caffeine.gjf")).unwrap();
        assert!(ion.contains("%nprocshared=4") && ion.contains("\n1 2\n"));
        assert!(neutral.contains("%nprocshared=4") && neutral.contains("\n0 1\n"));
    }

    #[test]
    fn batch_export_preserves_edited_inputs_and_the_launch_script_on_retry() {
        let s = queued_ethanol();
        let dir = tempfile::tempdir().unwrap();
        let export =
            || export_batch_project(dir.path(), &s.batch_queue, &s.input, &s.compute, &s.hpc);
        export().unwrap();
        let input = dir.path().join("01_Ethanol/ethanol.gjf");
        let script = dir.path().join("submit_batch.sh");
        fs::write(&input, "hand-edited input").unwrap();
        fs::write(&script, "custom launch script").unwrap();
        let retry = export();
        assert_eq!(fs::read_to_string(input).unwrap(), "hand-edited input");
        assert_eq!(fs::read_to_string(script).unwrap(), "custom launch script");
        assert!(retry.unwrap_err().contains("Choose another folder"));
    }

    #[test]
    fn batch_export_checks_later_job_folders_and_script_before_writing() {
        let mut s = queued_ethanol();
        act(&mut s, Action::BatchAddCurrent);
        for name in ["02_Ethanol", "submit_batch.sh"] {
            let dir = tempfile::tempdir().unwrap();
            let existing = dir.path().join(name);
            if name == "submit_batch.sh" {
                fs::write(&existing, "keep").unwrap();
            } else {
                fs::create_dir(&existing).unwrap();
            }
            let result =
                export_batch_project(dir.path(), &s.batch_queue, &s.input, &s.compute, &s.hpc);
            assert!(!dir.path().join("01_Ethanol").exists(), "{name}");
            assert!(result.unwrap_err().contains(name));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn batch_export_names_an_invalid_later_job_without_writing_the_first() {
        let mut s = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
        s.input.format = InputFormat::QuantumEspresso;
        act(&mut s, Action::BatchAddCurrent);
        s.structure.name = "Magnetic sample".into();
        s.structure.atoms[0].magmom = 1.;
        act(&mut s, Action::BatchAddCurrent);
        let dir = tempfile::tempdir().unwrap();
        let err = export_batch_project(dir.path(), &s.batch_queue, &s.input, &s.compute, &s.hpc)
            .unwrap_err();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(
            err.contains("Job 2 (Magnetic sample)") && err.contains("magnetic moments"),
            "{err}"
        );
        assert_eq!(s.submission_script().unwrap_err(), err);
    }

    #[test]
    fn export_errors_and_cancellation_stay_with_the_tab_that_started_the_export() {
        use crate::app::{App, Message};
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let source = app.tab.id;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let other = app.tab.id;
        let original = app.tab.studio3d.as_ref().unwrap().status.clone();
        for result in [Err("Job 2 (Ethanol): invalid charge".into()), Ok(None)] {
            let reply = Message::Studio3d(Action::ExportFinished(source, result));
            let _ = app.update(Message::Tab(source, Box::new(reply)));
            assert_eq!(app.tab.id, other);
            assert_eq!(app.tab.studio3d.as_ref().unwrap().status, original);
            assert_eq!(
                app.studio3d_for_tab_mut(source).unwrap().status,
                "Export failed: Job 2 (Ethanol): invalid charge"
            );
        }
    }

    #[test]
    fn scripts_use_the_calculation_shown_in_input_or_the_active_batch() {
        let mut s = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
        let mut product = s.structure.clone();
        product.atoms[1].xyz[0] += 0.2;
        s.neb_reactant = Some(s.structure.clone());
        s.neb_product = Some(product);
        s.input.format = InputFormat::QuantumEspresso;
        s.neb_images_input = "7".into();
        for scheduler in HpcScheduler::ALL {
            s.hpc.scheduler = scheduler;
            s.batch_queue.clear();
            s.neb_input_mode = true;
            let name = s.generated_input_files().unwrap()[0].name.clone();
            let path = s.submission_script().unwrap();
            assert!(s.script_target().contains("neb.x"));
            assert!(path.contains(&format!(r#"neb.x -inp "{name}""#)));
            assert!(!path.contains("pw.x"));
            s.neb_input_mode = false;
            let single = s.submission_script().unwrap();
            assert!(
                s.script_target().contains("Single structure")
                    && s.script_target().contains("pw.x")
            );
            assert!(single.contains("pw.x < ") && single.contains(".pw.in"));
            assert!(!single.contains("neb.x"));
            s.neb_input_mode = true;
            for name in ["first", "second"] {
                s.structure.name = name.into();
                act(&mut s, Action::BatchAddCurrent);
                let batch = s.submission_script().unwrap();
                assert!(
                    s.script_target().contains("Batch queue") && s.script_target().contains("pw.x")
                );
                assert!(batch.contains("pw.x < ") && batch.contains(".pw.in"));
                assert!(!batch.contains("neb.x"));
            }
        }
    }

    #[test]
    fn a_blocked_export_cannot_copy_an_unrelated_default_command() {
        let mut s = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
        s.structure.atoms[0].magmom = 1.;
        s.input.format = InputFormat::QuantumEspresso;
        assert!(
            s.submission_script()
                .unwrap_err()
                .contains("magnetic moments")
        );
        s.structure.name = "magnetic job".into();
        act(&mut s, Action::BatchAddCurrent);
        let err = s.submission_script().unwrap_err();
        assert!(err.contains("magnetic moments") && err.contains("magnetic job"));
    }

    #[test]
    fn hpc_script_and_batch_project_export_all_schedulers() {
        let mut hpc = HpcConfig::default();
        let input = InputConfig {
            cores: 12,
            memory_gb: 32,
            ..InputConfig::default()
        };
        let targets = vec![
            HpcJobTarget {
                dir: Some("01_ethanol".into()),
                primary_file: "ethanol.gjf".into(),
            },
            HpcJobTarget {
                dir: Some("02_caffeine".into()),
                primary_file: "caffeine.gjf".into(),
            },
        ];

        for sched in HpcScheduler::ALL {
            hpc.scheduler = sched;
            let script = generate_hpc_script(&hpc, &input, "testjob", &targets, false);
            assert!(script.starts_with("#!/usr/bin/env bash"));
            assert!(script.contains("ethanol.gjf"));
            assert!(script.contains("caffeine.gjf"));
            match sched {
                HpcScheduler::Slurm => {
                    assert!(script.contains("#SBATCH --array=1-2"));
                    assert!(script.contains("#SBATCH --cpus-per-task=12"));
                    assert!(script.contains("#SBATCH --mem=32G"));
                }
                HpcScheduler::Pbs => {
                    assert!(script.contains("#PBS -J 1-2"));
                    assert!(script.contains("ncpus=12:mem=32gb"));
                }
                HpcScheduler::Sge => assert!(script.contains("#$ -t 1-2")),
                HpcScheduler::LocalBash => assert!(script.contains("for i in \"${!DIRS[@]}\"")),
            }
        }

        // Single-entry batch export must cd into the sole job subfolder.
        let single_dir = tempfile::tempdir().expect("single tempdir");
        let mut s = queued_ethanol();
        hpc.scheduler = HpcScheduler::Slurm;
        export_batch_project(
            single_dir.path(),
            &s.batch_queue,
            &input,
            &ComputeConfig::default(),
            &hpc,
        )
        .expect("export single batch");
        let single_script =
            std::fs::read_to_string(single_dir.path().join("submit_batch.sh")).expect("read sh");
        assert!(
            single_script.contains("cd \"01_Ethanol\""),
            "{single_script}"
        );

        // Multi-entry export keeps per-job filenames in FILES=(...).
        act(&mut s, Action::LoadPreset(Preset::Caffeine));
        act(&mut s, Action::BatchAddCurrent);
        let dir = tempfile::tempdir().expect("tempdir");
        let written = export_batch_project(
            dir.path(),
            &s.batch_queue,
            &input,
            &ComputeConfig::default(),
            &hpc,
        )
        .expect("export batch project");
        assert_eq!(written, 2);
        let batch_script =
            std::fs::read_to_string(dir.path().join("submit_batch.sh")).expect("read batch sh");
        assert!(batch_script.contains("FILES=("), "{batch_script}");
        assert!(batch_script.contains("ethanol.gjf"), "{batch_script}");
        assert!(batch_script.contains("caffeine.gjf"), "{batch_script}");
        assert!(dir.path().join("01_Ethanol").exists());
        assert!(dir.path().join("02_Caffeine").exists());

        // Remote path quoting supports ~/ expansion and spaces safely.
        assert_eq!(quote_remote_path("~/reshiki_jobs"), "~/'reshiki_jobs'");
        assert_eq!(
            quote_remote_path("/home/user/my jobs"),
            "'/home/user/my jobs'"
        );
        assert_eq!(
            quote_remote_path("~/my jobs/run'1"),
            "~/'my jobs/run'\\''1'"
        );
    }
}
