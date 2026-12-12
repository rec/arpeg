"""Capacity-limited callback queues with a shared, latched failure."""

from __future__ import annotations

from queue import Queue
from threading import Lock
from time import perf_counter_ns
from typing import Generic, TypeVar

from pydantic import BaseModel, ConfigDict, Field

T = TypeVar("T")


class InputOverflow(RuntimeError):
    """Input can no longer be reproduced faithfully; end the session."""


class InputFailure(BaseModel):
    reason: str | None = None
    lock: Lock = Field(default_factory=Lock)

    def check(self) -> None:
        if self.reason is not None:
            raise InputOverflow(self.reason)

    model_config = ConfigDict(arbitrary_types_allowed=True)


class Inbox(BaseModel, Generic[T]):
    """Reserve count and payload capacity before retaining callback input."""

    packets: int = Field(gt=0)
    bytes: int = Field(gt=0)
    max_message_bytes: int = Field(gt=0)
    failure: InputFailure
    label: str = "MIDI input"
    items: Queue[tuple[int, T, int]] = Field(default_factory=Queue)
    queued_bytes: int = 0

    def put(self, value: T, size: int) -> None:
        with self.failure.lock:
            if self.failure.reason is not None:
                return
            if (
                size > self.max_message_bytes
                or self.items.qsize() >= self.packets
                or self.queued_bytes + size > self.bytes
            ):
                self.failure.reason = f"{self.label} overflow; play session ended"
                return
            self.items.put_nowait((perf_counter_ns(), value, size))
            self.queued_bytes += size

    def watermark(self, commands: Inbox[str | None]) -> tuple[int, int, int]:
        """Snapshot MIDI and command admissions at a single playback cutoff."""
        if commands.failure is not self.failure:
            raise ValueError("both queues must share the same admission lock")
        with self.failure.lock:
            self.failure.check()
            return perf_counter_ns(), self.items.qsize(), commands.items.qsize()

    def get_nowait(self) -> tuple[int, T]:
        with self.failure.lock:
            self.failure.check()
            at, value, size = self.items.get_nowait()
            self.queued_bytes -= size
            return at, value

    model_config = ConfigDict(arbitrary_types_allowed=True)
