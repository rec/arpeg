"""Publish completed MIDI notes as history or committed phrase revisions."""

from __future__ import annotations

from functools import cached_property
from typing import Literal

from pydantic import BaseModel, Field, field_validator
from ufor.arpeggiator import (
    Grammar,
    IndexPattern,
    IntervalEnvelope,
    Octaves,
    Transition,
)
from ufor.arpeggiator_capture import CapturedPhrase
from ufor.events import MidiEvent
from ufor.time import Timebase

from .capture import CAPTURE_BYTES, MidiCapture, MidiCaptureProfile
from .chance import interval_rank, transition_rank
from .octaves import expanded_indices


class BankNote(BaseModel, frozen=True):
    capture_id: str
    note_id: str
    octave_index: int = 0


class CaptureBank(BaseModel):
    """Record takes, then publish bank changes at the caller's step boundary."""

    mode: Literal["history", "phrase"]
    octaves: Octaves = Octaves()
    history_size: int = Field(default=8, ge=1)
    selection: (
        Literal["ascending", "descending", "played"]
        | IndexPattern
        | Grammar
        | Transition
        | IntervalEnvelope
    ) = "ascending"
    direction: Literal["forward", "reverse"] = "forward"
    retrigger_on_edit: bool = True
    recording: MidiCapture | None = None
    live_snapshot: CapturedPhrase | None = None
    takes: list[_Take] = Field(default_factory=list)
    published: list[BankNote] = Field(default_factory=list)
    revision: int = 0
    last_selected: BankNote | None = None
    selected_revision: int = -1
    history_floor: int = 0
    history_compact_at: int = 4096
    pattern_position: int = 0
    choice_count: int = 0
    _pitch_orders: dict[str, list[BankNote]] = {}
    _published_takes: int = -1

    @field_validator("selection")
    @classmethod
    def prepare_grammar(
        cls, selection: str | IndexPattern | Grammar | Transition | IntervalEnvelope
    ) -> str | IndexPattern | Transition | IntervalEnvelope:
        return selection.expand() if isinstance(selection, Grammar) else selection

    def record(
        self, capture_id: str, timebase: Timebase, profile: MidiCaptureProfile
    ) -> None:
        self.check_control("record")
        if any(t.phrase.capture_id == capture_id for t in self.takes):
            raise ValueError("capture ID already exists")
        self.recording = MidiCapture(
            capture_id=capture_id, timebase=timebase, profile=profile
        )
        self.live_snapshot = None
        self.history_floor = 0
        self.history_compact_at = 4096

    def accept(self, event: MidiEvent, note_id: str | None = None) -> None:
        if self.recording is None:
            raise ValueError("record before accepting MIDI")
        remaining = CAPTURE_BYTES - sum(t.retained_bytes for t in self.takes)
        if self.mode == "history" and (
            len(self.recording.events) >= self.history_compact_at
            or self.recording.bytes_after(event) > remaining
        ):
            self.history_floor = self.recording.compact_history(
                self.history_size, self.history_floor
            )
            retained = len(self.recording.events)
            self.history_compact_at = min(1_000_000, retained + 4096)
            if retained >= 1_000_000:
                raise ValueError("live history window reached its retained event limit")
        if self.recording.bytes_after(event) > remaining:
            raise ValueError("capture payload and expression references exceed 16 MiB")
        self.recording.accept(event, note_id)

    def advance(self, through_tick: int) -> None:
        """Make completed history notes eligible after their capture tail."""
        if self.mode == "history" and self.recording is not None:
            self.live_snapshot = self.recording.snapshot(
                through_tick, floor=self.history_floor
            )

    def commit(
        self, end_tick: int, update: Literal["replace", "overdub"] | None = None
    ) -> None:
        self.check_control("commit")
        assert self.recording is not None
        phrase = self.recording.finish(end_tick)
        if update is None:
            update = "overdub" if self.mode == "history" else "replace"
        self.takes.append(_Take(phrase=phrase, update=update))
        self.recording = None
        self.live_snapshot = None

    def undo_last_capture(self) -> None:
        self.check_control("undo")
        self.takes.pop()
        self._published_takes = -1
        self._pitch_orders.clear()

    def check_control(self, command: str) -> None:
        """Validate a capture edit before emitting due playback events."""
        if command == "record":
            if self.recording is not None:
                raise ValueError("a capture is already recording")
        elif command in ("commit", "overdub"):
            if self.recording is None:
                raise ValueError("record before committing")
            if self.mode == "phrase" and len(self.takes) >= 128:
                raise ValueError(
                    "phrase reached its 128-take limit; undo or clear first"
                )
        elif command == "undo":
            if not self.takes:
                raise ValueError("there is no committed capture to undo")
        else:
            raise ValueError("capture command must be record, commit, overdub or undo")

    def clear(self) -> None:
        self.recording = None
        self.live_snapshot = None
        self.takes.clear()
        if self.published:
            self.revision += 1
        self.published.clear()
        self._pitch_orders.clear()
        self._published_takes = -1
        self.last_selected = None
        self.pattern_position = 0

    def clear_history(self) -> None:
        """Forget selected history while preserving the live controller capture."""
        if self.mode != "history" or self.recording is None:
            raise ValueError("clear_history requires an active history capture")
        self.takes.clear()
        self.history_floor = len(self.recording.segments)
        self.live_snapshot = None
        self.published.clear()
        self._pitch_orders.clear()
        self._published_takes = -1
        self.last_selected = None
        self.pattern_position = 0
        self.revision += 1

    def publish_step(self) -> list[BankNote]:
        """Apply pending edits once at the next rhythm opportunity."""
        if self.mode == "phrase" and self._published_takes == len(self.takes):
            return self.published.copy()
        self._published_takes = len(self.takes)
        notes: list[BankNote] = []
        for take in self.takes:
            if take.update == "replace":
                notes.clear()
            notes.extend(
                BankNote(capture_id=take.phrase.capture_id, note_id=n.note_id)
                for n in take.phrase.notes
            )
        if self.mode == "history":
            if self.live_snapshot is not None:
                notes.extend(
                    BankNote(
                        capture_id=self.live_snapshot.capture_id, note_id=n.note_id
                    )
                    for n in self.live_snapshot.notes[-self.history_size :]
                )
            notes = notes[-self.history_size :]
        if notes != self.published:
            self._pitch_orders.clear()
            self.published = notes
            self.revision += 1
        return self.published.copy()

    def select_step(
        self, step: int = 0, seed: int | None = None, name: str = ""
    ) -> BankNote | None:
        """Publish changes and choose one identified note for this step."""
        self.publish_step()
        return self.select_published(step, seed, name)

    def select_published(
        self, step: int, seed: int | None, name: str
    ) -> BankNote | None:
        """Choose from the revision already published for this opportunity."""
        if not self.published:
            self.last_selected = None
            self.pattern_position = 0
            return None
        if self.selected_revision != self.revision:
            if self.retrigger_on_edit:
                self.last_selected = None
                self.pattern_position = 0
            self.selected_revision = self.revision
        selection = self.selection
        ordered = self.ordered_notes(
            selection if isinstance(selection, str) else "ascending"
        )
        previous = None
        if self.last_selected is not None and not isinstance(selection, IndexPattern):
            try:
                previous = ordered.index(self.last_selected)
            except ValueError:
                # The last selection may have disappeared in a bank edit.
                pass
        if isinstance(selection, IndexPattern):
            index = selection.indices[self.pattern_position]
            self.pattern_position = (self.pattern_position + 1) % len(selection.indices)
            if selection.boundary == "rest" and index >= len(ordered):
                return None
        elif isinstance(selection, (Transition, IntervalEnvelope)):
            if seed is None:
                raise ValueError("random selection requires an explicit seed")
            if isinstance(selection, Transition):
                index, self.choice_count = transition_rank(
                    selection,
                    len(ordered),
                    previous,
                    seed,
                    name,
                    self.revision,
                    self.choice_count,
                )
            else:
                index = interval_rank(
                    selection, len(ordered), previous, seed, name, self.revision, step
                )
            if index is None:
                return None
        else:
            index = 0 if previous is None else previous + 1
        self.last_selected = ordered[index % len(ordered)]
        return self.last_selected

    def ordered_notes(
        self, selection: Literal["ascending", "descending", "played"]
    ) -> list[BankNote]:
        if selection == "played":
            ordered = (
                self.published
                if self.direction == "forward"
                else list(reversed(self.published))
            )
        elif selection in self._pitch_orders:
            ordered = self._pitch_orders[selection]
        else:
            keys = {
                (c, n.note_id): n.key
                for c in {r.capture_id for r in self.published}
                for n in self.source(c).notes
            }

            def order(ref: BankNote) -> tuple[int, str, str]:
                key = keys[ref.capture_id, ref.note_id]
                if key is None:
                    raise ValueError("MIDI selection requires a source key")
                return (
                    key if selection == "ascending" else -key,
                    ref.capture_id,
                    ref.note_id,
                )

            ordered = sorted(self.published, key=order)
            self._pitch_orders[selection] = ordered
        reverse = (
            selection == "descending"
            or selection == "played"
            and self.direction == "reverse"
        )
        if self.octaves.offsets == [0] and len(ordered) <= 65_536:
            return ordered.copy()
        return [
            ordered[i].model_copy(update={"octave_index": j})
            for i, j in expanded_indices(len(ordered), self.octaves, reverse)
        ]

    def source(self, capture_id: str) -> CapturedPhrase:
        if (
            self.live_snapshot is not None
            and self.live_snapshot.capture_id == capture_id
        ):
            return self.live_snapshot
        for take in self.takes:
            if take.phrase.capture_id == capture_id:
                return take.phrase
        raise ValueError("source capture is not in the bank")


class _Take(BaseModel, frozen=True):
    phrase: CapturedPhrase
    update: Literal["replace", "overdub"]

    @cached_property
    def retained_bytes(self) -> int:
        return sum(
            len(e.data) for e in self.phrase.events if isinstance(e, MidiEvent)
        ) + 8 * sum(len(n.expression_events) for n in self.phrase.notes)
