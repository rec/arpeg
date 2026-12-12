from fractions import Fraction
from pathlib import Path
from tomllib import loads
from typing import Literal

import pytest
from middy import codecs
from middy.messages import Message
from ufor.arpeggiator import ArpeggiatorScore
from ufor.codec import parse_score

from arpeg.clock import ClockMode, ClockObservation, TransportClock
from arpeg.history import LiveHistoryArpeggiator
from arpeg.midi import MidiPlayer, decode_message


def test_invalid_clock_message_does_not_move_transport() -> None:
    clock = TransportClock(anchor_us=0)
    for data in ([], [0xF2, 1], [0xF2, 128, 0], [0xF8, 0xFC]):
        with pytest.raises(ValueError):
            clock.accept(500_000, data)
    assert clock.beat == 0
    assert not clock.observations


@pytest.mark.parametrize("group", [1, 5, 25])
def test_each_clock_pulse_counts_even_in_one_packet(group: int) -> None:
    clock = TransportClock(mode=ClockMode.external)
    clock.accept(0, [0xFA])
    for i in range(25):
        clock.accept(i // group * 1000, [0xF8])
    assert clock.beat == 1


def test_external_clock_continues_and_stops_with_a_full_observation_history() -> None:
    clock = TransportClock(mode=ClockMode.external)
    clock.accept(0, [0xFA])
    clock.accept(0, [0xF8])
    clock.observations = [ClockObservation(at_us=0, data=[0xF8])] * 1_000_000
    clock.accept(20_833, [0xF8])
    assert clock.active
    assert clock.beat == Fraction(1, 24)
    clock.accept(20_834, [0xFC])
    assert not clock.active
    assert len(clock.observations) == 1_000_000


def test_oversized_live_catch_up_keeps_stop_available() -> None:
    profile = parse_score(Path("conformance/up.toml").read_text())
    assert isinstance(profile, ArpeggiatorScore)
    player = MidiPlayer(profile=profile)
    player.accept(0, decode_message([144, 60, 100]))
    assert [list(codecs.encode(m)) for m in player.advance(0)] == [[144, 60, 100]]
    with pytest.raises(ValueError, match="catch-up"):
        player.advance(10_000_000_000_000)
    assert [list(codecs.encode(m)) for m in player.stop(10_000_000_000_000)] == [
        [128, 60, 0]
    ]


@pytest.mark.parametrize(
    "case",
    [
        c
        for f in ("transport", "performance", "phrase")
        for c in loads(Path(f"conformance/{f}.toml").read_text())["cases"]
    ],
    ids=lambda c: c["name"],
)
@pytest.mark.parametrize("poll_us", [None, 1000])
def test_shared_transport_trace(case: dict[str, object], poll_us: int | None) -> None:
    profile = parse_score(Path(f"conformance/{case['profile']}.toml").read_text())
    assert isinstance(profile, ArpeggiatorScore)
    player = MidiPlayer(
        profile=profile,
        clock=TransportClock(
            mode=ClockMode(str(case["mode"])),
            timeout_us=int(str(case.get("timeout_us", 500_000))),
        ),
    )
    actions = case["actions"]
    assert isinstance(actions, list)
    previous_at = 0
    for action in actions:
        at = action["at"] * 1000
        output: list[Message] = []
        if poll_us is not None:
            for tick in range(previous_at + poll_us * 1000, at, poll_us * 1000):
                output.extend(player.advance(tick))
        if "data" in action:
            source: Literal["notes", "clock", "both"] = action.get("source", "both")
            output.extend(
                player.accept(at, decode_message(action["data"]), source=source)
            )
        elif "tempo" in action:
            output.extend(player.set_tempo(at, action["tempo"]))
        elif "capture" in action:
            output.extend(player.capture(at, action["capture"]))
        elif "clear" in action:
            output.extend(player.clear(at))
        else:
            output.extend(player.advance(at))
        assert [list(codecs.encode(m)) for m in output] == action["output"], action
        assert player.clock.beat == Fraction(action["beat"]), action
        assert player.clock.active == action["active"], action
        if "state" in action:
            assert isinstance(player.engine, LiveHistoryArpeggiator)
            bank = player.engine.bank
            assert [
                bank.recording is not None,
                len(bank.published),
                bank.revision,
            ] == action["state"], action
        # Restoring the full player must preserve transport, input and owned output.
        player = MidiPlayer.model_validate_json(player.model_dump_json())
        previous_at = at
