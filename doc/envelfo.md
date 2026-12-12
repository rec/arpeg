# Shape each note with enveLFO

Run `uv sync --frozen --no-editable --extra midi --extra envelfo`.
This envelope raises channel pressure from zero to full over 100 ms.
Each hit restarts it. Choose a synth sound that responds to pressure.

```python
from fractions import Fraction
from envelfo import patch
from ufor.envelfo import Envelope
from ufor.segments import Segment
from arpeg.envelfo import EnveLFOBridge

rise = Envelope(start="event", retrigger="reset",
                segments=[Segment(duration="100 ms", to=1)])
p = patch.PreparedPatch(envelfos={"rise": rise}, outputs={"level": "rise"})
bridge = EnveLFOBridge(
    definition=p, state=patch.initial_patch(p, Fraction(0)),
    hit_target="rise", expression={"pressure": "level"},
)
```

Assign pressure to enveLFO. Start with the same preset as in
[Play a chord](chords.md).

```python
from pathlib import Path
from arpeg.midi import MidiPlayer, decode_message
from arpeg.profile import parse_profile

preset = Path("conformance/up.toml").read_text()
preset += '\nexpression = { lanes = { pressure = "envelfo" } }'
player = MidiPlayer(profile=parse_profile(preset))
messages = player.accept(0, decode_message([144, 60, 100]))
```

Deliver the hit before sampling the envelope. Check pressure at the
attack and again 50 ms later. It should rise from 0 to 64.

```python
for ms in (0, 50):
    at = Fraction(ms, 1000)
    player.schedule(ms * 1_000_000)
    for event in player.take_events().events:
        bridge.receive(at, event)
    sample = bridge.observe(at, next_delivery=at + Fraction(1, 1000))
    messages.extend(player.realize(sample.controls))
messages.extend(player.stop(100_000_000))
print(messages)
```

Repeat the scheduling and sampling sequence at each attack and between
attacks to hear the rise. Use one clock. Python player times are
nanoseconds and bridge times are seconds. Deliver messages in order and
stop if an event batch reports `exhausted`.

Apply any `step_controls` after `realize` for the next step. For repeatable
seeded density across Python and Rust, use binary fractions such as 3/8.
Save the player and bridge together between steps when pausing a session.
