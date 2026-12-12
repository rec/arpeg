//! Place completed MIDI gestures while keeping their expression independent.

use crate::time_math::{OVERFLOW, add, div, mul};
use num_rational::Ratio;

use crate::capture::{CapturedPhrase, MidiEvent, SourceNote};

/// A placement uses source ticks for original timing and destination units
/// (beats in the live history player) for fitted timing.
pub type Tick = Ratio<i64>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placement {
    pub note_id: String,
    pub onset: Tick,
    pub gate: Option<Tick>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RealizedEvent {
    pub tuning_semitones: f64,
    pub at: Tick,
    pub data: Vec<u8>,
    pub source_note: String,
    pub source_event: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Timing {
    Original,
    Fit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlapPolicy {
    Reject,
    Handoff,
}

#[derive(Clone, Copy)]
struct Reservation {
    channel: u8,
    gate_end: Tick,
    last_control: Tick,
}

struct OrderedEvent {
    phase: u8,
    serial: usize,
    event: RealizedEvent,
}

pub fn render(
    phrase: &CapturedPhrase,
    placements: &[Placement],
    channels: &[u8],
    timing: Timing,
    overlap: OverlapPolicy,
) -> Result<Vec<RealizedEvent>, &'static str> {
    if channels.is_empty()
        || channels.iter().any(|channel| *channel > 15)
        || channels
            .iter()
            .enumerate()
            .any(|(index, channel)| channels[index + 1..].contains(channel))
    {
        return Err("MIDI channels must be unique values from 0 to 15");
    }
    if placements
        .iter()
        .any(|placement| placement.onset < Tick::from_integer(0))
        || placements
            .windows(2)
            .any(|pair| pair[1].onset < pair[0].onset)
    {
        return Err("placements must have nonnegative ordered onsets");
    }
    let mut reservations = Vec::<Reservation>::new();
    let mut events = Vec::<OrderedEvent>::new();
    for (position, placement) in placements.iter().enumerate() {
        let note = phrase
            .notes
            .iter()
            .find(|note| note.note_id == placement.note_id)
            .ok_or("placement references an unknown source note")?;
        let source_gate_ticks = Tick::from_integer(
            note.gate_end_tick
                .checked_sub(note.onset_tick)
                .ok_or(OVERFLOW)?,
        );
        let output_gate = placement.gate.unwrap_or(source_gate_ticks);
        if output_gate < Tick::from_integer(0) {
            return Err("output gate must be nonnegative");
        }
        if timing == Timing::Original && output_gate != source_gate_ticks {
            return Err("original timing requires the source gate");
        }
        let units_per_tick = if timing == Timing::Fit && source_gate_ticks > Tick::from_integer(0) {
            div(output_gate, source_gate_ticks)?
        } else {
            Tick::from_integer(1)
        };
        let next_onset = placements.get(position + 1).map(|next| next.onset);
        let planned_end = add(placement.onset, output_gate)?;
        let clipped =
            overlap == OverlapPolicy::Handoff && next_onset.is_some_and(|next| next < planned_end);
        let end = if clipped {
            next_onset.expect("clipped placement has a successor")
        } else {
            planned_end
        };
        let mut controls = Vec::new();
        for &index in &note.expression_events {
            let source_tick = phrase
                .events
                .get(index)
                .ok_or("missing expression event")?
                .tick;
            let delta = source_tick.checked_sub(note.onset_tick).ok_or(OVERFLOW)?;
            let at = add(placement.onset, mul(delta.into(), units_per_tick)?)?;
            if at < end {
                controls.push((index, at));
            }
        }
        let channel = *channels
            .iter()
            .find(|channel| {
                reservations.iter().all(|reservation| {
                    reservation.channel != **channel
                        || reservation.gate_end <= placement.onset
                            && reservation.last_control < placement.onset
                })
            })
            .ok_or("no MIDI channel is free for independent expression")?;
        reservations.push(Reservation {
            channel,
            gate_end: end,
            last_control: controls
                .iter()
                .map(|&(_, at)| at)
                .max()
                .unwrap_or(Tick::from_integer(-1)),
        });
        let emitter = Emitter {
            phrase,
            note,
            channel,
        };
        let mut states: Vec<_> = note.entry_state.values().collect();
        states.sort_by_key(|state| state.source_event);
        for state in states {
            if let Some(index) = state.source_event {
                emitter.append(&mut events, placement.onset, 1, Some(index), None)?;
            }
        }
        // Keep instantaneous entry, attack and release in serial order.
        let instant = end == placement.onset;
        emitter.append(
            &mut events,
            placement.onset,
            if instant { 1 } else { 2 },
            Some(note.onset_event),
            None,
        )?;
        for (index, at) in controls {
            emitter.append(&mut events, at, 3, Some(index), None)?;
        }
        let release = [0x80 | channel, note.key, 0];
        emitter.append(
            &mut events,
            end,
            u8::from(instant),
            if clipped { None } else { note.release_event },
            Some(&release),
        )?;
    }
    events.sort_by_key(|ordered| (ordered.event.at, ordered.phase, ordered.serial));
    Ok(events.into_iter().map(|ordered| ordered.event).collect())
}

pub fn reorder(
    phrase: &CapturedPhrase,
    note_ids: &[&str],
    channels: &[u8],
) -> Result<Vec<RealizedEvent>, &'static str> {
    let mut placements = Vec::new();
    let mut at = Tick::from_integer(0);
    for note_id in note_ids {
        let note = phrase
            .notes
            .iter()
            .find(|note| note.note_id == *note_id)
            .ok_or("placement references an unknown source note")?;
        placements.push(Placement {
            note_id: (*note_id).into(),
            onset: at,
            gate: None,
        });
        at = add(
            at,
            note.cell_end_tick
                .checked_sub(note.onset_tick)
                .ok_or(OVERFLOW)?
                .into(),
        )?;
    }
    render(
        phrase,
        &placements,
        channels,
        Timing::Original,
        OverlapPolicy::Reject,
    )
}

struct Emitter<'a> {
    phrase: &'a CapturedPhrase,
    note: &'a SourceNote,
    channel: u8,
}

impl Emitter<'_> {
    fn append(
        &self,
        events: &mut Vec<OrderedEvent>,
        at: Tick,
        phase: u8,
        source_event: Option<usize>,
        fallback: Option<&[u8]>,
    ) -> Result<(), &'static str> {
        let data = if let Some(index) = source_event {
            midi(
                self.phrase
                    .events
                    .get(index)
                    .ok_or("missing gesture event")?,
            )?
        } else {
            fallback.ok_or("MIDI gesture requires source event")?
        };
        let mut data = data.to_vec();
        data[0] = data[0] & 0xf0 | self.channel;
        events.push(OrderedEvent {
            phase,
            serial: events.len(),
            event: RealizedEvent {
                tuning_semitones: 0.0,
                at,
                data,
                source_note: self.note.note_id.clone(),
                source_event,
            },
        });
        Ok(())
    }
}

fn midi(event: &MidiEvent) -> Result<&[u8], &'static str> {
    if (event.data.len() != 3 && !(event.data.len() == 2 && event.data[0] & 0xf0 == 0xd0))
        || !(0x80..0xf0).contains(&event.data[0])
    {
        return Err("MIDI gesture references a non-channel event");
    }
    Ok(&event.data)
}
