# Reorder parts of a recording

This example splits one second of mono audio in half and selects the
second half first. Use the recording’s actual sample rate and frame count.

```python
from arpeg.marked_sample import MarkedSample, SampleMarker

sample = MarkedSample(
    capture_id="take", asset="voice", sample_rate=48000, frames=48000,
    channels=[0],
    markers=[
        SampleMarker(note_id="a", at_frame=0, selection_key=2),
        SampleMarker(note_id="b", at_frame=24000, selection_key=1),
    ],
)
notes = sample.select("ascending")
print([n.note_id for n in notes])  # ['b', 'a']
```

Start at frame zero and list markers in recording order. Each region
ends at the next marker or the end of the recording. Use `selection_key`
to change playback order without moving markers.

Pass the selected regions and decoded audio to a sampler such as
[enge](https://github.com/rec/enge). To reproduce the original recording,
select `"played"` and play whole regions at the source rate without fades.
