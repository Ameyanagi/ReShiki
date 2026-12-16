//! Project Mode Batch Queue & Remote HPC Job Runner (Slurm / PBS / SGE / SSH).

#[cfg(not(target_arch = "wasm32"))]
use super::compute::ComputeConfig;
#[cfg(not(target_arch = "wasm32"))]
use super::input::generate_files;
use super::input::{InputConfig, InputFormat};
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
            last_output: String::new(),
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
    pub status: String,
}

fn solver_command(format: InputFormat, filename_expr: &str) -> String {
    match format {
        InputFormat::Gaussian => format!("g16 < \"{filename_expr}\" > \"${{base}}.log\""),
        InputFormat::Orca => format!("orca \"{filename_expr}\" > \"${{base}}.out\""),
        InputFormat::Gamess => format!("rungms \"{filename_expr}\" 00 $NCPUS > \"${{base}}.log\""),
        InputFormat::Vasp => "mpirun -np $NCPUS vasp_std > vasp.out".into(),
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
        let run_cmd = solver_command(input.format, "$file");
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
        let run_cmd = solver_command(input.format, primary_file);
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
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create project folder: {e}"))?;
    let mut targets = Vec::with_capacity(entries.len());

    for (idx, entry) in entries.iter().enumerate() {
        let sub = safe_dir_name(idx, &entry.name);
        let sub_path = dir.join(&sub);
        std::fs::create_dir_all(&sub_path)
            .map_err(|e| format!("Could not create {}: {e}", sub_path.display()))?;
        let files = generate_files(&entry.structure, input, compute)?;
        let primary_file = files
            .first()
            .map_or_else(|| "input.gjf".into(), |f| f.name.clone());
        for f in files {
            let p = sub_path.join(&f.name);
            reshiki::storage::write_saved(&p, f.text.as_bytes())?;
        }
        targets.push(HpcJobTarget {
            dir: Some(sub),
            primary_file,
        });
    }

    let script = generate_hpc_script(hpc, input, "reshiki_batch", &targets);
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
            let script = generate_hpc_script(&hpc, &input, "testjob", &targets);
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
        let single_entries = vec![BatchEntry {
            name: "Ethanol".into(),
            structure: Structure::preset(Preset::Ethanol),
            energy_ev: None,
            rel_kcal: None,
            status: "Queued".into(),
        }];
        hpc.scheduler = HpcScheduler::Slurm;
        export_batch_project(
            single_dir.path(),
            &single_entries,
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
        let written = export_batch_project(
            dir.path(),
            &entries,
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
