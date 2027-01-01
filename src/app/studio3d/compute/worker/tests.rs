use super::super::super::structure::Preset;
use super::*;

#[test]
fn external_worker_rejects_isotope_md_before_launch() {
    let mut s = Structure::preset(Preset::Benzene);
    let mut cfg = ComputeConfig {
        task: ComputeTask::MolecularDynamics,
        mlip_model: MlipModel::CustomStdio,
        worker_cmd: format!("\"{}\" --help", std::env::current_exe().unwrap().display()),
        ..ComputeConfig::default()
    };
    assert_eq!(cfg.unavailability_for_structure(&s, false), None);
    s.atoms[0].isotope = Some(13);
    let reason = cfg.unavailability_for_structure(&s, false).unwrap();
    assert!(reason.contains("isotope masses"));
    assert_eq!(
        try_run_stdio_worker_cancellable(&s, &cfg, &Default::default()).unwrap_err(),
        reason
    );

    cfg.task = ComputeTask::GeometryOpt;
    assert_eq!(cfg.unavailability_for_structure(&s, false), None);
    cfg.task = ComputeTask::MolecularDynamics;
    cfg.mlip_model = MlipModel::OrbMolV2Fp16;
    assert_eq!(
        cfg.unavailability_for_structure(&s, false),
        cfg.unavailability_reason(false, false)
    );
}

#[test]
fn single_point_displays_the_worker_energy_even_when_the_delta_is_zero() {
    let mut structure = Structure::empty();
    structure.add_atom("He", [0.; 3], None);
    let cfg = ComputeConfig {
        task: ComputeTask::SinglePoint,
        mlip_model: MlipModel::CustomStdio,
        ..ComputeConfig::default()
    };
    for (ev, expected) in [
        (-123.4567893, "-123.456789 eV"),
        (1.25, "1.25 eV"),
        (-1.25e-8, "-1.25e-8 eV"),
        (0., "0 eV"),
    ] {
        let output = serde_json::json!({"energy_ev":ev, "forces_ev_per_angstrom":[[0.,0.,0.]]});
        let mut result = parse_worker_output(&structure, &cfg, &output.to_string()).unwrap();
        assert_eq!(result.frames[0].delta_e_ev, Some(0.));
        assert_eq!(result.frames[0].energy_ev, Some(ev));
        assert_eq!(result.single_point_energy().as_deref(), Some(expected));
        result.frames[0].energy_ev = None;
        assert_eq!(result.single_point_energy().as_deref(), Some("—"));
    }
}

#[test]
fn mlip_worker_protocol_validates_frames_and_excludes_frozen_forces() {
    let mut s = Structure::preset(Preset::Pt111Slab);
    s.atoms.truncate(2);
    s.atoms[0].xyz = [0., 0., 2.];
    s.atoms[0].frozen = true;
    s.atoms[1].frozen = false;
    let cfg = ComputeConfig::default();
    let request: serde_json::Value =
        serde_json::from_str(&mlip_protocol_preview(&s, &cfg)).unwrap();
    assert_eq!(request["protocol"], "reshiki.mlip.v1");
    assert_eq!(request["atomic_numbers"].as_array().unwrap().len(), 2);
    assert_eq!(request["frozen_indices"], serde_json::json!([0]));

    let parse = |lines: &str| parse_worker_output(&s, &cfg, lines);
    let res = parse(r#"
        {"energy_ev":-10,"positions_angstrom":[[0,0,2],[0,0,4]],"forces_ev_per_angstrom":[[9,0,0],[0.2,0,0]]}
        {"energy_ev":-10.25,"positions_angstrom":[[0,0,2],[0,0,3.9]],"forces_ev_per_angstrom":[[9,0,0],[0.03,0,0]],"converged":true}
    "#).unwrap();
    assert!(res.executed_backend.starts_with("MLIP Worker"));
    assert!(res.converged);
    assert_eq!(res.frames.len(), 2);
    assert_eq!(res.frames[0].fmax_ev_a, Some(0.2));
    assert_eq!(res.frames[1].fmax_ev_a, Some(0.03));
    assert_eq!(res.frames[1].delta_e_ev.unwrap(), -0.25);

    let drift = r#"{"energy_ev":-10,"positions_angstrom":[[0,0,2.1],[0,0,4]],"forces_ev_per_angstrom":[[0,0,0],[0,0,0]]}"#;
    for task in [ComputeTask::GeometryOpt, ComputeTask::MolecularDynamics] {
        let config = ComputeConfig {
            task,
            ..cfg.clone()
        };
        let err = parse_worker_output(&s, &config, drift)
            .expect_err("a fixed-cell worker cannot move a frozen atom");
        assert!(err.contains("frozen atom drifted"), "{task:?}: {err}");
    }

    let err = parse(
        r#"{"energy_ev":-10,"positions_angstrom":[[0,0,2],[0,0,4]],"forces_ev_per_angstrom":[]}"#,
    )
    .expect_err("empty forces array must be rejected");
    assert!(err.contains("expected 2 force vectors"));
    let err = parse(r#"{"energy_ev":-10,"positions_angstrom":[[0,0,2],[0,0,4]],"forces_ev_per_angstrom":[[0,0,0],[0.01,0,0]],"cell_angstrom":[[1,0,0],[1,0,0],[0,0,1]]}"#)
        .expect_err("degenerate cell must be rejected");
    assert!(err.contains("degenerate cell_angstrom"));
}

#[test]
fn mlip_worker_preserves_fixed_cells_and_molecular_boundaries() {
    let mut s = Structure::preset(Preset::NaCl);
    s.atoms.truncate(1);
    let mut echoed = s.cell.unwrap().vectors;
    echoed[0][0] += 1e-7;
    let mut frame = serde_json::json!({
        "energy_ev": 0, "positions_angstrom": [s.atoms[0].xyz],
        "forces_ev_per_angstrom": [[0,0,0]], "cell_angstrom": echoed
    });
    let mut cfg = ComputeConfig::default();
    let res = parse_worker_output(&s, &cfg, &frame.to_string()).unwrap();
    assert_eq!(res.frames[0].cell, s.cell);
    assert!(res.converged);

    frame["cell_angstrom"][1][0] = serde_json::json!(0.1);
    for task in [
        ComputeTask::SinglePoint,
        ComputeTask::GeometryOpt,
        ComputeTask::MolecularDynamics,
    ] {
        cfg.task = task;
        let err = parse_worker_output(&s, &cfg, &frame.to_string()).unwrap_err();
        assert!(err.contains("fixed cell"), "{task:?}: {err}");
    }
    s.cell = None;
    let err = parse_worker_output(&s, &cfg, &frame.to_string()).unwrap_err();
    assert!(err.contains("unexpected cell_angstrom"));
}

#[test]
fn worker_must_keep_the_slab_plane_and_vacuum_vector_fixed() {
    let mut slab = Structure::preset(Preset::Pt111Slab);
    slab.atoms.truncate(1);
    slab.atoms[0].frozen = false;
    slab.cell = Some(Lattice {
        vectors: [[0., 4., 0.], [0., 0., 4.], [18., 2., 0.]],
    });
    let cfg = ComputeConfig {
        task: ComputeTask::CellOpt,
        ..Default::default()
    };
    let request: serde_json::Value =
        serde_json::from_str(&mlip_protocol_preview(&slab, &cfg)).unwrap();
    assert_eq!(request["slab_cell_opt"], true);
    let parse = |cell: [[f64; 3]; 3]| {
        let frame = serde_json::json!({
            "energy_ev": 0, "positions_angstrom": [slab.atoms[0].xyz],
            "forces_ev_per_angstrom": [[0,0,0]], "cell_angstrom": cell
        });
        parse_worker_output(&slab, &cfg, &frame.to_string())
    };
    let valid = [[0., 5., 1.], [0., 0., 3.], [18., 2., 0.]];
    parse(valid).unwrap();
    for (row, col) in [(0, 0), (1, 0), (2, 0), (2, 1)] {
        let mut changed = valid;
        changed[row][col] += 0.1;
        assert!(parse(changed).unwrap_err().contains("slab"));
    }
}

#[test]
fn mlip_worker_cell_relaxation_requires_each_cell_and_final_confirmation() {
    let mut s = Structure::preset(Preset::NaCl);
    s.atoms.truncate(1);
    let cfg = ComputeConfig {
        task: ComputeTask::CellOpt,
        ..ComputeConfig::default()
    };
    let parse = |lines: &str| parse_worker_output(&s, &cfg, lines);
    let mut frame = serde_json::json!({
        "energy_ev": 0, "positions_angstrom": [s.atoms[0].xyz], "forces_ev_per_angstrom": [[0,0,0]]
    });
    let missing = frame.to_string();
    let relaxed = [[5., 0., 0.], [0., 5., 0.], [0., 0., 5.]];
    frame["cell_angstrom"] = serde_json::json!(relaxed);
    let unconfirmed = frame.to_string();
    frame["converged"] = serde_json::json!(true);
    let err = parse(&format!("{missing}\n{frame}")).unwrap_err();
    assert!(err.contains("missing cell_angstrom"));
    assert!(!parse(&format!("{frame}\n{unconfirmed}")).unwrap().converged);
    let res = parse(&frame.to_string()).unwrap();
    assert_eq!(res.frames[0].cell.unwrap().vectors, relaxed);
    assert!(res.converged);
    frame["forces_ev_per_angstrom"][0][0] = serde_json::json!(1.0);
    assert!(!parse(&frame.to_string()).unwrap().converged);
}

#[test]
fn mlip_worker_cell_relaxation_holds_frozen_fractional_coordinates() {
    let mut s = Structure::preset(Preset::NaCl);
    s.atoms.truncate(1);
    s.atoms[0].frozen = true;
    s.atoms[0].xyz = [1., 2., 3.];
    let input = [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]];
    s.cell = Some(Lattice { vectors: input });
    let cfg = ComputeConfig {
        task: ComputeTask::CellOpt,
        ..ComputeConfig::default()
    };
    let frame = |cell: [[f64; 3]; 3], xyz: [f64; 3]| {
        serde_json::json!({
            "energy_ev": 0, "positions_angstrom": [xyz],
            "forces_ev_per_angstrom": [[1,0,0]], "cell_angstrom": cell
        })
    };
    let sheared = [[6., 0., 0.], [1., 4., 0.], [0., 0., 8.]];
    let valid = frame(sheared, [2., 2., 6.]);
    let res = parse_worker_output(&s, &cfg, &valid.to_string()).unwrap();
    assert_eq!(res.frames[0].fmax_ev_a, Some(0.));
    for drift in [frame(sheared, s.atoms[0].xyz), frame(input, [1.1, 2., 3.])] {
        let err = parse_worker_output(&s, &cfg, &format!("{valid}\n{drift}")).unwrap_err();
        assert!(err.contains("Frame 2: frozen atom drifted"), "{err}");
    }
}

#[cfg(unix)]
#[test]
fn external_worker_reads_the_request_and_can_be_canceled() {
    let mut s = Structure::preset(Preset::Pt111Slab);
    s.atoms.truncate(2);
    s.atoms[0].frozen = true;
    s.atoms[1].frozen = false;
    let script = r#"/usr/bin/python3 -c "
import sys, json
req = json.loads(sys.stdin.readline())
assert req['protocol'] == 'reshiki.mlip.v1'
assert req['frozen_indices'] == [0]
assert len(req['atomic_numbers']) == len(req['positions_angstrom']) == 2
print(json.dumps({'energy_ev': -10, 'positions_angstrom': req['positions_angstrom'], 'forces_ev_per_angstrom': [[9,0,0],[0,0,0]]}))
""#;
    let mut cfg = ComputeConfig {
        worker_cmd: script.into(),
        ..ComputeConfig::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let res = try_run_stdio_worker_cancellable(&s, &cfg, &cancel).unwrap();
    assert_eq!(res.frames[0].fmax_ev_a, Some(0.));

    // Cooperative cancellation must terminate a sleeping worker promptly.
    let cancel_trigger = cancel.clone();
    cfg.worker_cmd = "/usr/bin/python3 -c \"import time; time.sleep(10)\"".into();
    let t0 = std::time::Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(80));
        cancel_trigger.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let cancel_err = try_run_stdio_worker_cancellable(&s, &cfg, &cancel)
        .expect_err("canceled worker must terminate");
    assert!(cancel_err.contains("canceled"));
    assert!(t0.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn model_defaults_use_installed_weights_or_local_preview() {
    let mut cfg = ComputeConfig::default();
    for (periodic, preset) in [(false, Preset::Benzene), (true, Preset::NaCl)] {
        cfg.sync_for_structure(&Structure::preset(preset));
        assert_eq!(
            cfg.mlip_model,
            MlipModel::preferred_installed_native_for(periodic).unwrap_or(MlipModel::LocalDemo)
        );
        assert!(cfg.worker_cmd.is_empty());
        assert!(!cfg.worker_is_available());
    }
    cfg.periodic_mlip_model = MlipModel::OrbMolV2Fp16;
    cfg.sync_for_structure(&Structure::preset(Preset::NaCl));
    assert_eq!(cfg.mlip_model, MlipModel::LocalDemo);
}

#[test]
fn omat_checks_charge_for_run_scan_and_cleanup() {
    let mut s = Structure::empty();
    for i in 0..13 {
        s.add_atom("Au", [i as f64, 0., 0.], None);
    }
    let mut cfg = ComputeConfig::default();
    cfg.set_mlip_model_for(MlipModel::OrbV3Omat, false);
    assert_eq!(s.engine_input().electrons, 1027);
    assert_eq!(s.recommended_multiplicity(), 2);
    assert_eq!(
        MlipModel::OrbV3Omat.input_unavailability(s.engine_input()),
        None
    );
    s.atoms[0].charge = 1;
    assert_eq!(s.engine_input().electrons, 1026);
    assert_eq!(s.recommended_multiplicity(), 1);
    let reason = cfg.unavailability_for_structure(&s, false).unwrap();
    assert!(reason.contains("OrbMol-v2"));
    assert_eq!(cfg.scan_unavailability(s.engine_input()), Some(reason));
    assert_eq!(cfg.unavailability_for_structure(&s, true), None);
    assert_eq!(
        MlipModel::OrbMolV2Fp16.input_unavailability(s.engine_input()),
        None
    );
    assert!(
        cfg.native_clean_engines(&s)
            .iter()
            .all(|engine| engine.family != super::super::BackendFamily::Mlip
                || engine.mlip_model != MlipModel::OrbV3Omat)
    );

    s.cell = Structure::preset(Preset::NaCl).cell;
    let periodic = cfg.unavailability_for_structure(&s, false).unwrap();
    assert!(periodic.contains("periodic worker") && !periodic.contains("OrbMol"));
    assert_eq!(cfg.scan_unavailability(s.engine_input()), Some(periodic));
    assert!(cfg.native_clean_engines(&s).is_empty());

    s.cell = None;
    s.atoms[0].charge = 0;
    for atom in &mut s.atoms {
        atom.element = "Pt".into();
    }
    assert_eq!(s.recommended_multiplicity(), 1);
    assert_eq!(
        cfg.unavailability_for_structure(&s, false),
        cfg.unavailability_reason(false, false)
    );
}

#[test]
fn og_is_outside_native_orb_input_range_only() {
    let mut s = Structure::empty();
    s.add_atom("Ts", [0.; 3], None);
    s.add_atom("Ts", [3., 0., 0.], None);
    for model in MlipModel::MOLECULAR {
        assert_eq!(model.input_unavailability(s.engine_input()), None);
    }
    s.add_atom("Og", [6., 0., 0.], None);
    assert!(s.validate_elements().is_ok());
    for model in MlipModel::MOLECULAR {
        assert_eq!(
            model.input_unavailability(s.engine_input()),
            model.is_native_mlip().then_some(MlipModel::UNSUPPORTED_OG)
        );
    }
}

#[test]
fn xtb_methods_respect_element_limits_for_run_scan_and_cleanup() {
    use super::super::{BackendFamily, XtbMethod};

    let mut s = Structure::empty();
    s.add_atom("H", [0.; 3], None);
    s.add_atom("Rn", [2., 0., 0.], None);
    let mut cfg = ComputeConfig {
        family: BackendFamily::Xtb,
        task: ComputeTask::SinglePoint,
        ..ComputeConfig::default()
    };
    for (symbol, allowed) in [
        // GFN2-xTB, GFN-FF, g-xTB. Adding H makes Rn and Ra doublets.
        ("Rn", [true, false, true]),
        ("Fr", [false, true, true]),
        ("Ra", [false, false, true]),
        ("Lr", [false, true, true]),
        ("Rf", [false, false, false]),
        ("Og", [false, false, false]),
    ] {
        s.atoms[1].element = symbol.into();
        let engines = cfg.native_clean_engines(&s);
        assert_eq!(allowed.len(), XtbMethod::ALL.len());
        for (method, supported) in XtbMethod::ALL.into_iter().zip(allowed) {
            cfg.xtb_method = method;
            let reason = method.input_unavailability(s.engine_input());
            assert_eq!(reason.is_none(), supported);
            let expected = reason.or_else(|| BackendFamily::Xtb.unavailability(false));
            assert_eq!(cfg.unavailability_for_structure(&s, false), expected);
            assert_eq!(cfg.scan_unavailability(s.engine_input()), expected);
            assert_eq!(cfg.unavailability_for_structure(&s, true), None);
            assert_eq!(
                engines
                    .iter()
                    .any(|e| e.family == BackendFamily::Xtb && e.xtb_method == method),
                supported && reshiki_xtb_worker::INCLUDED && method != XtbMethod::GXtb
            );
        }
    }
}

#[cfg(feature = "xtb")]
#[test]
fn gxtb_requests_the_native_method_with_the_structure_charge_and_spin() {
    use super::super::{BackendFamily, XtbMethod, native_job};
    use reshiki_xtb_worker::protocol::Method;

    let cfg = ComputeConfig {
        family: BackendFamily::Xtb,
        xtb_method: XtbMethod::GXtb,
        task: ComputeTask::SinglePoint,
        ..Default::default()
    };
    let mut molecule = Structure::empty();
    molecule.add_atom("N", [0.; 3], None);
    molecule.add_atom("O", [1.15, 0., 0.], Some(0));
    for (charge, uhf) in [(0, 1), (1, 0)] {
        molecule.atoms[0].charge = charge;
        let (job, backend, label) = native_job(&molecule, &cfg).unwrap();
        assert_eq!(job.method, Method::Gxtb);
        assert_eq!((job.charge, job.uhf), (i32::from(charge), uhf));
        assert!(job.properties.unwrap().gradient);
        assert!(!job.optimize && job.solvent.is_none() && job.mlip.is_none());
        assert!(backend.contains("g-xTB"));
        assert_eq!(label, "g-xTB");
    }
    let slab = Structure::preset(Preset::Pt111Slab);
    assert!(cfg.unavailability_for_structure(&slab, false).is_some());
    assert!(cfg.scan_unavailability(slab.engine_input()).is_some());
    assert!(native_job(&slab, &cfg).is_err());
}

#[test]
fn custom_and_preset_commands_have_independent_readiness() {
    let mut cfg = ComputeConfig::default();
    let custom = format!(
        "\"{}\" --custom",
        std::env::current_exe().unwrap().display()
    );
    let available = |cfg: &ComputeConfig, model| {
        cfg.mlip_model_options(true)
            .find(|(m, _)| *m == model)
            .unwrap()
            .1
            .is_none()
    };
    cfg.set_mlip_model_for(MlipModel::CustomStdio, true);
    assert!(!available(&cfg, MlipModel::CustomStdio));
    cfg.worker_cmd = custom.clone();
    assert!(available(&cfg, MlipModel::CustomStdio));
    let preset_ready = resolve_worker_exe("reshiki-mlip-worker").is_some();
    assert_eq!(available(&cfg, MlipModel::UmaS1p1), preset_ready);

    cfg.set_mlip_model_for(MlipModel::UmaS1p1, true);
    assert_eq!(
        cfg.worker_cmd,
        "reshiki-mlip-worker --model uma-s-1p1 --jsonl"
    );
    cfg.worker_cmd.clear();
    assert!(!available(&cfg, MlipModel::UmaS1p1));
    assert!(available(&cfg, MlipModel::CustomStdio));
    cfg.worker_cmd = custom.clone();
    cfg.sync_for_structure(&Structure::preset(Preset::NaCl));
    assert!(available(&cfg, MlipModel::UmaS1p1));
    assert_eq!(available(&cfg, MlipModel::MaceMp0b3), preset_ready);
    for model in [MlipModel::LocalDemo, MlipModel::OrbV3Omat] {
        cfg.set_mlip_model_for(model, true);
        assert!(available(&cfg, MlipModel::UmaS1p1));
        assert!(!cfg.worker_is_available());
        cfg.set_mlip_model_for(MlipModel::CustomStdio, true);
        assert_eq!(cfg.worker_cmd, custom);
    }
    cfg.set_mlip_model_for(MlipModel::UmaS1p1, true);
    assert_eq!(cfg.worker_cmd, custom);
    cfg.device = super::super::Device::Cuda;
    cfg.native_device = crate::appearance::MlipDevicePref::Cpu;
    let structure = Structure::preset(Preset::NaCl);
    let request = build_protocol_request(&structure, &cfg, false);
    assert_eq!(request.model, "uma-s-1p1");
    assert_eq!(request.device, "CUDA");
    assert_eq!(request.uma_task, Some("OMat"));
}

#[test]
fn unavailable_engines_never_imply_local_preview() {
    let molecule = Structure::preset(Preset::Benzene);
    let mut cfg = ComputeConfig {
        mlip_model: MlipModel::UmaS1p1,
        worker_cmd: String::new(),
        ..ComputeConfig::default()
    };
    for model in [MlipModel::UmaS1p1, MlipModel::CustomStdio] {
        cfg.mlip_model = model;
        assert!(
            cfg.unavailability_for_structure(&molecule, false)
                .unwrap()
                .contains("executable")
        );
        assert_eq!(cfg.unavailability_for_structure(&molecule, true), None);
        assert!(cfg.browser_unavailability(&molecule, false).is_some());
        assert_eq!(cfg.browser_unavailability(&molecule, true), None);
    }
    cfg.worker_cmd = format!("\"{}\"", std::env::current_exe().unwrap().display());
    assert_eq!(cfg.unavailability_for_structure(&molecule, false), None);
    for task in [ComputeTask::Neb, ComputeTask::Conformers] {
        cfg.task = task;
        assert!(cfg.unavailability_for_structure(&molecule, false).is_some());
        assert_eq!(cfg.unavailability_for_structure(&molecule, true), None);
        assert!(cfg.browser_unavailability(&molecule, true).is_some());
    }
    cfg.task = ComputeTask::SinglePoint;
    cfg.mlip_model = MlipModel::OrbMolV2Fp16;
    assert!(cfg.browser_unavailability(&molecule, false).is_some());
    assert_eq!(cfg.browser_unavailability(&molecule, true), None);
    cfg.family = super::super::BackendFamily::Xtb;
    assert_eq!(
        cfg.unavailability_for_structure(&molecule, false).is_none(),
        reshiki_xtb_worker::INCLUDED
    );
    assert_eq!(cfg.unavailability_for_structure(&molecule, true), None);
}

#[test]
fn worker_resolution_checks_executability_and_keeps_quoted_arguments() {
    let exe = std::env::current_exe().unwrap();
    let (path, args) = resolve_worker_exe(&format!("\"{}\" 'two words'", exe.display())).unwrap();
    assert_eq!(std::path::Path::new(&path), exe);
    assert_eq!(args, ["two words"]);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("worker with spaces");
    std::fs::write(&file, b"no executable").unwrap();
    let command = format!("\"{}\"", file.display());
    assert!(resolve_worker_exe(&command).is_none());
    #[cfg(windows)]
    {
        for program in ["worker.com", "worker.v1.exe", "worker.v2.com"] {
            let file = dir.path().join(program);
            std::fs::write(&file, b"resolution only").unwrap();
            let (found, _) =
                resolve_worker_exe(&format!("\"{}\"", file.with_extension("").display())).unwrap();
            assert_eq!(std::path::Path::new(&found), file);
        }
        let extensionless = exe.with_extension("");
        assert!(resolve_worker_exe(&format!("\"{}\"", extensionless.display())).is_some());
    }
}

#[test]
fn empty_structure_and_unsupported_families_do_not_offer_a_calculation() {
    use super::super::BackendFamily;
    for family in BackendFamily::ALL {
        let cfg = ComputeConfig {
            family,
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        };
        for local in [false, true] {
            assert!(
                cfg.unavailability_for_structure(&Structure::empty(), local)
                    .unwrap()
                    .contains("Add atoms")
            );
        }
        assert_eq!(
            family.unavailability(true).is_none(),
            matches!(family, BackendFamily::Mlip | BackendFamily::ForceField)
        );
    }
    assert_eq!(
        BackendFamily::Xtb.unavailability(false).is_none(),
        reshiki_xtb_worker::INCLUDED
    );
    assert!(BackendFamily::ForceField.unavailability(false).is_none());
}
