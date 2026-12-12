//! Payload-independent bank, selection, rhythm, and occurrence lifecycle.
use crate::time_math::{OVERFLOW, add, deadline, div, mul};
use std::cmp::Reverse;
use std::collections::VecDeque;

use crate::chance::{Chance, draw_below};
use crate::timing_ports::{InputPort, TimingPorts};
use crate::{
    Bank, Beat, Selection,
    rhythm::{PatternStep, Rhythm, RhythmDecision, StepPatterns},
};
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retrigger {
    OnEmpty,
    BankEdit,
}

#[derive(Clone, Copy, Debug)]
pub struct Item<V: Copy> {
    pub id: u64,
    pub source_id: u64,
    pub identity: u64,
    pub rank: i128,
    pub layer: usize,
    pub onset: Beat,
    pub value: V,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SelectionPosition {
    Onset(Beat),
    Rank(i128),
    ReverseRank(Reverse<i128>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Occurrence<V: Copy> {
    pub at: Beat,
    pub start: bool,
    pub id: u64,
    pub source_id: u64,
    pub value: V,
    pub accent: Beat,
}

pub trait Processor {
    type Value: Copy;
    type Event;
    fn strum_spacing(&self) -> Option<Beat> {
        None
    }
    fn timing(&self) -> &TimingPorts;
    fn timing_mut(&mut self) -> &mut TimingPorts;
    fn expand(&self, active: &[Item<Self::Value>]) -> Result<Vec<Item<Self::Value>>, &'static str> {
        Ok(active.to_vec())
    }
    fn realize(
        &self,
        item: &Item<Self::Value>,
        _accent: Beat,
        pitch_interval: i64,
    ) -> Result<Option<Self::Value>, &'static str> {
        if pitch_interval != 0 {
            return Err("pitch intervals require a musical destination");
        }
        Ok(Some(item.value))
    }
    fn conflicts(&self, _left: Self::Value, _right: Self::Value) -> bool {
        false
    }
    fn event(&self, occurrence: Occurrence<Self::Value>) -> Self::Event;
    fn entry_key(
        &self,
        item: &Item<Self::Value>,
        position: SelectionPosition,
        _reverse: bool,
    ) -> (i64, SelectionPosition, u64, i64, u64) {
        (0, position, item.source_id, 0, item.id)
    }
    fn check_control(
        &self,
        port: InputPort,
        value: Beat,
        seed: Option<i64>,
    ) -> Result<(), &'static str> {
        TimingPorts::check_control(port, value, seed)
    }
    fn queue(&mut self, port: InputPort, value: Beat) -> Result<(), &'static str> {
        self.timing_mut().queue(port, value)
    }
    fn cancel_pending(&mut self) {
        self.timing_mut().cancel_pending();
    }
    fn begin_step(&mut self, at: Beat, index: i64, revision: u64, cycle: bool) -> bool {
        self.timing_mut()
            .begin_step(at, index, revision, false, cycle)
    }
}

#[derive(Clone, Copy, Debug)]
struct Active<V: Copy> {
    id: u64,
    source_id: u64,
    value: V,
    accent: Beat,
    end: Beat,
}
#[derive(Clone, Copy, Debug)]
struct Attack<V: Copy> {
    at: Beat,
    note: Item<V>,
    value: V,
    accent: Beat,
    gate: Beat,
}

pub struct Arpeggiator<P: Processor> {
    bank_mode: Bank,
    pub chance: Chance,
    pub patterns: StepPatterns,
    bank_revision: u64,
    decision_count: u64,
    walk_count: u64,
    walk_rank: usize,
    pattern_position: usize,
    shuffle_order: Vec<u64>,
    shuffle_position: usize,
    shuffle_revision: Option<u64>,
    shuffle_count: u64,
    choice_count: u64,
    rising: bool,
    retrigger: Retrigger,
    selection: Selection,
    rhythm: Rhythm,
    pub ports: P,
    next_step: Beat,
    step_index: i64,
    pending: VecDeque<Attack<P::Value>>,
    now: Beat,
    next_id: u64,
    next_output: u64,
    previous_key: Option<(i64, SelectionPosition, u64, i64, u64)>,
    input: Vec<Item<P::Value>>,
    bank: Vec<Item<P::Value>>,
    toggle_at: Option<Beat>,
    toggled_keys: Vec<u64>,
    toggle_added_keys: Vec<u64>,
    sounding: Vec<Active<P::Value>>,
}

impl<P: Processor> Arpeggiator<P> {
    pub fn new(
        bank: Bank,
        selection: Selection,
        rhythm: Rhythm,
        ports: P,
        retrigger: Retrigger,
        chance: Chance,
    ) -> Result<Self, &'static str> {
        rhythm.validate()?;
        chance.validate()?;
        if let Selection::Choice { weights, .. } = &selection {
            if weights.is_empty() || weights.contains(&0) {
                return Err("choice requires positive weights");
            }
            if chance.seed.is_none() {
                return Err("choice requires an explicit seed");
            }
        }
        if let Selection::Transition(transition) = &selection {
            if transition.weights.is_empty() {
                return Err("transition requires a nonempty weight table");
            }
            if chance.seed.is_none() {
                return Err("transition requires an explicit seed");
            }
        }
        if let Selection::IntervalEnvelope(envelope) = &selection {
            envelope.validate()?;
            if chance.seed.is_none() {
                return Err("interval envelope requires an explicit seed");
            }
        }
        if matches!(selection, Selection::Shuffle { .. }) && chance.seed.is_none() {
            return Err("shuffle requires an explicit seed");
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
        if let Selection::Walk(walk) = &selection {
            walk.validate()?;
            if walk.moves.len() > 1 && chance.seed.is_none() {
                return Err("weighted walk requires an explicit seed");
            }
        }
        if ports.timing().gate < Beat::from_integer(0) {
            return Err("gate must be nonnegative");
        }
        Ok(Self {
            bank_mode: bank,
            ports,
            chance,
            patterns: StepPatterns::default(),
            bank_revision: 0,
            decision_count: 0,
            walk_count: 0,
            walk_rank: 0,
            pattern_position: 0,
            shuffle_order: Vec::new(),
            shuffle_position: 0,
            shuffle_revision: None,
            shuffle_count: 0,
            choice_count: 0,
            rising: true,
            retrigger,
            selection,
            rhythm,
            next_step: Beat::from_integer(0),
            step_index: 0,
            pending: VecDeque::new(),
            now: Beat::from_integer(0),
            next_id: 0,
            next_output: 0,
            previous_key: None,
            input: Vec::new(),
            bank: Vec::new(),
            toggle_at: None,
            toggled_keys: Vec::new(),
            toggle_added_keys: Vec::new(),
            sounding: Vec::new(),
        })
    }

    pub(crate) fn check_press(&self, at: Beat, identity: u64) -> Result<(), &'static str> {
        self.check_time(at)?;
        if self.input.len() >= 4096 {
            return Err("held input exceeds the 4096 entry limit");
        }
        if self.bank.len() >= 4096 {
            let grows = match self.bank_mode {
                Bank::Held => false,
                Bank::LatchedAdd => true,
                Bank::LatchedReplace => !self.input.is_empty(),
                Bank::LatchedToggle
                    if self.toggle_at == Some(at) && self.toggled_keys.contains(&identity) =>
                {
                    self.toggle_added_keys.contains(&identity)
                }
                Bank::LatchedToggle => !self.bank.iter().any(|n| n.identity == identity),
            };
            if grows {
                return Err("latched bank exceeds the 4096 entry limit");
            }
        }
        Ok(())
    }

    pub fn press(
        &mut self,
        at: Beat,
        identity: u64,
        rank: i128,
        value: P::Value,
    ) -> Result<Vec<P::Event>, &'static str> {
        self.check_press(at, identity)?;
        let mut output = self.process_until(at, false)?;
        let new_chord = self.input.is_empty();
        let note = Item {
            id: self.next_id,
            source_id: self.next_id,
            layer: 0,
            identity,
            rank,
            value,
            onset: at,
        };
        self.input.push(note);
        let edited = match self.bank_mode {
            Bank::Held => true,
            Bank::LatchedReplace => {
                if new_chord {
                    self.bank.clear();
                }
                self.bank.push(note);
                true
            }
            Bank::LatchedAdd => {
                self.bank.push(note);
                true
            }
            Bank::LatchedToggle => {
                if self.toggle_at != Some(at) {
                    self.toggle_at = Some(at);
                    self.toggled_keys.clear();
                    self.toggle_added_keys.clear();
                }
                if !self.toggled_keys.contains(&identity) {
                    self.toggled_keys.push(identity);
                    if self.bank.iter().any(|entry| entry.identity == identity) {
                        self.bank.retain(|entry| entry.identity != identity);
                    } else {
                        self.bank.push(note);
                        self.toggle_added_keys.push(identity);
                    }
                    true
                } else if self.toggle_added_keys.contains(&identity) {
                    self.bank.push(note);
                    true
                } else {
                    false
                }
            }
        };
        if self.bank_mode != Bank::Held && self.bank.is_empty() {
            self.previous_key = None;
            self.pattern_position = 0;
            self.shuffle_order.clear();
            self.shuffle_position = 0;
            output.extend(self.release_all(at));
        }
        if edited {
            self.bank_revision += 1;
        }
        if edited && self.retrigger == Retrigger::BankEdit {
            self.previous_key = None;
            self.pattern_position = 0;
            self.shuffle_order.clear();
            self.shuffle_position = 0;
        }
        self.next_id += 1;
        Ok(output)
    }

    pub fn release(&mut self, at: Beat, identity: u64) -> Result<Vec<P::Event>, &'static str> {
        self.check_time(at)?;
        let index = self
            .input
            .iter()
            .position(|note| note.identity == identity)
            .ok_or("release has no matching onset")?;
        let mut output = self.process_until(at, false)?;
        self.input.remove(index);
        if self.bank_mode == Bank::Held {
            self.bank_revision += 1;
        }
        if self.bank_mode == Bank::Held && self.retrigger == Retrigger::BankEdit {
            self.previous_key = None;
            self.pattern_position = 0;
            self.shuffle_order.clear();
            self.shuffle_position = 0;
        }
        if self.bank_mode == Bank::Held && self.input.is_empty() {
            self.previous_key = None;
            self.pattern_position = 0;
            self.shuffle_order.clear();
            self.shuffle_position = 0;
            output.extend(self.release_all(at));
        }
        Ok(output)
    }

    pub fn advance(&mut self, through: Beat) -> Result<Vec<P::Event>, &'static str> {
        self.check_time(through)?;
        self.process_until(through, true)
    }

    pub fn before(&mut self, through: Beat) -> Result<Vec<P::Event>, &'static str> {
        self.check_time(through)?;
        let mut output = self.process_until(through, false)?;
        self.release_due(through, &mut output);
        Ok(output)
    }

    pub fn control(
        &mut self,
        at: Beat,
        port: InputPort,
        value: Beat,
    ) -> Result<Vec<P::Event>, &'static str> {
        self.check_time(at)?;
        self.ports.check_control(port, value, self.chance.seed)?;
        let output = self.before(at)?;
        self.ports.queue(port, value)?;
        Ok(output)
    }

    pub fn pause(&mut self, at: Beat) -> Result<Vec<P::Event>, &'static str> {
        if self.next_step < at {
            (self.step_index, self.next_step) = self.rhythm.position(at)?;
        }
        self.now = at;
        Ok(self.release_all(at))
    }

    pub fn relocate(&mut self, at: Beat) -> Result<Vec<P::Event>, &'static str> {
        (self.step_index, self.next_step) = self.rhythm.position(at)?;
        let output = self.release_all(at);
        self.ports.cancel_pending();
        self.now = at;
        self.previous_key = None;
        self.rising = true;
        self.pattern_position = 0;
        self.shuffle_order.clear();
        self.shuffle_position = 0;
        Ok(output)
    }

    /// Release output and discard the input and selection bank.
    pub fn stop(&mut self, at: Beat) -> Result<Vec<P::Event>, &'static str> {
        self.check_time(at)?;
        let mut output = self.process_until(at, false)?;
        output.extend(self.release_all(at));
        if !(if self.bank_mode == Bank::Held {
            &self.input
        } else {
            &self.bank
        })
        .is_empty()
        {
            self.bank_revision += 1;
        }
        self.input.clear();
        self.bank.clear();
        self.toggle_at = None;
        self.toggled_keys.clear();
        self.toggle_added_keys.clear();
        self.previous_key = None;
        self.pattern_position = 0;
        self.shuffle_order.clear();
        self.shuffle_position = 0;
        self.now = at;
        Ok(output)
    }

    pub fn clear(&mut self, at: Beat) -> Result<Vec<P::Event>, &'static str> {
        self.check_time(at)?;
        if self.bank_mode == Bank::Held {
            return Err("clear requires a latched bank");
        }
        let mut output = self.process_until(at, false)?;
        if !self.bank.is_empty() {
            self.bank_revision += 1;
        }
        self.bank.clear();
        self.toggle_at = None;
        self.toggled_keys.clear();
        self.toggle_added_keys.clear();
        self.previous_key = None;
        self.pattern_position = 0;
        self.shuffle_order.clear();
        self.shuffle_position = 0;
        output.extend(self.release_all(at));
        Ok(output)
    }

    pub fn next_deadline(&self) -> Beat {
        self.sounding
            .iter()
            .map(|note| note.end)
            .chain(self.pending.front().map(|attack| attack.at))
            .min()
            .map_or(self.next_step, |end| end.min(self.next_step))
    }

    fn check_time(&self, at: Beat) -> Result<(), &'static str> {
        if at < self.now {
            Err("live time must not go backwards")
        } else {
            Ok(())
        }
    }

    fn process_until(
        &mut self,
        through: Beat,
        inclusive: bool,
    ) -> Result<Vec<P::Event>, &'static str> {
        if through > self.next_step {
            let (index, onset) = self.rhythm.position(through)?;
            let due = index
                .saturating_sub(self.step_index)
                .saturating_add(i64::from(inclusive && onset == through));
            if due > crate::rhythm::LIVE_STEP_LIMIT {
                return Err("live rhythm catch-up exceeds 4096 steps");
            }
        }
        let mut output = Vec::new();
        loop {
            let next = self.next_deadline();
            if next > through || (!inclusive && next == through) {
                break;
            }
            self.release_due(next, &mut output);
            if self.next_step == next {
                let admitted = self.ports.begin_step(
                    next,
                    self.step_index,
                    self.bank_revision,
                    self.rhythm.starts_cycle(self.step_index),
                );
                let decision = self.rhythm.decide_step(
                    self.step_index,
                    self.ports.timing().gate,
                    &self.patterns,
                )?;
                let next_step = deadline(self.next_step, decision.duration)?;
                let next_index = self.step_index.checked_add(1).ok_or(OVERFLOW)?;
                if admitted {
                    let hit = self.schedule_step(next, decision)?;
                    if !matches!(&self.rhythm, Rhythm::Pattern { steps, .. } if matches!(steps[self.step_index as usize % steps.len()], PatternStep::Tie { .. }))
                    {
                        self.ports.timing_mut().outcome(hit);
                    }
                }
                self.next_step = next_step;
                self.step_index = next_index;
            }
            while self.pending.front().is_some_and(|attack| attack.at == next) {
                let attack = self.pending.pop_front().expect("due attack");
                self.attack(attack, &mut output)?;
            }
        }
        self.now = through;
        Ok(output)
    }

    fn release_due(&mut self, at: Beat, output: &mut Vec<P::Event>) {
        self.sounding.retain(|note| {
            if note.end <= at {
                output.push(self.ports.event(Occurrence {
                    at: note.end,
                    start: false,
                    id: note.id,
                    source_id: note.source_id,
                    value: note.value,
                    accent: note.accent,
                }));
                false
            } else {
                true
            }
        });
    }

    fn release_all(&mut self, at: Beat) -> Vec<P::Event> {
        self.pending.clear();
        self.sounding
            .drain(..)
            .map(|note| {
                self.ports.event(Occurrence {
                    at,
                    start: false,
                    id: note.id,
                    source_id: note.source_id,
                    value: note.value,
                    accent: note.accent,
                })
            })
            .collect()
    }

    fn schedule_step(&mut self, at: Beat, decision: RhythmDecision) -> Result<bool, &'static str> {
        let active = if self.bank_mode == Bank::Held {
            &self.input
        } else {
            &self.bank
        };
        let active = self.ports.expand(active)?;
        if active.is_empty() {
            self.previous_key = None;
            self.pattern_position = 0;
            self.shuffle_order.clear();
            self.shuffle_position = 0;
            return Ok(false);
        }
        if decision.repeats == 0 || decision.accent == Beat::from_integer(0) {
            return Ok(false);
        }
        let chance_index = self.decision_count;
        self.decision_count += 1;
        if !self.chance.allows(
            self.bank_revision,
            chance_index,
            self.ports.timing().density,
        ) {
            return Ok(false);
        }
        let width = if self.ports.strum_spacing().is_some() {
            active.len()
        } else {
            1
        };
        if decision.repeats > (4096 - self.pending.len()) / width {
            return Err("step exceeds the 4096 pending-attack limit");
        }
        let selection = &self.selection;
        let mut ordered = active;
        ordered.sort_unstable_by_key(|note| self.selection_key(note, selection));
        if let Some(spacing) = self.ports.strum_spacing() {
            if !matches!(
                selection,
                Selection::Ascending
                    | Selection::Descending
                    | Selection::Played
                    | Selection::ReversePlayed
            ) {
                return Err("strums require classic selection");
            }
            if spacing <= Beat::from_integer(0) {
                return Err("strum spacing must be positive");
            }
            let interval = div(decision.duration, (decision.repeats as i64).into())?;
            let mut attacks = Vec::new();
            let mut ranked = ordered.clone();
            ranked.sort_unstable_by_key(|n| self.selection_key(n, &Selection::Ascending));
            for (i, note) in ordered.iter().enumerate() {
                let selected = if self.ports.timing().selection_offset != 0 {
                    let rank = ranked.iter().position(|n| n.id == note.id).unwrap();
                    let Some(rank) = self.ports.timing().offset_rank(rank, ranked.len()) else {
                        continue;
                    };
                    &ranked[rank]
                } else {
                    note
                };
                let Some(value) = self.ports.realize(selected, decision.accent, 0)? else {
                    continue;
                };
                for j in 0..decision.repeats {
                    attacks.push(Attack {
                        at: add(
                            add(at, mul(interval, (j as i64).into())?)?,
                            mul(spacing, (i as i64).into())?,
                        )?,
                        note: *selected,
                        value,
                        accent: decision.accent,
                        gate: if j == decision.repeats - 1 {
                            decision.final_gate
                        } else {
                            decision.gate
                        },
                    });
                }
            }
            let hit = !attacks.is_empty();
            self.pending.extend(attacks);
            self.pending.make_contiguous().sort_by_key(|a| a.at);
            return Ok(hit);
        }
        let Some((selected, pitch_interval)) = self.select_note(ordered) else {
            return Ok(false);
        };
        let Some(value) = self
            .ports
            .realize(&selected, decision.accent, pitch_interval)?
        else {
            return Ok(false);
        };
        let interval = div(decision.duration, (decision.repeats as i64).into())?;
        for i in 0..decision.repeats {
            self.pending.push_back(Attack {
                at: add(at, mul(interval, (i as i64).into())?)?,
                note: selected,
                value,
                accent: decision.accent,
                gate: if i == decision.repeats - 1 {
                    decision.final_gate
                } else {
                    decision.gate
                },
            });
        }
        Ok(true)
    }

    fn select_note(&mut self, mut ordered: Vec<Item<P::Value>>) -> Option<(Item<P::Value>, i64)> {
        let selection = &self.selection;
        let mut pitch_interval = 0;
        let selected = if let Selection::IndexPattern {
            indices,
            rest_outside,
            intervals,
        } = selection
        {
            let index = indices[self.pattern_position];
            if let Some(intervals) = intervals {
                pitch_interval = intervals[self.pattern_position];
            }
            self.pattern_position = (self.pattern_position + 1) % indices.len();
            if *rest_outside && index >= ordered.len() as u64 {
                return None;
            }
            ordered[(index % ordered.len() as u64) as usize]
        } else if let Selection::Choice {
            weights,
            repeat_weights,
            no_repeat,
        } = selection
        {
            let candidates: Vec<_> = ordered
                .iter()
                .enumerate()
                .filter_map(|(i, n)| {
                    if *no_repeat
                        && ordered.len() > 1
                        && self.previous_key.is_some_and(|(_, _, _, _, id)| id == n.id)
                    {
                        return None;
                    }
                    let weight = if *repeat_weights {
                        weights[i % weights.len()]
                    } else {
                        weights.get(i).copied().unwrap_or(1)
                    };
                    Some((*n, u64::from(weight)))
                })
                .collect();
            weighted_note(
                candidates,
                &self.chance,
                self.bank_revision,
                &mut self.choice_count,
                "choice",
            )
        } else if let Selection::Transition(transition) = selection {
            let previous = ordered
                .iter()
                .position(|n| self.previous_key.is_some_and(|(_, _, _, _, id)| id == n.id));
            let rank = self.chance.transition_rank(
                transition,
                ordered.len(),
                previous,
                self.bank_revision,
                &mut self.choice_count,
            )?;
            ordered[rank]
        } else if let Selection::IntervalEnvelope(envelope) = selection {
            let previous = ordered
                .iter()
                .position(|n| self.previous_key.is_some_and(|(_, _, _, _, id)| id == n.id));
            let rank = self.chance.interval_rank(
                envelope,
                ordered.len(),
                previous,
                self.bank_revision,
                self.step_index,
            )?;
            ordered[rank]
        } else if let Selection::Shuffle {
            once,
            no_repeat,
            preserve,
        } = selection
        {
            let seed = self.chance.seed.expect("validated shuffle seed");
            let identities: Vec<_> = ordered.iter().map(|n| n.id).collect();
            let edited = self.shuffle_revision != Some(self.bank_revision);
            if edited && !self.shuffle_order.is_empty() && *preserve {
                let played = self.shuffle_order[..self.shuffle_position].to_vec();
                self.shuffle_order.retain(|i| identities.contains(i));
                self.shuffle_position = played.iter().filter(|i| identities.contains(i)).count();
                for identity in &identities {
                    if !self.shuffle_order.contains(identity) {
                        let offset = draw_below(
                            seed,
                            &self.chance.name,
                            "shuffle",
                            self.bank_revision,
                            self.shuffle_count,
                            NonZeroU64::new(
                                (self.shuffle_order.len() - self.shuffle_position + 1) as u64,
                            )
                            .expect("insertion slot"),
                        ) as usize;
                        self.shuffle_count += 1;
                        self.shuffle_order
                            .insert(self.shuffle_position + offset, *identity);
                    }
                }
            }
            let restart = self.shuffle_order.is_empty() || (edited && !preserve);
            let finished = self.shuffle_position == self.shuffle_order.len();
            if restart || (finished && !once) {
                self.shuffle_order = identities;
                self.shuffle_position = 0;
                for index in (1..self.shuffle_order.len()).rev() {
                    let chosen = draw_below(
                        seed,
                        &self.chance.name,
                        "shuffle",
                        self.bank_revision,
                        self.shuffle_count,
                        NonZeroU64::new((index + 1) as u64).expect("nonempty shuffle"),
                    ) as usize;
                    self.shuffle_count += 1;
                    self.shuffle_order.swap(index, chosen);
                }
                if *no_repeat
                    && self.shuffle_order.len() > 1
                    && self
                        .previous_key
                        .is_some_and(|(_, _, _, _, id)| self.shuffle_order[0] == id)
                {
                    let chosen = 1 + draw_below(
                        seed,
                        &self.chance.name,
                        "shuffle",
                        self.bank_revision,
                        self.shuffle_count,
                        NonZeroU64::new((self.shuffle_order.len() - 1) as u64)
                            .expect("alternative item"),
                    ) as usize;
                    self.shuffle_count += 1;
                    self.shuffle_order.swap(0, chosen);
                }
            } else if finished {
                self.shuffle_position = 0;
            }
            self.shuffle_revision = Some(self.bank_revision);
            let identity = self.shuffle_order[self.shuffle_position];
            self.shuffle_position += 1;
            *ordered
                .iter()
                .find(|n| n.id == identity)
                .expect("current shuffle identity")
        } else if matches!(selection, Selection::InsideOut | Selection::OutsideIn) {
            let size = ordered.len();
            let mut indices: Vec<_> = (0..size).collect();
            indices.sort_by_key(|i| {
                let distance = if matches!(selection, Selection::InsideOut) {
                    (2 * i).abs_diff(size - 1)
                } else {
                    (*i).min(size - 1 - i)
                };
                (distance, *i)
            });
            ordered = indices.into_iter().map(|i| ordered[i]).collect();
            let previous = self
                .previous_key
                .and_then(|(_, _, _, _, id)| ordered.iter().position(|note| note.id == id));
            ordered[previous.map_or(0, |i| (i + 1) % size)]
        } else if let Selection::Alternating { repeat_endpoints } = selection {
            if let Some(previous) = self.previous_key {
                if ordered.len() == 1 {
                    ordered[0]
                } else {
                    if !self.rising {
                        ordered.reverse();
                    }
                    let next = ordered.iter().find(|note| {
                        let key = self.selection_key(note, selection);
                        if self.rising {
                            key > previous
                        } else {
                            key < previous
                        }
                    });
                    if let Some(note) = next {
                        *note
                    } else {
                        self.rising = !self.rising;
                        ordered.reverse();
                        *ordered
                            .iter()
                            .find(|note| {
                                let key = self.selection_key(note, selection);
                                (if self.rising {
                                    key >= previous
                                } else {
                                    key <= previous
                                }) && (*repeat_endpoints || note.id != previous.4)
                            })
                            .unwrap_or(&ordered[0])
                    }
                }
            } else {
                self.rising = true;
                ordered[0]
            }
        } else if let Selection::Walk(walk) = selection {
            let previous = self
                .previous_key
                .and_then(|(_, _, _, _, id)| ordered.iter().position(|note| note.id == id));
            let should_move = previous.is_some()
                || if self.previous_key.is_none() {
                    walk.start_move
                } else {
                    walk.keep_rank
                };
            let mut rank = previous.unwrap_or(if self.previous_key.is_some() && walk.keep_rank {
                self.walk_rank % ordered.len()
            } else {
                0
            });
            if should_move {
                let mut chosen = draw_below(
                    self.chance.seed.unwrap_or(0),
                    &self.chance.name,
                    "walk",
                    self.bank_revision,
                    self.walk_count,
                    NonZeroU64::new(walk.weights.iter().sum()).expect("validated walk"),
                );
                for (offset, weight) in walk.moves.iter().zip(&walk.weights) {
                    if chosen < *weight {
                        rank = (rank as i128 + i128::from(*offset))
                            .rem_euclid(ordered.len() as i128)
                            as usize;
                        break;
                    }
                    chosen -= weight;
                }
            }
            self.walk_rank = rank;
            self.walk_count += 1;
            ordered[rank]
        } else {
            *ordered
                .iter()
                .find(|note| {
                    self.previous_key
                        .is_none_or(|previous| self.selection_key(note, selection) > previous)
                })
                .unwrap_or(&ordered[0])
        };
        self.previous_key = Some(self.selection_key(&selected, selection));
        let selected = if self.ports.timing().selection_offset != 0 {
            let mut ranked = ordered;
            ranked.sort_unstable_by_key(|n| self.selection_key(n, &Selection::Ascending));
            let rank = ranked.iter().position(|n| n.id == selected.id).unwrap();
            let rank = self.ports.timing().offset_rank(rank, ranked.len())?;
            ranked[rank]
        } else {
            selected
        };
        Some((selected, pitch_interval))
    }

    fn attack(
        &mut self,
        attack: Attack<P::Value>,
        output: &mut Vec<P::Event>,
    ) -> Result<(), &'static str> {
        let at = attack.at;
        let selected = attack.note;
        let end = add(at, attack.gate)?;
        for note in self
            .sounding
            .iter_mut()
            .filter(|n| self.ports.conflicts(n.value, attack.value))
        {
            output.push(self.ports.event(Occurrence {
                at,
                start: false,
                id: note.id,
                source_id: note.source_id,
                value: note.value,
                accent: note.accent,
            }));
            note.end = at;
        }
        self.sounding.retain(|note| note.end > at);
        let id = self.next_output;
        self.next_output += 1;
        output.push(self.ports.event(Occurrence {
            at,
            start: true,
            id,
            source_id: selected.source_id,
            value: attack.value,
            accent: attack.accent,
        }));
        if end == at {
            output.push(self.ports.event(Occurrence {
                at,
                start: false,
                id,
                source_id: selected.source_id,
                value: attack.value,
                accent: attack.accent,
            }));
        } else {
            self.sounding.push(Active {
                id,
                source_id: selected.source_id,
                value: attack.value,
                accent: attack.accent,
                end,
            });
        }
        Ok(())
    }

    fn selection_key(
        &self,
        note: &Item<P::Value>,
        selection: &Selection,
    ) -> (i64, SelectionPosition, u64, i64, u64) {
        let position = match selection {
            Selection::Played => SelectionPosition::Onset(note.onset),
            Selection::ReversePlayed => SelectionPosition::Onset(-note.onset),
            Selection::Descending => SelectionPosition::ReverseRank(Reverse(note.rank)),
            _ => SelectionPosition::Rank(note.rank),
        };
        self.ports.entry_key(
            note,
            position,
            matches!(selection, Selection::Descending | Selection::ReversePlayed),
        )
    }
}

fn weighted_note<V: Copy>(
    candidates: Vec<(Item<V>, u64)>,
    chance: &Chance,
    revision: u64,
    count: &mut u64,
    lane: &str,
) -> Item<V> {
    let mut chosen = draw_below(
        chance.seed.expect("validated selection seed"),
        &chance.name,
        lane,
        revision,
        *count,
        NonZeroU64::new(candidates.iter().map(|(_, w)| w).sum()).expect("positive weight total"),
    );
    *count += 1;
    candidates
        .into_iter()
        .find_map(|(note, weight)| {
            if chosen < weight {
                Some(note)
            } else {
                chosen -= weight;
                None
            }
        })
        .expect("positive selection weight total")
}
