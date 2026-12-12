//! Exact event decisions without MIDI ports, audio, or Python.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

use num_rational::Ratio;

pub mod bank;
pub mod capture;
pub mod chance;
pub mod clock;
pub mod engine;
pub mod gesture;
pub mod grammar;
pub mod history;
pub mod inversion;
pub mod live;
pub mod marked_sample;
pub mod octaves;
pub mod ports;
pub mod rhythm;
mod time_math;
pub mod timing_ports;
pub mod token;
pub mod tuning;

pub type Beat = Ratio<i64>;

/// Parse signed components and normalize before checking the reduced beat.
pub fn parse_ratio(text: &str) -> Result<Beat, &'static str> {
    let (n, d) = text.split_once('/').unwrap_or((text, "1"));
    let n = n.parse::<i64>().map_err(|_| "invalid rational numerator")?;
    let d = d
        .parse::<i64>()
        .map_err(|_| "invalid rational denominator")?;
    if d == 0 {
        return Err("rational denominator must not be zero");
    }
    time_math::narrow(Ratio::new(i128::from(n), i128::from(d)))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Selection {
    Ascending,
    Descending,
    Played,
    ReversePlayed,
    Alternating {
        repeat_endpoints: bool,
    },
    InsideOut,
    OutsideIn,
    IndexPattern {
        indices: Vec<u64>,
        rest_outside: bool,
        intervals: Option<Vec<i64>>,
    },
    Shuffle {
        once: bool,
        no_repeat: bool,
        preserve: bool,
    },
    Choice {
        weights: Vec<u32>,
        repeat_weights: bool,
        no_repeat: bool,
    },
    Transition(Transition),
    IntervalEnvelope(IntervalEnvelope),
    Walk(Walk),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transition {
    pub weights: Vec<Vec<u32>>,
    pub missing_weight: u32,
    pub start_random: bool,
    pub uniform_when_blocked: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RankRange {
    pub min: i64,
    pub max: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntervalEnvelope {
    pub ranges: Vec<RankRange>,
    pub rest_outside: bool,
}

impl IntervalEnvelope {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.ranges.is_empty()
            || self.ranges.iter().any(|r| {
                r.min > r.max || i128::from(r.max) - i128::from(r.min) >= i128::from(u64::MAX)
            })
        {
            return Err("interval envelope requires ordered ranges with sizes fitting u64");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Walk {
    pub moves: Vec<i64>,
    pub weights: Vec<u64>,
    pub start_move: bool,
    pub keep_rank: bool,
}

impl Walk {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.moves.is_empty()
            || self.moves.len() != self.weights.len()
            || self.weights.contains(&0)
            || self
                .weights
                .iter()
                .try_fold(0_u64, |total, weight| total.checked_add(*weight))
                .is_none()
        {
            return Err("walk requires positive weights matching moves with a total fitting u64");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bank {
    Held,
    LatchedReplace,
    LatchedAdd,
    LatchedToggle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeldNote<'a> {
    pub id: &'a str,
    pub key: i32,
    pub onset: Beat,
    pub release: Beat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Occurrence<'a> {
    pub source_id: &'a str,
    pub trigger_id: String,
    pub bank_revision: usize,
    pub decision: usize,
    pub onset: Beat,
    pub gate_end: Beat,
}

pub fn render_held<'a>(
    notes: &'a [HeldNote<'a>],
    bank_mode: Bank,
    selection: Selection,
    rhythm: rhythm::Rhythm,
    gate: Beat,
    through: Beat,
) -> Result<Vec<Occurrence<'a>>, &'static str> {
    if matches!(selection, Selection::Walk(_)) {
        return Err("walk selection currently requires live input");
    }
    if matches!(selection, Selection::Alternating { .. }) {
        return Err("alternating selection currently requires live input");
    }
    if matches!(selection, Selection::InsideOut | Selection::OutsideIn) {
        return Err("center/edge selection currently requires live input");
    }
    if matches!(selection, Selection::IndexPattern { .. }) {
        return Err("index pattern selection currently requires live input");
    }
    if matches!(selection, Selection::Shuffle { .. }) {
        return Err("shuffle selection currently requires live input");
    }
    if matches!(selection, Selection::Choice { .. }) {
        return Err("choice selection currently requires live input");
    }
    if matches!(selection, Selection::Transition(_)) {
        return Err("transition selection currently requires live input");
    }
    if matches!(selection, Selection::IntervalEnvelope(_)) {
        return Err("interval envelope currently requires live input");
    }
    rhythm.validate()?;
    if matches!(rhythm, rhythm::Rhythm::Pattern { .. }) {
        return Err("pattern rhythm currently requires live input");
    }
    if gate < Beat::from_integer(0) {
        return Err("gate must be nonnegative");
    }
    if through < Beat::from_integer(0) {
        return Err("render horizon must be nonnegative");
    }
    if rhythm.position(through)?.0 > 1_000_000 {
        return Err("file rendering exceeds one million rhythm steps");
    }
    let mut occurrences = Vec::new();
    let changes = bank_changes(notes, bank_mode);
    let mut empty = Vec::new();
    let mut size = 0i64;
    for group in changes.chunk_by(|a, b| a.0 == b.0) {
        for (_, add, _) in group {
            size += if *add { 1 } else { -1 };
        }
        if size == 0 {
            empty.push(group[0].0);
        }
    }
    let mut changes = changes.into_iter().peekable();
    let mut active = BTreeSet::new();
    let mut previous_key = None;
    let mut revision = 0;
    let mut at = Beat::from_integer(0);
    let mut index = 0;
    let patterns = rhythm::StepPatterns::default();
    while at < through {
        let mut changed = false;
        while let Some((_, add, note)) = changes.next_if(|(time, _, _)| *time <= at) {
            let key = selection_key(note, &selection);
            if add {
                active.insert(key);
            } else {
                active.remove(&key);
            }
            changed = true;
        }
        revision += usize::from(changed);
        if active.is_empty() {
            previous_key = None;
            let Some(&(next, _, _)) = changes.peek() else {
                break;
            };
            if next >= through {
                break;
            }
            (index, at) = rhythm.position(next)?;
            continue;
        }
        let decision = rhythm.decide_step(index, gate, &patterns)?;
        let step = decision.duration;
        index += 1;
        if decision.repeats == 0 {
            at = time_math::deadline(at, step)?;
            continue;
        }
        let selected = previous_key
            .and_then(|key| active.range((Excluded(key), Unbounded)).next())
            .or_else(|| active.first())
            .expect("nonempty bank");
        previous_key = Some(*selected);
        let mut gate_end = time_math::add(at, decision.gate)?;
        if let Some(end) = empty.get(empty.partition_point(|t| *t <= at)) {
            gate_end = gate_end.min(*end);
        }
        let decision = occurrences.len();
        occurrences.push(Occurrence {
            source_id: selected.1,
            trigger_id: format!("arp-{decision}"),
            bank_revision: revision,
            decision,
            onset: at,
            gate_end,
        });
        at = time_math::deadline(at, step)?;
    }
    Ok(occurrences)
}

fn selection_key<'a>(note: &HeldNote<'a>, selection: &Selection) -> (Beat, &'a str) {
    let position = match selection {
        Selection::Ascending
        | Selection::Walk(_)
        | Selection::Alternating { .. }
        | Selection::Choice { .. }
        | Selection::Transition(_)
        | Selection::IntervalEnvelope(_)
        | Selection::Shuffle { .. }
        | Selection::IndexPattern { .. }
        | Selection::InsideOut
        | Selection::OutsideIn => Beat::from_integer(note.key.into()),
        Selection::Descending => -Beat::from_integer(note.key.into()),
        Selection::Played => note.onset,
        Selection::ReversePlayed => -note.onset,
    };
    (position, note.id)
}

fn bank_changes<'a>(notes: &'a [HeldNote<'a>], mode: Bank) -> Vec<(Beat, bool, &'a HeldNote<'a>)> {
    let mut changes = Vec::with_capacity(if mode == Bank::Held {
        2 * notes.len()
    } else {
        notes.len()
    });
    if mode == Bank::Held {
        for note in notes {
            if note.onset < note.release {
                changes.push((note.onset, true, note));
                changes.push((note.release, false, note));
            }
        }
        changes.sort_unstable_by_key(|&(at, add, _)| (at, add));
        return changes;
    }

    let mut ordered: Vec<_> = notes.iter().collect();
    ordered.sort_unstable_by_key(|n| (n.onset, n.key));
    let mut latched = BTreeMap::<i32, Vec<&HeldNote>>::new();
    let mut held_until = Beat::from_integer(0);
    for group in ordered.chunk_by(|a, b| a.onset == b.onset) {
        let start = group[0].onset;
        if mode == Bank::LatchedReplace && start >= held_until {
            changes.extend(latched.values().flatten().map(|n| (start, false, *n)));
            latched.clear();
        }
        for pitch in group.chunk_by(|a, b| a.key == b.key) {
            let key = pitch[0].key;
            if mode == Bank::LatchedToggle {
                if let Some(previous) = latched.remove(&key) {
                    changes.extend(previous.into_iter().map(|n| (start, false, n)));
                    continue;
                }
            }
            for &note in pitch {
                held_until = held_until.max(note.release);
                if mode != Bank::LatchedAdd {
                    latched.entry(key).or_default().push(note);
                }
                changes.push((start, true, note));
            }
        }
    }
    changes
}
