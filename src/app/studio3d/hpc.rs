//! Project Mode Batch Queue & Remote HPC Job Runner (Slurm / PBS / SGE / SSH).

use super::compute::ComputeConfig;
use super::input::{InputConfig, InputFormat, generate_files};
use super::structure::Structure;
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
    pub cpus: u32,
    pub mem_gb: u32,
    pub last_output: String,
}

impl Default for HpcConfig {
    fn default() -> Self {
        Self {
            scheduler: HpcScheduler::Slurm,
            ssh_host: String::new(),
            remote_dir: "~/reshiki_jobs".into(),
            partition: "compute".into(),
            walltime: "24:00:00".into(),
            cpus: 8,
            mem_gb: 16,
            last_output: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct BatchEntry {
    pub name: String,
    pub structure: Structure,
    pub energy_ev: Option<f64>,
    pub rel_kcal: Option<f64>,
    pub status: String,
}

fn solver_command(format: InputFormat, filename: &str) -> String {
    match format {
        InputFormat::Gaussian => format!("g16 < \"{filename}\" > \"${{base}}.log\""),
        InputFormat::Orca => format!("orca \"{filename}\" > \"${{base}}.out\""),
        InputFormat::Gamess => format!("rungms \"{filename}\" 00 $NCPUS > \"${{base}}.log\""),
        InputFormat::Vasp => "mpirun -np $NCPUS vasp_std > vasp.out".into(),
        InputFormat::QuantumEspresso => {
            format!("mpirun -np $NCPUS pw.x < \"{filename}\" > \"${{base}}.out\"")
        }
        InputFormat::Xyz | InputFormat::AseMlip | InputFormat::ExtXyz => {
            format!("echo \"Prepared {filename}\"")
        }
    }
}

fn safe_dir_name(index: usize, name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let trimmed = clean.trim_matches('_');
    let stem = if trimmed.is_empty() { "job" } else { trimmed };
    let short: String = stem.chars().take(32).collect();
    format!("{:02}_{short}", index + 1)
}

/// Generates a scheduler submission script (`submit.sh`) for either a single job or a batch array.
pub(super) fn generate_hpc_script(
    hpc: &HpcConfig,
    format: InputFormat,
    job_name: &str,
    primary_file: &str,
    batch_dirs: &[String],
) -> String {
    let cpus = hpc.cpus.max(1);
    let mem = hpc.mem_gb.max(1);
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
    let is_batch = batch_dirs.len() > 1;
    let count = batch_dirs.len().max(1);
    let run_cmd = solver_command(format, primary_file);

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
        script.push_str("\nDIRS=(\n");
        for d in batch_dirs {
            script.push_str(&format!("  \"{d}\"\n"));
        }
        script.push_str(")\n");
        match hpc.scheduler {
            HpcScheduler::Slurm => {
                script.push_str("IDX=$((SLURM_ARRAY_TASK_ID - 1))\n");
                script.push_str("cd \"${DIRS[$IDX]}\"\n");
                script.push_str(&format!(
                    "base=$(basename \"{primary_file}\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
                ));
            }
            HpcScheduler::Pbs => {
                script.push_str("IDX=$((PBS_ARRAY_INDEX - 1))\n");
                script.push_str("cd \"${DIRS[$IDX]}\"\n");
                script.push_str(&format!(
                    "base=$(basename \"{primary_file}\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
                ));
            }
            HpcScheduler::Sge => {
                script.push_str("IDX=$((SGE_TASK_ID - 1))\n");
                script.push_str("cd \"${DIRS[$IDX]}\"\n");
                script.push_str(&format!(
                    "base=$(basename \"{primary_file}\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
                ));
            }
            HpcScheduler::LocalBash => {
                script.push_str(
                    "for d in \"${DIRS[@]}\"; do\n  echo \"=== Running $d ===\"\n  (cd \"$d\"\n",
                );
                script.push_str(&format!(
                    "    base=$(basename \"{primary_file}\" | sed 's/\\.[^.]*$//')\n    {run_cmd}\n  )\ndone\n"
                ));
            }
        }
    } else {
        script.push_str(&format!(
            "\nbase=$(basename \"{primary_file}\" | sed 's/\\.[^.]*$//')\n{run_cmd}\n"
        ));
    }

    script
}

/// Exports a full Project Mode batch directory containing per-structure subdirectories
/// and a scheduler submission script (`submit_batch.sh`).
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
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create project folder: {e}"))?;
    let mut subdirs = Vec::with_capacity(entries.len());
    let mut primary_name = String::from("input.gjf");

    for (idx, entry) in entries.iter().enumerate() {
        let sub = safe_dir_name(idx, &entry.name);
        let sub_path = dir.join(&sub);
        std::fs::create_dir_all(&sub_path)
            .map_err(|e| format!("Could not create {}: {e}", sub_path.display()))?;
        let files = generate_files(&entry.structure, input, compute)?;
        if idx == 0
            && let Some(first) = files.first()
        {
            primary_name = first.name.clone();
        }
        for f in files {
            let p = sub_path.join(&f.name);
            reshiki::storage::write_saved(&p, f.text.as_bytes())?;
        }
        subdirs.push(sub);
    }

    let script = generate_hpc_script(hpc, input.format, "reshiki_batch", &primary_name, &subdirs);
    let script_path = dir.join("submit_batch.sh");
    reshiki::storage::write_saved(&script_path, script.as_bytes())?;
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
    let remote_target = format!("{remote_base}/{folder_name}");

    let mkdir = std::process::Command::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", host])
        .arg(format!("mkdir -p {remote_base}"))
        .output()
        .map_err(|e| format!("Failed to launch ssh: {e}"))?;
    if !mkdir.status.success() {
        let stderr = String::from_utf8_lossy(&mkdir.stderr);
        return Err(format!("SSH mkdir failed: {}", stderr.trim()));
    }

    let scp = std::process::Command::new("scp")
        .args(["-r", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
        .arg(local_dir)
        .arg(format!("{host}:{remote_base}/"))
        .output()
        .map_err(|e| format!("Failed to launch scp: {e}"))?;
    if !scp.status.success() {
        let stderr = String::from_utf8_lossy(&scp.stderr);
        return Err(format!("SCP upload failed: {}", stderr.trim()));
    }

    let submit_cmd = match hpc.scheduler {
        HpcScheduler::Slurm => format!("cd {remote_target} && sbatch {script_name}"),
        HpcScheduler::Pbs | HpcScheduler::Sge => {
            format!("cd {remote_target} && qsub {script_name}")
        }
        HpcScheduler::LocalBash => format!("cd {remote_target} && bash {script_name}"),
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

    #[test]
    fn hpc_script_and_batch_project_export_all_schedulers() {
        let mut hpc = HpcConfig::default();
        let dirs = vec!["01_ethanol".into(), "02_caffeine".into()];

        for sched in HpcScheduler::ALL {
            hpc.scheduler = sched;
            let script =
                generate_hpc_script(&hpc, InputFormat::Gaussian, "testjob", "mol.gjf", &dirs);
            assert!(script.starts_with("#!/usr/bin/env bash"));
            match sched {
                HpcScheduler::Slurm => assert!(script.contains("#SBATCH --array=1-2")),
                HpcScheduler::Pbs => assert!(script.contains("#PBS -J 1-2")),
                HpcScheduler::Sge => assert!(script.contains("#$ -t 1-2")),
                HpcScheduler::LocalBash => assert!(script.contains("for d in")),
            }
        }

        let entries = vec![
            BatchEntry {
                name: "Ethanol".into(),
                structure: Structure::preset(Preset::Ethanol),
                energy_ev: None,
                rel_kcal: None,
                status: "Queued".into(),
            },
            BatchEntry {
                name: "Caffeine".into(),
                structure: Structure::preset(Preset::Caffeine),
                energy_ev: None,
                rel_kcal: None,
                status: "Queued".into(),
            },
        ];
        let dir = tempfile::tempdir().expect("tempdir");
        hpc.scheduler = HpcScheduler::Slurm;
        let written = export_batch_project(
            dir.path(),
            &entries,
            &InputConfig::default(),
            &ComputeConfig::default(),
            &hpc,
        )
        .expect("export batch project");
        assert_eq!(written, 2);
        assert!(dir.path().join("submit_batch.sh").exists());
        assert!(dir.path().join("01_Ethanol").exists());
        assert!(dir.path().join("02_Caffeine").exists());
    }
}
