//! Host-clock connections between arpeg and enveLFO, without device or audio IO.
//!
//! Schedule arpeg, deliver hits at their host timestamps, then observe once and
//! realize MIDI with fresh expression before note-on. The host owns cadence,
//! transport mapping, lane ownership and delivery. Neither core depends on the
//! other. Cloning a bridge preserves pending Patch deliveries and random state.

use std::collections::BTreeMap;

use arpeg_core::{
    Beat,
    ports::{InputPort, OutputPort, PortEvent},
};
use engelfo::{
    Error,
    patch::{ChildCommand, ChildEvent, ClockMapping, Node, Patch, PatchState},
    stages::OutputEvent,
    time::Time,
};

#[derive(Clone, Debug, PartialEq)]
pub struct ExpressionObservation {
    pub values: BTreeMap<String, f64>,
    pub controls: Vec<(InputPort, Beat)>,
    pub step_controls: Vec<(InputPort, Beat)>,
    pub events: Vec<OutputEvent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnveLFOBridge {
    definition: Patch,
    pub state: PatchState,
    hit_target: String,
    expression: Vec<(InputPort, String)>,
    performance: Vec<(InputPort, String)>,
}

impl EnveLFOBridge {
    pub fn new(
        definition: Patch,
        state: PatchState,
        hit_target: String,
        expression: Vec<(InputPort, String)>,
        performance: Vec<(InputPort, String)>,
    ) -> Result<Self, Error> {
        if !definition
            .children
            .iter()
            .any(|c| c.name == hit_target && matches!(c.node, Node::Envelope(_)))
        {
            return Err(Error::InvalidDefinition(
                "hit target must be a Patch-owned Envelope",
            ));
        }
        for (i, (port, name)) in expression.iter().enumerate() {
            if !matches!(
                port,
                InputPort::Breath | InputPort::Bend | InputPort::Pressure
            ) || expression[..i].iter().any(|(p, _)| p == port)
                || !definition.outputs.iter().any(|o| o.name == *name)
            {
                return Err(Error::InvalidDefinition(
                    "expression mappings require unique expression lanes and named Patch outputs",
                ));
            }
        }
        for (i, (port, name)) in performance.iter().enumerate() {
            if !matches!(
                port,
                InputPort::Gate | InputPort::Density | InputPort::SelectionOffset
            ) || performance[..i].iter().any(|(p, _)| p == port)
                || !definition.outputs.iter().any(|o| o.name == *name)
            {
                return Err(Error::InvalidDefinition(
                    "performance mappings require unique gate, density, or selection offset ports and named Patch outputs",
                ));
            }
        }
        Ok(Self {
            definition,
            state,
            hit_target,
            expression,
            performance,
        })
    }

    /// Translate a hit using explicit host seconds, not its source beat position.
    pub fn receive(
        &mut self,
        at: Time,
        event: &PortEvent,
        clock: &impl ClockMapping,
    ) -> Result<Vec<OutputEvent>, Error> {
        if event.port != OutputPort::Hit {
            return Ok(vec![]);
        }
        let ordinal = self
            .definition
            .next_ordinal(&self.state, &self.hit_target)?;
        self.definition.command(
            &mut self.state,
            &self.hit_target,
            &ChildEvent {
                at,
                ordinal,
                command: ChildCommand::Start,
            },
            clock,
            false,
        )
    }

    /// Observe after same-time hits. Invalid samples leave state intact.
    /// Realize expression first, then submit step controls through the player.
    pub fn observe(
        &mut self,
        at: Time,
        next_delivery: Time,
        clock: &impl ClockMapping,
    ) -> Result<ExpressionObservation, Error> {
        let mut state = self.state.clone();
        let result = self
            .definition
            .advance(&mut state, at, next_delivery, clock)?;
        let mut controls = Vec::with_capacity(self.expression.len());
        for (port, name) in &self.expression {
            let value = result.values[name];
            let lower = if *port == InputPort::Bend { -1.0 } else { 0.0 };
            if !value.is_finite() || !(lower..=1.0).contains(&value) {
                return Err(Error::InvalidDefinition(
                    "expression sample is outside its normalized range",
                ));
            }
            let value = Beat::approximate_float(value).ok_or(Error::Overflow)?;
            controls.push((*port, value));
        }
        let mut step_controls = Vec::with_capacity(self.performance.len());
        for (port, name) in &self.performance {
            let value = result.values[name];
            let valid = value.is_finite()
                && match port {
                    InputPort::Gate => value >= 0.0,
                    InputPort::Density => (0.0..=1.0).contains(&value),
                    InputPort::SelectionOffset => {
                        let limit = -(i64::MIN as f64);
                        value.fract() == 0.0 && (-limit..limit).contains(&value)
                    }
                    _ => unreachable!("performance ports were validated at construction"),
                };
            if !valid {
                return Err(Error::InvalidDefinition(
                    "performance sample is outside its port range",
                ));
            }
            let value = if *port == InputPort::SelectionOffset {
                Beat::from_integer(value as i64)
            } else {
                Beat::approximate_float(value).ok_or(Error::Overflow)?
            };
            step_controls.push((*port, value));
        }
        self.state = state;
        Ok(ExpressionObservation {
            values: result.values,
            controls,
            step_controls,
            events: result.events,
        })
    }
}
