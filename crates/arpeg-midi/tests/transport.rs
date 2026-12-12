use arpeg_core::{
    Beat,
    clock::{ClockMode, ClockObservation, TransportClock},
};
use arpeg_midi::{
    parse_profile,
    player::{InputSource, MidiPlayer},
};

#[test]
fn clock_counts_each_pulse_even_in_one_packet() {
    for group in [1, 5, 25] {
        let mut clock = TransportClock::new(ClockMode::External, 120, 500_000).unwrap();
        clock.accept(0, &[0xfa]).unwrap();
        for i in 0..25 {
            clock.accept(i / group * 1000, &[0xf8]).unwrap();
        }
        assert_eq!(clock.beat, Beat::from_integer(1));
    }
}

#[test]
fn external_clock_continues_and_stops_with_a_full_observation_history() {
    let mut clock = TransportClock::new(ClockMode::External, 120, 500_000).unwrap();
    clock.accept(0, &[0xfa]).unwrap();
    clock.accept(0, &[0xf8]).unwrap();
    clock
        .observations
        .resize_with(1_000_000, || ClockObservation {
            at_us: 0,
            data: Vec::new(),
        });
    clock.accept(20_833, &[0xf8]).unwrap();
    assert!(clock.active());
    assert_eq!(clock.beat, Beat::new(1, 24));
    clock.accept(20_834, &[0xfc]).unwrap();
    assert!(!clock.active());
    assert_eq!(clock.observations.len(), 1_000_000);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn rejects_incomplete_input_and_still_stops_after_oversized_catch_up() {
    let profile = include_str!("../../../conformance/up.toml");
    let mut player = MidiPlayer::new(
        parse_profile(profile, None).unwrap(),
        ClockMode::Internal,
        120,
        500_000,
    )
    .unwrap();
    for data in [
        &[][..],
        &[0xd0],
        &[0xe0, 0],
        &[0xf2, 0],
        &[0xd0, 64, 0],
        &[0xe0, 0, 64, 0],
        &[0xb0, 2, 64, 0],
        &[0xf8, 0xfc],
        &[0xf0, 1],
    ] {
        assert!(player.accept(0, data, InputSource::Both).is_err());
    }
    assert!(player.clock.observations.is_empty());
    assert!(player.clock.accept(0, &[0xf2, 0]).is_err());
    player
        .accept(0, &[144, 60, 100], InputSource::Both)
        .unwrap();
    assert_eq!(player.advance(0).unwrap(), [vec![144, 60, 100]]);
    assert!(
        player
            .advance(10_000_000_000)
            .unwrap_err()
            .contains("catch-up")
    );
    assert_eq!(player.stop(10_000_000_000).unwrap(), [vec![128, 60, 0]]);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn transport_matches_shared_exact_wire_traces() {
    for text in [
        include_str!("../../../conformance/transport.toml"),
        include_str!("../../../conformance/performance.toml"),
        include_str!("../../../conformance/phrase.toml"),
    ] {
        let traces: toml::Value = toml::from_str(text).unwrap();
        for case in traces["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let text = match case["profile"].as_str().unwrap() {
                "up" => include_str!("../../../conformance/up.toml"),
                "history-wind" => include_str!("../../../conformance/history-wind.toml"),
                "live-wind" => include_str!("../../../conformance/live-wind.toml"),
                "history-live-wind" => include_str!("../../../conformance/history-live-wind.toml"),
                "phrase-wind" => include_str!("../../../conformance/phrase-wind.toml"),
                _ => panic!("unknown profile"),
            };
            let mode = if case["mode"].as_str() == Some("internal") {
                ClockMode::Internal
            } else {
                ClockMode::External
            };
            for poll_us in [None, Some(1000)] {
                let mut player = MidiPlayer::new(
                    parse_profile(text, None).unwrap(),
                    mode,
                    120,
                    case.get("timeout_us")
                        .and_then(toml::Value::as_integer)
                        .unwrap_or(500_000),
                )
                .unwrap();
                let mut previous_at = 0;
                for action in case["actions"].as_array().unwrap() {
                    let at = action["at"].as_integer().unwrap();
                    let mut output = Vec::new();
                    if let Some(poll_us) = poll_us {
                        let mut tick = previous_at + poll_us;
                        while tick < at {
                            output.extend(player.advance(tick).unwrap());
                            tick += poll_us;
                        }
                    }
                    output.extend(if let Some(data) = action.get("data") {
                        let data: Vec<u8> = data
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v.as_integer().unwrap().try_into().unwrap())
                            .collect();
                        let source = match action.get("source").and_then(toml::Value::as_str) {
                            Some("notes") => InputSource::Notes,
                            Some("clock") => InputSource::Clock,
                            _ => InputSource::Both,
                        };
                        player.accept(at, &data, source).unwrap()
                    } else if let Some(bpm) = action.get("tempo") {
                        player
                            .set_tempo(at, bpm.as_integer().unwrap().try_into().unwrap())
                            .unwrap()
                    } else if let Some(command) = action.get("capture") {
                        player.capture(at, command.as_str().unwrap()).unwrap()
                    } else if action.get("clear").is_some() {
                        player.clear(at).unwrap()
                    } else {
                        player.advance(at).unwrap()
                    });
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
                    let beat: Beat = action["beat"].as_str().unwrap().parse().unwrap();
                    assert_eq!(output, expected, "{name}: {action}");
                    assert_eq!(player.clock.beat, beat, "{name}: {action}");
                    if let Some(state) = action.get("state") {
                        let state = state.as_array().unwrap();
                        assert_eq!(
                            player.capture_state(),
                            Some((
                                state[0].as_bool().unwrap(),
                                state[1].as_integer().unwrap() as usize,
                                state[2].as_integer().unwrap() as usize
                            )),
                            "{name}: {action}"
                        );
                    }
                    assert_eq!(
                        player.clock.active(),
                        action["active"].as_bool().unwrap(),
                        "{name}: {action}"
                    );
                    previous_at = at;
                }
            }
        }
    }
}
