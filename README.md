# arpeg

🧬 An expressive arpeggiator 🧬

## Play in a browser

The [browser instrument](web/README.md) offers a built-in synth, an on-screen
and computer keyboard, note orders, latch, tempo, gate, transpose, and pitch
bend. It uses the existing Rust/WebAssembly player with no backend or JavaScript
dependencies. Build with `node web/build.mjs`, then serve `dist/web` over HTTP.
Click **Start audio** to enable sound. The initial audio host uses a 40 ms
presentation delay to preserve note spacing through ordinary polling jitter.

## Engine

The project design is in [plan/arpeggiator.md](plan/arpeggiator.md). The Python
package and the Rust event core render held and latched notes in ascending,
descending, and played order against an exact beat grid. Both cores process
live held and latched notes incrementally. Python also captures expressive MIDI
phrases with controller entry state and retained source events. Marked sample
regions can now be lowered to source-frame notes and realized through enge's
existing sampler. Live sample playback is not wired yet.

The Python package uses uFor's portable profile and capture contracts. The Rust
crate in `crates/arpeg-core` contains event decisions only; it has no dependency
on Python, MIDI device libraries, or audio processing.

The payload-independent state machine lives in [arpeg/engine.py](arpeg/engine.py)
and [Rust engine.rs](crates/arpeg-core/src/engine.rs). It owns held/latched banks,
selection, exact rhythm, and occurrence lifetimes. Input identity, ordering rank,
and payload are separate; neither ranks nor identities have MIDI limits. Musical
preparation supplies inversion, voicing, octave expansion, tuning, pitch bounds,
and same-pitch collision handling around that state machine. Existing MIDI
capture/history and gesture processing remain musical modules.

arpeg and enveLFO remain separate projects. Their optional bridge connects them
without making either runtime depend on the other.

The second example is [keyboard-to-text](web/README.md#keyboard-to-text), using
the same engine through WebAssembly. Open `text.html` in the built static site,
click **Start**, and hold typing keys in the focused input area. Tokens follow
entry order into the bank. Every occurrence start appends a character, including
spaces; occurrence ends never erase text. Keyboard auto-repeat is ignored.
Leaving the input area stops playback and clears held/latched state.

For Python, `TokenArpeggiator` in `arpeg.engine` accepts `press(at, identity,
rank, value)`, `release(at, identity)`, and `advance(through)` with exact beat
times and string values. Output occurrences carry source and occurrence IDs,
start/end kind, beat, and the original string. Adapters for other payloads
specialize `Arpeggiator`; the scheduler never interprets their contents. Drain
`engine.ports.take_events()` regularly to consume bounded decision notifications.

The readable Python live engine is [arpeg/live.py](arpeg/live.py).
`LiveArpeggiator` accepts a uFor profile and provides `note_on`, `note_off`,
`advance`, `clear`, and `stop` methods with exact beat times. Its behavior is
covered in [test/test_live.py](test/test_live.py) and the shared
[live traces](conformance/live-classic.json). The standalone executable uses the Rust
engine, so Python is not required when playing from MIDI ports.

Grid and Euclidean rhythms support preset swing in Python and Rust/WebAssembly:

```toml
rhythm = {kind = "grid", step = "1/4 beat", swing = "2/3"}
```

`swing` is the first interval's share of each two-step pair: `"1/2"` is
straight (the default), `"2/3"` is 2:1, and `"3/4"` is 3:1. It must be at
least one half and less than one. With the example above, starts occur at
0, 1/3, 1/2, 5/6, and 1 beat. Gates then use each swung interval, so 80%
gate gives lengths 4/15 and 2/15 beat alternately. Pair phase continues
through rests, empty banks, chord edits, and odd-length Euclidean loops.
Pause and seeking retain the correct next swung opportunity. Recorded
history/phrase gestures fit these intervals too. Custom patterns do not
accept swing yet, and there is no live swing control. See the playable
[up-swing preset](conformance/up-swing.toml) and shared
[exact traces](conformance/swing.toml). The text example offers swing before
starting; its setting stays fixed during playback.

Grid and Euclidean rhythms can use repeating groove weights:

```toml
[body.rhythm]
kind = "grid"
step = "1/4 beat"
groove = [3, 1, 2, 2]
```

This places starts at 0, 3/8, 1/2, 3/4, then 1 beat. The four-step template
still totals one beat, and gates follow each shaped interval. Weights must be
positive exact integers or rational strings. Groove phase continues through
rests, chord edits, and Euclidean loop boundaries. Choose either a groove or
non-straight swing; `groove = [2, 1]` gives 2:1 swing timing. Custom patterns
retain their explicitly authored durations.

Weighted transition tables let the current entry influence what comes next:

```toml
[body]
selection = {kind = "transition", weights = [[0, 3, 1], [1, 0, 1], [4, 1, 0]]}
rhythm = {kind = "grid", step = "1/4 beat"}
seed = 42
```

Rows identify the current expanded rank; columns weight the next rank. Here
zero diagonal entries forbid consecutive selections of the same entry. Missing
rows or columns use `missing_weight = 1`; set it to `0` to restrict the graph.
`start = "lowest"` is the default; `"random"` gives a seeded uniform opening.
A surviving entry follows its new rank after chord edits; removing it restarts
the opening rule. Bank-edit retrigger overrides preservation.

A blocked row defaults to `blocked = "rest"`, retaining its state until a path
becomes available or it is reset. `"uniform"` keeps playing by allowing every
available entry, deliberately relaxing the table. Repeats reuse one choice.
Held, latched, history, and committed phrase banks are supported, including the
WebAssembly profile API.

Interval envelopes vary the distance between successive selections:

```toml
[body]
selection = {kind = "interval_envelope", ranges = [{min = 1, max = 1}, {min = -2, max = 2}, {min = 2, max = 3}]}
rhythm = {kind = "grid", step = "1/4 beat"}
seed = 42
```

The opening uses the lowest entry. Later selections use the current rhythm
step's range, choosing a signed rank movement uniformly. `boundary = "wrap"`
is the default; `"rest"` restricts moves to the bank and rests when none fit.
Ranges keep their rhythmic phase through rests, chance rejection, and chord
edits; repeats share a choice. Surviving entries use their current ranks;
removing the previous entry restarts the opening. Distances address expanded
entries and work for text as well as musical notes. Held, latched, history,
and committed phrase playback and the musical WebAssembly profile API are
supported.

Finite grammars prepare longer patterns from small replacement rules:

```toml
[body]
selection = {kind = "grammar", axiom = ["A"], rules = {A = ["A", "B"], B = ["A"]}, terminals = {A = 0, B = 1}, rounds = 3}
rhythm = {kind = "grid", step = "1/4 beat"}
```

Three simultaneous rounds produce the looping ranks `[0, 1, 0, 0, 1]`.
Symbols without a rule remain unchanged; final symbols require terminal ranks.
The prepared result uses existing index-pattern playback, including expanded
bank ranks, repeats, and `boundary = "wrap"` or `"rest"`. Grammar rules need no
seed. Preparation rejects empty/unmapped results, more than 32 rounds, or any
expansion beyond 4,096 symbols. Held, latched, history, and committed phrase
playback, generic item banks, and the musical WebAssembly profile API are
supported.

Captured banks use their existing grid rhythm and fitted recorded gestures.
Ranks order source pitches and identities before octave expansion. Ordinary bank
edits retain surviving transition/interval identities and grammar position;
`retrigger = "bank_edit"` restarts selection on publication. Empty banks, clear,
and transport relocation restart selection. Interval ranges retain absolute
rhythm phase; transition draw counters survive resets. Blocked or out-of-bank
selections report rests without cutting off an existing gesture. See
[shared captured-selector traces](conformance/captured-selectors.toml).

Custom rhythm hits can play only on selected passes through their pattern:

```toml
[body.rhythm]
kind = "pattern"
steps = [
  {kind = "hit", duration = "1/4 beat"},
  {kind = "hit", duration = "1/4 beat", condition = {passes = [4], out_of = 4}},
]
```

Here the second hit plays only on every fourth pass. Skipped hits leave note
selection and chance unchanged. Passes follow transport position through silence
and chord edits; repeats share their hit's condition, and ties sustain admitted
hits normally.

Custom and Euclidean rhythms also accept an optional positive `cycles` limit:

```toml
[body.rhythm]
kind = "euclidean"
steps = 8
pulses = 3
step = "1/4 beat"
cycles = 4
```

This plays four complete eight-step passes. Omit `cycles` to loop indefinitely.
Silent passes count, chord edits keep the allowance, and seeking follows the
transport position. Seeking back to the beginning makes the sequence available
again. Final notes finish their gates, but ties in unplayed passes cannot extend
them. The session stays active for controls and cleanup after new hits stop.
Plain grids have no cycle limit.

Live playback also accepts independent preset accent and gate patterns:

```toml
[body]
rhythm = {kind = "grid", step = "1/4 beat"}
patterns = {accents = ["1", "1/2", "0", "2"], gates = ["1", "1/2"]}
```

Each list loops on the absolute rhythm step, including rests, rejected chance,
empty banks, and ties. Accents multiply source attack velocity; positive values
round halves upward and stay within 1–127. A zero accent makes a rest before
chance or selection and leaves existing notes alone. Gates multiply the current
global gate after onset spacing, including swing, is established. An untied
zero-gate hit still emits its immediate start/end. Repeats reuse their step's
values; ties retain the originating accent and use their own cell's gate factor
in the existing lookahead calculation. Chord edits retain phase, seeking uses
the target rhythm position, and pending repeats/ties keep their realized values.

Both lists default to `[1]`; omit `patterns` for ordinary playback. Values must
be nonnegative exact rationals and lists must be nonempty. This works with held,
latched, history, and phrase playback in Python and Rust/WebAssembly, with
recorded release velocity and expression values retained. Generic token events
carry the exact accent without changing text payloads. File rendering rejects
configured patterns. See [the playable preset](conformance/up-patterns.toml)
and [shared traces](conformance/step-patterns.toml).

Held and latched banks also accept [Euclidean rhythm](conformance/euclidean.toml)
in Python and Rust, for live playing or file rendering. Three pulses in eight
steps gives `10010010`; positive rotation moves hits later. Rests leave note
selection unchanged, while gates still release at their scheduled times. The
mask repeats on the local step clock, including through empty banks and bank
edits. Zero pulses is silence and full pulses is the ordinary grid. Exact masks,
rotations, and event traces are shared in [the fixture](conformance/euclidean.json).
Recorded-history playback currently requires grid rhythm.

[Custom step patterns](conformance/custom-steps.toml) repeat a list of `hit`,
`rest`, and `tie` steps, each with an exact beat `duration`. A hit can specify
`repeats` to divide its duration into evenly spaced attacks of one selected
note. Selection advances once per hit; rests and ties do not select a new note.
Gates use each attack's subdivision duration. Consecutive ties sustain the
final attack through the chain, with the gate fraction applied to the final
tie; an already longer gate is preserved. Ties can cross the cycle boundary,
and leading ties without an occurrence are silent. Stop, clear, or an empty
bank cancels pending attacks and releases owned notes. Chord edits preserve an
already selected repeat group. The [shared traces](conformance/custom-steps.json)
check the Python and Rust schedulers with irregular polling.
Custom patterns currently support live held and latched banks; file rendering
and recorded history reject them.

### Octave expansion

Live held, latched, history, and committed phrase playback supports:

```toml
[body.octaves]
offsets = [0, 1, 2]
traversal = "notes_first"
```

Offsets are signed whole octaves in authored order; `[0]` is the default.
Negative offsets visit lower octaves, and repeated offsets create distinct
selector entries. `notes_first` visits all source notes within each layer:
C4, E4, G4, C5, E5, G5 for `[0, 1]`. `octaves_first` visits every layer within
each source note: C4, C5, E4, E5, G4, G5. Descending and reverse-played traversal
reverse the layer order as well as their existing source ordering. These are
source/layer orders, rather than a global sort of the resulting pitches when
source registers overlap.

Walks, index patterns, weights, center/edge orders, and shuffles address the
expanded ranks. No-repeat distinguishes source/layer entries, so different
octaves of the same source may follow each other. Selection offset applies to
expanded ascending ranks, then octave displacement and transposition determine
the emitted pitch using the existing drop/fold/error policy. Repeats and ties
retain their chosen pitch. Copies preserve source identity, velocity, recorded
expression, and release velocity; the captured bank is not expanded or mutated.
Snapshots preserve traversal through bank edits. Octave configuration is fixed
in the preset; it is not a scalar live control.

Try [up-octaves](conformance/up-octaves.toml) with either MIDI host or load it
through the WebAssembly player API. The limited file renderer rejects expanded
octaves. [Shared traces](conformance/octaves.toml) cover both layouts and selectors.

### Register limits

Constrain live held, latched, history, or committed phrase output with inclusive
MIDI note bounds:

```toml
[body.register_limits]
low = 48
high = 72
boundary = "drop"
```

Omitting the table disables register limiting. Bounds default to 0 and 127,
must be whole MIDI note numbers, and must satisfy `low <= high`. `drop` is the
default: an out-of-window selection becomes a rest while traversal continues.
`fold` moves a pitch by the fewest whole octaves needed to enter the window.
If a narrow window contains no octave-equivalent pitch, the hit becomes a rest.
`error` ends playback with a diagnostic and owned-note cleanup.

The window checks the pitch after octave displacement and transposition. Its
policy replaces the general MIDI-range policy while enabled. Source notes,
weights, and recorded gestures remain intact, even when folding maps distinct
entries onto the same output pitch. Repeats and ties retain their realized pitch;
snapshots retain the window and traversal. Bounds are preset-only in this slice,
and the limited file renderer rejects them.

[register-fold](conformance/register-fold.toml) demonstrates folded octave
entries. [Shared register traces](conformance/register.toml) check boundaries,
rests, exact folding, and transform order in Python, Rust, and WebAssembly.


### Chord inversions

Held and latched presets can rotate a chord before octave expansion:

```toml
[body]
inversion = 1
rhythm = { kind = "grid", step = "1/4 beat" }
```

Zero is the default. Each positive rotation moves the lowest note by enough
whole octaves to put it strictly above the highest note. Negative counts move
the highest below the lowest. C4–E4–G4 becomes E4–G4–C5 at `1`, or G3–C4–E4
at `-1`. A wide C3–E4–G4 chord also becomes E4–G4–C5 at `1`.
Counts continue through multiple rotations; they do not wrap back to the input
register. A single note moves one octave per rotation; an empty bank is silent.
Equal pitches use source identity to choose which note moves first.

Pitch-based selectors, index patterns, weights, and selection offsets use the
inverted ranks. As-played selection retains onset order. Each note retains its
source identity, velocity, and expression. Chord edits recalculate the voicing
from the current source chord; pending repeats and ties keep their realized pitch.

The transform order is inversion, octave expansion, scale mapping and degree
shift, semitone transposition, then register/MIDI limits. Limit policies handle
any out-of-range results. Inversion is preset-only and requires held or latched
banks; history/phrase chord grouping is deferred, and the limited file renderer
rejects nonzero inversion. [Shared traces](conformance/inversion.toml) cover
ordering, wide chords, duplicates, and extreme signed counts.

### Chord voicing

Held and latched presets can assign octave shifts to ascending chord ranks:

```toml
[body]
voicing = [0, 1, 0]
rhythm = { kind = "grid", step = "1/4 beat" }
```

For C4–E4–G4, this raises E by one octave, producing C4–G4–E5 in ascending
playback. Omit `voicing` to disable it. Lists must be nonempty and contain signed
whole-octave offsets. Unspecified ranks stay unchanged; extra offsets are unused.
Equal pitches are ranked by source identity.

Voicing applies after inversion, using the inverted chord's ascending ranks.
For C4–E4–G4, `inversion = 1` and `voicing = [0, 1, 0]` produce E4–C5–G5
in ascending playback. Octave expansion, scale mapping, semitone transposition,
and register/MIDI limits follow. Pitch-based selectors, indices, weights, and
selection offsets use the voiced ranks; played order retains source onsets.

Source identities, velocities, and expressive gestures stay attached to their
notes. Chord edits reassign voicing from the current inverted chord; scheduled
repeats and ties keep their realized pitch. Settings are preset-only and require
held or latched banks. History/phrase chord grouping remains deferred, and the
limited file renderer rejects voicing. See [shared traces](conformance/voicing.toml).

### Scale mapping and degree shifts

Scale mapping uses uFor's existing `Scale` definition, shared with tuney:

```toml
[body.scale]
definition = { notes = "CDEFGAB" }
degrees = 1
mapping = "nearest"
```

This selects C major and moves each mapped grid note one degree upward: C becomes
D, E becomes F, and B becomes the next C. Omit the table to disable mapping.
`definition` supports the shared note names, root/begin/end, adjacent intervals,
accidentals, selected notes, and grid offset. Its `note_numbers` determine the
allowed positions within its `octave_length`; no twelve-division restriction is
added by arpeg. Degrees defaults to zero, which still maps off-scale input.

`nearest` chooses the closest grid position, with the lower position winning ties.
`up` and `down` choose the next allowed position in that direction; `drop` makes
an off-scale selection a rest. Mapping and degree shifts operate on logical grid
indices before tuning, and do not change selector ranks or captured sources.
The former root-number/semitone-offset scale syntax has been replaced.

### Microtonal tuning

Arpeg uses uFor's `Tuning` definitions, including computed divisions, ratio tables,
interval patterns, and finite absolute frequency tables. For nineteen equal
divisions of a 2:1 period:

```toml
[body]
bend_range = 2
rhythm = { kind = "grid", step = "1/4 beat" }

[body.tuning]
source = { notes_per_octave = 19, octave_ratio = "2" }
root_note = 69
root_frequency = "440"
```

Tuning sources follow uFor's field-based format. In existing tuning presets,
remove the source's `kind` and rename a table's `values` to `ratios` or
`frequencies` as appropriate.

Incoming MIDI numbers index the tuning grid. Here 69 is 440 Hz, 70 is the next
of nineteen divisions, and 88 is one period above 69. The receiver must use the
configured pitch-bend range in physical semitones; arpeg does not change the
receiver's range automatically. MIDI output chooses the nearest note number
(ties upward), sends the residual tuning bend before note-on, and adds current,
recorded, or Envelfo bends to that offset. Unknown expression starts from a
neutral tuning bend. Repeated recorded samples retain their order.

A combined bend outside the configured range ends playback with owned-note
cleanup. It is never clamped. Without `tuning`, existing MIDI pitches and bend
messages retain their original behavior. Fractional pitch is retained internally
until destination encoding, using floating-point logarithmic pitch coordinates;
MIDI 1.0 pitch-wheel resolution limits the final result.

Inversion, voicing, and octave expansion move by the tuning's repeating period:
computed divisions, ratio-table length, or interval-pattern length. A `3` repeat
ratio therefore gives 3:1 layers. Finite frequency/ratio/interval tables have no
period and reject nonzero period-based transforms and folding; missing finite
table entries report an error. Selectors retain logical grid order even for
nonmonotonic tuning tables.

The order is inversion, voicing, octave expansion, scale mapping/degree shift,
tuning, physical semitone transposition, then register/MIDI limits. Register
bounds refer to physical MIDI pitch coordinates; folding uses the tuning period
and rests if no equivalent pitch fits. Repeats and ties retain their realized
pitch and tuning offset. Source pitches, identities, velocities, and recorded
expression remain intact. Tuning and scale definitions are preset-only and the
limited MIDI file renderer rejects them. Scala import/export is provided by
uFor's `scala` module through its shared ratio-table model.

See [scale traces](conformance/scale.toml), [tuning traces](conformance/tuning.toml),
and [the nineteen-division preset](conformance/nineteen.toml). Python, native Rust,
and the WebAssembly MIDI API use the same authored profiles and wire traces.
The browser's oscillator front end is unchanged by this slice.

[Weighted walks](conformance/weighted-walk.toml) move through the bank in pitch
order, breaking equal-pitch ties by source identity. `moves` contains signed
rank offsets, `weights` contains their positive integer weights, and movement
wraps around the bank. `start = "lowest"` plays the lowest note first;
`start = "move"` applies a weighted move from that position before playing.
When a chord edit removes the selected note, `on_remove = "lowest"` restarts
at the lowest note; `on_remove = "rank"` keeps the previous rank modulo the
new bank size, then applies a move. Both defaults are `"lowest"`. A retained
note continues from its current rank. Bank-edit retrigger uses the start policy.

`probability = "2/3"` admits each eligible hit with that exact probability.
The default is `1`; `0` is silence. Rejected hits leave selection unchanged
and do not move the rhythm clock. Repeats share one decision and one note.
Rests, ties, and empty-bank steps do not consume chance decisions. An explicit
integer `seed` is required for probability strictly between zero and one and
for walks with multiple moves. Probability and walk choices have separate
counters; profile name and bank revision also enter each choice. The same
profile and input trace therefore reproduce the same decisions regardless of
polling intervals. Python snapshots retain these counters and traversal state.
The [random contract](conformance/random.md) and
[shared traces](conformance/chance-walk.json) specify Python/Rust parity.
Probability and walks currently support live held and latched banks;
file rendering and recorded history reject them.

[Alternating selection](conformance/alternating.toml) walks up and down through
the chord in pitch order. With `repeat_endpoints = false` (the default), three
notes play `60, 64, 67, 64, 60, 64…`. Setting it to `true` plays
`60, 64, 67, 67, 64, 60, 60…`. Equal pitches remain distinct source notes.
The first admitted hit starts at the lowest note, moving upward. Ordinary
chord edits preserve direction and continue to the nearest note beyond the
previous pitch/identity; if none remains, direction reverses. Only a retained
endpoint can be repeated. A single-note bank keeps playing that note, and an
empty bank resets traversal. `retrigger = "bank_edit"` restarts at the lowest
note. Repeats reuse a selection, and rests, ties, and chance-rejected hits do
not advance traversal. Python snapshots retain direction. The
[shared traces](conformance/alternating.json) check both engines under irregular
polling. Alternating selection currently supports live held and latched banks.

[Inside-out](conformance/inside-out.toml) selection visits notes from the center
outward; [outside-in](conformance/outside-in.toml) visits the edges first.
Use `selection = { kind = "inside_out" }` or `kind = "outside_in"`.
For pitches `60, 64, 67, 72`, their repeating orders are respectively
`64, 67, 60, 72` and `60, 72, 64, 67`. For an odd-sized chord, inside-out
starts at the center, then visits the lower side before the upper side at
each distance; outside-in always starts on the lower side. Equal pitches
are ordered by source identity. Each cycle visits every note once.
Chord edits rebuild the order and continue after the selected identity if it
survives; removal restarts at the beginning. Bank-edit retrigger, clear, and an
empty bank also restart. Single-note banks repeat that note. Rests, ties,
chance-rejected hits, and repeated attacks follow the existing selection rules.
Both Python and Rust support these orders for live held and latched banks.
File rendering and recorded history reject them. The
[shared traces](conformance/center-edge.json) specify their exact behavior.

[Index patterns](conformance/index-pattern.toml) cycle through explicit chord
positions: `selection = { kind = "index_pattern", indices = [0, 2, 1, 2] }`.
Positions start at zero, ordered by ascending pitch and then source identity.
`boundary = "wrap"` is the default: each index is taken modulo the bank size.
Set `boundary = "rest"` to skip a missing position and advance to the next slot.
Ordinary chord edits preserve the pattern position; bank-edit retrigger, an empty
bank, clear, and stop reset it. Repeats reuse one selection. Rhythm rests, ties,
masked steps, and chance-rejected hits leave the position unchanged. Python
snapshots retain it, including after a missing-index rest. Both engines support
live held, latched, history, and committed phrase banks; file rendering and
marked samples reject this selection.
[Shared traces](conformance/index-pattern.json) check the order and both
boundary policies under irregular polling.

### Phrase substitution and chord-relative templates

An index pattern can substitute notes from the current chord and apply an
authored pitch interval to each selection:

```toml
[body]
selection = {kind = "index_pattern", indices = [0, 1, 2, 1], intervals = [0, 0, 12, -12]}
rhythm = {kind = "grid", step = "1/4 beat"}
```

With C4–E4–G4 this plays C4–E4–G5–E3. Changing the chord changes the source
notes while retaining the template position, unless bank-edit retrigger is
enabled. Each occurrence keeps its selected source's velocity, identity, and
captured expression. Source pitches and the captured phrase remain unchanged.
For a literal melody relative to the lowest chord entry, use
`indices = [0, 0, 0, 0]` and `intervals = [0, 4, 7, 12]`.

Intervals are signed whole pitch-grid steps, which are semitones with ordinary
tuning. There must be one interval per index; omission leaves pitches unchanged.
Selection offset and octave expansion choose the source first, then the phrase
interval applies before scale mapping, tuning, global transposition, and pitch
limits. The source rank, rather than a recognized chord name, is the anchor.
No notes are generated from an empty bank.

Missing-rank rests consume their slot and interval together; masked or rejected
opportunities do not. Repeats and ties retain their realized pitches through
later chord edits. Held and latched banks support the existing rhythms; history
and committed phrase banks retain their grid-only, fitted-gesture contract.
This is authored template playback. Conversion of a recorded phrase against a
separate live chord is not implemented. File rendering and marked samples still
reject index patterns; nonzero pitch intervals require a musical destination.
See [the playable chord phrase](conformance/chord-phrase.toml) and
[shared phrase traces](conformance/phrase-templates.toml).

### Strums and independent arp lanes

```toml
[body]
rhythm = {kind = "grid", step = "1/2 beat"}
gate = "1/2"
strum = {spacing = "1/8 beat"}

[body.lanes.bass]
channel = 2
rhythm = {kind = "grid", step = "1/3 beat"}
gate = "1/2"
transposition = {semitones = -12}
```

The primary lane strums the held chord on channel 1 while the named bass lane
arpeggiates independently on channel 2. All lanes receive the same channel-1
input and use one transport and tempo. Each lane has a complete preset body
with its own defaults, bank, selector, rhythm, gates, patterns and random state.
Settings are not inherited from the primary lane. `channel` ranges from 1 to 16
and defaults to 1; every lane must have a distinct channel. There may be up to
15 additional lanes, and lanes cannot nest. Named lanes process in name order
after the primary lane; events merge by exact beat, preserving that order for
equal times. Decision and note notifications include their 1-based `channel`.

Strums support held and latched banks with ascending, descending or played
selection. Each admitted hit freezes the expanded chord, applies selection
offset and pitch transforms, then places attacks at successive exact `spacing`
intervals. Spacing must be positive. Gates run from each note's own onset;
repeats reuse the chord snapshot and ties extend the last repeat group. Strums
may overlap later hits. Same-pitch collisions retain the existing handoff rule
within a channel. Later chord edits do not rewrite queued attacks; an empty
held bank cancels them. Stop and seek cancel queued attacks and release every
owned note in every lane. Clear clears latched lanes while held lanes continue.

Breath, bend and pressure are channel-wide within each lane. Expression follows
each lane's configured current/Envelfo ownership. Simultaneously sounding notes
on a channel must require the same tuning bend; a conflict ends playback with
an error and permits owned-note cleanup. Independent per-note expression needs
a channel allocator and is outside this delivery. Live scalar controls broadcast
to all lanes; preset settings can differ independently. History and phrase
banks support a configured output channel but reject strums and multiple lanes.
The limited file renderer rejects these live features.

Each lane retains its 4,096-decision buffer; merged decisions are bounded by
16 lanes. The MIDI player reserves all owned releases in its shared 4,096-note
notification buffer. A strum that would exceed 4,096 queued attacks fails before
queuing the new group. See [the playable preset](conformance/strummed-lanes.toml)
and [shared exact traces](conformance/strums-lanes.toml).

[Shuffle selection](conformance/shuffle.toml) visits every note once per cycle.
`selection = { kind = "shuffle" }` shuffles again each cycle; `mode = "once"`
repeats the initial order. An explicit integer `seed` is required. The default
allows the same source note at the end of one cycle and the beginning of the
next. Set `no_repeat = true` to prevent consecutive selections of that source
when more than one note is available. A hit's repeats still reuse its selection.

`on_edit = "restart"` is the default: chord edits start a fresh shuffled cycle.
With `on_edit = "preserve"`, surviving notes retain their order, removed notes
disappear, and added notes are inserted randomly into the unplayed portion.
The updated complete order is reused in `once` mode. Bank-edit retrigger, an
empty bank, clear, and stop discard the order. Rhythm rests, ties, masked steps,
and chance-rejected hits leave the queue unchanged. Random counters persist
through resets and in Python snapshots. Both engines support live held and
latched banks; file rendering, history, and marked samples reject shuffle.
[Shared traces](conformance/shuffle.json) check both modes and edit policies.

[Weighted choice](conformance/choice.toml) independently selects a note on each
admitted hit: `selection = { kind = "choice", weights = [4, 1] }`.
Weights follow ascending pitch/source identity ranks and are positive integers
through `4294967295`. The default weights `[1]` make every note equally likely.
`extend = "ones"` supplies weight 1 for unspecified ranks; `extend = "repeat"`
cycles the weight list across the bank. Extra weights beyond the bank are unused.
Thus `[4, 1]` gives three notes weights `[4, 1, 1]` by default or `[4, 1, 4]`
with repetition. Chord edits update rank weights on the next admitted hit.

An explicit integer `seed` is required. Repeated selections are allowed by
default. `no_repeat = true` excludes the previous source identity before drawing
when another note is available; it preserves the remaining notes' original rank
weights. A single-note bank still plays. A hit's repeats reuse its choice, and
rhythm rests, ties, masked steps, and chance-rejected hits consume no choice.
Bank-edit retrigger, an empty bank, clear, and stop forget the previous identity
while retaining the random counter. Python snapshots retain both. Both engines
support live held and latched banks; file rendering, history, and marked samples
reject choice. [Shared traces](conformance/choice.json) specify the exact draws.

[arpeg/capture.py](arpeg/capture.py) records a MIDI phrase through
`MidiCapture.accept` and closes it with `finish`. Its profile declares whether
overlapping onsets hand off a monophonic segment or remain independent notes.
The original MIDI bytes stay in the captured ledger, including velocity-zero
note-on releases. The Python capture fixture checks use the wind and gap traces
in `conformance/`.

The Python [gesture renderer](arpeg/gesture.py) reorders completed MIDI
notes in source timing or fits their gestures to an output gate. It restores
known controller entry values before each onset, retains note-local event times,
and allocates a separate channel when gestures overlap. Unowned gap events remain
in the captured phrase and are not sent into an unrelated output note. It can
instead use live breath and bend, or replay the original MIDI ledger unchanged.
For a single-channel destination, `overlap="handoff"` ends the old output note
before initializing the new gesture on channel 1.

[arpeg/bank.py](arpeg/bank.py) records history or phrase takes. Completed
history notes wait for the declared capture tail, and replace, overdub, and undo
changes become visible at `publish_step`. Clear empties the published bank
immediately. `select_step` chooses a
source note from the published revision; callers can place it through the
gesture renderer at an output onset.

[arpeg/history.py](arpeg/history.py) is the Python reference for live
recorded history. `LiveHistoryArpeggiator` captures channel 1 MIDI, selects
completed notes at exact grid steps, and fits their recorded breath and bend
gestures to each output gate. It owns one sounding output note at a time:
each new step ends the old note before starting the next gesture. `clear`
forgets the history and releases the output note while continuing to capture
new input. The Rust event core implements the same step and handoff rules.

[arpeg/marked_sample.py](arpeg/marked_sample.py) turns ordered frame
markers into identified `SourceNote` regions. An explicit marker at frame zero
accounts for any prefix, and the last region ends at the asset boundary.
Selection keys order regions without claiming an acoustic pitch. The Rust core
checks the same [region fixture](conformance/marked-sample.json). The enge
`sample_regions` adapter consumes these notes through its prepared sampler;
adjacent source regions share a continuous cursor run. Source-rate identity and
reordered playback have one-second WAV regressions on both sampler backends.
See [marked-sample playback](doc/marked-samples.md) for the playback contract.

The standalone `arpeg` executable validates supported profiles, renders
single-track metrical MIDI files containing note and tempo events, and plays
classic or recorded-history arpeggios through middy/libremidi on Linux, Windows,
and macOS.
The Rust executable runs middy's native MIDI clients in worker processes with
a five-second deadline per request. The Python `arpeg-python` host runs the
reference engines with the same presets and also isolates its MIDI clients
by default. Python's `--no-isolated` selects in-process operation. Both
hosts read MIDI channel 1 and output on the configured lane channels (channel 1
by default). The default clock uses internal BPM; both
hosts also accept external MIDI Clock and transport. They timestamp packets
as the host callback admits them to the shared queue. Each poll advances only
through the time sampled with that poll's queued packets. Note and clock input
therefore follow queue admission order across connections. A fragmented message
uses the time of its completing packet. Hosts poll every millisecond and send
events immediately when due. Isolation adds transport
overhead; both hosts disable backend timestamp capture and do not schedule
future native output timestamps. The prior macOS virtual checks used meedee.
Middy delivery, cleanup, and timing still need native qualification.

Published releases build native ZIP downloads for Apple Silicon and Intel Macs,
Windows x64, and Linux x64. Once every native and WebAssembly check passes, the
workflow attaches the executables, sample profiles, and SHA-256 checksums to the
release. See [standalone download instructions](packaging/README-NATIVE.md).
Before publishing, manually run **Release builds and tests** on the intended
release tag to check the same matrix and inspect the artifacts. The manual run
uploads Actions artifacts. Release attachments require a publication event.

[Performance verification](doc/performance.md) records repeatable synthetic
timing/load probes, dense-capture cleanup regressions, and remaining device-host
limits. These checks do not establish physical MIDI or synth latency.

Python MIDI port access requires the `midi` extra. The default package installs
the pure reference engines without middy. The `midi` extra supplies middy
and its native extension; development installs include it for message tests.
`MidiPlayer` accepts and returns immutable `middy.messages.Message` objects
with channels 1–16. Checkout installs build middy from the Git revision in
`uv.lock` and require the native build tools listed below. A compatible
published middy wheel supplies the compiled Python extension.

```sh
uv sync --frozen --no-editable --extra midi
uv run --no-sync arpeg-python list-ports
uv run --no-sync arpeg-python play --profile conformance/up.toml --source 0 --destination 1 --bpm 120
uv run --no-sync arpeg-python play --profile conformance/history-wind.toml --source 0 --destination 1 --bpm 120
```

Use the indices listed by the host you intend to run; Python and Rust port
enumeration need not use the same order. Both hosts decode raw chunks
with a bounded middy decoder per input. Running status, fragmented SysEx and
interleaved real-time messages retain their protocol semantics. A decoder
diagnostic stops playback and attempts owned-note cleanup. EOF and Quit also
report an unfinished message on either decoded stream. Observed receive loss
stops playback, including packet-sequence gaps detected by the Python host.
After a disconnect or worker failure, restart with fresh port indices from
`list-ports` and confirm the source and destination names. Clear any remaining
sounding notes at the destination before restarting if delivery was uncertain.
The Python CLI can select in-process operation with `--no-isolated` for both
`list-ports` and `play`.

```sh
cargo run -p arpeg-midi -- validate conformance/up.toml
cargo run -p arpeg-midi -- render-file conformance/up.toml input.mid output.mid
cargo run -p arpeg-midi -- list-ports
cargo run -p arpeg-midi -- play conformance/up.toml SOURCE_INDEX DESTINATION_INDEX 120
cargo run -p arpeg-midi -- play conformance/live-latch.toml SOURCE_INDEX DESTINATION_INDEX 120
cargo run -p arpeg-midi -- play conformance/euclidean.toml SOURCE_INDEX DESTINATION_INDEX 120
cargo run -p arpeg-midi -- play conformance/custom-steps.toml SOURCE_INDEX DESTINATION_INDEX 120
cargo run -p arpeg-midi -- play conformance/weighted-walk.toml SOURCE_INDEX DESTINATION_INDEX 120
cargo run -p arpeg-midi -- play conformance/alternating.toml SOURCE_INDEX DESTINATION_INDEX 120
cargo run -p arpeg-midi -- play conformance/history-wind.toml SOURCE_INDEX DESTINATION_INDEX 120
```

`render-file` writes and syncs a temporary sibling before replacing the output
path. This preserves an existing file on write failure, including when the
output path is also the input path. An existing symlink is replaced at the
output path itself.

### Input capacity

Both play commands accept these positive integer limits:

| Option | Default | Limit |
| --- | ---: | --- |
| `--input-packets` | 4096 | Queued MIDI packets across note and clock inputs |
| `--input-bytes` | 1048576 | Queued MIDI payload bytes across those inputs |
| `--max-message-bytes` | 65536 | One packet or assembled SysEx message, including delimiters |

Both hosts receive raw middy byte chunks and bound SysEx assembled across
packets. Overflow attempts to release owned output notes, reports an error, and
ends the session. Restart playback to obtain fresh input state. There is no queue-age
cutoff or controller coalescing. Console input is limited to 32 queued commands
and 1024 UTF-8 bytes per line, including its newline, with the same overflow
policy. Blank console lines are ignored. EOF and `quit` stop after earlier
queued commands. A console read or UTF-8 error stops playback with a diagnostic
and attempts owned-note cleanup. Callbacks never wait for queue space.

These limits bound payload retained by arpeg, plus one packet being processed
and one partial SysEx per input. Middy additionally maintains bounded receive
queues per connection; operating-system and driver buffers are separate.

### Output bandwidth

Output protection is disabled by default. Set `--output-bytes-per-second RATE`
on either play command to enable it. `--output-burst-bytes BYTES` sets the burst
allowance, defaulting to 64. Both values must be positive integers. For a DIN
connection, for example, append:

```sh
--output-bytes-per-second 3125 --output-burst-bytes 64
```

Credit starts at the burst allowance, refills at the configured rate, and never
exceeds that allowance. Each ordered batch returned by a player operation must
fit the available credit before any of it is sent. A batch larger than the
burst allowance is always refused. Accounting counts complete MIDI message
bytes, including status and SysEx delimiters, without assuming running-status
compression. Accepted batches retain every controller sample and their original
order. The host adds no output queue, pacing delay, or controller thinning.

On overload, the host refuses the batch, reports an error, and ends the session.
Cleanup bypasses the budget and sends matching Note Offs for notes successfully
accepted by the output port, including an older note whose proposed replacement
was refused. The budget estimates the configured destination capacity; it cannot
observe driver queues or guarantee actual device delivery. Traditional DIN MIDI
supports 3125 bytes per second; faster destinations should use their own rate.
[MIDI transport overview](https://devblogs.microsoft.com/windows-music-dev/midi-40-and-the-new-windows-midi-services/)

### Live clock and transport

For external synchronization, add `--clock external` to either play command.
Clock and transport come from the note input by default. Add `--clock-source INDEX`
to use a separate input; that port accepts only Clock, Start, Continue, Stop and
Song Position Pointer, while the note port supplies performance events. Selecting
the note port's own index opens it once.

MIDI Clock uses [24 pulses per quarter note](https://midi.org/about-midi-part-3midi-messages).
External playback initially waits for Start or Continue, then the first pulse
anchors the current beat. The second pulse establishes an interval. Between
pulses, the clock interpolates using the latest interval, capped at the next
expected pulse. Late pulses never move playback backwards. This conservative
estimator can stall with jitter; it does not extrapolate through missing pulses.
After `--clock-timeout-ms` (default 500), it stops and releases owned notes.
Fresh pulses alone do not restart it: send Start or Continue to reacquire.

Enter `start` to restart rhythm and traversal while retaining the source bank;
`pause` releases output and freezes beats and traversal; `continue` resumes them.
The corresponding MIDI transport messages do the same. Song Position Pointer
uses sixteenth-note units, releases output, resets traversal, and resumes at the
next eligible rhythm boundary. Seeks discard pending repeats and gestures rather
than emitting crossed attacks. Random counters remain intact across transport
changes. External Continue and seeks wait for a pulse before resuming.

With the internal clock, enter `tempo 90` to change BPM without changing beat
phase. Recorded source timestamps remain microseconds; fitted gestures and gates
follow playback beats, including through tempo changes and pauses. Capture remains
available while playback is stopped. Python player snapshots retain both engine
and clock state, including the first million clock observations. Playback
continues after observation storage fills. [Shared transport traces](conformance/transport.toml)
check the same beats and MIDI bytes in both implementations.

A live engine rejects catch-up across more than 4,096 rhythm steps per lane
in one call. Stop can still release output after that error. The file renderer
accepts at most one million rhythm steps per render.

Enter `clear` to empty a latched or history bank and release its owned output notes.
Live history keeps its recent playable notes and incomplete gestures. It
periodically discards unneeded raw events while retaining the controller events
that those notes still reference. Source-event indices refer to their own
capture snapshot. Phrase recording keeps its complete source ledger.
Enter `quit` or press Ctrl-C to exit live playback. The default `retrigger = "on_empty"`
continues selection through chord edits; `retrigger = "bank_edit"` restarts
selection at the first note on the next grid step without moving the grid.
File rendering rejects `bank_edit` until it can reproduce the same live
decisions from a complete input trace. Recorded history is live only; file
rendering rejects its profile. The current history preset captures CC2 breath
and pitch bend from channel 1 and fits their recorded note gestures to each
step. Channel 1 handoff ends overlapping gestures rather than assigning them
independent MIDI channels.

For API callers, `MidiPlayer.stop` halts transport, cancels pending attacks,
and releases owned output. Continue resumes from the player’s retained bank.
Engine-level Stop releases output and discards its bank. In the browser,
instrument Stop also releases physical key ownership and retains the latched
chord. The text demo discards its bank and starts a new player on Start.

Player timestamps are monotonic host nanoseconds in Python and microseconds
in Rust and WebAssembly. Captured engines receive both an exact playback beat
and a capture-ledger timestamp in microseconds. A host that supplies enveLFO
observations converts its host clock to seconds at that boundary.

### Live expressive performance

Both hosts now follow channel 1 breath (CC2), pitch bend and channel pressure
with held or latched notes. Known values are restored before each generated
onset, in breath/bend/pressure order; unseen values are left alone. Changes
follow the owned sounding note. They are remembered during rests and pauses
without being sent to an unrelated voice. Other input channels, sustain pedal,
polyphonic pressure and other controllers are not live expression lanes yet.

[live-wind](conformance/live-wind.toml) latches overlapping keys into a chord and
uses live expression. Its gate exceeds the step, demonstrating channel 1
handoff. Scheduled releases belonging to an earlier output occurrence cannot
cut off the new one, even when the pitch repeats.

[history-live-wind](conformance/history-live-wind.toml) captures recent completed
notes and plays their pitches and velocities with your current breath, bend and
pressure. The recorded controller ledger remains stored but its gestures are
not played in this mode. [history-wind](conformance/history-wind.toml) instead
restores recorded entry values and fits recorded changes, now including channel
pressure, to each gate. Controllers arriving outside a completed capture cell
remain in the raw ledger and can establish the next note's entry state; they do
not extend that cell or become part of its gesture.

Use either preset as the `--profile` value in Python or the profile argument in
Rust. [Shared performance traces](conformance/performance.toml) cover live and
recorded expression, handoff, unknown state, pause and clear cleanup. The live
hosts share expression within each dedicated lane channel. MPE and MIDI 2.0
remain later work.

### Live phrase capture

Use [phrase-wind](conformance/phrase-wind.toml) as the live profile in either
Python or Rust. The phrase bank starts empty and listens to channel 1:

- `record` starts a new take immediately. The previous committed bank keeps playing.
- `commit` ends the take and replaces the bank at the next grid step.
- `overdub` ends the take and adds its notes to the bank at the next grid step.
- `undo` removes the latest committed take at the next grid step, restoring the
  preceding bank. An ongoing recording continues.
- `clear` discards the bank and any recording and releases owned output immediately.

Committing closes any still-held captured notes. An empty replacement makes
subsequent steps silent; an already sounding gesture keeps its scheduled release.
Capture controls do not cut off sounding gestures. New notes hand off channel 1
at their scheduled step as usual. The preset restarts traversal on each published
bank edit; `retrigger = "on_empty"` preserves traversal through edits.

Known breath, bend, and channel pressure are sampled at the recording boundary
and stored as entry state. Changes within the take retain their MIDI bytes and
source timing; playback fits their gestures to the gate. Set expression
`source = "current"` to use live expression instead. Recording works while
transport is paused, and commits wait for a step after playback resumes.
Input is captured material rather than MIDI through.

The same controls are available through `MidiPlayer.capture(time, command)` in
Python, Rust, and WebAssembly. Python uses nanoseconds; Rust and WebAssembly use
microseconds. The native hosts report recording status, published note count,
and bank revision after commands. Recording is bounded to one million events
between clears and 128 committed takes, including undo history. Undo frees a take
slot; clear frees both budgets. Capture identities stay unique after undo and clear.
The raw captured source remains in the bank, independent of rendered output.
[Shared phrase traces](conformance/phrase.toml) cover replacement, overdub, undo,
entry state, pause, boundary timing, and cleanup with coarse and frequent polling.
Phrase playback currently uses a grid with classic note orders, fit timing,
and carried gaps, matching history playback.

### enveLFO integration

The optional Python `arpeg.envelfo.EnveLFOBridge` and separate Rust
`arpeg-envelfo` crate connect hits to a standalone Envelope and named Patch
outputs to expression lanes and next-step gate, density, and selection-offset
controls, without coupling the cores. See
[the integration contract and examples](doc/envelfo.md) for host clock ownership,
continuation, and scheduling phases. Both players expose `schedule` and `realize`:
schedule the boundary, deliver hits to enveLFO, observe once, then realize MIDI
with the fresh expression before note-on. Submit returned step controls after
realization so they publish at the next step. Ordinary `advance` uses the same path
without new samples. Python snapshots also preserve an unrealized batch.

### Envelfo control ports

Live MIDI expression has one declared source per lane. For example:

```toml
[body.expression]
source = "current"
lanes = { breath = "envelfo", bend = "recorded" }
```

Unspecified lanes inherit `source`; each override accepts `current`, `recorded`,
or `envelfo`. Recorded lanes require a history or phrase bank and the existing
`timing = "fit", gaps = "carry"` playback policy. Held and latched banks support
current and Envelfo lanes. Received MIDI remains captured regardless of ownership.

Envelfo samples reach the sounding note immediately. Breath and channel pressure
use exact values from 0 to 1; bend uses normalized wheel position from -1 to 1,
with 0 at center. The synth sets the bend interval. Values round to the nearest
MIDI integer, with ties upward. There is no interpolation or source mixing.
Samples during rests or pauses are held for the next onset; an unsampled lane
has no invented initial value. Current/Envelfo entry values precede the recorded
entry bundle and note-on, preserving recorded event order. Envelfo samples are
not added to the received MIDI recording. Python snapshots retain exact samples.

Use [envelfo-expression](conformance/envelfo-expression.toml) with either native
host and enter `breath 1/2`, `bend -1/4`, or `pressure 1`. Python uses
`ArpeggiatorControl` with those port names; WebAssembly uses `control(time, port,
value)`. These expression controls belong to the MIDI player; the pure step
engines and limited file renderer reject them.

Live selection offset chooses another identified note from the current bank,
including that note's velocity and recorded expression:

```toml
[body.selection_offset]
ranks = 1
boundary = "wrap"
```

Ranks count upward by source pitch, using source identity to break equal-pitch
ties, regardless of the selector's own order. With C–E–G, +1 maps C to E,
E to G, and G to C. The selector continues from its original choices, so offset
changes preserve ascending, shuffled, and random progression. `ranks` defaults
to 0 and accepts signed 64-bit whole numbers. `boundary` defaults to `wrap`;
`rest` skips targets outside the bank while advancing the selector. An empty
bank emits rest. A single-note bank wraps to itself; rest requires rank zero.
Index-pattern rests are resolved before applying this offset, and density
rejections do not advance selection. Transposition applies after choosing the
target. Rhythm timing, sounding gestures, and repeated groups remain unchanged.

Enter `selection_offset -1` during live playback, or send `selection_offset`
through the Python, Rust, or WebAssembly control API. It publishes at the next
step, with the same latest-value, pause, and seek rules as transposition. Python
snapshots preserve the original selector cursor and the effective and queued
offsets. Nonzero preset offsets require live playback rather than file rendering.

Live transposition changes the selected note's MIDI pitch without changing its
source identity, selection order, or recorded controller values. Configure it
in the preset:

```toml
[body.transposition]
semitones = 12
boundary = "drop"
```

`semitones` defaults to 0. `boundary` defaults to `drop`: an out-of-range
selection advances the order and emits rest. `fold` moves an out-of-range pitch
by the fewest octaves needed to reach MIDI 0–127, leaving in-range pitches alone.
`error` reports an invalid selected pitch; API hosts should stop playback on
that error to release their last delivered note. Native hosts do this on exit.
No policy clamps pitches. Whole signed 64-bit semitone offsets are supported;
fractional offsets are rejected. Nonzero preset transposition requires live
playback rather than the limited file renderer.

Enter `transposition -12` during live playback, or send the `transposition`
control port from Python, Rust, or WebAssembly. The latest value takes effect
at the next step. Sounding notes and pending repeats retain the pitch realized
for their original step. Pause retains pending controls; Start and position
seeks cancel them, retaining the last published value.

Live held, latched, history, and phrase engines accept two scalar input ports:

- `gate`: a nonnegative exact gate fraction. Values above 1 allow overlap.
- `density`: hit probability between 0 and 1. It starts at the preset's
  probability and replaces it when changed. Fractional density requires an
  explicit preset seed and uses the existing probability draw counter.

Changes publish at the next unprocessed step, including a control delivered
before that step at the same time. The latest queued value per port wins.
Sounding notes, fitted gestures, tied gates, and pending repeat groups keep their
realized parameters. A pause retains queued controls; Start or song-position
relocation cancels them. Density rejections leave note selection unchanged.

Use [envelfo-ports](conformance/envelfo-ports.toml) in either native MIDI host and
enter `gate 1/2` or `density 2/3`. The preset includes the required seed.
For a Python host:

```python
from ufor.arpeggiator_ports import ArpeggiatorControl

control = ArpeggiatorControl.model_validate({"port": "density", "value": "2/3"})
messages = player.control(now_ns, control)
messages.extend(player.advance(now_ns))
batch = player.take_events()
for event in batch.events:
    print(event.at, event.port, event.index, event.revision)
```

Rust accepts `player.control(now_us, InputPort::Density, value)` and returns the
same MIDI output plus a separate `take_events()` batch. Both pure event engines
also expose controls and their `ports` state. Python snapshots preserve effective
values, queued controls, undrained events, and probability counters.

Every opportunity produces `step`, then `hit` when a source note was admitted or
`rest` otherwise. Ties produce only `step`; repeats share one `hit`. Events carry
exact beat time, rhythm index, and bank revision. They describe source admission;
a MIDI destination may subsequently hand off an older output note.

History and phrase banks emit `capture_ready` when a step publishes a changed,
nonempty bank, before `step` and its outcome. The event carries the publication's
beat, step index, and bank revision. Several captures published together emit one
notification. Replacement, overdub, and undo can notify; unfinished recording,
unchanged banks, and empty banks do not. Readiness is independent of density:
even a rejected hit can publish usable captured material. Route this event to a
Envelfo that should restart when a new bank becomes eligible.

`cycle` marks the first step of an authored rhythm loop, including the first
loop. Euclidean loops contain `steps` opportunities; custom patterns loop after
their final cell, using the cells' exact durations. Plain grids emit no cycle
event. Rotation moves Euclidean hits without moving the cycle boundary. Empty
banks, rests, ties, density rejection, and chord edits preserve rhythm phase.
Pause preserves phase; Start and seeks relocate it without replaying crossed
boundaries. Each cycle event carries its step's beat, index, and bank revision,
before `step` and its outcome. This describes rhythm loops independently of note
selector traversal. Hosts can use it to restart a Envelfo once per rhythm loop.

The MIDI player's batch also has `notes`: realized `note_start` and `note_end`
notifications with exact beat `at`, player-local `occurrence`, source identity
`source`, delivered `key`, and attack/release `velocity`. Held/latched sources
use `input:ID`; captured sources use `CAPTURE:NOTE`. Repeated attacks and pitches
have distinct occurrences; each end retains its start's identity. Handoffs emit
old end before new start. Zero gates emit start then end at the same beat.
Pause, clear, empty-bank release, and seeks close owned occurrences once; stale
scheduled releases produce no duplicate notification. A note end reports a MIDI
release, rather than the end of a synth's audible tail. Pure engines leave this
list empty. Python snapshots retain sounding and undrained lifecycle state.

Each list holds at most 4096 events. A delivered start reserves a slot for its
end. If `notes` fills, new output attacks and their gestures are suppressed while
owned releases continue; draining permits future attacks without replaying
skipped ones. `batch.exhausted` reports either list's exhaustion. Drain both
lists using the same `take_events()` call. This describes returned MIDI output;
it does not confirm delivery to hardware or reconcile a restored synth.

The host samples its Envelfo before the target step and routes collected events
to other Envelfos. Convert sampled scalar values to explicit rational values;
there is no hidden float rounding or embedded Envelfo graph evaluator. Feedback
needs an explicit delay of at least one scheduling quantum and a bounded host
event budget.

Drain after each operation. The output buffer holds 4096 events and reserves two
slots before admitting a step, plus one for each `capture_ready` or `cycle`.
Notifications, step, and outcome are admitted together. When this decision list
fills, new step admissions and their notifications stop while due
releases and already realized repeats continue. `batch.exhausted` reports the
condition; draining permits future steps without replaying skipped attacks.
Skipped notifications are not replayed; subsequent steps still report the bank
revision. Native MIDI hosts drain automatically and print a diagnostic on exhaustion.
[Shared traces](conformance/ports.toml) cover selection offsets, target expression,
transposition, folding, gate edits,
density and seeded decisions, ties, repeats, captured material, pause, seeks,
and polling parity.

### Preset header defaults

Presets may omit `kind`; it defaults to `"arpeggiator"`. They may also omit
`name` when loaded from a file: `presets/bright.v2.toml` becomes `"bright.v2"`.
An explicit name takes precedence. In-memory presets still require a name,
and invalid explicit names or kinds remain errors.

The Python preset reader is `arpeg.profile.parse_profile(text, path=None)`;
pass the source `Path` when reading a file. Rust's `parse_profile(text, path)`
accepts `Some(path)` for file content or `None` for in-memory content. Both live
hosts supply the profile path, as do Rust's validation and file-rendering commands.
The resulting Python score retains its resolved name and kind when serialized.

For example, `up.toml` can contain:

```toml
title = "Up"

[body]
selection = { kind = "ascending" }
rhythm = { kind = "grid", step = "1/4 beat" }
```

## Development

Building the Rust MIDI host requires Rust 1.87+, CMake 3.22+ and a C++20 compiler.
The optional device-host dependency uses middy's Git `main` branch;
`Cargo.lock` records the resolved commit for reproducible `--locked` builds.
Middy statically builds its bundled libremidi, so no separate libremidi install
is needed. Linux also requires ALSA development headers and `pkg-config`
(`libasound2-dev` and `pkg-config` on Debian/Ubuntu), with ALSA available at runtime.
Windows needs an MSVC C++ toolchain/Windows SDK and uses WinMM; macOS uses CoreMIDI.
Windows MIDI Services is not enabled by this migration. Pure event-core and
WebAssembly builds keep device-host disabled and do not compile middy or start
native MIDI clients. Cross-compiling the device host also requires a target CMake
toolchain and sysroot; a Cargo target flag alone is insufficient.

GitHub Actions builds and tests both implementations on Linux, Windows, and
macOS, including Python installation with the MIDI extra. These tests need no
physical MIDI device and do not establish hardware latency or USB-driver behavior.

```sh
uv sync --frozen --no-editable
uv run --no-sync python -m pytest test
uv run --no-sync ruff check .
uv run --no-sync ruff format --check .
uv run --no-sync ty check arpeg
cargo test --workspace
```
