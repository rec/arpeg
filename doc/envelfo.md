# Connecting arpeg and enveLFO

Install the optional bridge with `uv sync --frozen --no-editable --extra envelfo`.
Python hosts using `MidiPlayer` also need `--extra midi`. Rust hosts use
`arpeg-envelfo`; neither event core depends on the other or opens MIDI/audio
devices through the bridge.

The bridge sends arpeg `hit` events to a Patch-owned Envelope's `start` command
and maps named Patch outputs to expression or step controls. It does not route
note-end to Envelope release. Filter `event.channel` before `receive` to trigger
from one arp lane; returned controls broadcast to all owning arp lanes.
Configure ownership explicitly in the player's profile:

```toml
expression = { lanes = { breath = "envelfo", pressure = "envelfo" } }
seed = 42
```

Input controllers still enter capture; generated expression does not overwrite
them. Controls for lanes owned by current or recorded expression are rejected.
Breath/pressure use 0–1 and bend uses −1–1; the synth defines the bend interval.

## Host scheduling

Use one monotonic host clock: Python player times are nanoseconds, Rust player
times are microseconds, and bridge times are exact rational seconds. Event
beats and capture-ledger microseconds are separate coordinates.

At each scheduled boundary:

1. Deliver input/transport changes in player order, then call `schedule`. Supply
   tempo changes through its tempo argument so the attack stays unrealized.
2. Drain port events, check `exhausted`, and deliver every hit to `receive` at its
   exact host time. Same-time hits retain order and distinct command ordinals.
3. Call `observe` once after those hits, with the explicit `next_delivery` time
   for Threshold edges.
4. Pass the expression controls (`observation.controls`) to `realize` and
   deliver returned MIDI in order. Releases
   precede entry controllers and attacks. Drain again for note lifecycle events.
5. Submit `step_controls` through `player.control` at that same host time after
   realization. They publish at the next step; the current attack, gate, and
   queued strum/repeat pitches retain their realized settings. Deliver any
   returned MIDI in order.

The optional `performance` mapping accepts `gate`, `density`, and
`selection_offset`. Gate is a nonnegative step multiplier, density is 0–1,
and selection offset is a whole signed 64-bit rank. Invalid samples leave the
bridge observation uncommitted. No clipping, scaling, or rounding is implicit;
prepare signals with Patch Affine/Quantize operators when needed. Fractional
density requires an explicit player seed. Step controls retain the player's
existing pause/resume and Start/seek cancellation rules.

Between scheduling and realization, do not call `control` or mutate the player.
`stop` can cancel unsent attacks and release realized notes; it cannot undo
Envelope commands already delivered. On player failure, Stop releases the last
successfully returned notes; consumed input and transport retain their progress.

Merge player deadlines, Patch deliveries, external input, and expression sampling
chronologically. `next_deadline` includes lanes, strum attacks, and releases.
Each attack boundary needs its own observation; `realize` rejects fresh samples
across multiple attack boundaries. Do not advance far ahead and replay old hits
at the wake-up time. Honor exhausted batches rather than dropping them.

For beat-clock Patch children, supply Python's `tempo_map` or Rust's
`ClockMapping` with the same accepted transport/tempo observations. Seconds
clocks keep advancing during Stop; seeks do not reset Patch children implicitly.

## Python example

```python
from fractions import Fraction

from envelfo import patch
from ufor import envelfo
from ufor.segments import Segment

from arpeg.envelfo import EnveLFOBridge

definition = patch.PreparedPatch(
    envelfos={
        "wave": envelfo.LFO(rate=1, shape="triangle", center=0.5, depth=0.5),
        "attack": envelfo.Envelope(
            start="event",
            retrigger="reset",
            segments=[Segment(duration="250 ms", to=1)],
        ),
    },
    outputs={"breath": "wave", "accent": "attack"},
)
bridge = EnveLFOBridge(
    definition=definition,
    state=patch.initial_patch(definition, Fraction(0)),
    hit_target="attack",
    expression={"breath": "breath", "pressure": "accent"},
    performance={"gate": "breath", "density": "breath"},
)
```

With `player`, `at_ns`, and rational `next_delivery` supplied by the host:

```python
player.schedule(at_ns)  # Use tempo=bpm at a tempo boundary.
at = Fraction(at_ns, 1_000_000_000)
batch = player.take_events()
if batch.exhausted:
    raise RuntimeError("arpeg output capacity exhausted")
events = []
for event in batch.events:
    events.extend(bridge.receive(at, event))
observation = bridge.observe(at, next_delivery=next_delivery)
events.extend(observation.events)
messages = player.realize(observation.controls)
for sample in observation.step_controls:
    messages.extend(player.control(at_ns, sample))
```

Returned observations contain named floating-point values, rational controls,
and Patch events. Preserve or deliver returned events as part of host state.
Seeded hits match across languages when the rational density and decision
inputs match. Python treats `0.3333333333333333` as a decimal fraction while
Rust recovers 1/3. Their different denominators can produce different hits
with the same seed. For repeatable cross-language playback, supply exact
rational controls or quantize Patch density to binary fractions such as 3/8.

## Rust and continuation

See the [Rust composition tests](../crates/arpeg-envelfo/tests/composition.rs)
for complete construction and the same schedule/receive/observe/realize sequence.
The final `EnveLFOBridge::new` argument maps performance ports to named outputs;
pass an empty vector for expression-only use. Pass the expression controls
to `player.realize(&observation.controls)`, then submit each
`step_controls` pair through `player.control(at_us, port, value)`.
They share the [composition trace](../conformance/envelfo-composition.toml)
with [Python](../test/test_envelfo.py).

Save Python player and bridge JSON together at one phase boundary, including
pending output and any undelivered host events. Restore with their respective
`model_validate_json` methods and resupply the host clock mapping; do not
schedule a restored pending batch again. Rust continuation uses `Clone`, with
no serialized combined snapshot or cross-language interchange. Restoring
internal state cannot rewind an instrument.

Feedback and expression-source mixing remain outside this bridge.
