//! Step-published history and explicitly committed phrase takes.

use std::{collections::HashMap, sync::OnceLock};

use crate::chance::Chance;
use crate::octaves::Octaves;
use crate::{
    Selection,
    capture::{CAPTURE_BYTES, CapturedPhrase, MidiCapture, MidiEvent, Profile, Timebase},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    History(usize),
    Phrase,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankNote {
    pub capture_id: String,
    pub note_id: String,
    pub octave_index: usize,
}

impl BankNote {
    pub(crate) fn at_layer((note, octave_index): (&Self, usize)) -> Self {
        Self {
            octave_index,
            ..note.clone()
        }
    }

    pub(crate) fn matches(&self, (note, layer): (&Self, usize)) -> bool {
        self.octave_index == layer
            && self.note_id == note.note_id
            && self.capture_id == note.capture_id
    }
}

pub struct CaptureBank {
    pub octaves: Octaves,
    pub mode: CaptureMode,
    pub recording: Option<MidiCapture>,
    pub published: Vec<BankNote>,
    pub revision: usize,
    pub last_selected: Option<BankNote>,
    selection: Selection,
    retrigger: bool,
    selected_revision: usize,
    live_snapshot: Option<CapturedPhrase>,
    takes: Vec<Take>,
    published_takes: Option<usize>,
    pitch_orders: [OnceLock<Vec<usize>>; 2],
    history_floor: usize,
    history_compact_at: usize,
    pub pattern_position: usize,
    choice_count: u64,
}

impl CaptureBank {
    pub fn new(
        mode: CaptureMode,
        selection: Selection,
        retrigger: bool,
        profile: Profile,
    ) -> Result<Self, &'static str> {
        if mode == CaptureMode::History(0) {
            return Err("history requires positive capacity");
        }
        if !matches!(
            selection,
            Selection::Ascending
                | Selection::Descending
                | Selection::Played
                | Selection::ReversePlayed
                | Selection::IndexPattern { .. }
                | Selection::Transition(_)
                | Selection::IntervalEnvelope(_)
        ) {
            return Err("unsupported captured note selection");
        }
        if let Selection::IndexPattern {
            indices, intervals, ..
        } = &selection
        {
            if indices.is_empty() {
                return Err("index pattern requires at least one index");
            }
            if intervals.as_ref().is_some_and(|v| v.len() != indices.len()) {
                return Err("intervals must have one value per index");
            }
        }
        if let Selection::Transition(transition) = &selection {
            if transition.weights.is_empty() {
                return Err("transition requires a nonempty weight table");
            }
        }
        if let Selection::IntervalEnvelope(envelope) = &selection {
            envelope.validate()?;
        }
        let mut bank = Self {
            octaves: Octaves::default(),
            mode,
            recording: None,
            published: Vec::new(),
            revision: 0,
            last_selected: None,
            selection,
            retrigger,
            selected_revision: 0,
            live_snapshot: None,
            takes: Vec::new(),
            published_takes: None,
            pitch_orders: Default::default(),
            history_floor: 0,
            history_compact_at: 4096,
            pattern_position: 0,
            choice_count: 0,
        };
        if matches!(mode, CaptureMode::History(_)) {
            bank.record("live", profile)?;
        }
        Ok(bank)
    }

    pub fn check_control(&self, command: &str) -> Result<(), &'static str> {
        match command {
            "record" if self.recording.is_some() => Err("a capture is already recording"),
            "commit" | "overdub" if self.recording.is_none() => Err("record before committing"),
            "commit" | "overdub" if self.mode == CaptureMode::Phrase && self.takes.len() >= 128 => {
                Err("phrase reached its 128-take limit; undo or clear first")
            }
            "undo" if self.takes.is_empty() => Err("there is no committed capture to undo"),
            "record" | "commit" | "overdub" | "undo" => Ok(()),
            _ => Err("capture command must be record, commit, overdub or undo"),
        }
    }

    pub fn record(&mut self, id: &str, profile: Profile) -> Result<(), &'static str> {
        self.check_control("record")?;
        if self.takes.iter().any(|t| t.phrase.capture_id == id) {
            return Err("capture ID already exists");
        }
        self.recording = Some(MidiCapture::new(
            id,
            Timebase {
                name: "microseconds".into(),
                rate_numerator: 1_000_000,
                rate_denominator: 1,
            },
            profile,
        )?);
        self.live_snapshot = None;
        self.history_floor = 0;
        self.history_compact_at = 4096;
        Ok(())
    }

    pub fn accept(&mut self, event: MidiEvent) -> Result<(), &'static str> {
        let capture = self
            .recording
            .as_mut()
            .ok_or("record before accepting MIDI")?;
        let remaining = CAPTURE_BYTES - self.takes.iter().map(|t| t.retained_bytes).sum::<usize>();
        if let CaptureMode::History(capacity) = self.mode {
            if capture.event_count() >= self.history_compact_at
                || capture.bytes_after(&event) > remaining
            {
                self.history_floor = capture.compact_history(capacity, self.history_floor);
                let retained = capture.event_count();
                self.history_compact_at = (retained + 4096).min(1_000_000);
                if retained >= 1_000_000 {
                    return Err("live history window reached its retained event limit");
                }
            }
        }
        if capture.bytes_after(&event) > remaining {
            return Err("capture payload and expression references exceed 16 MiB");
        }
        capture.accept(event, None)
    }

    pub fn commit(&mut self, tick: i64, overdub: bool) -> Result<(), &'static str> {
        self.check_control("commit")?;
        self.recording
            .as_ref()
            .expect("validated recording")
            .check_end(tick)?;
        let capture = self.recording.take().expect("validated recording");
        self.takes.push(Take {
            retained_bytes: capture.retained_bytes,
            phrase: capture.finish(tick)?,
            overdub,
        });
        self.live_snapshot = None;
        Ok(())
    }

    pub fn undo(&mut self) -> Result<(), &'static str> {
        self.check_control("undo")?;
        self.takes.pop();
        self.published_takes = None;
        self.pitch_orders = Default::default();
        Ok(())
    }

    pub fn clear(&mut self) {
        self.recording = None;
        self.live_snapshot = None;
        self.takes.clear();
        if !self.published.is_empty() {
            self.revision += 1;
        }
        self.published.clear();
        self.published_takes = None;
        self.pitch_orders = Default::default();
        self.last_selected = None;
        self.pattern_position = 0;
    }

    pub fn clear_history(&mut self) -> Result<(), &'static str> {
        if !matches!(self.mode, CaptureMode::History(_)) {
            return Err("clear_history requires an active history capture");
        }
        self.history_floor = self
            .recording
            .as_ref()
            .ok_or("clear_history requires an active history capture")?
            .note_count();
        self.live_snapshot = None;
        self.takes.clear();
        self.published.clear();
        self.published_takes = None;
        self.pitch_orders = Default::default();
        self.last_selected = None;
        self.pattern_position = 0;
        self.revision += 1;
        Ok(())
    }

    pub fn advance(&mut self, tick: i64) -> Result<(), &'static str> {
        if matches!(self.mode, CaptureMode::History(_)) {
            if let Some(capture) = &mut self.recording {
                self.live_snapshot = Some(capture.snapshot_from(tick, self.history_floor)?);
            }
        }
        Ok(())
    }

    pub fn publish_step(&mut self) {
        if self.mode == CaptureMode::Phrase && self.published_takes == Some(self.takes.len()) {
            return;
        }
        self.published_takes = Some(self.takes.len());
        let mut notes = Vec::new();
        for take in &self.takes {
            if !take.overdub {
                notes.clear();
            }
            notes.extend(take.phrase.notes.iter().map(|n| BankNote {
                capture_id: take.phrase.capture_id.clone(),
                note_id: n.note_id.clone(),
                octave_index: 0,
            }));
        }
        if let CaptureMode::History(capacity) = self.mode {
            if let Some(phrase) = &self.live_snapshot {
                let start = phrase.notes.len().saturating_sub(capacity);
                notes.extend(phrase.notes.iter().skip(start).map(|n| BankNote {
                    capture_id: phrase.capture_id.clone(),
                    note_id: n.note_id.clone(),
                    octave_index: 0,
                }));
            }
            if notes.len() > capacity {
                notes.drain(..notes.len() - capacity);
            }
        }
        if notes != self.published {
            self.pitch_orders = Default::default();
            self.published = notes;
            self.revision += 1;
        }
    }

    pub fn select_step(
        &mut self,
        chance: &Chance,
        step: i64,
    ) -> Result<Option<BankNote>, &'static str> {
        self.publish_step();
        self.select_published(chance, step)
    }

    pub(crate) fn select_published(
        &mut self,
        chance: &Chance,
        step: i64,
    ) -> Result<Option<BankNote>, &'static str> {
        if self.published.is_empty() {
            self.last_selected = None;
            self.pattern_position = 0;
            return Ok(None);
        }
        if self.selected_revision != self.revision {
            if self.retrigger {
                self.last_selected = None;
                self.pattern_position = 0;
            }
            self.selected_revision = self.revision;
        }
        let mut ordered = self.note_layers(match self.selection {
            Selection::Transition(_)
            | Selection::IntervalEnvelope(_)
            | Selection::IndexPattern { .. } => &Selection::Ascending,
            _ => &self.selection,
        })?;
        let position = || {
            self.last_selected
                .as_ref()
                .and_then(|r| ordered.clone().position(|n| r.matches(n)))
        };
        let mut choice_count = self.choice_count;
        let mut pattern_position = self.pattern_position;
        let rank = match &self.selection {
            Selection::IndexPattern {
                indices,
                rest_outside,
                ..
            } => {
                let index = indices[self.pattern_position];
                pattern_position = (pattern_position + 1) % indices.len();
                if *rest_outside && index >= ordered.len() as u64 {
                    None
                } else {
                    Some((index % ordered.len() as u64) as usize)
                }
            }
            Selection::Transition(selection) => {
                if chance.seed.is_none() {
                    return Err("transition requires an explicit seed");
                }
                chance.transition_rank(
                    selection,
                    ordered.len(),
                    position(),
                    self.revision as u64,
                    &mut choice_count,
                )
            }
            Selection::IntervalEnvelope(selection) => {
                if chance.seed.is_none() {
                    return Err("interval envelope requires an explicit seed");
                }
                chance.interval_rank(
                    selection,
                    ordered.len(),
                    position(),
                    self.revision as u64,
                    step,
                )
            }
            _ => Some(position().map_or(0, |i| (i + 1) % ordered.len())),
        };
        let selected = rank
            .and_then(move |i| ordered.nth(i))
            .map(BankNote::at_layer);
        self.pattern_position = pattern_position;
        self.choice_count = choice_count;
        let Some(selected) = selected else {
            return Ok(None);
        };
        self.last_selected = Some(selected.clone());
        Ok(Some(selected))
    }

    pub fn ordered_notes(&self, selection: &Selection) -> Result<Vec<BankNote>, &'static str> {
        Ok(self
            .note_layers(selection)?
            .map(BankNote::at_layer)
            .collect())
    }

    pub(crate) fn note_layers(
        &self,
        selection: &Selection,
    ) -> Result<impl ExactSizeIterator<Item = (&BankNote, usize)> + Clone, &'static str> {
        if self.octaves.offsets.is_empty() {
            return Err("octave offsets must not be empty");
        }
        let reverse = matches!(selection, Selection::Descending | Selection::ReversePlayed);
        let order = &self.pitch_orders[usize::from(reverse)];
        let pitch_order = if matches!(selection, Selection::Ascending | Selection::Descending) {
            if order.get().is_none() {
                let mut keys = HashMap::new();
                for reference in &self.published {
                    if !keys.contains_key(reference.capture_id.as_str()) {
                        let phrase = self.source(&reference.capture_id)?;
                        keys.insert(
                            reference.capture_id.as_str(),
                            phrase
                                .notes
                                .iter()
                                .map(|n| (n.note_id.as_str(), n.key))
                                .collect::<HashMap<_, _>>(),
                        );
                    }
                }
                let mut keyed = Vec::with_capacity(self.published.len());
                for (i, reference) in self.published.iter().enumerate() {
                    let key = keys[reference.capture_id.as_str()]
                        .get(reference.note_id.as_str())
                        .ok_or("source note is missing")?;
                    let pitch = i32::from(*key) * if reverse { -1 } else { 1 };
                    keyed.push((pitch, &reference.capture_id, &reference.note_id, i));
                }
                keyed.sort_unstable();
                order.get_or_init(|| keyed.into_iter().map(|(_, _, _, i)| i).collect());
            }
            order.get()
        } else {
            None
        };
        Ok(self
            .octaves
            .iter_indices(self.published.len(), reverse)?
            .map(move |(i, j)| {
                let index = match pitch_order {
                    Some(indices) => indices[i],
                    None if reverse => self.published.len() - 1 - i,
                    None => i,
                };
                (&self.published[index], j)
            }))
    }

    pub fn source(&self, id: &str) -> Result<&CapturedPhrase, &'static str> {
        if let Some(phrase) = &self.live_snapshot {
            if phrase.capture_id == id {
                return Ok(phrase);
            }
        }
        self.takes
            .iter()
            .find(|t| t.phrase.capture_id == id)
            .map(|t| &t.phrase)
            .ok_or("source capture is not in the bank")
    }

    /// Pitch offset of the most recently consumed index-pattern slot.
    pub fn selected_interval(&self) -> i64 {
        match &self.selection {
            Selection::IndexPattern {
                indices,
                intervals: Some(intervals),
                ..
            } => intervals[(self.pattern_position + indices.len() - 1) % indices.len()],
            _ => 0,
        }
    }
}

struct Take {
    retained_bytes: usize,
    phrase: CapturedPhrase,
    overdub: bool,
}
