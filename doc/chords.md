# Play a chord in Python

Give the player every note at the same beat before advancing time.
This plays C, E and G in ascending order, one note per quarter beat.

```python
from fractions import Fraction
from pathlib import Path
from arpeg.live import LiveArpeggiator
from arpeg.profile import parse_profile

preset = Path("conformance/up.toml")
arp = LiveArpeggiator(profile=parse_profile(preset.read_text()))
for key in (67, 60, 64):
    arp.note_on(Fraction(0), key, 100)

events = arp.advance(Fraction(1, 2))
print([e.key for e in events if e.kind == "on"])  # [60, 64, 67]
events.extend(arp.stop(Fraction(3, 4)))
```

Times are absolute beats. Keep events in the order returned, including
releases from `stop`. To hear the result, [connect a synth](performance.md).

For a descending pattern, copy the preset and change `ascending` to
`descending`. To shorten each note to half a step, add `gate = "1/2"`
under `[body]`.
