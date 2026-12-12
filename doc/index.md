# arpeg

An expressive arpeggiator with Python reference engines, a Rust MIDI host,
and WebAssembly bindings.

- [Connecting enveLFO](envelfo.md): expression controls and host scheduling.
- [Marked samples](marked-samples.md): source regions and playback guarantees.
- [Verification](performance.md): checks, host limits, and hardware gaps.
- Use [up.toml](../conformance/up.toml) with the MIDI player.

The [sample configuration](sample-config.toml) is for the Python item engine.
From the checkout, load it with

```python
from pathlib import Path
from tomllib import loads

from arpeg.engine import EngineSettings

settings = EngineSettings.model_validate(loads(Path("doc/sample-config.toml").read_text()))
```
