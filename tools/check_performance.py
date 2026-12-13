"""Measure the live player with synthetic MIDI, without opening device ports."""

import tracemalloc
from fractions import Fraction
from json import dumps
from pathlib import Path
from time import perf_counter_ns, process_time_ns, sleep

import tyro
from middy import codecs
from middy.messages import ControlChange, NoteOff, NoteOn
from pydantic import BaseModel, Field
from reccy.checks import Outcome, Report, Result

from arpeg.midi import MidiPlayer
from arpeg.profile import parse_profile
from arpeg.tuning import PreparedTuning


class CheckPerformance(BaseModel, frozen=True):
    duration_ms: int = Field(default=2000, ge=100)
    controller_hz: int = Field(default=1000, ge=1, le=100_000)
    stall_ms: int = Field(default=0, ge=0)
    phrase_notes: int | None = Field(default=None, ge=1, le=65_536)

    def run(self) -> None:
        root = Path(__file__).resolve().parents[1]
        if self.phrase_notes is not None:
            check_phrase(root, self.phrase_notes)
            return
        player = MidiPlayer(
            profile=parse_profile((root / "conformance/live-wind.toml").read_text())
        )
        duration = self.duration_ms * 1_000_000
        interval = 1_000_000_000 // self.controller_hz
        next_input = interval
        samples: list[int] = []
        lateness: list[int] = []
        owned: dict[int, int] = {}
        attacks = 0
        releases = 0
        wire_bytes = 0
        exhausted = False
        stalled = False
        origin = perf_counter_ns()
        player.accept(0, NoteOn(channel=1, note=60, velocity=100))
        while (now := perf_counter_ns() - origin) < duration:
            if not stalled and self.stall_ms and now >= duration // 2:
                sleep(self.stall_ms / 1000)
                stalled = True
                continue
            started = perf_counter_ns()
            while next_input <= now:
                messages = player.accept(
                    next_input, ControlChange(channel=1, controller=2, value=64)
                )
                wire_bytes += sum(len(list(codecs.encode(m))) for m in messages)
                next_input += interval
            messages = player.advance(now)
            wire_bytes += sum(len(list(codecs.encode(m))) for m in messages)
            batch = player.take_events()
            exhausted |= batch.exhausted
            delivered = perf_counter_ns() - origin
            for event in batch.notes:
                due = Fraction(event.at) * 500_000_000
                lateness.append(max(0, delivered - int(due)))
                if event.port == "note_start":
                    owned[event.occurrence] = event.key
                    attacks += 1
                else:
                    if owned.pop(event.occurrence, None) != event.key:
                        raise RuntimeError("Release does not match an owned occurrence")
                    releases += 1
            samples.append(perf_counter_ns() - started)
            sleep(0.001)
        wire_bytes += sum(
            len(list(codecs.encode(m))) for m in player.stop(perf_counter_ns() - origin)
        )
        for event in player.take_events().notes:
            if (
                event.port != "note_end"
                or owned.pop(event.occurrence, None) != event.key
            ):
                raise RuntimeError("Stop did not release an owned occurrence")
            releases += 1
        elapsed = perf_counter_ns() - origin
        report = performance_report(len(owned), attacks, releases, exhausted)
        if not report.ok:
            raise RuntimeError(
                "Load check left owned notes or exhausted an event buffer"
            )
        samples.sort()
        lateness.sort()
        print(
            dumps(
                {
                    "runtime": "python",
                    "controller_hz": self.controller_hz,
                    "stall_ms": self.stall_ms,
                    "elapsed_ms": elapsed / 1_000_000,
                    "polls": len(samples),
                    "batch_p99_us": samples[(len(samples) * 99 + 99) // 100 - 1] / 1000,
                    "batch_max_us": samples[-1] / 1000,
                    "note_lateness_p99_us": (
                        lateness[(len(lateness) * 99 + 99) // 100 - 1] / 1000
                    ),
                    "note_lateness_max_us": lateness[-1] / 1000,
                    "wire_bytes_per_second": wire_bytes * 1_000_000_000 / elapsed,
                    "attacks": attacks,
                    "releases": releases,
                    "owned_after_stop": len(owned),
                },
                sort_keys=True,
            )
        )


def tuning_report(tuning: PreparedTuning, notes: list[int]) -> Report:
    """Check selected tuning indices before measuring a performance."""
    results: list[Result] = []
    indices = {f"note.{n}": n for n in notes}
    for key, note in indices.items():
        try:
            pitch = tuning.pitch(note)
        except RuntimeError as error:
            results.append(Result(key=key, outcome=Outcome.failed, detail=str(error)))
        else:
            results.append(
                Result(key=key, outcome=Outcome.passed, detail=f"MIDI pitch {pitch}")
            )
    return Report(required=list(indices), results=results)


def performance_report(
    owned: int, attacks: int, releases: int, exhausted: bool
) -> Report:
    """Check the final counters outside the measured playback loop."""
    return Report(
        required=["released", "balanced", "capacity"],
        results=[
            Result(
                key="released",
                outcome=Outcome.failed if owned else Outcome.passed,
                detail=f"{owned} notes still owned",
            ),
            Result(
                key="balanced",
                outcome=Outcome.passed if attacks == releases else Outcome.failed,
                detail=f"{attacks} attacks and {releases} releases",
            ),
            Result(
                key="capacity",
                outcome=Outcome.failed if exhausted else Outcome.passed,
                detail="Buffer exhausted" if exhausted else "Buffer within capacity",
            ),
        ],
    )


def check_phrase(root: Path, notes: int) -> None:
    """Measure steady playback separately from capture, publication and MIDI I/O."""
    player = MidiPlayer(
        profile=parse_profile((root / "conformance/phrase-wind.toml").read_text())
    )
    player.capture(0, "record")
    for i in range(notes):
        key = 48 + i % 24
        player.accept(i * 2000, NoteOn(channel=1, note=key, velocity=100))
        player.accept(i * 2000 + 1000, NoteOff(channel=1, note=key, velocity=0))
    player.capture(notes * 2000, "commit")
    step = 125_000_000
    first = (notes * 2000 + step - 1) // step
    player.advance(first * step)
    player.take_events()

    steps = 128

    def poll(start: int) -> None:
        for i in range(start, start + steps):
            messages = player.advance(i * step)
            if len(messages) != 2 or player.take_events().exhausted:
                raise RuntimeError("expected one release and one attack per step")

    started = process_time_ns()
    poll(first + 1)
    cpu = process_time_ns() - started
    tracemalloc.start()
    try:
        poll(first + steps + 1)
        _, peak = tracemalloc.get_traced_memory()
    finally:
        tracemalloc.stop()
    player.stop((first + 2 * steps) * step)
    print(
        dumps(
            {
                "phrase_notes": notes,
                "cpu_us_per_step": cpu / steps / 1000,
                "peak_allocated_bytes": peak,
            }
        )
    )


if __name__ == "__main__":
    tyro.cli(CheckPerformance, prog="check_performance.py").run()
