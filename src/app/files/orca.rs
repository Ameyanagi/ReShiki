//! Convert ORCA checkpoints privately, then open the existing Molden reader.

use super::{Opened, Prepared, prepare_qc_file};
use crate::app::{App, Message};
use iced::Task;
use reshiki::qcread::{self, MAX_FILE_BYTES};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(25);
const INPUT: &str = "checkpoint.gbw";
const OUTPUT: &str = "checkpoint.molden.input";

fn executable(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    }
}

fn runnable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}

fn installed(dir: &Path, program: &str) -> Option<PathBuf> {
    let candidate = dir.join(executable(program));
    if runnable(&candidate) {
        return candidate.canonicalize().ok();
    }
    None
}

fn first_word(value: &str) -> Option<&str> {
    let value = value.trim_start();
    match value.as_bytes().first()? {
        b'"' | b'\'' => {
            let quote = value.chars().next()?;
            value
                .strip_prefix(quote)?
                .split_once(quote)
                .map(|(word, _)| word)
        }
        _ => value.split_ascii_whitespace().next(),
    }
}

/// Find literal paths in small shell launchers without invoking the shell.
fn wrapper_install(wrapper: &Path, program: &str) -> Option<PathBuf> {
    if !runnable(wrapper) {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(wrapper)
        .ok()?
        .take(16 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let script = std::str::from_utf8(&bytes).ok()?.strip_prefix("#!")?;
    let mut variables = BTreeMap::new();
    if let Some(home) = std::env::home_dir() {
        variables.insert("HOME", home);
    }
    let expand = |word: &str, variables: &BTreeMap<&str, PathBuf>| {
        let mut path = word.to_owned();
        for (name, value) in variables {
            path = path
                .replace(&format!("${{{name}}}"), &value.to_string_lossy())
                .replace(&format!("${name}"), &value.to_string_lossy());
        }
        let path = PathBuf::from(path);
        path.is_absolute().then_some(path)
    };
    for row in script.lines().skip(1).map(str::trim) {
        let assignment = row.strip_prefix("export ").unwrap_or(row);
        if let Some((key, value)) = assignment.split_once('=')
            && key
                .as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && let Some(path) = first_word(value).and_then(|word| expand(word, &variables))
        {
            variables.insert(key, path);
        }
        let command = row.strip_prefix("exec ").unwrap_or(row);
        if let Some(target) = first_word(command).and_then(|word| expand(word, &variables))
            && target.file_name() == Some(OsStr::new(&executable("orca")))
            && let Some(found) = target.parent().and_then(|dir| installed(dir, program))
        {
            return Some(found);
        }
    }
    ["ORCA_DIR", "ORCA_HOME", "ORCA_PATH"]
        .into_iter()
        .find_map(|name| {
            let dir = variables.get(name)?;
            installed(dir, program).or_else(|| installed(&dir.join("bin"), program))
        })
}

fn orca_folder(name: &str) -> Option<&str> {
    let (prefix, suffix) = name.split_at_checked(4)?;
    prefix
        .eq_ignore_ascii_case("orca")
        .then_some(suffix.trim_start_matches(['_', '-', '.', ' ']))
}

fn find(
    program: &str,
    configured: &[PathBuf],
    path: Option<&OsStr>,
    roots: &[PathBuf],
) -> Option<PathBuf> {
    let directory = |path: &Path| {
        installed(path, program)
            .or_else(|| installed(&path.join("bin"), program))
            .or_else(|| installed(&path.join("Contents/MacOS"), program))
    };
    let adjacent = |path: &Path| {
        if path.is_dir() {
            return directory(path);
        }
        if path.file_name() == Some(OsStr::new(&executable(program))) && runnable(path) {
            return path.canonicalize().ok();
        }
        path.parent()
            .and_then(directory)
            .or_else(|| directory(path.canonicalize().ok()?.parent()?))
            .or_else(|| wrapper_install(path, program))
    };
    let scan = |root: &Path| {
        let orca_root = root
            .file_name()
            .and_then(OsStr::to_str)
            .and_then(orca_folder)
            .is_some();
        let mut releases: Vec<_> = std::fs::read_dir(root)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let name = name.to_str()?;
                let suffix = orca_folder(name).or_else(|| {
                    (orca_root && name.as_bytes().first().is_some_and(u8::is_ascii_digit))
                        .then_some(name)
                })?;
                let version: Vec<_> = suffix
                    .split(['.', '_', '-'])
                    .map_while(|part| part.parse::<u32>().ok())
                    .collect();
                Some((version, entry.path()))
            })
            .collect();
        releases.sort_unstable();
        releases.iter().rev().find_map(|(_, path)| directory(path))
    };
    configured
        .iter()
        .find_map(|p| adjacent(p).or_else(|| scan(p)))
        .or_else(|| {
            std::env::split_paths(path?)
                .find_map(|dir| directory(&dir).or_else(|| adjacent(&dir.join(executable("orca")))))
        })
        .or_else(|| {
            roots
                .iter()
                .find_map(|dir| directory(dir).or_else(|| scan(dir)))
        })
}

fn discover(program: &str) -> Option<PathBuf> {
    let configured: Vec<_> = ["RESHIKI_ORCA_PATH", "ORCA_PATH", "ORCA_DIR", "ORCA_HOME"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    let mut roots: Vec<PathBuf> = [
        "/opt/orca",
        "/opt",
        "/usr/local/orca",
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/Applications/ORCA",
        "/Applications",
        "/Applications/ORCA.app/Contents/MacOS",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = std::env::home_dir() {
        roots.push(home.clone());
        roots.extend(
            [".local/bin", ".local/opt/orca", "orca", "Applications/ORCA"]
                .map(|dir| home.join(dir)),
        );
    }
    if cfg!(windows) {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        roots.push(PathBuf::from(format!("{drive}\\")));
    }
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let root = PathBuf::from(program_files);
        roots.push(root.join("ORCA"));
        roots.push(root);
    }
    find(
        program,
        &configured,
        std::env::var_os("PATH").as_deref(),
        &roots,
    )
}

fn convert(
    helper: &Path,
    bytes: &[u8],
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let directory =
        tempfile::tempdir().map_err(|e| format!("Could not create an ORCA working folder: {e}"))?;
    std::fs::write(directory.path().join(INPUT), bytes)
        .map_err(|e| format!("Could not copy the GBW to the ORCA working folder: {e}"))?;
    let log = directory.path().join("conversion.log");
    let output = std::fs::File::create(&log)
        .and_then(|file| Ok((file.try_clone()?, file)))
        .map_err(|e| format!("Could not open the ORCA conversion log: {e}"))?;
    if cancelled.load(Ordering::Acquire) {
        return Err("ORCA conversion canceled".into());
    }
    let mut command = Command::new(helper);
    command
        .args(["checkpoint", "-molden"])
        .current_dir(directory.path())
        .stdin(Stdio::null())
        .stdout(output.0)
        .stderr(output.1);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start orca_2mkl: {e}"))?;
    let started = Instant::now();
    let status = loop {
        let error = if cancelled.load(Ordering::Acquire) {
            "ORCA conversion canceled".into()
        } else if started.elapsed() >= timeout {
            format!("orca_2mkl timed out after {} seconds", timeout.as_secs())
        } else {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    std::thread::sleep(POLL);
                    continue;
                }
                Err(error) => format!("Could not wait for orca_2mkl: {error}"),
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    };
    if !status.success() {
        return Err(failed(&log, &format!("orca_2mkl failed ({status})")));
    }
    let mut molden = Vec::new();
    std::fs::File::open(directory.path().join(OUTPUT))
        .map_err(|_| failed(&log, "orca_2mkl did not create checkpoint.molden.input"))?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut molden)
        .map_err(|e| format!("Could not read the converted Molden file: {e}"))?;
    Ok(molden)
}

fn failed(log: &Path, error: &str) -> String {
    let detail = (|| -> std::io::Result<String> {
        let mut file = std::fs::File::open(log)?;
        let size = file.metadata()?.len();
        file.seek(std::io::SeekFrom::Start(size.saturating_sub(2048)))?;
        let mut tail = Vec::new();
        file.take(2048).read_to_end(&mut tail)?;
        let text = String::from_utf8_lossy(&tail);
        Ok(text
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map_or_else(String::new, |line| line.chars().take(240).collect()))
    })()
    .unwrap_or_default();
    if detail.is_empty() {
        error.into()
    } else {
        format!("{error}\n{detail}")
    }
}

fn prepare(path: &Path, bytes: &[u8], cancelled: &AtomicBool) -> Result<Prepared, String> {
    prepare_with(discover("orca_2mkl").as_deref(), path, bytes, cancelled)
}

fn prepare_with(
    helper: Option<&Path>,
    path: &Path,
    bytes: &[u8],
    cancelled: &AtomicBool,
) -> Result<Prepared, String> {
    let helper = helper.ok_or(super::GBW_HELP)?;
    let molden = convert(helper, bytes, cancelled, TIMEOUT)?;
    let name = crate::app::import::name(path);
    let mut file = qcread::read(&name, &molden)
        .map_err(|e| format!("Could not read ORCA's converted Molden file: {e}"))?;
    let hash = format!("{:x}", Sha256::digest(bytes));
    for result in file.jobs.iter_mut().filter_map(|job| job.result.as_mut()) {
        if let reshiki::qcdata::Source::Imported {
            format,
            file_sha256,
            ..
        } = &mut result.provenance.source
        {
            *format = "ORCA GBW".into();
            *file_sha256 = Some(hash.clone());
        }
    }
    prepare_qc_file(name, file)
}

#[derive(Default)]
pub(in crate::app) struct State {
    next: u64,
    running: BTreeMap<u64, (String, Arc<AtomicBool>)>,
}

impl Drop for State {
    fn drop(&mut self) {
        for (_, cancel) in self.running.values() {
            cancel.store(true, Ordering::Release);
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Finished(u64, Opened),
    Cancel(u64),
}

impl App {
    pub(in crate::app) fn orca_progress(&self) -> Option<(u64, &str)> {
        let (&id, (name, _)) = self.orca.running.last_key_value()?;
        Some((id, name))
    }

    pub(super) fn start_gbw(&mut self, path: PathBuf, contents: Arc<Vec<u8>>) -> Task<Message> {
        self.orca.next += 1;
        let id = self.orca.next;
        let cancel = Arc::new(AtomicBool::new(false));
        self.orca
            .running
            .insert(id, (crate::app::import::name(&path), Arc::clone(&cancel)));
        Task::perform(
            async move {
                let source = path.clone();
                let result =
                    reshiki::task::spawn_blocking(move || prepare(&source, &contents, &cancel))
                        .await
                        .map_err(|e| format!("The ORCA conversion worker stopped: {e}"))
                        .and_then(|r| r);
                Some((path, result))
            },
            move |opened| Message::Orca(Action::Finished(id, opened)),
        )
    }

    pub(in crate::app) fn orca_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Finished(id, outcome) => {
                if self.orca.running.remove(&id).is_some() {
                    return self.file_prepared(outcome);
                }
            }
            Action::Cancel(id) => {
                if let Some((_, cancel)) = self.orca.running.remove(&id) {
                    cancel.store(true, Ordering::Release);
                    self.error = false;
                    self.status = "ORCA conversion canceled".into();
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests;
