use arpeg_core::rhythm::Rhythm;
use arpeg_core::{Bank, Beat, HeldNote, Selection, render_held};
use serde_json::Value;

#[test]
fn sparse_render_keeps_absolute_phase_and_clips_at_the_first_gap() {
    // Many short notes fall entirely between opportunities after a long rest.
    let mut notes: Vec<_> = (0..50_000)
        .map(|i| HeldNote {
            id: "between",
            key: 60,
            onset: Beat::new(1_800_001 + 2 * i, 2),
            release: Beat::new(3_600_003 + 4 * i, 4),
        })
        .collect();
    notes.push(HeldNote {
        id: "last",
        key: 62,
        onset: Beat::new(1_900_001, 2),
        release: Beat::new(3_800_005, 4),
    });
    let rendered = render_held(
        &notes,
        Bank::Held,
        Selection::Played,
        Rhythm::Euclidean {
            step: 1.into(),
            swing: Beat::new(1, 2),
            groove: None,
            steps: 2,
            pulses: 1,
            rotation: 1,
            cycles: None,
        },
        1.into(),
        950_002.into(),
    )
    .unwrap();
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].onset, Beat::from_integer(950_001));
    assert_eq!(rendered[0].gate_end, Beat::new(3_800_005, 4));
    assert_eq!(rendered[0].bank_revision, 50_001);
}

fn ratio(text: &str) -> Beat {
    match text.split_once('/') {
        Some((numerator, denominator)) => Beat::new(
            numerator.parse().expect("rational numerator"),
            denominator.parse().expect("rational denominator"),
        ),
        None => Beat::from_integer(text.parse().expect("rational integer")),
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn euclidean_renderer_matches_shared_exact_trace() {
    let notes = ["c", "e", "g"]
        .into_iter()
        .zip([60, 64, 67])
        .map(|(id, key)| HeldNote {
            id,
            key,
            onset: Beat::from_integer(0),
            release: Beat::from_integer(2),
        })
        .collect::<Vec<_>>();
    let occurrences = render_held(
        &notes,
        Bank::Held,
        Selection::Ascending,
        Rhythm::Euclidean {
            groove: None,
            cycles: None,
            swing: arpeg_core::Beat::new(1, 2),
            step: Beat::new(1, 4),
            steps: 8,
            pulses: 3,
            rotation: 0,
        },
        Beat::new(4, 5),
        Beat::from_integer(2),
    )
    .unwrap();
    let actual: Vec<_> = occurrences
        .iter()
        .map(|o| {
            vec![
                o.source_id.to_owned(),
                o.onset.to_string(),
                o.gate_end.to_string(),
            ]
        })
        .collect();
    let fixture: Value =
        serde_json::from_str(include_str!("../../../conformance/euclidean.json")).unwrap();
    let expected: Vec<Vec<String>> = serde_json::from_value(fixture["rendered"].clone()).unwrap();
    assert_eq!(actual, expected);
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn held_chord_matches_shared_exact_trace() {
    for (fixture, selection, expected_name) in [
        (
            include_str!("../../../conformance/held-chord.json"),
            Selection::Ascending,
            "expected",
        ),
        (
            include_str!("../../../conformance/held-chord.json"),
            Selection::Descending,
            "expected_descending",
        ),
        (
            include_str!("../../../conformance/played-order.json"),
            Selection::Played,
            "expected",
        ),
        (
            include_str!("../../../conformance/played-order.json"),
            Selection::ReversePlayed,
            "expected_reverse",
        ),
        (
            include_str!("../../../conformance/latched-replace.json"),
            Selection::Played,
            "expected",
        ),
        (
            include_str!("../../../conformance/latched-toggle.json"),
            Selection::Ascending,
            "expected",
        ),
    ] {
        let case: Value = serde_json::from_str(fixture).expect("shared fixture");
        let phrase = &case["phrase"];
        let tempo = ratio(case["tempo"]["points"][0]["bpm"].as_str().expect("tempo"));
        let rate = phrase["timebase"]["rate"]["numerator"]
            .as_i64()
            .expect("tick rate");
        let notes: Vec<_> = phrase["notes"]
            .as_array()
            .expect("source notes")
            .iter()
            .map(|note| {
                let at =
                    |field| Beat::new(note[field].as_i64().expect("note tick"), rate) * tempo / 60;
                HeldNote {
                    id: note["note_id"].as_str().expect("note identity"),
                    key: note["key"].as_i64().expect("note key") as i32,
                    onset: at("onset_tick"),
                    release: at("gate_end_tick"),
                }
            })
            .collect();
        let step = ratio(
            case["profile"]["body"]["rhythm"]["step"]
                .as_str()
                .expect("grid step")
                .strip_suffix(" beat")
                .expect("beat unit"),
        );
        let through = ratio(case["through"].as_str().expect("render horizon"));
        let bank = match case["profile"]["body"]["bank"]["update"].as_str() {
            Some("replace") => Bank::LatchedReplace,
            Some("add") => Bank::LatchedAdd,
            Some("toggle") => Bank::LatchedToggle,
            _ => Bank::Held,
        };
        let occurrences = render_held(
            &notes,
            bank,
            selection,
            Rhythm::Grid {
                groove: None,
                step,
                swing: Beat::new(1, 2),
            },
            Beat::new(4, 5),
            through,
        )
        .expect("held arp");
        let actual: Vec<_> = occurrences
            .iter()
            .map(|occurrence| {
                vec![
                    occurrence.source_id.to_owned(),
                    occurrence.onset.to_string(),
                    occurrence.gate_end.to_string(),
                ]
            })
            .collect();
        let expected: Vec<Vec<String>> =
            serde_json::from_value(case[expected_name].clone()).expect("expected occurrence trace");
        assert_eq!(actual, expected);
        assert_eq!(occurrences.len(), expected.len());
        assert!(
            occurrences
                .windows(2)
                .all(|window| window[0].trigger_id != window[1].trigger_id)
        );
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn overlapping_notes_stay_latched_after_release() {
    let notes = [
        HeldNote {
            id: "c",
            key: 60,
            onset: Beat::from_integer(0),
            release: Beat::from_integer(2),
        },
        HeldNote {
            id: "g",
            key: 67,
            onset: Beat::new(1, 4),
            release: Beat::from_integer(2),
        },
        HeldNote {
            id: "e",
            key: 64,
            onset: Beat::new(1, 2),
            release: Beat::from_integer(2),
        },
    ];
    for (bank, expected) in [
        (Bank::LatchedReplace, ["e", "c"]),
        (Bank::LatchedAdd, ["e", "c"]),
    ] {
        let occurrences = render_held(
            &notes,
            bank,
            Selection::Played,
            Rhythm::Grid {
                groove: None,
                swing: arpeg_core::Beat::new(1, 2),
                step: Beat::new(1, 4),
            },
            Beat::new(4, 5),
            Beat::new(5, 2),
        )
        .expect("latched arp");
        let tail: Vec<_> = occurrences
            .iter()
            .rev()
            .take(2)
            .map(|o| o.source_id)
            .rev()
            .collect();
        assert_eq!(tail, expected);
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn finite_euclidean_rendering_preserves_the_final_gate() {
    let notes = [HeldNote {
        id: "a",
        key: 60,
        onset: Beat::from_integer(0),
        release: Beat::from_integer(2),
    }];
    let occurrences = render_held(
        &notes,
        Bank::Held,
        Selection::Ascending,
        Rhythm::Euclidean {
            groove: None,
            cycles: Some(1),
            steps: 2,
            pulses: 2,
            rotation: 0,
            step: Beat::new(1, 4),
            swing: Beat::new(1, 2),
        },
        Beat::from_integer(2),
        Beat::from_integer(2),
    )
    .unwrap();
    assert_eq!(
        occurrences.iter().map(|o| o.onset).collect::<Vec<_>>(),
        [Beat::from_integer(0), Beat::new(1, 4)]
    );
    assert_eq!(occurrences.last().unwrap().gate_end, Beat::new(3, 4));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn file_rendering_includes_an_early_grooved_start_before_the_horizon() {
    let notes = [HeldNote {
        id: "a",
        key: 60,
        onset: Beat::from_integer(0),
        release: Beat::from_integer(2),
    }];
    let events = render_held(
        &notes,
        Bank::Held,
        Selection::Ascending,
        Rhythm::Grid {
            step: Beat::new(1, 4),
            swing: Beat::new(1, 2),
            groove: Some(vec![1.into(), 3.into()]),
        },
        Beat::new(4, 5),
        Beat::new(1, 5),
    )
    .unwrap();
    assert_eq!(
        events.iter().map(|e| e.onset).collect::<Vec<_>>(),
        [Beat::from_integer(0), Beat::new(1, 8)]
    );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn transition_selection_requires_live_playback() {
    let result = render_held(
        &[],
        Bank::Held,
        Selection::Transition(arpeg_core::Transition {
            weights: vec![vec![1]],
            missing_weight: 1,
            start_random: false,
            uniform_when_blocked: false,
        }),
        Rhythm::Grid {
            step: Beat::new(1, 4),
            swing: Beat::new(1, 2),
            groove: None,
        },
        Beat::new(4, 5),
        Beat::from_integer(1),
    );
    assert_eq!(
        result.unwrap_err(),
        "transition selection currently requires live input"
    );
}
