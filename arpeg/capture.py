"""Capture MIDI note gestures without changing the source event ledger."""

from __future__ import annotations

from typing import Literal, Self

from pydantic import BaseModel, Field, model_validator
from ufor.arpeggiator_capture import CapturedPhrase, EntryState, SourceNote
from ufor.events import MidiEvent
from ufor.time import Timebase

CAPTURE_BYTES = 16 * 1024 * 1024


class MidiCaptureProfile(BaseModel, frozen=True):
    """Interpret a MIDI channel's notes and channel expression."""

    channel: int = Field(default=0, ge=0, le=15)
    overlap: Literal["handoff", "independent"] = "handoff"
    breath_cc: int = Field(default=2, ge=0, le=127)
    track_bend: bool = True
    tail_ticks: int = Field(default=0, ge=0)


class MidiCapture(BaseModel):
    """Record one explicitly delimited phrase in native source ticks."""

    capture_id: str
    timebase: Timebase
    profile: MidiCaptureProfile = Field(default_factory=MidiCaptureProfile, frozen=True)
    events: list[MidiEvent] = Field(default_factory=list)
    segments: list[_Segment] = Field(default_factory=list)
    prefix_events: list[int] = Field(default_factory=list)
    controller_state: dict[str, EntryState] = Field(default_factory=dict)
    active: list[int] = Field(default_factory=list)
    reported_notes: list[str] = Field(default_factory=list)
    discarded_notes: int = 0
    advanced_through: int | None = None
    closed: bool = False
    _retained_bytes: int = 0

    @model_validator(mode="after")
    def initial_state(self) -> Self:
        self._count_bytes()
        if not self.controller_state:
            self.controller_state = {"breath": EntryState()}
            if self.profile.track_bend:
                self.controller_state["bend"] = EntryState()
        return self

    def _count_bytes(self) -> None:
        self._retained_bytes = sum(len(e.data) for e in self.events) + 8 * sum(
            len(n.expression_events) for n in self.segments
        )

    def bytes_after(self, event: MidiEvent) -> int:
        """Charge one wire payload plus one index per expression recipient."""
        data = event.data
        profile = self.profile
        expression = (
            len(data) == 2
            and data[0] == 0xD0 + profile.channel
            or len(data) == 3
            and (
                data[0] == 0xB0 + profile.channel
                and data[1] == profile.breath_cc
                or data[0] == 0xE0 + profile.channel
                and profile.track_bend
            )
        )
        return (
            self._retained_bytes
            + len(data)
            + (8 * len(self.active) if expression else 0)
        )

    def accept(self, event: MidiEvent, note_id: str | None = None) -> None:
        """Append one wire event in (tick, ordinal) order."""
        if self.closed:
            raise ValueError("capture has ended")
        if self.advanced_through is not None and event.tick <= self.advanced_through:
            raise ValueError("MIDI event arrived after its capture time was published")
        if (
            event.tick < 0
            or self.events
            and (
                event.tick,
                event.ordinal,
            )
            <= (self.events[-1].tick, self.events[-1].ordinal)
        ):
            raise ValueError("capture events must increase in (tick, ordinal) order")
        status = event.data[0]
        kind = status & 0xF0
        onset = (
            0x80 <= status < 0xF0
            and status & 15 == self.profile.channel
            and kind == 0x90
            and len(event.data) == 3
            and event.data[2] > 0
        )
        if onset:
            if note_id is None:
                note_id = f"note-{self.discarded_notes + len(self.segments)}"
            if any(n.note_id == note_id for n in self.segments):
                raise ValueError("duplicate source note ID")
            if (
                self.profile.overlap == "handoff"
                and self.segments
                and self.segments[-1].onset_tick == event.tick
            ):
                raise ValueError("simultaneous onsets require independent overlap")
        if (usage := self.bytes_after(event)) > CAPTURE_BYTES:
            raise ValueError("capture payload and expression references exceed 16 MiB")
        self._retained_bytes = usage
        index = len(self.events)
        self.events.append(event)
        if not 0x80 <= status < 0xF0 or status & 15 != self.profile.channel:
            self._retain_context(index)
            return
        if kind == 0xD0 and len(event.data) == 2:
            self.controller_state["pressure"] = EntryState(
                value=event.data[1] / 127, source_event=index
            )
            self._expression_or_context(index)
            return
        if len(event.data) != 3:
            self._retain_context(index)
            return
        _, first, value = event.data
        if onset:
            assert note_id is not None
            self._onset(index, first, value, note_id)
        elif kind == 0x80 or kind == 0x90 and value == 0:
            self._release(index, first, value)
        elif kind == 0xB0 and first == self.profile.breath_cc:
            self.controller_state["breath"] = EntryState(
                value=value / 127, source_event=index
            )
            self._expression_or_context(index)
        elif kind == 0xE0 and self.profile.track_bend:
            bend = (first | value << 7) - 8192
            self.controller_state["bend"] = EntryState(
                value=bend / 8192, source_event=index
            )
            self._expression_or_context(index)
        else:
            self._retain_context(index)

    def finish(self, end_tick: int) -> CapturedPhrase:
        """End open gates and trailing cells at the declared phrase boundary."""
        if self.closed:
            raise ValueError("capture has ended")
        if (
            end_tick < 0
            or self.events
            and end_tick < self.events[-1].tick
            or self.advanced_through is not None
            and end_tick < self.advanced_through
        ):
            raise ValueError("phrase end precedes source events")
        if any(n.onset_tick >= end_tick for n in self.segments):
            raise ValueError("cell end must follow onset")
        for segment in self.segments:
            if segment.gate_end_tick is None:
                segment.gate_end_tick = end_tick
            if segment.cell_end_tick is None:
                self._close_cell(segment, end_tick)
        phrase = CapturedPhrase(
            capture_id=self.capture_id,
            timebase=self.timebase,
            end_tick=end_tick,
            events=self.events,
            prefix_events=self.prefix_events,
            notes=[self._source_note(n) for n in self.segments],
        )
        self.closed = True
        return phrase

    def advance(self, through_tick: int) -> list[SourceNote]:
        """Publish newly complete cells after their declared capture tail."""
        if self.closed:
            raise ValueError("capture has ended")
        if (
            through_tick < 0
            or self.events
            and through_tick < self.events[-1].tick
            or self.advanced_through is not None
            and through_tick < self.advanced_through
        ):
            raise ValueError("capture time precedes source events")
        self.advanced_through = through_tick
        return self._complete_through(through_tick)

    def _complete_through(self, through_tick: int) -> list[SourceNote]:
        ready: list[SourceNote] = []
        reported = set(self.reported_notes)
        for index, segment in enumerate(self.segments):
            gate = segment.gate_end_tick
            if (
                gate is None
                or through_tick < gate + self.profile.tail_ticks
                or through_tick <= segment.onset_tick
            ):
                continue
            if segment.cell_end_tick is None and index not in self.active:
                self._close_cell(
                    segment, max(gate + self.profile.tail_ticks, segment.onset_tick + 1)
                )
            if segment.cell_end_tick is not None and segment.note_id not in reported:
                ready.append(self._source_note(segment))
                self.reported_notes.append(segment.note_id)
        return ready

    def snapshot(self, through_tick: int, *, floor: int = 0) -> CapturedPhrase:
        """Expose complete notes and the current source ledger while recording."""
        self.advance(through_tick)
        reported = set(self.reported_notes)
        return CapturedPhrase(
            capture_id=self.capture_id,
            timebase=self.timebase,
            end_tick=through_tick,
            events=self.events,
            notes=[
                self._source_note(n)
                for n in self.segments[floor:]
                if n.note_id in reported
            ],
            prefix_events=self.prefix_events,
        )

    def compact_history(self, capacity: int, floor: int) -> int:
        """Keep selectable and incomplete notes and remap their ledger references."""
        if self.events:
            self._complete_through(self.events[-1].tick - 1)
        reported = set(self.reported_notes)
        visible = [
            i
            for i, n in enumerate(self.segments)
            if i >= floor and n.note_id in reported
        ]
        cutoff = visible[-capacity] if len(visible) >= capacity else floor
        kept = [
            i
            for i, n in enumerate(self.segments)
            if i >= cutoff or n.note_id not in reported
        ]
        segment_indices = {old: new for new, old in enumerate(kept)}
        self.discarded_notes += len(self.segments) - len(kept)
        self.segments = [self.segments[i] for i in kept]
        self.active = [segment_indices[i] for i in self.active]
        self.reported_notes = [
            n.note_id for n in self.segments if n.note_id in reported
        ]

        references = {len(self.events) - 1} if self.events else set()
        for segment in self.segments:
            references.add(segment.onset_event)
            if segment.release_event is not None:
                references.add(segment.release_event)
            references.update(segment.expression_events)
            references.update(segment.following_events)
            references.update(
                s.source_event
                for s in segment.entry_state.values()
                if s.source_event is not None
            )
        references.update(
            s.source_event
            for s in self.controller_state.values()
            if s.source_event is not None
        )
        ordered = sorted(references)
        indices = {old: new for new, old in enumerate(ordered)}
        self.events = [self.events[i] for i in ordered]
        self.prefix_events = [indices[i] for i in self.prefix_events if i in indices]
        self.controller_state = _remap_entry_state(self.controller_state, indices)
        for segment in self.segments:
            segment.onset_event = indices[segment.onset_event]
            if segment.release_event is not None:
                segment.release_event = indices[segment.release_event]
            segment.expression_events = [indices[i] for i in segment.expression_events]
            segment.following_events = [indices[i] for i in segment.following_events]
            segment.entry_state = _remap_entry_state(segment.entry_state, indices)
        self._count_bytes()
        return sum(i < floor for i in kept)

    def _close_cell(self, segment: _Segment, end: int) -> None:
        segment.cell_end_tick = end
        segment.following_events = [
            i for i in segment.following_events if self.events[i].tick < end
        ]

    def _onset(self, index: int, key: int, velocity: int, note_id: str) -> None:
        tick = self.events[index].tick
        if self.profile.overlap == "handoff":
            for active in self.active:
                segment = self.segments[active]
                segment.gate_end_tick = tick
            self.active.clear()
            if self.segments and self.segments[-1].cell_end_tick is None:
                self._close_cell(self.segments[-1], tick)
        self.segments.append(
            _Segment(
                note_id=note_id,
                onset_tick=tick,
                onset_event=index,
                key=key,
                velocity=velocity,
                entry_state=self.controller_state.copy(),
            )
        )
        self.active.append(len(self.segments) - 1)

    def _release(self, index: int, key: int, velocity: int) -> None:
        for active in self.active:
            segment = self.segments[active]
            if segment.key == key:
                segment.gate_end_tick = self.events[index].tick
                segment.release_event = index
                segment.release_velocity = velocity
                self.active.remove(active)
                return
        self._retain_context(index)

    def _expression_or_context(self, index: int) -> None:
        if self.active:
            for active in self.active:
                self.segments[active].expression_events.append(index)
        elif self.segments:
            self._retain_context(index)

    def _retain_context(self, index: int) -> None:
        if not self.segments:
            self.prefix_events.append(index)
        elif not self.active and self.segments[-1].cell_end_tick is None:
            self.segments[-1].following_events.append(index)

    def _source_note(self, segment: _Segment) -> SourceNote:
        assert segment.gate_end_tick is not None
        assert segment.cell_end_tick is not None
        return SourceNote(
            capture_id=self.capture_id,
            note_id=segment.note_id,
            onset_tick=segment.onset_tick,
            gate_end_tick=segment.gate_end_tick,
            cell_end_tick=segment.cell_end_tick,
            onset_event=segment.onset_event,
            release_event=segment.release_event,
            expression_events=segment.expression_events,
            following_events=segment.following_events,
            entry_state=segment.entry_state,
            key=segment.key,
            velocity=segment.velocity / 127,
            release_velocity=(
                segment.release_velocity / 127
                if segment.release_velocity is not None
                else None
            ),
        )


class _Segment(BaseModel):
    note_id: str
    onset_tick: int
    onset_event: int
    key: int
    velocity: int
    entry_state: dict[str, EntryState]
    gate_end_tick: int | None = None
    cell_end_tick: int | None = None
    release_event: int | None = None
    release_velocity: int | None = None
    expression_events: list[int] = Field(default_factory=list)
    following_events: list[int] = Field(default_factory=list)


def _remap_entry_state(
    states: dict[str, EntryState], indices: dict[int, int]
) -> dict[str, EntryState]:
    return {
        key: s.model_copy(update={"source_event": indices[s.source_event]})
        if s.source_event is not None
        else s
        for key, s in states.items()
    }
