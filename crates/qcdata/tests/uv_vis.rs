use reshiki_qcdata::{
    ExcitedState,
    uv_vis::{Broadening, LineShape, broaden},
};

const HC: f64 = 1_239.841_984_332;

fn state(energy_ev: f64, oscillator_strength: Option<f64>) -> ExcitedState {
    ExcitedState {
        index: 1,
        label: None,
        multiplicity: None,
        energy_ev,
        wavelength_nm: Some(HC / energy_ev),
        oscillator_strength,
        transition_dipole_e_bohr: None,
        rotatory_strength_1e40_cgs: None,
        rotatory_strength_velocity_1e40_cgs: None,
        configurations: vec![],
        has_nto: false,
        ntos: Vec::new(),
    }
}

fn close(actual: f64, reference: f64) {
    assert!(
        (actual - reference).abs() <= 1e-8,
        "{actual} != {reference}"
    );
}

#[test]
fn gaussian_peak_uses_the_default_one_over_e_half_width() {
    let samples = [HC / 4.4, HC / 4.0, HC / 3.6];
    let spectrum = broaden(&[state(4.0, Some(0.4))], &samples, Broadening::default()).unwrap();
    let peak = 16_196.023_605_437_3;
    close(spectrum.curve[1].energy_ev, 4.0);
    close(spectrum.curve[1].molar_absorptivity, peak);
    close(
        spectrum.curve[0].molar_absorptivity,
        peak / std::f64::consts::E,
    );
    close(
        spectrum.curve[2].molar_absorptivity,
        peak / std::f64::consts::E,
    );
    close(spectrum.sticks[0].point.wavelength_nm, samples[1]);
    assert_eq!(spectrum.sticks[0].oscillator_strength, 0.4);
}

#[test]
fn lorentzian_sums_and_uses_half_width_at_half_maximum() {
    let spectrum = broaden(
        &[
            state(4.0, Some(0.2)),
            state(4.5, Some(0.2)),
            state(4.0, None),
        ],
        &[HC / 4.0],
        Broadening {
            shape: LineShape::Lorentzian,
            width_ev: 0.5,
        },
    )
    .unwrap();
    let peak = 1.306_297_4e8 * 0.2 / (0.5 * (1e7 / HC) * std::f64::consts::PI.sqrt());
    close(spectrum.curve[0].molar_absorptivity, 1.5 * peak);
    assert_eq!(spectrum.sticks.len(), 2);
    assert_eq!(spectrum.sticks[1].state, 1);
}

#[test]
fn csv_includes_samples_and_sticks_in_wavelength_order() {
    let spectrum = broaden(
        &[state(4.0, Some(1e-12))],
        &[330.0, 295.0],
        Broadening::default(),
    )
    .unwrap();
    let csv = spectrum.to_csv();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("wavelength_nm,energy_ev,molar_absorptivity_M-1_cm-1,oscillator_strength")
    );
    let rows: Vec<_> = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0][0], "295");
    assert!(rows[0][3].is_empty());
    assert_eq!(rows[1][1], "4");
    assert_eq!(rows[1][3].parse::<f64>().unwrap(), 1e-12);
    assert_eq!(rows[2][0], "330");
}

#[test]
fn invalid_grid_and_width_return_errors() {
    assert!(broaden(&[], &[0.0], Broadening::default()).is_err());
    assert!(
        broaden(
            &[],
            &[],
            Broadening {
                width_ev: f64::INFINITY,
                ..Broadening::default()
            }
        )
        .is_err()
    );
}

#[test]
fn dark_states_are_omitted_from_the_sticks() {
    let spectrum = broaden(&[state(4.0, Some(0.0))], &[HC / 4.0], Broadening::default()).unwrap();
    assert!(spectrum.sticks.is_empty());
    assert_eq!(spectrum.curve[0].molar_absorptivity, 0.0);
}

#[test]
fn lorentzian_far_tails_sum_every_transition() {
    // A thousand narrow bands from 5.8 to 6.2 eV, read far out at 450 nm.
    let states: Vec<_> = (0..1000)
        .map(|i| state(5.8 + 0.4 * f64::from(i) / 999., Some(0.1)))
        .collect();
    let options = Broadening {
        shape: LineShape::Lorentzian,
        width_ev: 0.05,
    };
    let spectrum = broaden(&states, &[450.], options).unwrap();
    let energy = HC / 450.;
    let width_cm = 0.05 * 1e7 / HC;
    let exact: f64 = states
        .iter()
        .map(|s| {
            let x = (energy - s.energy_ev) / 0.05;
            1.306_297_4e8 / width_cm * 0.1 / (std::f64::consts::PI.sqrt() * (1. + x * x))
        })
        .sum();
    let curve = spectrum.curve[0].molar_absorptivity;
    assert!((curve - exact).abs() <= 1e-9 * exact, "{curve} vs {exact}");
}
