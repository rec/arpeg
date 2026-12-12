use arpeg_core::{Beat, rhythm::Rhythm};
use serde_json::Value;

#[test]
fn large_ratios_reduce_before_narrowing() {
    use arpeg_core::{
        clock::{ClockMode, TransportClock},
        parse_ratio,
    };
    assert_eq!(
        parse_ratio("-9223372036854775808/-2"),
        Ok((1_i64 << 62).into())
    );
    assert!(parse_ratio("-9223372036854775808/-1").is_err());
    assert!(parse_ratio("1/-9223372036854775808").is_err());
    let mut clock = TransportClock::new(ClockMode::Internal, 1000, 100).unwrap();
    clock.initialize(0);
    assert_eq!(
        clock.advance(10_000_000_000_000_000),
        Ok(Beat::new(500_000_000_000, 3))
    );
}

#[test]
fn large_steps_advance_exactly_or_fail_without_wrapping() {
    use arpeg_core::{
        Bank, Selection,
        chance::Chance,
        engine::{Arpeggiator, Retrigger},
        rhythm::{StepPatterns, grid_duration},
        timing_ports::TimingPorts,
        token::TokenPorts,
    };
    let step = Beat::from_integer(1_i64 << 62);
    let swing = Beat::new(1, 2);
    assert_eq!(grid_duration(step, swing, 0, None), Ok(step));
    assert!(grid_duration(1.into(), swing, 0, Some(&[i64::MAX.into(), 1.into()])).is_err());
    let rhythm = Rhythm::Grid {
        step,
        swing,
        groove: None,
    };
    let patterns = StepPatterns {
        gates: vec![2.into()],
        ..Default::default()
    };
    assert!(rhythm.decide_step(0, 1.into(), &patterns).is_err());
    let mut engine = Arpeggiator::new(
        Bank::Held,
        Selection::Played,
        rhythm,
        TokenPorts {
            timing: TimingPorts::new(1.into(), 1.into()),
        },
        Retrigger::OnEmpty,
        Chance::default(),
    )
    .unwrap();
    engine.press(0.into(), 1, 1, 1).unwrap();
    assert!(!engine.advance(0.into()).unwrap().is_empty());
    assert!(engine.advance(step).is_err());
}
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn euclidean_rotations_match_canonical_masks() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../conformance/euclidean.json")).unwrap();
    for rotation in -8_i64..16 {
        let rhythm = Rhythm::Euclidean {
            groove: None,
            cycles: None,
            swing: arpeg_core::Beat::new(1, 2),
            step: Beat::new(1, 4),
            steps: 8,
            pulses: 3,
            rotation,
        };
        let actual: String = (0..16)
            .map(|i| if rhythm.allows_step(i) { '1' } else { '0' })
            .collect();
        assert_eq!(
            (0..16)
                .filter(|i| rhythm.starts_cycle(*i))
                .collect::<Vec<_>>(),
            [0, 8]
        );
        let expected = fixture["masks"][rotation.rem_euclid(8) as usize]
            .as_str()
            .unwrap()
            .repeat(2);
        assert_eq!(actual, expected);
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn euclidean_pulse_counts_and_spacing() {
    for steps in 1..=16 {
        for pulses in 0..=steps {
            for rotation in 0..steps {
                let rhythm = Rhythm::Euclidean {
                    groove: None,
                    cycles: None,
                    swing: arpeg_core::Beat::new(1, 2),
                    step: Beat::new(1, 3),
                    steps,
                    pulses,
                    rotation,
                };
                let hits: Vec<_> = (0..steps).filter(|i| rhythm.allows_step(*i)).collect();
                assert_eq!(hits.len() as i64, pulses);
                if !hits.is_empty() {
                    let gaps: Vec<_> = hits
                        .iter()
                        .zip(hits.iter().skip(1).copied().chain([hits[0] + steps]))
                        .map(|(a, b)| b - a)
                        .collect();
                    assert!(gaps.iter().max().unwrap() - gaps.iter().min().unwrap() <= 1);
                }
            }
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn invalid_euclidean_masks_are_rejected_before_playback() {
    for (steps, pulses) in [(0, 0), (-1, 0), (8, -1), (8, 9)] {
        let rhythm = Rhythm::Euclidean {
            groove: None,
            cycles: None,
            swing: arpeg_core::Beat::new(1, 2),
            step: Beat::new(1, 4),
            steps,
            pulses,
            rotation: 0,
        };
        assert!(rhythm.validate().is_err());
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn seeking_finds_swung_opportunities_instead_of_straight_grid_positions() {
    use arpeg_core::rhythm::grid_position;
    for (at, index, expected) in [
        (Beat::new(1, 4), 1, Beat::new(1, 3)),
        (Beat::new(1, 3), 1, Beat::new(1, 3)),
        (Beat::new(2, 5), 2, Beat::new(1, 2)),
        (Beat::new(1, 2), 2, Beat::new(1, 2)),
        (Beat::new(3, 5), 3, Beat::new(5, 6)),
    ] {
        assert_eq!(
            grid_position(Beat::new(1, 4), Beat::new(2, 3), at, None).unwrap(),
            (index, expected)
        );
    }
}
