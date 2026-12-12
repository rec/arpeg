use arpeg_core::ports::{
    OutputPort, PerformancePorts, PitchBoundary, PitchRegister, ScaleMapping, ScaleTransform,
};

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn invalid_scales_and_extreme_register_inputs_do_not_wrap() {
    let mut scale = ScaleTransform {
        offset: 0,
        period: 0,
        intervals: vec![0],
        degrees: 0,
        mapping: ScaleMapping::Nearest,
    };
    assert_eq!(scale.map_pitch(60), None);
    scale.period = 12;
    scale.intervals.clear();
    assert_eq!(scale.map_pitch(60), None);

    let mut ports = PerformancePorts::new(1.into(), 1.into());
    ports.register_limits = Some(PitchRegister::new(60, 71, PitchBoundary::Fold).unwrap());
    assert_eq!(ports.realize_pitch(i128::MIN).unwrap().unwrap().key, 64);
    ports.transposition = 1;
    assert!(ports.realize_pitch(i128::MAX).is_err());
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn capture_publication_reserves_its_whole_step_and_reports_exhaustion() {
    let mut ports = PerformancePorts::new("4/5".parse().unwrap(), 1.into());
    for index in 0..2047 {
        assert!(ports.begin_step(index.into(), index, 0, false, false));
        ports.outcome(false);
    }
    assert!(!ports.begin_step(2047.into(), 2047, 1, true, false));
    let batch = ports.take_events();
    assert!(batch.exhausted);
    assert_eq!(batch.events.len(), 4094);
    assert!(
        batch
            .events
            .iter()
            .all(|e| e.port != OutputPort::CaptureReady)
    );
    assert!(ports.begin_step(2048.into(), 2048, 1, false, false));
    ports.outcome(false);
    assert_eq!(
        ports
            .take_events()
            .events
            .iter()
            .map(|e| e.port)
            .collect::<Vec<_>>(),
        [OutputPort::Step, OutputPort::Rest]
    );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn cycle_notifications_share_step_capacity_and_are_not_replayed() {
    let mut ports = PerformancePorts::new("4/5".parse().unwrap(), 1.into());
    for index in 0..2047 {
        assert!(ports.begin_step(index.into(), index, 0, false, false));
        ports.outcome(false);
    }
    assert!(!ports.begin_step(2047.into(), 2047, 1, false, true));
    let batch = ports.take_events();
    assert!(batch.exhausted);
    assert_eq!(batch.events.len(), 4094);
    assert!(batch.events.iter().all(|e| e.port != OutputPort::Cycle));
    assert!(ports.begin_step(2048.into(), 2048, 1, true, true));
    ports.outcome(false);
    assert_eq!(
        ports
            .take_events()
            .events
            .iter()
            .map(|e| e.port)
            .collect::<Vec<_>>(),
        [
            OutputPort::CaptureReady,
            OutputPort::Cycle,
            OutputPort::Step,
            OutputPort::Rest
        ]
    );
}
