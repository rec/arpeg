"""Optional MIDI byte budget and ownership of successfully sent notes."""

from collections.abc import Callable

from middy import codecs
from middy.messages import (
    Message,
    NoteOff,
    NoteOn,
)
from middy.midi import MidiError
from pydantic import BaseModel, Field


class OutputOverload(RuntimeError):
    """The destination's configured bandwidth has been exceeded."""


class MidiDelivery(BaseModel):
    bytes_per_second: int | None = Field(default=None, gt=0, frozen=True)
    burst_bytes: int = Field(default=64, gt=0, frozen=True)
    credit: int = 0
    updated_ns: int | None = None
    failed: bool = False
    owned: dict[int, int] = Field(default_factory=dict)

    def send(
        self,
        messages: list[Message],
        at_ns: int,
        write: Callable[[Message], None],
    ) -> None:
        if self.failed:
            raise OutputOverload("MIDI output bandwidth exceeded; play session ended")
        if self.bytes_per_second is not None and messages:
            ceiling = self.burst_bytes * 1_000_000_000
            available = (
                ceiling
                if self.updated_ns is None
                else min(
                    ceiling,
                    self.credit + (at_ns - self.updated_ns) * self.bytes_per_second,
                )
            )
            required = sum(len(codecs.encode(m)) for m in messages) * 1_000_000_000
            if required > available:
                self.failed = True
                raise OutputOverload(
                    "MIDI output bandwidth exceeded; play session ended"
                )
            self.credit = available - required
            self.updated_ns = at_ns
        for message in messages:
            write(message)
            self._record(message)

    def cleanup(
        self, messages: list[Message], write: Callable[[Message], None]
    ) -> None:
        """Preserve supplied release velocities, then release any remaining owners."""
        failures: dict[int, str] = {}

        def release(note: int, message: Message) -> None:
            try:
                write(message)
            except (MidiError, OSError, RuntimeError, ValueError) as error:
                failures[note] = f"channel {note // 128 + 1}, key {note % 128}: {error}"
            else:
                self._record(message)

        for message in messages:
            if not (
                isinstance(message, NoteOff)
                or isinstance(message, NoteOn)
                and message.velocity == 0
            ):
                continue
            channel = message.channel
            assert channel is not None
            note = (channel - 1) * 128 + message.note
            if note in self.owned and note not in failures:
                release(note, message)
        for note, count in sorted(self.owned.items()):
            for _ in range(count):
                if note in failures:
                    break
                release(
                    note, NoteOff(channel=note // 128 + 1, note=note % 128, velocity=0)
                )
        if failures:
            raise RuntimeError("MIDI release failures: " + "; ".join(failures.values()))

    def _record(self, message: Message) -> None:
        if not isinstance(message, (NoteOn, NoteOff)):
            return
        channel = message.channel
        assert channel is not None
        note = (channel - 1) * 128 + message.note
        if isinstance(message, NoteOn) and message.velocity > 0:
            self.owned[note] = self.owned.get(note, 0) + 1
        else:
            if (count := self.owned.get(note, 0)) > 1:
                self.owned[note] = count - 1
            else:
                self.owned.pop(note, None)
