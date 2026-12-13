use arpeg_core::{
    clock::ClockMode,
    ports::{InputPort, OutputPort, PortEvent},
};
use arpeg_envelfo::EnveLFOBridge;
use arpeg_midi::{
    parse_profile,
    player::{InputSource, MidiPlayer},
};
use engelfo::{
    envelope::{Envelope, Marker, Retrigger, Segment, Start},
    lfo::{LFO, Shape},
    patch::{
        Child, ClockMapping, Connection, ConnectionAction, Node, Output, Patch, Port, Seconds,
    },
    signal::Operator,
    time::Time,
};

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn composition_matches_python_wire_trace() {
    let trace: toml::Value = toml::from_str(include_str!(
        "../../../conformance/envelfo-composition.toml"
    ))
    .unwrap();
    for poll_us in [None, Some(1000)] {
        let mut player = MidiPlayer::new(
            parse_profile(trace["profile"].as_str().unwrap(), None).unwrap(),
            ClockMode::Internal,
            120,
            500_000,
        )
        .unwrap();
        let mut bridge = bridge(false);
        let mut previous = 0;
        for action in trace["actions"].as_array().unwrap() {
            let tick = action["at_us"].as_integer().unwrap();
            let mut output = vec![];
            if let Some(poll_us) = poll_us {
                let mut poll = previous + poll_us;
                while poll < tick {
                    output.extend(player.advance(poll).unwrap());
                    let batch = player.take_events();
                    assert!(!batch.exhausted);
                    assert!(!batch.events.iter().any(|e| e.port == OutputPort::Hit));
                    poll += poll_us;
                }
            }
            if let Some(data) = action.get("data") {
                for data in data.as_array().unwrap() {
                    let bytes: Vec<u8> = data
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_integer().unwrap().try_into().unwrap())
                        .collect();
                    output.extend(player.accept(tick, &bytes, InputSource::Both).unwrap());
                }
            }
            if action.get("stop").and_then(toml::Value::as_bool) == Some(true) {
                output.extend(player.stop(tick).unwrap());
            }
            player
                .schedule(
                    tick,
                    action
                        .get("tempo")
                        .map(|t| t.as_integer().unwrap().try_into().unwrap()),
                )
                .unwrap();
            let batch = player.take_events();
            assert!(!batch.exhausted);
            let at = Time::new(tick, 1_000_000).unwrap();
            for event in batch.events {
                bridge.receive(at, &event, &Seconds).unwrap();
            }
            let result = bridge
                .observe(
                    at,
                    at.checked_add(Time::new(1, 1000).unwrap()).unwrap(),
                    &Seconds,
                )
                .unwrap();
            for name in ["breath", "accent"] {
                assert!((result.values[name] - action[name].as_float().unwrap()).abs() < 1e-12);
            }
            output.extend(player.realize(&result.controls).unwrap());
            let expected: Vec<Vec<u8>> = action["output"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    a.as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_integer().unwrap().try_into().unwrap())
                        .collect()
                })
                .collect();
            assert_eq!(output, expected, "{action}");
            // The portable Rust continuation contract is Clone, not serialized JSON.
            bridge = bridge.clone();
            previous = tick;
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn pending_delivery_survives_clone_without_replaying_a_hit() {
    let mut bridge = bridge(true);
    bridge.receive(Time::ZERO, &hit(0), &Seconds).unwrap();
    bridge
        .observe(
            Time::new(1, 4).unwrap(),
            Time::new(3, 10).unwrap(),
            &Seconds,
        )
        .unwrap();
    assert_eq!(bridge.state.pending_count(), 1);
    let saved = bridge.clone();
    let mut restored = saved.clone();
    let expected = bridge
        .observe(
            Time::new(3, 10).unwrap(),
            Time::new(2, 5).unwrap(),
            &Seconds,
        )
        .unwrap();
    let actual = restored
        .observe(
            Time::new(3, 10).unwrap(),
            Time::new(2, 5).unwrap(),
            &Seconds,
        )
        .unwrap();
    assert_eq!(actual, expected);
    assert!((actual.values["captured"] - 0.6).abs() < 1e-12);
    assert_eq!(restored.state.pending_count(), 0);
    assert_eq!(saved.state.pending_count(), 1);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn same_time_hits_and_time_reversal_preserve_scheduler_contracts() {
    let mut bridge = bridge(false);
    bridge.receive(Time::ZERO, &hit(0), &Seconds).unwrap();
    bridge.receive(Time::ZERO, &hit(1), &Seconds).unwrap();
    let result = bridge
        .observe(Time::new(1, 8).unwrap(), Time::ONE, &Seconds)
        .unwrap();
    assert_eq!(result.values["accent"], 0.5);
    let saved = bridge.clone();
    assert!(bridge.receive(Time::ZERO, &hit(2), &Seconds).is_err());
    assert_eq!(bridge, saved);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn invalid_expression_does_not_commit_an_observation() {
    let mut definition = definition(false);
    if let Node::LFO { body, .. } = &mut definition.children[0].node {
        body.center = 0.0;
        body.depth = 1.0;
    }
    let state = definition
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let mut bridge = EnveLFOBridge::new(
        definition,
        state,
        "attack".into(),
        vec![(InputPort::Breath, "breath".into())],
        vec![],
    )
    .unwrap();
    let saved = bridge.clone();
    assert!(bridge.observe(Time::ZERO, Time::ONE, &Seconds).is_err());
    assert_eq!(bridge, saved);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn host_tempo_maps_each_child_without_a_second_clock() {
    struct HostClock;
    impl ClockMapping for HostClock {
        fn local_time(&self, child: &str, seconds: Time) -> Result<Time, engelfo::Error> {
            if child == "attack" {
                seconds.checked_mul(Time::from_integer(2))
            } else {
                Ok(seconds)
            }
        }
        fn host_time(&self, child: &str, local: Time) -> Result<Option<Time>, engelfo::Error> {
            Ok(Some(if child == "attack" {
                local.checked_div(Time::from_integer(2))?
            } else {
                local
            }))
        }
    }
    let definition = definition(false);
    let state = definition
        .initial(Time::ZERO, "patch", 0, None, &HostClock)
        .unwrap();
    let mut bridge = EnveLFOBridge::new(
        definition,
        state,
        "attack".into(),
        vec![
            (InputPort::Breath, "breath".into()),
            (InputPort::Pressure, "accent".into()),
        ],
        vec![],
    )
    .unwrap();
    bridge.receive(Time::ZERO, &hit(0), &HostClock).unwrap();
    let result = bridge
        .observe(
            Time::new(1, 16).unwrap(),
            Time::new(1, 8).unwrap(),
            &HostClock,
        )
        .unwrap();
    assert_eq!(result.values["breath"], 0.125);
    assert_eq!(result.values["accent"], 0.5);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn performance_controls_publish_on_the_next_step() {
    let trace: toml::Value = toml::from_str(include_str!(
        "../../../conformance/envelfo-performance.toml"
    ))
    .unwrap();
    for case in trace["cases"].as_array().unwrap() {
        let mut player = MidiPlayer::new(
            parse_profile(trace["profile"].as_str().unwrap(), None).unwrap(),
            ClockMode::Internal,
            120,
            500_000,
        )
        .unwrap();
        for (key, velocity) in [(60, 100), (64, 90), (67, 80)] {
            player
                .accept(0, &[144, key, velocity], InputSource::Both)
                .unwrap();
        }
        let mut bridge = performance_bridge(&[
            (InputPort::Gate, case["gate"].as_float().unwrap()),
            (InputPort::Density, case["density"].as_float().unwrap()),
            (
                InputPort::SelectionOffset,
                case["selection_offset"].as_float().unwrap(),
            ),
        ]);
        player.schedule(0, None).unwrap();
        let observation = bridge
            .observe(Time::ZERO, Time::new(1, 8).unwrap(), &Seconds)
            .unwrap();
        let first = player.realize(&observation.controls).unwrap();
        for (port, value) in &observation.step_controls {
            assert!(player.control(0, *port, *value).unwrap().is_empty());
        }
        bridge = bridge.clone();
        assert_eq!(
            bridge
                .observe(Time::new(1, 8).unwrap(), Time::new(1, 4).unwrap(), &Seconds)
                .unwrap()
                .step_controls,
            observation.step_controls,
        );
        let next = player.advance(125_000).unwrap();
        let stop = player.stop(187_500).unwrap();
        for (name, output) in [("first", first), ("next", next), ("stop", stop)] {
            let expected: Vec<Vec<u8>> = case[name]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    a.as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_integer().unwrap().try_into().unwrap())
                        .collect()
                })
                .collect();
            assert_eq!(output, expected, "{case}: {name}");
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn invalid_performance_sample_preserves_observation() {
    for (port, value) in [
        (InputPort::Gate, -0.5),
        (InputPort::Density, 1.5),
        (InputPort::SelectionOffset, 0.5),
        (InputPort::SelectionOffset, -(i64::MIN as f64)),
    ] {
        let mut bridge = performance_bridge(&[(port, value)]);
        let saved = bridge.clone();
        assert!(
            bridge
                .observe(Time::new(1, 8).unwrap(), Time::new(1, 4).unwrap(), &Seconds)
                .is_err()
        );
        assert_eq!(bridge, saved);
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn performance_mappings_require_unique_supported_ports_and_named_outputs() {
    for performance in [
        vec![(InputPort::Gate, "missing".into())],
        vec![(InputPort::Transposition, "breath".into())],
        vec![
            (InputPort::Gate, "breath".into()),
            (InputPort::Gate, "accent".into()),
        ],
    ] {
        let definition = definition(false);
        let state = definition
            .initial(Time::ZERO, "patch", 0, None, &Seconds)
            .unwrap();
        assert!(
            EnveLFOBridge::new(definition, state, "attack".into(), vec![], performance).is_err()
        );
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn performance_samples_follow_the_patch_clock() {
    let trace: toml::Value = toml::from_str(include_str!(
        "../../../conformance/envelfo-performance.toml"
    ))
    .unwrap();
    let definition = definition(false);
    let state = definition
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let mut bridge = EnveLFOBridge::new(
        definition,
        state,
        "attack".into(),
        vec![],
        vec![
            (InputPort::Gate, "breath".into()),
            (InputPort::Density, "breath".into()),
        ],
    )
    .unwrap();
    for action in trace["observations"].as_array().unwrap() {
        let at = Time::new(action["at_us"].as_integer().unwrap(), 1_000_000).unwrap();
        let observation = bridge
            .observe(
                at,
                at.checked_add(Time::new(1, 1000).unwrap()).unwrap(),
                &Seconds,
            )
            .unwrap();
        let expected = action["value"]
            .as_str()
            .unwrap()
            .parse::<arpeg_core::Beat>()
            .unwrap();
        assert_eq!(
            observation.step_controls,
            [(InputPort::Gate, expected), (InputPort::Density, expected)]
        );
    }
    let case = &trace["fractional_density"];
    let mut bridge =
        performance_bridge(&[(InputPort::Density, case["sample"].as_float().unwrap())]);
    let observation = bridge.observe(Time::ZERO, Time::ONE, &Seconds).unwrap();
    assert_eq!(
        observation.step_controls[0].1.to_string(),
        case["rust"].as_str().unwrap()
    );
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn selection_mapping_preserves_large_whole_ranks() {
    for value in [i64::MIN as f64, -(i64::MIN as f64) - 1024.0] {
        let mut bridge = performance_bridge(&[(InputPort::SelectionOffset, value)]);
        let observation = bridge.observe(Time::ZERO, Time::ONE, &Seconds).unwrap();
        assert_eq!(
            observation.step_controls[0].1,
            arpeg_core::Beat::from_integer(value as i64)
        );
    }
}

fn performance_bridge(values: &[(InputPort, f64)]) -> EnveLFOBridge {
    let mut definition = definition(false);
    let mut performance = vec![];
    for (index, (port, value)) in values.iter().enumerate() {
        let name = format!("control{index}");
        definition.children.push(Child {
            name: name.clone(),
            node: Node::Signal(Operator::Affine {
                input: "wave".into(),
                scale: 0.0,
                offset: *value,
            }),
        });
        definition.outputs.push(Output {
            name: name.clone(),
            source: name.clone(),
        });
        performance.push((*port, name));
    }
    let state = definition
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    EnveLFOBridge::new(definition, state, "attack".into(), vec![], performance).unwrap()
}

fn hit(index: i64) -> PortEvent {
    PortEvent {
        channel: 1,
        at: 0.into(),
        port: OutputPort::Hit,
        index,
        revision: 1,
    }
}

fn bridge(retained: bool) -> EnveLFOBridge {
    let definition = definition(retained);
    let state = definition
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    EnveLFOBridge::new(
        definition,
        state,
        "attack".into(),
        vec![
            (InputPort::Breath, "breath".into()),
            (InputPort::Pressure, "accent".into()),
        ],
        vec![],
    )
    .unwrap()
}

fn definition(retained: bool) -> Patch {
    let mut wave = LFO::new(Time::ONE).unwrap();
    wave.shape = Shape::Triangle;
    wave.center = 0.5;
    wave.depth = 0.5;
    let mut attack = Envelope::new(
        0.0,
        vec![Segment {
            duration: Some(Time::new(1, 4).unwrap()),
            to: 1.0,
            curve: 0.0,
            progress_table: None,
            approach: None,
        }],
    )
    .unwrap();
    attack.start = Start::Event;
    attack.retrigger = Retrigger::Initial;
    let mut definition = Patch {
        children: vec![
            Child {
                name: "wave".into(),
                node: Node::LFO {
                    body: wave,
                    markers: if retained {
                        vec![Marker {
                            name: "tick".into(),
                            position: Time::new(1, 4).unwrap(),
                        }]
                    } else {
                        vec![]
                    },
                },
            },
            Child {
                name: "attack".into(),
                node: Node::Envelope(attack),
            },
        ],
        outputs: vec![
            Output {
                name: "breath".into(),
                source: "wave".into(),
            },
            Output {
                name: "accent".into(),
                source: "attack".into(),
            },
        ],
        event_outputs: vec![],
        connections: vec![],
    };
    if retained {
        definition.children.push(Child {
            name: "held".into(),
            node: Node::Signal(Operator::Latch("wave".into())),
        });
        definition.outputs.push(Output {
            name: "captured".into(),
            source: "held".into(),
        });
        definition.connections.push(Connection {
            source: Port {
                child: "wave".into(),
                port: "tick".into(),
            },
            target: "held".into(),
            action: ConnectionAction::Capture,
            every: 1,
            offset: 0,
            probability: 1.0,
            delay: Time::new(1, 20).unwrap(),
        });
    }
    definition
}
