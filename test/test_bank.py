from fractions import Fraction

import pytest
from ufor.arpeggiator import StepPatterns
from ufor.events import MidiEvent
from ufor.time import Timebase

from arpeg.bank import BankNote, CaptureBank
from arpeg.capture import MidiCaptureProfile
from arpeg.gesture import MidiGestureRenderer, MidiPlacement
from arpeg.history import LiveHistoryArpeggiator


@pytest.mark.parametrize(
    "selection, after_edit",
    [
        (
            {
                "kind": "transition",
                "weights": [[0, 1, 0], [0, 0, 1], [1, 0, 0]],
                "missing_weight": 0,
            },
            "low",
        ),
        ({"kind": "interval_envelope", "ranges": [{"min": 1, "max": 1}]}, "g"),
        (
            {
                "kind": "grammar",
                "axiom": ["A", "B", "C"],
                "terminals": {"A": 0, "B": 1, "C": 2},
            },
            "e",
        ),
    ],
)
@pytest.mark.parametrize("retrigger", [False, True])
def test_captured_selectors_preserve_identity_or_retrigger_on_edits(
    selection: dict[str, object], after_edit: str, retrigger: bool
) -> None:
    bank = CaptureBank.model_validate(
        {"mode": "phrase", "selection": selection, "retrigger_on_edit": retrigger}
    )
    bank.record("chord", _timebase(), MidiCaptureProfile())
    for i, key in enumerate([60, 64, 67]):
        _note(bank, key, i * 100, ["c", "e", "g"][i])
    bank.commit(300)
    assert bank.select_step(0, 42).note_id == "c"
    assert bank.select_step(1, 42).note_id == "e"
    bank.record("added", _timebase(), MidiCaptureProfile())
    _note(bank, 48, 0, "low")
    bank.commit(60, "overdub")
    assert bank.select_step(2, 42).note_id == ("low" if retrigger else after_edit)
    bank.undo_last_capture()
    assert bank.select_step(3, 42).note_id == "c"
    bank.clear()
    assert bank.select_step(4, 42) is None
    bank.record("new", _timebase(), MidiCaptureProfile())
    _note(bank, 72, 0, "new")
    bank.commit(60)
    assert bank.select_step(5, 42).note_id == "new"


@pytest.mark.parametrize(
    "selection",
    [
        {"kind": "transition", "weights": [[0, 1], [1, 0]], "missing_weight": 0},
        {"kind": "interval_envelope", "ranges": [{"min": 1, "max": 1}]},
        {"kind": "grammar", "axiom": ["A", "B"], "terminals": {"A": 0, "B": 1}},
    ],
)
def test_pause_preserves_captured_selection_and_seek_restarts_it(
    selection: dict[str, object],
) -> None:
    bank = CaptureBank.model_validate({"mode": "phrase", "selection": selection})
    bank.record("chord", _timebase(), MidiCaptureProfile())
    _note(bank, 60, 0, "c")
    _note(bank, 64, 100, "e")
    bank.commit(200)
    engine = LiveHistoryArpeggiator(bank=bank, step=Fraction(1, 4), seed=42)
    assert [
        e.data[1] for e in engine.advance(Fraction(0), 200_000) if e.data[0] == 144
    ] == [60]
    engine.pause(Fraction(1, 8), 250_000)
    assert [
        e.data[1] for e in engine.advance(Fraction(1, 4), 300_000) if e.data[0] == 144
    ] == [64]
    engine.relocate(Fraction(0), 350_000)
    assert [
        e.data[1] for e in engine.advance(Fraction(0), 350_000) if e.data[0] == 144
    ] == [60]


def _timebase() -> Timebase:
    return Timebase.model_validate(
        {"name": "milliseconds", "rate": {"numerator": 1000}}
    )


def _note(bank: CaptureBank, key: int, start: int, note_id: str) -> None:
    bank.accept(MidiEvent(tick=start, ordinal=0, data=[144, key, 90]), note_id=note_id)
    bank.accept(MidiEvent(tick=start + 50, ordinal=0, data=[128, key, 0]))


@pytest.mark.parametrize("gate, multiplier", [(0, 1), (1, 0)])
def test_instant_phrase_attack_releases_before_a_rest(
    gate: int, multiplier: int
) -> None:
    bank = CaptureBank(mode="phrase")
    bank.record("take", _timebase(), MidiCaptureProfile())
    _note(bank, 60, 0, "c")
    bank.commit(100)
    engine = LiveHistoryArpeggiator(
        bank=bank,
        step=Fraction(1, 4),
        gate=Fraction(gate),
        patterns=StepPatterns(
            accents=[Fraction(1), Fraction(0)], gates=[Fraction(multiplier)]
        ),
    )
    assert [e.data for e in engine.advance(Fraction(0), 0)] == [
        [144, 60, 90],
        [128, 60, 0],
    ]
    assert engine.advance(Fraction(1, 4), 125_000) == []
    assert engine.stop(Fraction(1, 3), 166_667) == []


@pytest.fixture
def descending_take() -> LiveHistoryArpeggiator:
    bank = CaptureBank(mode="phrase")
    bank.record("take", _timebase(), MidiCaptureProfile())
    for i in range(1024):
        _note(bank, 127 - i % 128, i * 100, f"n{i:04}")
    bank.commit(102_400)
    return LiveHistoryArpeggiator(bank=bank, step=Fraction(1, 4))


def test_long_take_preserves_pitch_and_source_order_across_polls(
    descending_take: LiveHistoryArpeggiator,
) -> None:
    for i in range(128):
        events = descending_take.advance(Fraction(i, 4), i * 125_000)
        attack = events[-1]
        assert attack.data == [144, i // 8, 90]
        assert attack.source_note == f"take:n{127 - i // 8 + 128 * (i % 8):04}"


def test_history_publishes_completed_notes_on_steps_with_a_bounded_bank() -> None:
    bank = CaptureBank(mode="history", history_size=1)
    bank.record("take", _timebase(), MidiCaptureProfile(tail_ticks=20))
    _note(bank, 60, 0, "c")
    bank.advance(69)
    assert bank.publish_step() == []
    bank.advance(70)
    assert bank.publish_step() == [BankNote(capture_id="take", note_id="c")]
    assert bank.revision == 1
    _note(bank, 64, 100, "e")
    bank.advance(170)
    assert bank.publish_step() == [BankNote(capture_id="take", note_id="e")]
    assert bank.revision == 2
    assert [n.note_id for n in bank.source("take").notes] == ["c", "e"]
    bank.commit(180)
    assert bank.publish_step() == [BankNote(capture_id="take", note_id="e")]
    assert bank.revision == 2

    bank.record("next", _timebase(), MidiCaptureProfile())
    _note(bank, 67, 0, "g")
    bank.commit(60)
    assert bank.publish_step() == [BankNote(capture_id="next", note_id="g")]


def test_history_eviction_preserves_held_notes_and_controller_provenance() -> None:
    bank = CaptureBank(mode="history", history_size=1)
    bank.record("live", _timebase(), MidiCaptureProfile())
    bank.accept(MidiEvent(tick=0, ordinal=0, data=[176, 2, 80]))
    for tick, key in [(1, 60), (3, 64)]:
        bank.accept(MidiEvent(tick=tick, ordinal=0, data=[144, key, 90]))
        bank.accept(MidiEvent(tick=tick + 1, ordinal=0, data=[128, key, 0]))
    bank.accept(MidiEvent(tick=5, ordinal=0, data=[144, 67, 90]))
    for tick in range(6, 4200):
        bank.accept(MidiEvent(tick=tick, ordinal=0, data=[177, 1, 0]))
    bank.accept(MidiEvent(tick=4200, ordinal=0, data=[128, 67, 20]))
    bank.advance(4200)
    assert bank.publish_step() == [BankNote(capture_id="live", note_id="note-2")]
    phrase = bank.source("live")
    assert [n.note_id for n in phrase.notes] == ["note-1", "note-2"]
    assert len(phrase.events) < 120
    note = phrase.notes[-1]
    assert phrase.events[note.onset_event].data == [144, 67, 90]
    assert phrase.events[note.release_event].data == [128, 67, 20]
    assert phrase.events[note.entry_state["breath"].source_event].data == [176, 2, 80]
    bank.accept(MidiEvent(tick=4201, ordinal=0, data=[144, 70, 90]))
    bank.accept(MidiEvent(tick=4202, ordinal=0, data=[128, 70, 0]))
    bank.advance(4202)
    assert bank.publish_step() == [BankNote(capture_id="live", note_id="note-3")]


def test_phrase_replace_overdub_undo_and_clear_publish_revisions() -> None:
    bank = CaptureBank(mode="phrase")
    bank.record("first", _timebase(), MidiCaptureProfile())
    _note(bank, 60, 0, "c")
    bank.commit(60)
    assert bank.published == []
    assert bank.publish_step() == [BankNote(capture_id="first", note_id="c")]

    bank.record("second", _timebase(), MidiCaptureProfile())
    _note(bank, 64, 0, "e")
    bank.commit(60, update="overdub")
    assert bank.publish_step() == [
        BankNote(capture_id="first", note_id="c"),
        BankNote(capture_id="second", note_id="e"),
    ]
    bank.undo_last_capture()
    assert bank.publish_step() == [BankNote(capture_id="first", note_id="c")]

    bank.record("replacement", _timebase(), MidiCaptureProfile())
    _note(bank, 67, 0, "g")
    bank.commit(60, update="replace")
    assert bank.publish_step() == [BankNote(capture_id="replacement", note_id="g")]
    bank.undo_last_capture()
    assert bank.publish_step() == [BankNote(capture_id="first", note_id="c")]
    bank.clear()
    assert bank.publish_step() == []


def test_live_history_step_selects_and_plays_a_completed_gesture() -> None:
    bank = CaptureBank(mode="history")
    bank.record("wind", _timebase(), MidiCaptureProfile(tail_ticks=10))
    bank.accept(MidiEvent(tick=0, ordinal=0, data=[176, 2, 0]))
    bank.accept(MidiEvent(tick=0, ordinal=1, data=[144, 60, 90]), note_id="c")
    bank.accept(MidiEvent(tick=8, ordinal=0, data=[176, 2, 80]))
    bank.accept(MidiEvent(tick=100, ordinal=0, data=[128, 60, 10]))
    bank.advance(109)
    assert bank.select_step() is None
    bank.advance(110)
    selected = bank.select_step()
    assert selected == BankNote(capture_id="wind", note_id="c")
    phrase = bank.source(selected.capture_id)
    events = MidiGestureRenderer(phrase=phrase, channels=[0]).render(
        [MidiPlacement(note_id=selected.note_id, onset=200)]
    )
    assert [(e.at, e.data) for e in events] == [
        (200, [176, 2, 0]),
        (200, [144, 60, 90]),
        (208, [176, 2, 80]),
        (300, [128, 60, 10]),
    ]


def test_phrase_budget_counts_expression_fanout_and_undo(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("arpeg.bank.CAPTURE_BYTES", 25)
    bank = CaptureBank(mode="phrase")
    profile = MidiCaptureProfile(overlap="independent")
    bank.record("first", _timebase(), profile)
    for ordinal, key in enumerate([60, 64]):
        bank.accept(MidiEvent(tick=0, ordinal=ordinal, data=[144, key, 100]))
    bank.accept(MidiEvent(tick=1, ordinal=0, data=[176, 2, 70]))
    bank.commit(2, "overdub")
    bank.record("next", _timebase(), profile)
    bank = CaptureBank.model_validate_json(bank.model_dump_json())
    event = MidiEvent(tick=3, ordinal=0, data=[144, 67, 100])
    with pytest.raises(ValueError, match="payload"):
        bank.accept(event)
    bank.undo_last_capture()
    bank.accept(event)
    bank.clear()
    bank.record("last", _timebase(), profile)
    bank.accept(event)


def test_history_reclaims_unreferenced_sysex_before_rejecting(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("arpeg.bank.CAPTURE_BYTES", 10)
    bank = CaptureBank(mode="history")
    bank.record("live", _timebase(), MidiCaptureProfile())
    for tick in range(5):
        bank.accept(MidiEvent(tick=tick, ordinal=0, data=[240, 1, 2, 247]))
    bank.advance(5)
    assert [e.tick for e in bank.source("live").events] == [3, 4]
