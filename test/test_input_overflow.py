from __future__ import annotations

from collections.abc import Callable
from contextlib import nullcontext
from io import StringIO
from pathlib import Path
from signal import SIGINT, getsignal, raise_signal
from types import SimpleNamespace
from typing import Literal

import pytest
from middy import codecs, events
from middy.messages import (
    Message,
    NoteOff,
    NoteOn,
    SysEx,
    TimingClock,
)

from arpeg import cli, inbox
from arpeg.inbox import Inbox, InputOverflow
from arpeg.midi import MidiPlayer
from arpeg.output import OutputOverload


class Output:
    worker_failure: Exception | None = None

    def __init__(self) -> None:
        self.messages: list[list[int]] = []

    def ports(self) -> list[SimpleNamespace]:
        return [SimpleNamespace(name="synth")]

    def connect(self, port: SimpleNamespace) -> nullcontext[Output]:
        return nullcontext(self)

    def send(self, packet: bytes) -> None:
        self.messages.append(list(packet))


class Input:
    dropped_packets: int = 0
    worker_failure: Exception | None = None
    closed: bool = False

    def __init__(self, host: Backend) -> None:
        self.host = host

    def ports(self) -> list[SimpleNamespace]:
        return [SimpleNamespace(name="notes")]

    def connect(
        self, port: SimpleNamespace, callback: Callable[[events.ReceivedPacket], None]
    ) -> nullcontext[Input]:
        self.host.receive = callback
        self.host.emit(NoteOn(channel=1, note=60, velocity=100))
        return nullcontext(self)


class Backend:
    def __init__(self) -> None:
        self.output = Output()
        self.input = Input(self)
        self.receive: Callable[[events.ReceivedPacket], None] | None = None
        self.sequence = 0

    def packet(self, data: bytes, *, sequence: int | None = None) -> None:
        assert self.receive is not None
        self.receive(
            events.ReceivedPacket(
                timestamp_ns=-123,
                clock=events.Clock(
                    identity="test",
                    backend=cli.midi.Backend.CoreMidi,
                    mode=cli.midi.TimestampMode.Absolute,
                ),
                packet=data,
                sequence=self.sequence if sequence is None else sequence,
            )
        )
        self.sequence += 1

    def emit(self, message: Message) -> None:
        self.packet(codecs.encode(message))


@pytest.fixture
def host(monkeypatch: pytest.MonkeyPatch) -> Backend:
    backend = Backend()
    monkeypatch.setattr(cli.midi, "Input", lambda **_: backend.input)
    monkeypatch.setattr(cli.midi, "Output", lambda **_: backend.output)
    monkeypatch.setattr(cli.Thread, "start", lambda _: None)
    monkeypatch.setattr(cli, "perf_counter_ns", lambda: 0)
    monkeypatch.setattr(inbox, "perf_counter_ns", lambda: cli.perf_counter_ns())
    return backend


@pytest.mark.parametrize(
    "limits, burst",
    [
        ({"input_packets": 1}, [TimingClock(), TimingClock()]),
        ({"input_bytes": 3}, [NoteOn(channel=1, note=0, velocity=64), TimingClock()]),
        ({"max_message_bytes": 3}, [SysEx(data=bytes([1, 2]))]),
    ],
)
def test_overflow_ends_play_and_releases_sounding_output(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
    limits: dict[str, int],
    burst: list[Message],
) -> None:
    def burst_input(_: float) -> None:
        assert host.receive is not None
        for m in burst:
            host.emit(m)

    monkeypatch.setattr(cli, "sleep", burst_input)
    with pytest.raises(InputOverflow, match="MIDI input overflow"):
        cli.Play(
            profile=Path("conformance/up.toml"), source=0, destination=0, **limits
        ).run(cli.start_console)
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


def test_host_releases_sent_notes_when_playback_and_player_stop_fail(
    host: Backend, monkeypatch: pytest.MonkeyPatch
) -> None:
    def fail_playback(_: float) -> None:
        raise InputOverflow("playback failed")

    def fail_stop(self: MidiPlayer, at_ns: int) -> list[Message]:
        raise ValueError("player stop failed")

    monkeypatch.setattr(cli, "sleep", fail_playback)
    monkeypatch.setattr(MidiPlayer, "stop", fail_stop)
    errors = StringIO()
    monkeypatch.setattr(cli, "stderr", errors)
    with pytest.raises(InputOverflow, match="playback failed"):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            cli.start_console
        )
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]
    assert "player stop failed" in errors.getvalue()


def test_overflow_preserves_a_release_already_produced_by_input(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    accept = MidiPlayer.accept

    def accept_and_overflow(
        self: MidiPlayer,
        at: int,
        message: Message,
        *,
        source: Literal["notes", "clock", "both"] = "both",
    ) -> list[Message]:
        messages = accept(self, at, message, source=source)
        if list(codecs.encode(message))[0] & 0xF0 == 0x80:
            assert host.receive is not None
            host.emit(TimingClock())
            host.emit(TimingClock())
        return messages

    def release_input(_: float) -> None:
        assert host.receive is not None
        host.emit(NoteOff(channel=1, note=60, velocity=64))

    monkeypatch.setattr(MidiPlayer, "accept", accept_and_overflow)
    monkeypatch.setattr(cli, "sleep", release_input)
    with pytest.raises(InputOverflow):
        cli.Play(
            profile=Path("conformance/up.toml"),
            source=0,
            destination=0,
            input_packets=1,
        ).run(cli.start_console)
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


@pytest.mark.parametrize("text", ["pause\n" * 33, "x" * 1025])
def test_console_capacity_failure_ends_play(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
    text: str,
) -> None:
    monkeypatch.setattr(cli, "stdin", StringIO(text))
    monkeypatch.setattr(cli.Thread, "start", lambda t: t.run())
    with pytest.raises(InputOverflow, match="Console input overflow"):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            cli.start_console
        )
    assert host.output.messages == []


def test_output_overload_releases_sent_note_instead_of_refused_attack(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    now = 0

    def next_step(_: float) -> None:
        nonlocal now
        now = 125_000_000
        assert host.receive is not None
        host.emit(NoteOn(channel=1, note=64, velocity=90))

    monkeypatch.setattr(cli, "perf_counter_ns", lambda: now)
    monkeypatch.setattr(cli, "sleep", next_step)
    with pytest.raises(OutputOverload):
        cli.Play(
            profile=Path("conformance/up.toml"),
            source=0,
            destination=0,
            output_bytes_per_second=1,
            output_burst_bytes=3,
        ).run(cli.start_console)
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


def test_interrupt_after_accepted_attack_still_releases_it(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    previous = getsignal(SIGINT)
    write = host.output.send

    def interrupt(packet: bytes) -> None:
        write(packet)
        if packet[0] == 0x90:
            raise_signal(SIGINT)

    monkeypatch.setattr(host.output, "send", interrupt)
    cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
        cli.start_console
    )
    assert host.output.messages == [[144, 60, 100], [128, 60, 0]]
    assert getsignal(SIGINT) == previous


def test_bad_tempo_is_rejected_but_catch_up_error_cleans_up(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    queues: list[Inbox[str | None]] = []
    now = 0

    def next_step(_: float) -> None:
        nonlocal now
        if not now:
            queues[0].put("tempo 0", 7)
            now = 1
        else:
            assert now == 1, "playback failure was ignored"
            queues[0].put("tempo 90", 8)
            now = 10_000_000_000_000

    monkeypatch.setattr(cli, "sleep", next_step)
    monkeypatch.setattr(cli, "perf_counter_ns", lambda: now)
    with pytest.raises(ValueError, match="catch-up"):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            queues.append
        )
    assert host.output.messages == [[144, 60, 100], [128, 60, 0]]


def test_only_connected_sessions_start_their_console(host: Backend) -> None:
    queues: list[Inbox[str | None]] = []

    def quit_session(commands: Inbox[str | None]) -> None:
        queues.append(commands)
        commands.put("quit", 4)

    with pytest.raises(ValueError, match="source index"):
        cli.Play(profile=Path("conformance/up.toml"), source=1, destination=0).run(
            quit_session
        )
    assert not queues
    for _ in range(2):
        host.sequence = 0
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            quit_session
        )
    assert len(queues) == 2 and queues[0] is not queues[1]


def test_register_error_during_a_tempo_command_ends_play_with_cleanup(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    commands: Inbox[str | None] | None = None
    now = 0

    def command_thread(
        *, target: object, args: tuple[Inbox[str | None]], daemon: bool
    ) -> SimpleNamespace:
        nonlocal commands
        commands = args[0]
        return SimpleNamespace(start=lambda: None)

    def next_step(_: float) -> None:
        nonlocal now
        assert now == 0, "range error did not end the session"
        now = 125_000_000
        assert host.receive is not None and commands is not None
        host.emit(NoteOn(channel=1, note=73, velocity=90))
        commands.put("tempo 90", 8)

    profile = tmp_path / "register.toml"
    profile.write_text("""title="Register"
[body]
rhythm={kind="grid",step="1/4 beat"}
gate=2
register_limits={low=60,high=72,boundary="error"}
""")
    monkeypatch.setattr(cli, "Thread", command_thread)
    monkeypatch.setattr(cli, "perf_counter_ns", lambda: now)
    monkeypatch.setattr(cli, "sleep", next_step)
    with pytest.raises(RuntimeError, match="register limits"):
        cli.Play(profile=profile, source=0, destination=0).run(cli.start_console)
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


@pytest.mark.parametrize(
    "boundary, data, diagnostic",
    [
        line.split("\t")
        for line in Path("conformance/damaged-midi-stream.tsv").read_text().splitlines()
    ],
)
def test_decoder_diagnostics_end_play_and_release_sent_notes(
    host: Backend,
    monkeypatch: pytest.MonkeyPatch,
    boundary: str,
    data: str,
    diagnostic: str,
) -> None:
    threads: list[cli.Thread] = []
    monkeypatch.setattr(cli.Thread, "start", lambda t: threads.append(t))
    monkeypatch.setattr(cli, "stdin", StringIO("quit\n"))
    calls = 0

    def damaged_packet(_: float) -> None:
        nonlocal calls
        calls += 1
        if calls == 1:
            host.packet(bytes.fromhex(data))
        elif calls == 2 and boundary == "finish":
            threads[0].run()
        else:
            pytest.fail("Damaged MIDI did not stop playback")

    monkeypatch.setattr(cli, "sleep", damaged_packet)
    with pytest.raises(InputOverflow, match=diagnostic):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            cli.start_console
        )
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


@pytest.mark.parametrize("tail", ["", "quit\n"])
def test_console_clear_before_eof_or_quit_preserves_held_lane(
    host: Backend, monkeypatch: pytest.MonkeyPatch, tmp_path: Path, tail: str
) -> None:
    profile = tmp_path / "mixed.toml"
    profile.write_text(
        Path("conformance/up.toml").read_text()
        + """
[body.lanes.latch]
channel=2
bank={kind='latched'}
rhythm={kind='grid',step='1/4 beat'}
"""
    )
    threads: list[cli.Thread] = []
    monkeypatch.setattr(cli.Thread, "start", lambda t: threads.append(t))
    monkeypatch.setattr(cli, "stdin", StringIO(f"  \nclear\n{tail}"))
    now = 0

    def command(_: float) -> None:
        nonlocal now
        now = 25_000_000
        if threads:
            threads.pop().run()

    monkeypatch.setattr(cli, "perf_counter_ns", lambda: now)
    monkeypatch.setattr(cli, "sleep", command)
    cli.Play(profile=profile, source=0, destination=0).run(cli.start_console)
    assert host.output.messages == [
        [0x90, 60, 100],
        [0x91, 60, 100],
        [0x81, 60, 0],
        [0x80, 60, 0],
    ]


@pytest.mark.parametrize("console", ["\udcff\n", OSError("reader failed")])
def test_failed_console_reader_releases_sounding_output(
    host: Backend, monkeypatch: pytest.MonkeyPatch, console: str | OSError
) -> None:
    class Console:
        def readline(self, size: int) -> str:
            if isinstance(console, OSError):
                raise console
            return console

    threads: list[cli.Thread] = []
    monkeypatch.setattr(cli.Thread, "start", lambda t: threads.append(t))
    monkeypatch.setattr(cli, "stdin", Console())
    monkeypatch.setattr(cli, "sleep", lambda _: threads.pop().run())
    with pytest.raises(InputOverflow, match="Console input failed"):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            cli.start_console
        )
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


def test_fragmented_input_uses_completing_packet_arrival_and_preserves_release(
    host: Backend, monkeypatch: pytest.MonkeyPatch
) -> None:
    received: list[tuple[int, Message]] = []
    accept = MidiPlayer.accept
    now = 0

    def observe(
        self: MidiPlayer,
        at: int,
        message: Message,
        *,
        source: Literal["notes", "clock", "both"] = "both",
    ) -> list[Message]:
        received.append((at, message))
        return accept(self, at, message, source=source)

    def feed(_: float) -> None:
        nonlocal now
        now += 20_000_000
        if now == 20_000_000:
            host.packet(b"\x80\x3c")
        elif now == 40_000_000:
            assert host.output.messages == [[0x90, 60, 100]]
            host.packet(b"\x14")
        else:
            host.packet(b"\xf9")

    monkeypatch.setattr(cli, "perf_counter_ns", lambda: now)
    monkeypatch.setattr(MidiPlayer, "accept", observe)
    monkeypatch.setattr(cli, "sleep", feed)
    with pytest.raises(InputOverflow, match="UndefinedStatus"):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            cli.start_console
        )
    assert received == [
        (0, NoteOn(channel=1, note=60, velocity=100)),
        (40_000_000, NoteOff(channel=1, note=60, velocity=20)),
    ]
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


@pytest.mark.parametrize("failure", ["sequence", "drops", "worker"])
def test_transport_loss_stops_before_processing_more_input(
    host: Backend, monkeypatch: pytest.MonkeyPatch, failure: str
) -> None:
    def lose(_: float) -> None:
        if failure == "sequence":
            host.packet(b"\xf8", sequence=3)
        elif failure == "drops":
            host.input.dropped_packets = 1
        else:
            host.input.worker_failure = cli.midi.WorkerError("test worker failed")

    monkeypatch.setattr(cli, "sleep", lose)
    with pytest.raises(RuntimeError, match="input lost|worker failed"):
        cli.Play(profile=Path("conformance/up.toml"), source=0, destination=0).run(
            cli.start_console
        )
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]


def test_fragmented_sysex_cannot_exceed_assembled_limit(
    host: Backend, monkeypatch: pytest.MonkeyPatch
) -> None:
    fragments = iter([b"\xf0\x01", b"\x02\xf7"])
    monkeypatch.setattr(cli, "sleep", lambda _: host.packet(next(fragments)))
    with pytest.raises(InputOverflow, match="SysExTooLarge"):
        cli.Play(
            profile=Path("conformance/up.toml"),
            source=0,
            destination=0,
            max_message_bytes=3,
        ).run(cli.start_console)
    assert host.output.messages == [[0x90, 60, 100], [0x80, 60, 0]]
