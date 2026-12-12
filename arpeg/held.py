"""Deterministic held-note arpeggiation on an exact local beat grid."""

from bisect import bisect_right, insort
from fractions import Fraction
from itertools import groupby

from ufor.arpeggiator import (
    ArpeggiatorScore,
    Ascending,
    Descending,
    Euclidean,
    Grid,
    HeldBank,
    LatchedBank,
    Played,
)
from ufor.arpeggiator_capture import CapturedPhrase, Occurrence, SourceNote
from ufor.base import Identifier
from ufor.control import Clock, TempoMap

from .rhythm import allows_step, grid_duration, rhythm_position


def render_held(
    profile: ArpeggiatorScore,
    phrase: CapturedPhrase,
    tempo: TempoMap,
    through: Fraction,
    destination: Identifier,
) -> list[Occurrence]:
    """Render supported held and latched selections before ``through``."""
    body = profile.body
    if body.strum is not None or body.lanes is not None or body.channel != 1:
        raise ValueError("strums and channel lanes require live playback")
    if not isinstance(body.bank, (HeldBank, LatchedBank)):
        raise ValueError("held rendering requires a held or latched bank")
    selection = body.selection
    if not isinstance(selection, (Ascending, Descending, Played)):
        raise ValueError("held rendering requires a classic note selection")
    if isinstance(selection, (Ascending, Descending)) and selection.key != "pitch":
        raise ValueError("held rendering requires pitch selection")
    if isinstance(selection, Ascending) and selection.repeats != 1:
        raise ValueError("held rendering does not support repeated selections")
    if not isinstance(body.rhythm, (Grid, Euclidean)):
        raise ValueError("held rendering requires grid or Euclidean rhythm")
    if body.patterns is not None:
        raise ValueError("accent and gate patterns currently require live input")
    if body.probability != 1:
        raise ValueError("probability currently requires live input")
    if body.transposition.semitones != 0:
        raise ValueError("transposition currently requires live input")
    if body.selection_offset.ranks != 0:
        raise ValueError("selection offset currently requires live input")
    if body.octaves.offsets != [0]:
        raise ValueError("octave expansion currently requires live input")
    if body.tuning is not None:
        raise ValueError("tuning currently requires live input")
    if body.scale is not None:
        raise ValueError("scale mapping currently requires live input")
    if body.inversion:
        raise ValueError("inversion currently requires live input")
    if body.voicing is not None:
        raise ValueError("voicing currently requires live input")
    if body.register_limits is not None:
        raise ValueError("register limits currently require live input")
    if any(s != "current" for s in body.expression.lanes.values()):
        raise ValueError(
            "per-lane recorded and Envelfo expression require live playback"
        )
    if body.retrigger != "on_empty":
        raise ValueError("held rendering does not support bank-edit retrigger")
    if through < 0:
        raise ValueError("render horizon must be nonnegative")

    step = Fraction(body.rhythm.step.removesuffix(" beat"))
    note_times = [
        (
            note,
            tempo.elapsed_beats(
                Fraction(0),
                Fraction(
                    note.onset_tick * phrase.timebase.rate.denominator,
                    phrase.timebase.rate.numerator,
                ),
            ),
            tempo.elapsed_beats(
                Fraction(0),
                Fraction(
                    note.gate_end_tick * phrase.timebase.rate.denominator,
                    phrase.timebase.rate.numerator,
                ),
            ),
        )
        for note in phrase.notes
    ]
    if any(n.key is None for n, _, _ in note_times):
        raise ValueError("held pitch selection requires keyed notes")

    steps, _ = rhythm_position(body.rhythm, through)
    if steps > 1_000_000:
        raise ValueError("file rendering exceeds one million rhythm steps")
    changes = _bank_changes(note_times, body.bank)
    del note_times
    empty: list[Fraction] = []
    size = 0
    for boundary, edits in changes:
        size += sum(1 if a else -1 for a, _ in edits)
        if not size:
            empty.append(boundary)

    occurrences: list[Occurrence] = []
    active: list[tuple[Fraction, str]] = []
    previous_key: tuple[Fraction, str] | None = None
    revision = cursor = index = 0
    at = Fraction(0)
    while index < steps:
        changed = False
        while cursor < len(changes) and changes[cursor][0] <= at:
            for add, note in changes[cursor][1]:
                key = _selection_key(note, selection)
                if add:
                    insort(active, key)
                else:
                    active.pop(bisect_right(active, key) - 1)
            cursor += 1
            changed = True
        if changed:
            revision += 1
        if not active:
            previous_key = None
            if cursor == len(changes) or changes[cursor][0] >= through:
                break
            index, at = rhythm_position(body.rhythm, changes[cursor][0])
            continue
        duration = grid_duration(step, body.rhythm.swing, index, body.rhythm.groove)
        play = allows_step(body.rhythm, index)
        index += 1
        onset = at
        at += duration
        if not play:
            continue
        rank = bisect_right(active, previous_key) if previous_key is not None else 0
        previous_key = active[rank % len(active)]
        gate_end = onset + duration * body.gate
        if (i := bisect_right(empty, onset)) < len(empty):
            gate_end = min(gate_end, empty[i])
        occurrences.append(
            Occurrence(
                source_capture=phrase.capture_id,
                source_note=previous_key[1],
                bank_revision=revision,
                decision=len(occurrences),
                destination=destination,
                trigger_id=f"arp-{len(occurrences)}",
                clock=Clock.beats,
                onset=onset,
                gate_end=gate_end,
            )
        )
    return occurrences


def _selection_key(
    note: SourceNote, selection: Ascending | Descending | Played
) -> tuple[Fraction, str]:
    if isinstance(selection, Played):
        position = Fraction(note.onset_tick)
        return (
            -position if selection.direction == "reverse" else position
        ), note.note_id
    assert note.key is not None
    pitch = Fraction(note.key)
    return (-pitch if isinstance(selection, Descending) else pitch), note.note_id


def _bank_changes(
    note_times: list[tuple[SourceNote, Fraction, Fraction]],
    bank: HeldBank | LatchedBank,
) -> list[tuple[Fraction, list[tuple[bool, SourceNote]]]]:
    changes: dict[Fraction, list[tuple[bool, SourceNote]]] = {}
    if isinstance(bank, HeldBank):
        for note, start, end in note_times:
            if start < end:
                changes.setdefault(start, []).append((True, note))
                changes.setdefault(end, []).append((False, note))
        return sorted(changes.items())

    latched: dict[int, list[SourceNote]] = {}
    held_until = Fraction(0)
    note_times.sort(key=lambda t: t[1])
    for start, group in groupby(note_times, key=lambda t: t[1]):
        edits = changes[start] = []
        if bank.update == "replace" and start >= held_until:
            edits.extend((False, n) for g in latched.values() for n in g)
            latched.clear()
        toggled_off: set[int] = set()
        seen: set[int] = set()
        for note, _, end in group:
            assert note.key is not None
            held_until = max(held_until, end)
            if bank.update == "toggle" and note.key not in seen and note.key in latched:
                edits.extend((False, n) for n in latched.pop(note.key))
                toggled_off.add(note.key)
            seen.add(note.key)
            if note.key not in toggled_off:
                if bank.update != "add":
                    latched.setdefault(note.key, []).append(note)
                edits.append((True, note))
    return list(changes.items())
