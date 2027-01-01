//! One resident helper per fixed-cell run. Keep llmlip and all GPU55 settings
//! in its process, independent of the app's Rayon pool and other ML workers.
use super::{Cancel, Failure, GPA_PER_EV_PER_ANG3, Limits, Mat3, Point, canceled};
use reshiki_model::chemistry::ELEMENTS;
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

// llmlip 1929f8a, check_fast_path.configure_smoke_runtime(True, 4, False, False).
const GPU55: &[(&str, &str)] = &[
    ("RAYON_NUM_THREADS", "4"),
    ("OMP_NUM_THREADS", "4"),
    ("OMP_DYNAMIC", "FALSE"),
    ("VECLIB_MAXIMUM_THREADS", "1"),
    ("MKL_NUM_THREADS", "1"),
    ("OPENBLAS_NUM_THREADS", "1"),
    ("LLMLIP_MP0B_PROFILE", "auto1044"),
    ("LLMLIP_CPU_POOL_ENTRY", "on"),
    ("LLMLIP_DYNAMIC_SKIN", "1"),
    ("LLMLIP_MACE_METAL", "0"),
    ("LLMLIP_MACE_MP0B_METAL", "1"),
    ("LLMLIP_MP0B_FRESH_METAL", "1"),
    ("LLMLIP_MP0B_RESIDENT_SKIN", "1"),
    ("LLMLIP_MP0B_DEVICE_SHELL", "checked"),
    ("LLMLIP_MP0B_REVERSE_TILE", "both"),
    ("LLMLIP_MP0B_SMALL_VJP", "1"),
    ("LLMLIP_MP0B_PRODUCT_TILE", "unroll"),
    ("LLMLIP_MP0B_SCALAR_TILE", "unroll"),
    ("LLMLIP_MP0B_VALUE_TILE", "unroll"),
    ("LLMLIP_MP0B_LOCAL_HEAD", "1"),
    ("LLMLIP_MP0B_PAIR_OVERLAP", "0"),
    ("LLMLIP_TRIAL_RECEIVER_VECTOR", "1"),
    ("LLMLIP_DYNAMIC_EDGE_ADJOINT", "1"),
    ("LLMLIP_DYNAMIC_LATE_CARTESIAN", "off"),
    ("LLMLIP_DYNAMIC_RECEIVER_SCRATCH", "1"),
    ("LLMLIP_MP0B_REQUIRE_METAL", "1"),
];

pub(super) struct Mace {
    child: Child,
    requests: Sender<Vec<u8>>,
    replies: Receiver<io::Result<String>>,
}

impl Drop for Mace {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn failure(error: impl std::fmt::Display) -> Failure {
    Failure::Other(format!("MACE Metal worker: {error}"))
}

impl Mace {
    pub(super) fn new(
        executable: &Path,
        model_dir: &Path,
        numbers: &[u8],
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Self, Failure> {
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        let species = numbers
            .iter()
            .map(|&z| {
                ELEMENTS
                    .get(usize::from(z))
                    .filter(|_| z != 0)
                    .map(|e| e.symbol)
                    .ok_or_else(|| failure(format!("invalid atomic number {z}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let binary = env::var_os("RESHIKI_MACE_BIN")
            .filter(|p| !p.is_empty())
            .map_or_else(|| executable.with_file_name("reshiki-mace"), Into::into);
        let session = Self::launch(&binary, model_dir)?;
        session.request::<()>(&(species, cell), Limits::default().open, cancel)?;
        Ok(session)
    }

    fn launch(binary: &Path, model_dir: &Path) -> Result<Self, Failure> {
        let mut command = Command::new(binary);
        for (key, _) in env::vars_os() {
            if ["LLMLIP_", "RAYON_", "OMP_"]
                .iter()
                .any(|prefix| key.as_encoded_bytes().starts_with(prefix.as_bytes()))
            {
                command.env_remove(key);
            }
        }
        let mut child = command
            .envs(GPU55.iter().copied())
            .arg(model_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| {
                failure(format!(
                    "could not start {} ({e}). Set RESHIKI_MACE_BIN to the helper executable.",
                    binary.display()
                ))
            })?;
        let mut input = child.stdin.take().expect("piped stdin");
        let mut output = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let (requests, incoming) = mpsc::channel::<Vec<u8>>();
        let (outgoing, replies) = mpsc::channel();
        let session = Self {
            child,
            requests,
            replies,
        };
        // Both pipes can block on a large frame. Keep cancellation responsive
        // during writes as well as while Metal compiles or evaluates a graph.
        thread::Builder::new()
            .name("mace-io".into())
            .spawn(move || {
                for request in incoming {
                    let result = input.write_all(&request).and_then(|_| {
                        output.next().unwrap_or_else(|| {
                            Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "helper exited without a reply",
                            ))
                        })
                    });
                    let failed = result.is_err();
                    if outgoing.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(failure)?;
        Ok(session)
    }

    fn request<T: serde::de::DeserializeOwned>(
        &self,
        value: &impl serde::Serialize,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<T, Failure> {
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        let mut bytes = serde_json::to_vec(value).map_err(failure)?;
        bytes.push(b'\n');
        self.requests.send(bytes).map_err(failure)?;
        let start = Instant::now();
        loop {
            match self.replies.recv_timeout(Duration::from_millis(10)) {
                Ok(line) => {
                    return serde_json::from_str::<Result<T, String>>(&line.map_err(failure)?)
                        .map_err(failure)?
                        .map_err(failure);
                }
                Err(RecvTimeoutError::Disconnected) => return Err(failure("helper disconnected")),
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() {
                        return Err(canceled());
                    }
                    if start.elapsed() >= timeout {
                        return Err(failure("request timed out"));
                    }
                }
            }
        }
    }

    pub(super) fn evaluate(
        &mut self,
        positions: &[[f64; 3]],
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        let (energy_ev, forces_ev_per_ang, stress): (f64, Vec<[f64; 3]>, Mat3) =
            self.request(&positions, Limits::default().compute, cancel)?;
        if forces_ev_per_ang.len() != positions.len() {
            return Err(failure("expected one force per atom"));
        }
        // llmlip returns ASE stress, positive in tension, in eV/Å³.
        Ok(Point {
            energy_ev,
            forces_ev_per_ang,
            stress_gpa: Some(stress.map(|row| row.map(|x| x * GPA_PER_EV_PER_ANG3))),
        })
    }
}

#[test]
fn cancel_unresponsive_mace_process() {
    // sleep holds the pipes open but never sends a response.
    let worker = Mace::launch(Path::new("/bin/sleep"), Path::new("5")).unwrap();
    let cancel = Cancel::default();
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(30));
            cancel.cancel();
        });
        let result = worker.request::<()>(&(), Duration::from_secs(2), &cancel);
        assert!(
            matches!(result, Err(Failure::Other(message)) if message == "Calculation canceled")
        );
    });
}

#[test]
#[ignore = "requires Apple Silicon, RESHIKI_MACE_BIN and RESHIKI_MACE_MODEL"]
fn mace_metal_resident_silicon() {
    // Independent llmlip FP32 Hermite results for the two-atom primitive
    // cell, followed by a 0.03 Å displacement along x.
    let cell = [
        [0., 2.7155, 2.7155],
        [2.7155, 0., 2.7155],
        [2.7155, 2.7155, 0.],
    ];
    let mut positions = [[0.; 3], [1.35775; 3]];
    let cancel = Cancel::default();
    let model = env::var_os("RESHIKI_MACE_MODEL").unwrap();
    let mut worker = Mace::new(
        &env::current_exe().unwrap(),
        Path::new(&model),
        &[14, 14],
        cell,
        &cancel,
    )
    .unwrap();
    let first = worker.evaluate(&positions, &cancel).unwrap();
    assert!((first.energy_ev + 10.76206331).abs() < 1e-5);
    assert!((first.stress_gpa.unwrap()[0][0] + 1.84551).abs() < 1e-3);
    positions[0][0] = 0.03;
    let second = worker.evaluate(&positions, &cancel).unwrap();
    assert!((second.energy_ev + 10.75637787).abs() < 1e-5);
    assert!((second.forces_ev_per_ang[0][0] + 0.37870556).abs() < 1e-4);
    assert!((second.stress_gpa.unwrap()[1][2] + 1.047).abs() < 1e-3);
}
