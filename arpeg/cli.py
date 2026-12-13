"""Native MIDI commands for the Python player."""

from __future__ import annotations

from collections.abc import Callable
from contextlib import ExitStack
from functools import partial
from pathlib import Path
from signal import SIGINT, signal
from sys import exception, exit, stderr, stdin
from threading import Thread
from time import perf_counter_ns, sleep
from types import FrameType
from typing import Annotated, Literal

import tyro
from middy import codecs, events, midi
from middy.messages import Message
from pydantic import BaseModel, Field
from ufor import arpeggiator_ports

from .clock import ClockMode, TransportClock
from .history import LiveHistoryArpeggiator
from .inbox import Inbox, InputFailure, InputOverflow
from .midi import CommandRejected, MidiPlayer, decode_message
from .output import MidiDelivery
from .profile import parse_profile


class ListPorts(BaseModel, frozen=True):
    """List MIDI source and destination indices."""

    isolated: bool = True

    def run(self) -> None:
        input_client = midi.Input(run_in_subprocess=self.isolated)
        output_client = midi.Output(run_in_subprocess=self.isolated)
        print("Sources:")
        for index, port in enumerate(input_client.ports()):
            print(f"  {index}: {port.name}")
        print("Destinations:")
        for index, port in enumerate(output_client.ports()):
            print(f"  {index}: {port.name}")


class Play(BaseModel, frozen=True):
    """Play a profile through MIDI ports on its configured lane channels."""

    profile: Path
    source: int = Field(ge=0)
    destination: int = Field(ge=0)
    bpm: int = Field(default=120, ge=1, le=1000)
    clock: ClockMode = ClockMode.internal
    clock_source: int | None = Field(default=None, ge=0)
    clock_timeout_ms: int = Field(default=500, gt=0)
    isolated: bool = True
    input_packets: int = Field(default=4096, gt=0)
    input_bytes: int = Field(default=1048576, gt=0)
    max_message_bytes: int = Field(default=65536, gt=0)
    output_bytes_per_second: int | None = Field(default=None, gt=0)
    output_burst_bytes: int = Field(default=64, gt=0)

    def run(self, start_console: Callable[[Inbox[str | None]], None]) -> None:
        profile = parse_profile(self.profile.read_text(), self.profile)
        if self.clock_source is not None and self.clock != ClockMode.external:
            raise ValueError("clock source requires external clock")
        player = MidiPlayer(
            profile=profile,
            clock=TransportClock(
                mode=self.clock, bpm=self.bpm, timeout_us=self.clock_timeout_ms * 1000
            ),
        )
        input_client = midi.Input(
            raw=True,
            run_in_subprocess=self.isolated,
            timestamps=midi.TimestampMode.Off,
            receive_byte_limit=self.input_bytes,
        )
        output_client = midi.Output(run_in_subprocess=self.isolated)
        sources = input_client.ports()
        destinations = output_client.ports()
        if self.source >= len(sources):
            raise ValueError("MIDI source index is unavailable")
        if self.destination >= len(destinations):
            raise ValueError("MIDI destination index is unavailable")
        if self.clock_source is not None and self.clock_source >= len(sources):
            raise ValueError("MIDI clock source index is unavailable")
        separate = self.clock_source is not None and self.clock_source != self.source
        failure = InputFailure()
        incoming = Inbox[
            tuple[events.ReceivedPacket, Literal["notes", "clock", "both"]]
        ](
            packets=self.input_packets,
            bytes=self.input_bytes,
            max_message_bytes=self.max_message_bytes,
            failure=failure,
        )
        commands = Inbox[str | None](
            packets=32,
            bytes=32768,
            max_message_bytes=1024,
            failure=failure,
            label="Console input",
        )
        delivery = MidiDelivery(
            bytes_per_second=self.output_bytes_per_second,
            burst_bytes=self.output_burst_bytes,
        )

        def receive(
            packet: events.ReceivedPacket,
            *,
            source: Literal["notes", "clock", "both"],
        ) -> None:
            if not isinstance(packet.packet, bytes):
                with failure.lock:
                    failure.reason = failure.reason or "unexpected UMP on MIDI 1 input"
                return
            incoming.put((packet, source), len(packet.packet))

        decoders = [
            codecs.Decoder(sysex_limit=max(1, self.max_message_bytes - 2)),
            codecs.Decoder(sysex_limit=max(1, self.max_message_bytes - 2)),
        ]
        sequences = [0, 0]
        with ExitStack() as stack:
            output = stack.enter_context(
                output_client.connect(destinations[self.destination])
            )
            connections = [
                stack.enter_context(
                    input_client.connect(
                        sources[self.source],
                        partial(receive, source="notes" if separate else "both"),
                    )
                )
            ]
            if separate:
                assert self.clock_source is not None
                clock = midi.Input(
                    raw=True,
                    run_in_subprocess=self.isolated,
                    timestamps=midi.TimestampMode.Off,
                    receive_byte_limit=self.input_bytes,
                )
                clock_ports = clock.ports()
                if self.clock_source >= len(clock_ports):
                    raise ValueError("MIDI clock source index is unavailable")
                selected = sources[self.clock_source]
                port = clock_ports[self.clock_source]
                if (port.name, port.backend, port.backend_id) != (
                    selected.name,
                    selected.backend,
                    selected.backend_id,
                ):
                    raise ValueError(
                        "MIDI clock source changed during discovery; select ports again"
                    )
                connections.append(
                    stack.enter_context(
                        clock.connect(
                            port,
                            partial(receive, source="clock"),
                        )
                    )
                )

            interrupted = False

            def request_stop(signum: int, frame: FrameType | None) -> None:
                nonlocal interrupted
                interrupted = True

            def write(message: Message) -> None:
                output.send(codecs.encode(message))

            def send(message: Message) -> None:
                # Defer SIGINT until the previous write has been recorded.
                if interrupted:
                    raise KeyboardInterrupt
                write(message)

            previous = signal(SIGINT, request_stop)
            stack.callback(signal, SIGINT, previous)
            start_console(commands)
            print(
                f"Playing with {self.clock} clock. "
                "Enter start, pause, continue, tempo BPM, gate FRACTION, "
                "density FRACTION, transposition SEMITONES, selection_offset RANKS, "
                "breath FRACTION, bend FRACTION, pressure FRACTION, "
                "record, commit, "
                "overdub, undo, clear, or quit."
            )
            stopped = False
            ambient_error = exception()
            try:
                while not stopped and not interrupted:
                    for connection in connections:
                        if connection.worker_failure is not None:
                            raise connection.worker_failure
                        if connection.dropped_packets:
                            raise InputOverflow(
                                "MIDI transport input lost; play session ended"
                            )
                        if connection.closed:
                            raise RuntimeError("MIDI input closed; play session ended")
                    if output.worker_failure is not None:
                        raise output.worker_failure
                    through, count, command_count = incoming.watermark(commands)
                    for _ in range(count):
                        if interrupted:
                            raise KeyboardInterrupt
                        at, (packet, source) = incoming.get_nowait()
                        index = int(source == "clock")
                        if (
                            packet.sequence is not None
                            and packet.sequence != sequences[index]
                        ):
                            raise InputOverflow(
                                "MIDI transport input lost; play session ended"
                            )
                        sequences[index] += 1
                        assert isinstance(packet.packet, bytes)
                        for message in decoders[index].feed(packet.packet):
                            if isinstance(message, codecs.Diagnostic):
                                raise InputOverflow(
                                    f"MIDI decode {message.kind} "
                                    f"at byte {message.offset}; play session ended"
                                )
                            if len(codecs.encode(message)) > self.max_message_bytes:
                                raise InputOverflow(
                                    "MIDI message overflow; play session ended"
                                )
                            delivery.send(
                                player.accept(at, message, source=source),
                                perf_counter_ns(),
                                send,
                            )
                    for _ in range(command_count):
                        if interrupted:
                            raise KeyboardInterrupt
                        _, command = commands.get_nowait()
                        if command is None or command == "quit":
                            stopped = True
                            break
                        try:
                            messages = apply_command(player, through, command)
                        except CommandRejected as error:
                            print(str(error), file=stderr)
                            continue
                        delivery.send(messages, perf_counter_ns(), send)
                    failure.check()
                    if stopped:
                        break
                    delivery.send(
                        player.advance(through),
                        perf_counter_ns(),
                        send,
                    )
                    if player.take_events().exhausted:
                        print(
                            "Arpeggiator event buffers exhausted; "
                            "skipped attacks or steps",
                            file=stderr,
                        )
                    sleep(0.001)
                for decoder in decoders:
                    for message in decoder.finish():
                        if isinstance(message, codecs.Diagnostic):
                            raise InputOverflow(
                                f"MIDI decode {message.kind} "
                                f"at byte {message.offset}; play session ended"
                            )
            except KeyboardInterrupt:
                pass
            finally:
                playback_error = exception()
                if playback_error is ambient_error:
                    playback_error = None
                stop_error = None
                try:
                    releases = player.stop(perf_counter_ns())
                except (midi.MidiError, OSError, RuntimeError, ValueError) as error:
                    releases = []
                    stop_error = error
                    if playback_error is not None:
                        print(f"MIDI player stop failed: {error}", file=stderr)
                try:
                    delivery.cleanup(releases, write)
                except RuntimeError as error:
                    if playback_error is None and stop_error is None:
                        raise
                    print(str(error), file=stderr)
                if playback_error is None and stop_error is not None:
                    raise stop_error


def apply_command(player: MidiPlayer, at: int, command: str) -> list[Message]:
    """Apply a validated console line. Playback errors end the session."""
    if command == "clear":
        if not player.can_clear:
            raise CommandRejected("clear requires a latched, history or phrase bank")
        return player.clear(at)
    if command in ("start", "pause", "continue"):
        status = {"start": 0xFA, "pause": 0xFC, "continue": 0xFB}[command]
        return player.accept(at, decode_message([status]))
    if command in ("record", "commit", "overdub", "undo"):
        messages = player.capture(at, command)
        assert isinstance(player.engine, LiveHistoryArpeggiator)
        bank = player.engine.bank
        print(
            f"{command}: recording={bank.recording is not None}, "
            f"notes={len(bank.published)}, revision={bank.revision}. "
            "Committed edits publish at the next step."
        )
        return messages
    try:
        port, value = command.split()
        if port == "tempo":
            bpm = int(value)
        else:
            control = arpeggiator_ports.ArpeggiatorControl.model_validate(
                {"port": port, "value": value}
            )
    except ValueError as error:
        raise CommandRejected(str(error)) from error
    if port == "tempo":
        return player.set_tempo(at, bpm)
    return player.control(at, control)


def main() -> None:
    command = tyro.cli(
        Annotated[ListPorts, tyro.conf.subcommand(name="list-ports")]
        | Annotated[Play, tyro.conf.subcommand(name="play")],
        prog="arpeg-python",
    )
    try:
        if isinstance(command, Play):
            command.run(start_console)
        else:
            command.run()
    except (ValueError, OSError, RuntimeError, ImportError, midi.MidiError) as error:
        exit(str(error))


def start_console(commands: Inbox[str | None]) -> None:
    """The standalone CLI owns stdin until process exit."""
    Thread(target=_read_commands, args=(commands,), daemon=True).start()


def _read_commands(commands: Inbox[str | None]) -> None:
    while True:
        try:
            line = stdin.readline(commands.max_message_bytes + 1)
            size = len(line.encode())
        except (OSError, UnicodeError) as error:
            with commands.failure.lock:
                commands.failure.reason = commands.failure.reason or (
                    f"Console input failed: {error}; play session ended"
                )
            return
        if not line:
            commands.put(None, 0)
            return
        if size > commands.max_message_bytes:
            commands.put("", size)
            return
        command = line.strip()
        if not command:
            continue
        if command == "quit":
            commands.put("quit", 4)
            return
        if command in (
            "clear",
            "start",
            "pause",
            "continue",
            "record",
            "commit",
            "overdub",
            "undo",
        ) or (
            command.startswith(
                (
                    "tempo ",
                    "gate ",
                    "density ",
                    "transposition ",
                    "selection_offset ",
                    "breath ",
                    "bend ",
                    "pressure ",
                )
            )
            and len(command.split()) == 2
        ):
            commands.put(command, size)
            if commands.failure.reason is not None:
                return
        else:
            print(
                "enter start, pause, continue, tempo BPM, gate FRACTION, "
                "density FRACTION, transposition SEMITONES, selection_offset RANKS, "
                "breath FRACTION, bend FRACTION, pressure FRACTION, "
                "record, commit, "
                "overdub, undo, clear, or quit",
                file=stderr,
            )
