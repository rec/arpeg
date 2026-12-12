//! Stepwise history and phrase selection with owned MIDI output for completed gestures.

use crate::time_math::{OVERFLOW, add, div, mul};
use std::collections::VecDeque;

use crate::{
    Beat, Selection,
    bank::{CaptureBank, CaptureMode},
    capture::{MidiEvent, Profile},
    chance::Chance,
    gesture::{self, OverlapPolicy, Placement, RealizedEvent, Tick, Timing},
    ports::{InputPort, PerformancePorts},
};

pub struct HistoryArpeggiator {
    pub bank: CaptureBank,
    capture_profile: Profile,
    next_capture_id: u64,
    step: Beat,
    pub swing: Beat,
    pub groove: Option<Vec<Beat>>,
    pub patterns: crate::rhythm::StepPatterns,
    pub ports: PerformancePorts,
    pub chance: Chance,
    step_index: i64,
    decision_count: u64,
    next_step: Beat,
    queue: VecDeque<RealizedEvent>,
    sounding: Option<(String, u8)>,
    pub processed_to: Beat,
    pub capture_to: i64,
    pub inclusive: bool,
    input_events: usize,
    current_expression: bool,
}

impl HistoryArpeggiator {
    pub fn new(
        mode: CaptureMode,
        selection: Selection,
        retrigger_on_edit: bool,
        step: Beat,
        gate: Beat,
        profile: Profile,
        current_expression: bool,
    ) -> Result<Self, &'static str> {
        if step <= Beat::from_integer(0) || gate < Beat::from_integer(0) {
            return Err("capture playback requires positive step and nonnegative gate");
        }
        Ok(Self {
            bank: CaptureBank::new(mode, selection, retrigger_on_edit, profile)?,
            capture_profile: profile,
            next_capture_id: 0,
            step,
            swing: Beat::new(1, 2),
            groove: None,
            patterns: crate::rhythm::StepPatterns::default(),
            ports: PerformancePorts::new(gate, Beat::from_integer(1)),
            chance: Chance::default(),
            step_index: 0,
            decision_count: 0,
            next_step: Beat::from_integer(0),
            queue: VecDeque::new(),
            sounding: None,
            processed_to: Beat::from_integer(0),
            capture_to: 0,
            inclusive: false,
            input_events: 0,
            current_expression,
        })
    }

    pub fn accept(&mut self, event: MidiEvent) -> Result<(), &'static str> {
        if self.bank.mode == CaptureMode::Phrase && self.bank.recording.is_none() {
            return Ok(());
        }
        if self.bank.mode == CaptureMode::Phrase && self.input_events >= 1_000_000 {
            return Err("live capture reached its event limit");
        }
        if event.tick < self.capture_to || event.tick == self.capture_to && self.inclusive {
            return Err("MIDI input arrived after its live output time");
        }
        self.bank.accept(event)?;
        if self.bank.mode == CaptureMode::Phrase {
            self.input_events += 1;
        }
        Ok(())
    }

    /// Process before `beat`, using the corresponding capture time in microseconds.
    pub fn before(
        &mut self,
        beat: Beat,
        capture_tick: i64,
    ) -> Result<Vec<RealizedEvent>, &'static str> {
        self.process(beat, capture_tick, false)
    }

    /// Process through `beat`, using the corresponding capture time in microseconds.
    pub fn advance(
        &mut self,
        beat: Beat,
        capture_tick: i64,
    ) -> Result<Vec<RealizedEvent>, &'static str> {
        self.process(beat, capture_tick, true)
    }

    pub fn control(
        &mut self,
        at: Beat,
        tick: i64,
        port: InputPort,
        value: Beat,
    ) -> Result<Vec<RealizedEvent>, &'static str> {
        PerformancePorts::check_control(port, value, self.chance.seed)?;
        if at < self.processed_to {
            return Err("live time must not go backwards");
        }
        let output = if at > self.processed_to {
            self.before(at, tick)?
        } else {
            Vec::new()
        };
        self.ports.queue(port, value)?;
        Ok(output)
    }

    pub fn clear(&mut self, at: Beat, tick: i64) -> Result<Vec<RealizedEvent>, &'static str> {
        let mut events = if at == self.processed_to && self.inclusive {
            Vec::new()
        } else {
            self.before(at, tick)?
        };
        self.queue.clear();
        if let Some((source_note, key)) = self.sounding.take() {
            events.push(RealizedEvent {
                tuning_semitones: 0.0,
                at,
                data: vec![0x80, key, 0],
                source_note,
                source_event: None,
            });
        }
        if self.bank.mode == CaptureMode::Phrase {
            self.bank.clear();
            self.input_events = 0;
        } else {
            self.bank.clear_history()?;
        }
        Ok(events)
    }

    pub fn check_control(&self, command: &str) -> Result<(), &'static str> {
        if self.bank.mode != CaptureMode::Phrase {
            return Err("capture controls require a phrase bank");
        }
        self.bank.check_control(command)
    }

    pub fn capture(
        &mut self,
        command: &str,
        at: Beat,
        tick: i64,
    ) -> Result<Vec<RealizedEvent>, &'static str> {
        self.check_control(command)?;
        let events = if at > self.processed_to {
            self.before(at, tick)?
        } else {
            Vec::new()
        };
        match command {
            "record" => {
                self.bank.record(
                    &format!("take-{}", self.next_capture_id),
                    self.capture_profile,
                )?;
                self.next_capture_id = self
                    .next_capture_id
                    .checked_add(1)
                    .ok_or("capture identity limit reached")?;
            }
            "undo" => self.bank.undo()?,
            _ => self.bank.commit(tick, command == "overdub")?,
        }
        self.capture_to = tick;
        self.inclusive = false;
        Ok(events)
    }

    pub fn check_record_budget(&self, prefix_events: usize) -> Result<(), &'static str> {
        if self.input_events + prefix_events > 1_000_000 {
            Err("live capture reached its event limit")
        } else {
            Ok(())
        }
    }

    /// Cancel output at playback beat `at`, preserving the capture bank.
    pub fn pause(
        &mut self,
        at: Beat,
        capture_tick: i64,
    ) -> Result<Vec<RealizedEvent>, &'static str> {
        (self.step_index, self.next_step) = crate::rhythm::grid_position(
            self.step,
            self.swing,
            at.max(self.next_step),
            self.groove.as_deref(),
        )?;
        self.queue.clear();
        let output = self
            .sounding
            .take()
            .map_or(Vec::new(), |(source_note, key)| {
                vec![RealizedEvent {
                    tuning_semitones: 0.0,
                    at,
                    data: vec![0x80, key, 0],
                    source_note,
                    source_event: None,
                }]
            });
        self.processed_to = at;
        self.capture_to = capture_tick;
        self.inclusive = true;
        Ok(output)
    }

    pub fn relocate(&mut self, at: Beat, tick: i64) -> Result<Vec<RealizedEvent>, &'static str> {
        let output = self.pause(at, tick)?;
        (self.step_index, self.next_step) =
            crate::rhythm::grid_position(self.step, self.swing, at, self.groove.as_deref())?;
        self.ports.cancel_pending();
        self.bank.last_selected = None;
        self.bank.pattern_position = 0;
        self.inclusive = false;
        Ok(output)
    }

    fn process(
        &mut self,
        through: Beat,
        capture_tick: i64,
        inclusive: bool,
    ) -> Result<Vec<RealizedEvent>, &'static str> {
        if through < self.processed_to
            || through == self.processed_to && self.inclusive && !inclusive
        {
            return Err("live time must not go backwards");
        }
        if through > self.next_step {
            let (index, onset) = crate::rhythm::grid_position(
                self.step,
                self.swing,
                through,
                self.groove.as_deref(),
            )?;
            let due = index
                .saturating_sub(self.step_index)
                .saturating_add(i64::from(inclusive && onset == through));
            if due > crate::rhythm::LIVE_STEP_LIMIT {
                return Err("live rhythm catch-up exceeds 4096 steps");
            }
        }
        let mut output = Vec::new();
        loop {
            let deadline = self
                .queue
                .front()
                .map_or(self.next_step, |event| self.next_step.min(event.at));
            if deadline > through {
                break;
            }
            if deadline == through && !inclusive {
                if self.queue.front().is_some_and(|e| {
                    e.at == through
                        && (e.data[0] & 0xf0 == 0x80 || e.data[0] & 0xf0 == 0x90 && e.data[2] == 0)
                }) {
                    output.push(self.queue.pop_front().expect("due release"));
                    self.sounding = None;
                }
                break;
            }
            if self.next_step == deadline {
                let source_at = if through == self.processed_to {
                    Tick::from_integer(capture_tick)
                } else {
                    add(
                        self.capture_to.into(),
                        mul(
                            capture_tick
                                .checked_sub(self.capture_to)
                                .ok_or(OVERFLOW)?
                                .into(),
                            div(
                                add(deadline, -self.processed_to)?,
                                add(through, -self.processed_to)?,
                            )?,
                        )?,
                    )?
                };
                let next_step = crate::time_math::deadline(
                    self.next_step,
                    crate::rhythm::grid_duration(
                        self.step,
                        self.swing,
                        self.step_index,
                        self.groove.as_deref(),
                    )?,
                )?;
                let next_index = self.step_index.checked_add(1).ok_or(OVERFLOW)?;
                self.play_step(deadline, source_at.floor().to_integer(), &mut output)?;
                self.next_step = next_step;
                self.step_index = next_index;
            } else {
                let event = self.queue.pop_front().expect("due gesture event");
                if event.data[0] & 0xf0 == 0x90 && event.data[2] > 0 {
                    self.sounding = Some((event.source_note.clone(), event.data[1]));
                } else if event.data[0] & 0xf0 == 0x80
                    || event.data[0] & 0xf0 == 0x90 && event.data[2] == 0
                {
                    self.sounding = None;
                }
                output.push(event);
            }
        }
        self.capture_to = capture_tick;
        self.processed_to = through;
        self.inclusive = inclusive;
        Ok(output)
    }

    fn play_step(
        &mut self,
        at: Beat,
        source_tick: i64,
        output: &mut Vec<RealizedEvent>,
    ) -> Result<(), &'static str> {
        self.bank.advance(source_tick)?;
        let revision = self.bank.revision;
        self.bank.publish_step();
        if !self.ports.begin_step(
            at,
            self.step_index,
            self.bank.revision as u64,
            self.bank.revision != revision && !self.bank.published.is_empty(),
            false,
        ) {
            return Ok(());
        }
        if self.bank.published.is_empty() {
            self.bank.last_selected = None;
            self.bank.pattern_position = 0;
            self.ports.outcome(false);
            return Ok(());
        }
        let accent = self.patterns.accents[self.step_index as usize % self.patterns.accents.len()];
        if accent == Beat::from_integer(0) {
            self.ports.outcome(false);
            return Ok(());
        }
        let index = self.decision_count;
        self.decision_count += 1;
        if !self
            .chance
            .allows(self.bank.revision as u64, index, self.ports.density)
        {
            self.ports.outcome(false);
            return Ok(());
        }
        let Some(note) = self.bank.select_published(&self.chance, self.step_index)? else {
            self.ports.outcome(false);
            return Ok(());
        };
        let note = if self.ports.selection_offset != 0 {
            let mut ranked = self.bank.note_layers(&Selection::Ascending)?;
            let rank = ranked
                .clone()
                .position(|r| note.matches(r))
                .ok_or("missing selected note")?;
            let Some(rank) = self.ports.offset_rank(rank, ranked.len()) else {
                self.ports.outcome(false);
                return Ok(());
            };
            crate::bank::BankNote::at_layer(ranked.nth(rank).ok_or("missing offset note")?)
        } else {
            note
        };
        let phrase = self.bank.source(&note.capture_id)?;
        let source = phrase
            .notes
            .iter()
            .find(|n| n.note_id == note.note_id)
            .ok_or("missing captured note")?;
        let Some(key) = self.ports.realize_pitch(
            i128::from(source.key)
                + i128::from(self.bank.selected_interval())
                + i128::from(
                    self.ports
                        .tuning
                        .as_ref()
                        .and_then(|t| t.period)
                        .unwrap_or(12),
                ) * i128::from(self.bank.octaves.offsets[note.octave_index]),
        )?
        else {
            self.ports.outcome(false);
            return Ok(());
        };
        self.ports.outcome(true);
        self.queue.clear();
        if let Some((source_note, key)) = self.sounding.take() {
            output.push(RealizedEvent {
                tuning_semitones: 0.0,
                at,
                data: vec![0x80, key, 0],
                source_note,
                source_event: None,
            });
        }
        let events = gesture::render(
            phrase,
            &[Placement {
                note_id: note.note_id.clone(),
                onset: at,
                gate: Some(mul(
                    mul(
                        crate::rhythm::grid_duration(
                            self.step,
                            self.swing,
                            self.step_index,
                            self.groove.as_deref(),
                        )?,
                        self.ports.gate,
                    )?,
                    self.patterns.gates[self.step_index as usize % self.patterns.gates.len()],
                )?),
            }],
            &[0],
            Timing::Fit,
            OverlapPolicy::Handoff,
        )?;
        self.queue.extend(
            events
                .into_iter()
                .map(|mut e| {
                    if matches!(e.data[0] & 0xf0, 0x80 | 0x90) {
                        e.data[1] = key.key;
                    }
                    if e.data[0] & 0xf0 == 0x90 && e.data[2] > 0 {
                        e.data[2] = crate::live::accent_velocity(e.data[2], accent);
                    }
                    e.tuning_semitones = key.tuning_semitones;
                    e.source_note = format!("{}:{}", note.capture_id, e.source_note);
                    e
                })
                .filter(|e| !self.current_expression || matches!(e.data[0] & 0xf0, 0x80 | 0x90)),
        );
        Ok(())
    }
}
