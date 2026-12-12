# Sequence words

Give each key a distinct identity and a rank. The rank sets the order,
so even two keys with the same text can play separately.

```python
from fractions import Fraction
from arpeg.engine import TokenArpeggiator

arp = TokenArpeggiator()
arp.press(Fraction(0), identity=1, rank=2, value="world")
arp.press(Fraction(0), identity=2, rank=1, value="hello")
events = arp.advance(Fraction(1, 4))
print([e.value for e in events if e.kind == "on"])  # ['hello', 'world']
```

Use the same identity when releasing a key. For text output, append
each `on` value once and ignore releases.

To change the rhythm, load the [sample settings](sample-config.toml)
from the checkout and set the step to half a beat.

```python
from pathlib import Path
from tomllib import loads
from arpeg.engine import EngineSettings

data = loads(Path("doc/sample-config.toml").read_text())
data["rhythm"]["step"] = "1/2 beat"
arp = TokenArpeggiator(settings=EngineSettings.model_validate(data))
```
