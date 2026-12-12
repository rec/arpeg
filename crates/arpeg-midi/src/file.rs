//! Render single-track Standard MIDI Files with the portable arpeggiator.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use arpeg_core::{Beat, HeldNote, bank::CaptureMode, live::Retrigger, render_held};
use midly::{
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::{u4, u7, u28},
};

use crate::{Profile, expression::Source, parse_profile};

pub fn render_file(profile: &str, input: &[u8], path: Option<&Path>) -> Result<Vec<u8>, String> {
    let profile = match parse_profile(profile, path)? {
        Profile::Classic(p) => p,
        Profile::Captured(p) => {
            return Err(if p.mode == CaptureMode::Phrase {
                "phrase profiles require live MIDI input"
            } else {
                "history profiles require live MIDI input"
            }
            .into());
        }
    };
    if profile.patterns.is_some() {
        return Err("accent and gate patterns currently require live input".into());
    }
    if profile.chance.probability != Beat::from_integer(1) {
        return Err("probability currently requires live input".into());
    }
    if profile.strum_spacing.is_some() || !profile.lanes.is_empty() || profile.channel != 0 {
        return Err("strums and channel lanes require live playback".into());
    }
    if profile.transposition != 0 {
        return Err("transposition currently requires live input".into());
    }
    if profile.selection_offset != 0 {
        return Err("selection offset currently requires live input".into());
    }
    if profile.octaves.offsets != [0] {
        return Err("octave expansion currently requires live input".into());
    }
    if profile.tuning.is_some() {
        return Err("tuning currently requires live input".into());
    }
    if profile.inversion != 0 {
        return Err("inversion currently requires live input".into());
    }
    if !profile.voicing.is_empty() {
        return Err("voicing currently requires live input".into());
    }
    if profile.scale.is_some() {
        return Err("scale mapping currently requires live input".into());
    }
    if profile.register_limits.is_some() {
        return Err("register limits currently require live input".into());
    }
    if profile
        .expression_sources
        .values()
        .any(|s| *s != Source::Current)
    {
        return Err("Envelfo expression requires live playback".into());
    }
    if profile.retrigger != Retrigger::OnEmpty {
        return Err("file rendering does not support bank-edit retrigger".into());
    }
    let file = Smf::parse(input).map_err(|e| e.to_string())?;
    if file.header.format != Format::SingleTrack || file.tracks.len() != 1 {
        return Err("only single-track MIDI files are supported".into());
    }
    let Timing::Metrical(ticks_per_beat) = file.header.timing else {
        return Err("only metrical MIDI timing is supported".into());
    };
    let ticks_per_beat = ticks_per_beat.as_int();
    if ticks_per_beat == 0 {
        return Err("MIDI ticks per beat must be positive".into());
    }
    let mut notes = Vec::new();
    let mut active: HashMap<(u8, u8), VecDeque<usize>> = HashMap::new();
    let mut tempo = Vec::new();
    let mut at = 0u32;
    let mut end = None;
    for event in &file.tracks[0] {
        if end.is_some() {
            return Err("MIDI events occur after end-of-track".into());
        }
        at = at
            .checked_add(event.delta.as_int())
            .ok_or("MIDI time overflow")?;
        match event.kind {
            TrackEventKind::Midi {
                channel,
                message: MidiMessage::NoteOn { key, vel },
            } if vel.as_int() != 0 => {
                let index = notes.len();
                notes.push(InputNote {
                    id: format!("n{index:020}"),
                    key,
                    channel,
                    velocity: vel,
                    onset: at,
                    release: None,
                    release_message: None,
                });
                active
                    .entry((channel.as_int(), key.as_int()))
                    .or_default()
                    .push_back(index);
            }
            TrackEventKind::Midi {
                channel,
                message:
                    message @ (MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, vel: _ }),
            } => {
                let index = active
                    .get_mut(&(channel.as_int(), key.as_int()))
                    .and_then(VecDeque::pop_front)
                    .ok_or("MIDI release has no matching onset")?;
                notes[index].release = Some(at);
                notes[index].release_message = Some(message);
            }
            TrackEventKind::Meta(MetaMessage::Tempo(value)) => tempo.push((at, value)),
            TrackEventKind::Meta(MetaMessage::EndOfTrack) => end = Some(at),
            _ => return Err("unsupported MIDI event in held-note input".into()),
        }
    }
    let end = end.ok_or("MIDI file has no end-of-track event")?;
    if notes.iter().any(|note| note.release.is_none()) {
        return Err("MIDI input has unreleased notes".into());
    }
    let held: Vec<_> = notes
        .iter()
        .map(|note| HeldNote {
            id: &note.id,
            key: i32::from(note.key.as_int()),
            onset: Beat::new(i64::from(note.onset), i64::from(ticks_per_beat)),
            release: Beat::new(
                i64::from(note.release.expect("checked release")),
                i64::from(ticks_per_beat),
            ),
        })
        .collect();
    let through = Beat::new(i64::from(end), i64::from(ticks_per_beat));
    let occurrences = render_held(
        &held,
        profile.bank,
        profile.selection,
        profile.rhythm,
        profile.gate,
        through,
    )
    .map_err(str::to_owned)?;
    let mut events: Vec<TimedEvent> = tempo
        .into_iter()
        .map(|(tick, value)| TimedEvent {
            tick,
            priority: 0,
            decision: 0,
            phase: 0,
            kind: TrackEventKind::Meta(MetaMessage::Tempo(value)),
        })
        .collect();
    let sources: HashMap<_, _> = notes.iter().map(|note| (note.id.as_str(), note)).collect();
    let mut owned_end = HashMap::new();
    for occurrence in &occurrences {
        let note = sources[occurrence.source_id];
        let key = (note.channel.as_int(), note.key.as_int());
        if owned_end
            .get(&key)
            .is_some_and(|end| *end > occurrence.onset)
        {
            return Err("overlapping same-key output requires an allocation policy".into());
        }
        owned_end.insert(key, occurrence.gate_end);
        let onset = round_tick(occurrence.onset, ticks_per_beat)?;
        let gate_end = round_tick(occurrence.gate_end, ticks_per_beat)?;
        events.push(TimedEvent {
            tick: onset,
            priority: 1,
            decision: occurrence.decision,
            phase: 0,
            kind: TrackEventKind::Midi {
                channel: note.channel,
                message: MidiMessage::NoteOn {
                    key: note.key,
                    vel: note.velocity,
                },
            },
        });
        events.push(TimedEvent {
            tick: gate_end,
            priority: if gate_end == onset { 1 } else { 0 },
            decision: occurrence.decision,
            phase: if gate_end == onset { 1 } else { 0 },
            kind: TrackEventKind::Midi {
                channel: note.channel,
                message: note.release_message.expect("checked release"),
            },
        });
    }
    events.sort_by_key(|event| (event.tick, event.priority, event.decision, event.phase));
    let final_tick = events.last().map_or(end, |event| end.max(event.tick));
    events.push(TimedEvent {
        tick: final_tick,
        priority: 3,
        decision: occurrences.len(),
        phase: 0,
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    let mut previous = 0;
    let track: Vec<_> = events
        .into_iter()
        .map(|event| {
            let delta = event.tick - previous;
            previous = event.tick;
            Ok(TrackEvent {
                delta: u28::try_from(delta).ok_or("MIDI delta exceeds 28 bits")?,
                kind: event.kind,
            })
        })
        .collect::<Result<_, String>>()?;
    let output = Smf {
        header: Header::new(Format::SingleTrack, Timing::Metrical(ticks_per_beat.into())),
        tracks: vec![track],
    };
    let mut bytes = Vec::new();
    output.write_std(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

struct InputNote {
    id: String,
    key: u7,
    channel: u4,
    velocity: u7,
    onset: u32,
    release: Option<u32>,
    release_message: Option<MidiMessage>,
}

struct TimedEvent<'a> {
    tick: u32,
    priority: u8,
    decision: usize,
    phase: u8,
    kind: TrackEventKind<'a>,
}

fn round_tick(beat: Beat, ticks_per_beat: u16) -> Result<u32, String> {
    let scaled = beat * i64::from(ticks_per_beat);
    let numerator = *scaled.numer();
    let denominator = *scaled.denom();
    let whole = numerator / denominator;
    let remainder = numerator % denominator;
    let rounded = whole
        + i64::from(
            remainder * 2 > denominator || (remainder * 2 == denominator && whole % 2 != 0),
        );
    u32::try_from(rounded).map_err(|_| "output MIDI tick is out of range".into())
}
