use arpeg_core::{
    Selection,
    capture::{MidiEvent, Profile},
    gesture::Tick,
    history::HistoryArpeggiator,
};

fn event(tick: i64, ordinal: u32, data: &[u8]) -> MidiEvent {
    MidiEvent {
        tick,
        ordinal,
        data: data.to_vec(),
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn history_eviction_preserves_held_notes_and_controller_provenance() {
    use arpeg_core::bank::{CaptureBank, CaptureMode};
    let mut bank = CaptureBank::new(
        CaptureMode::History(1),
        Selection::Ascending,
        false,
        Profile::default(),
    )
    .unwrap();
    bank.accept(event(0, 0, &[176, 2, 80])).unwrap();
    for (tick, key) in [(1, 60), (3, 64)] {
        bank.accept(event(tick, 0, &[144, key, 90])).unwrap();
        bank.accept(event(tick + 1, 0, &[128, key, 0])).unwrap();
    }
    bank.accept(event(5, 0, &[144, 67, 90])).unwrap();
    for tick in 6..4200 {
        bank.accept(event(tick, 0, &[177, 1, 0])).unwrap();
    }
    bank.accept(event(4200, 0, &[128, 67, 20])).unwrap();
    bank.advance(4200).unwrap();
    bank.publish_step();
    assert_eq!(bank.published[0].note_id, "note-2");
    let phrase = bank.source("live").unwrap();
    let ids = phrase
        .notes
        .iter()
        .map(|n| n.note_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["note-1", "note-2"]);
    assert!(phrase.events.len() < 120);
    let note = phrase.notes.last().unwrap();
    assert_eq!(phrase.events[note.onset_event].data, [144, 67, 90]);
    assert_eq!(
        phrase.events[note.release_event.unwrap()].data,
        [128, 67, 20]
    );
    let breath = note.entry_state["breath"].source_event.unwrap();
    assert_eq!(phrase.events[breath].data, [176, 2, 80]);
    bank.accept(event(4201, 0, &[144, 70, 90])).unwrap();
    bank.accept(event(4202, 0, &[128, 70, 0])).unwrap();
    bank.advance(4202).unwrap();
    bank.publish_step();
    assert_eq!(bank.published[0].note_id, "note-3");
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn completed_wind_note_plays_on_next_step_with_fitted_breath() {
    let mut arp = HistoryArpeggiator::new(
        arpeg_core::bank::CaptureMode::History(8),
        Selection::Ascending,
        true,
        Tick::new(1, 4),
        Tick::new(4, 5),
        Profile::default(),
        false,
    )
    .unwrap();
    arp.accept(event(0, 0, &[176, 2, 0])).unwrap();
    arp.accept(event(0, 1, &[144, 60, 100])).unwrap();
    assert!(arp.before(Tick::new(8, 400), 8).unwrap().is_empty());
    arp.accept(event(8, 0, &[176, 2, 80])).unwrap();
    arp.before(Tick::new(50, 400), 50).unwrap();
    arp.accept(event(50, 0, &[128, 60, 20])).unwrap();
    let output = arp.advance(Tick::new(100, 400), 100).unwrap();
    assert_eq!(
        output
            .iter()
            .map(|event| (event.at, event.data.clone()))
            .collect::<Vec<_>>(),
        [
            (Tick::new(1, 4), vec![176, 2, 0]),
            (Tick::new(1, 4), vec![144, 60, 100]),
        ]
    );
    assert_eq!(arp.bank.revision, 1);
    let expression = arp.advance(Tick::new(113, 400), 113).unwrap();
    assert_eq!(expression.len(), 1);
    assert_eq!(expression[0].at, Tick::new(141, 500));
    assert_eq!(expression[0].data, [176, 2, 80]);
    assert_eq!(
        arp.advance(Tick::new(180, 400), 180)
            .unwrap()
            .iter()
            .map(|event| event.data.clone())
            .collect::<Vec<_>>(),
        [vec![128, 60, 20]]
    );
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn channel_one_handoff_cancels_old_controls_and_releases_owned_note() {
    let mut arp = HistoryArpeggiator::new(
        arpeg_core::bank::CaptureMode::History(8),
        Selection::Ascending,
        true,
        Tick::new(1, 4),
        Tick::from_integer(2),
        Profile::default(),
        false,
    )
    .unwrap();
    arp.accept(event(0, 0, &[144, 60, 100])).unwrap();
    arp.before(Tick::new(50, 400), 50).unwrap();
    arp.accept(event(50, 0, &[128, 60, 0])).unwrap();
    assert_eq!(
        arp.advance(Tick::new(100, 400), 100)
            .unwrap()
            .iter()
            .map(|event| event.data.clone())
            .collect::<Vec<_>>(),
        [vec![144, 60, 100]]
    );
    let at_200 = arp.advance(Tick::new(200, 400), 200).unwrap();
    assert_eq!(
        at_200
            .iter()
            .map(|event| event.data.clone())
            .collect::<Vec<_>>(),
        [vec![128, 60, 0], vec![144, 60, 100]]
    );
    assert_eq!(
        arp.clear(Tick::new(250, 400), 250)
            .unwrap()
            .iter()
            .map(|event| event.data.clone())
            .collect::<Vec<_>>(),
        [vec![128, 60, 0]]
    );
    assert!(arp.advance(Tick::new(350, 400), 350).unwrap().is_empty());
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn late_input_after_a_published_step_is_rejected() {
    let mut arp = HistoryArpeggiator::new(
        arpeg_core::bank::CaptureMode::History(8),
        Selection::Ascending,
        true,
        Tick::new(1, 4),
        Tick::from_integer(1),
        Profile::default(),
        false,
    )
    .unwrap();
    arp.advance(Tick::new(0, 400), 0).unwrap();
    assert!(arp.accept(event(0, 0, &[144, 60, 100])).is_err());
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn clear_forgets_old_notes_but_keeps_capturing_new_ones() {
    let mut arp = HistoryArpeggiator::new(
        arpeg_core::bank::CaptureMode::History(8),
        Selection::Ascending,
        true,
        Tick::new(1, 4),
        Tick::new(4, 5),
        Profile::default(),
        false,
    )
    .unwrap();
    arp.accept(event(0, 0, &[144, 60, 100])).unwrap();
    arp.before(Tick::new(50, 400), 50).unwrap();
    arp.accept(event(50, 0, &[128, 60, 0])).unwrap();
    assert_eq!(
        arp.advance(Tick::new(100, 400), 100).unwrap()[0].data,
        [144, 60, 100]
    );
    assert_eq!(
        arp.clear(Tick::new(150, 400), 150).unwrap()[0].data,
        [128, 60, 0]
    );
    assert!(arp.advance(Tick::new(200, 400), 200).unwrap().is_empty());
    arp.accept(event(210, 0, &[144, 64, 90])).unwrap();
    arp.before(Tick::new(230, 400), 230).unwrap();
    arp.accept(event(230, 0, &[128, 64, 0])).unwrap();
    assert_eq!(
        arp.advance(Tick::new(300, 400), 300).unwrap()[0].data,
        [144, 64, 90]
    );
}

#[test]
fn phrase_budget_includes_held_expression_references_and_reclaims_undo() {
    use arpeg_core::{
        bank::{CaptureBank, CaptureMode},
        capture::Overlap,
    };
    let profile = Profile {
        overlap: Overlap::Independent,
        ..Profile::default()
    };
    let mut bank =
        CaptureBank::new(CaptureMode::Phrase, Selection::Ascending, false, profile).unwrap();
    bank.record("first", profile).unwrap();
    let mut payload = vec![0; 16 * 1024 * 1024 - 24];
    payload[0] = 0xf0;
    *payload.last_mut().unwrap() = 0xf7;
    bank.accept(MidiEvent {
        tick: 0,
        ordinal: 0,
        data: payload,
    })
    .unwrap();
    bank.commit(1, true).unwrap();
    bank.record("next", profile).unwrap();
    bank.accept(event(2, 0, &[144, 60, 90])).unwrap();
    bank.accept(event(2, 1, &[144, 64, 90])).unwrap();
    assert!(
        bank.accept(event(3, 0, &[176, 2, 80]))
            .unwrap_err()
            .contains("payload")
    );
    bank.undo().unwrap();
    bank.accept(event(3, 0, &[176, 2, 80])).unwrap();
    bank.commit(4, false).unwrap();
    assert!(
        bank.source("next")
            .unwrap()
            .notes
            .iter()
            .all(|n| n.expression_events == [2])
    );
}
