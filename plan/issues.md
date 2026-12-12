# arpeg code review

Reviewed main at `6ac955b` on 2026-12-12. These are open findings from source,
dependency, test and documentation review. The examples below are proposed
device-free regression cases. No runtime, hardware or sanitizer checks were run.
Paths under `core/` and `midi/` below refer to `crates/arpeg-core/src/` and
`crates/arpeg-midi/src/`.

## P1 · Incorrect output, crashes and resource exhaustion

### 1. Release ordering and ownership can leave notes sounding

**Optimized Python.** In `arpeg/output.py:78,95` both assignments to channel
are inside assertions. Under `python -O` the first On reaches the writer,
then tracking raises UnboundLocalError. Cleanup has no record of that key.
Move both assignments out of assertions and check On followed by cleanup
with a collecting writer under optimization.

**Captured notes with zero gate.**

`arpeg/gesture.py:149–187` and `core/gesture.rs:133–167` sort releases in
phase 0 and attacks in phase 2. A zero gate puts both at the same time.
History and phrase playback therefore send Off, then On, and record a sounding
note. It can last until another attack or Stop. Clipping a gesture to a
simultaneous successor creates the same problem.

Order each instantaneous note's entry controls, On and Off together. Keep
the previous owner's Off before any replacement On. Check a single captured
note with gate 0 followed by a rest, a zero gate multiplier, and two same-key
placements at one time. Assert wire order and no outstanding ownership.

### 2. A malformed expression message can panic Rust and trap WASM

`midi/player.rs:182–248,750–756` uses midly to parse a message but then
classifies the original bytes by status. midly accepts a sufficient prefix.
With an active internal clock, pass `[0xD0, 64, 0]` to `MidiPlayer.accept`.
The pressure branch runs, but `midi/expression.rs::lane` requires exactly
two bytes. The subsequent `expect` panics. The WASM binding accepts raw arrays.

Require a single complete message before changing clock, expression or
playback state. External clock input `[0xF8, 0xFC]` silently loses Stop and
stores the entire slice in the observation log, up to a million times.
Test extra bytes on pressure, bend, CC2 and transport, then
send a valid message to the same player. Keep chunk decoding in middy.

### 3. One hit bypasses the pending attack limit

`arpeg/engine.py:489,705–718` and `core/engine.rs:588–594,896–907` limit
strums to 4,096 pending attacks but materialize every ordinary repeat.
`midi/lib.rs:1159–1170` and uFor's HitStep accept large positive counts.
One held note and a hit with 100 million repeats can exhaust memory before
the host gets a chance to drain anything. The catch-up guard counts steps.

Apply the same admission rule to both paths before selection or allocation.
Check 4,096 and 4,097 repeats with and without a strum. Draining by
`pop(0)` or `remove(0)` also shifts every remaining attack. Consume ordered
groups with a cursor or deque while preserving simultaneous attack order.

### 4. Accepted rational values can break forward progress

`midi/lib.rs::parse_ratio` accepts full signed 64-bit components. In
`core/rhythm.rs::grid_duration`, a straight grid doubles the step before
multiplying by one half. A step of `4611686018427387904 beat` overflows
that intermediate even though the final duration fits. A checked build can
panic. Wrapping can move the deadline backwards inside the scheduler loop.
The pre-loop step count cannot enforce progress there.

Use checked arithmetic for duration, position and deadline calculations.
Return an error on an unrepresentable result or a non-increasing deadline.
Check both build modes, extreme groove totals, and multiplication by gate
patterns. Also check elapsed microseconds times BPM in `core/clock.rs:65–67`
and remainder doubling in `midi/file.rs::round_tick`. Keep exact values
where representable.

### 5. Capture limits do not bound retained memory

- `arpeg/bank.py::accept`, `core/bank.rs::accept` and both history engines
  count events. Large SysEx packets can leave the queue and accumulate in
  the ledger. A phrase containing 10,000 messages of 64 KiB already holds
  625 MiB of raw data before Python list storage or snapshots.
- `arpeg/capture.py::_expression_or_context` and `core/capture.rs:470–476`
  append one index per active note for every expression event in independent
  mode. A thousand active notes and 100,000 samples create 100 million
  references. Held notes survive history compaction.

Account for retained payload and references before admission. Preserve the
chosen automatic history eviction policy and fail explicitly if required
data cannot fit. Exercise small budgets with long holds, controller bursts,
overdub, undo and Clear. Clarify the queue-only scope of README lines 773–775.

### 6. Additive latch grows during normal balanced input

`arpeg/engine.py::press` and `core/engine.rs:241–344` append every press in
add mode. Release removes only the physical input. Repeated taps of one
key produce an ever larger bank that gets expanded and sorted on each step,
even with empty host queues. Missing releases also grow the physical input list.

Bound bank admission before mutation and report exhaustion. Preserve distinct
intentional duplicates. Check balanced taps, repeated On without Off, octave
expansion and recovery via Clear or Stop with a small test limit.

## P2 · Data integrity, liveness and performance

### 7. A failed Python capture finish can poison a retry

`arpeg/capture.py:117–143` writes end ticks before constructing validated
uFor notes. Press at tick 10 and call `finish(10)`. uFor rejects an empty
cell. Retrying at 11 keeps the invalid end of 10. Validate proposed bounds
before mutation, as in `core/capture.rs::check_end`, and compare the retry
with a fresh successful capture. Also test a following controller and the
next handoff onset at the same tick. The old cell excludes its right edge,
but `_onset` leaves that controller in its following events.

### 8. History can publish a cell beyond its snapshot

With default tail 0, accept On and Off at tick 10 in ordinal order and call
`snapshot(10)`. Both capture implementations mark the note complete while
forcing cell end to at least 11. Python's CapturedPhrase rejects this and
Rust can expose a note past the phrase end. In `arpeg/capture.py:159–196`
and `core/capture.rs:250–295`, defer publication until the full cell fits.
Check that tick 11 publishes exactly once, including across compaction.

### 9. Python can continue after a playback error as if a command was invalid

`arpeg/midi.py:248–309` catches ValueError around both parsing and execution.
For example, a tempo change can advance through a due out-of-range pitch
with the error policy. The same catch handles an invalid BPM.
`_output_transaction` restores output bookkeeping only. Clock, pending
releases and selection may already have changed.

Separate rejected commands from failed playback as Rust's CommandError does.
Check that invalid input leaves playback running and a failure after processing
a due release ends the session and cleans up the last successfully sent notes.

### 10. Queue ordering and shutdown can lose input or delivery state

- Both host loops snapshot MIDI count, drain that batch, then take commands
  from a still-live queue at the earlier timestamp. A note admitted during
  the drain followed by Commit can miss the take. Quit can finish a decoder
  before a queued continuation. Sample both counts under the shared lock.
  Test both sides of the cutoff with a paused consumer.
- `arpeg/inbox.py:40–60` and `midi/input.rs:70–106` invoke caller-supplied
  factories and clocks under the shared lock. Re-entry into a sibling queue
  can deadlock. Current hosts only timestamp and assemble packets. Narrow
  the hooks to those operations while keeping admission atomic.

- `arpeg/output.py::send` writes before recording ownership. Ctrl-C between
  the two is caught by `arpeg/midi.py::Play.run`. Cleanup skips an unrecorded
  attack even when the write succeeded. Request shutdown at a safe boundary
  and test with a fake writer that signals interruption after accepting On.
  Distinguish a known success from an uncertain driver failure.
- `midi/live.rs:156–170` installs a process-wide Ctrl-C handler per play
  call and detaches a blocking stdin reader. A second call in one process
  can fail handler registration. Python starts its daemon reader even before
  connecting. On failure it can keep consuming later input. Make console and
  signal ownership explicit at the CLI boundary. Check two sessions and
  startup failure with controlled input streams.
- Rust checks Stop at the outer poll only. A full input batch can trigger many
  synchronous sends after Ctrl-C. A worker deadline applies to one request.
  Check cancellation between packets and output writes using a slow fake sink,
  with releases still attempted for all accepted attacks.

### 11. Public Rust inputs can panic on invalid indices and empty values

`core/capture.rs:60–87` exposes editable ledger references.
`core/gesture.rs::render` and `Emitter::append` index directly into events.
A stale onset, entry or expression index panics despite the Result API.
Use checked lookup and return an error. Also check `TransportClock.accept`
in `arpeg/clock.py`, which advances and records before indexing an empty or
short song-position message. Match Rust's rejection before mutation.
In `core/ports.rs::map_pitch` a zero period or empty interval list can panic.
`midi/expression.rs::tuning_message` assumes a nonempty message and complete
bend. Validate these public entry points independently of the preset parser.

### 12. File playback disagrees with live chord replacement

`arpeg/held.py::_bank_at` and `core/lib.rs::bank_at` replace the latch per
distinct onset time. Live replace starts a new chord when physical input
was empty. Hold C, add E a fraction of a beat later, then release both.
Offline playback keeps only E while live keeps both. Decide which grouping
the file format promises and add a shared trace. In `midi/file.rs`, also
check played order for 12 simultaneous notes. Sorting generated string IDs
puts `n10` before `n2`, losing original track order.

### 13. Offline rendering repeatedly rebuilds the entire bank

`arpeg/held.py::render_held` and `core/lib.rs::render_held` scan all inputs
per opportunity and again at intervening boundaries. Latched mode repeatedly
sorts the elapsed prefix. Python iterates even an empty phrase over an
arbitrarily large horizon. Rust limits steps but still scans for each
source in `midi/file.rs`. Sweep ordered onset/release boundaries once,
index source IDs and stop when no further output is possible. Compare empty,
sparse and dense tracks against existing exact traces and bound Python work.

### 14. Captured pitch selection is quadratic per step

`arpeg/bank.py::ordered_notes` and `core/bank.rs::ordered_notes` search a
phrase from the start for every published reference. Both history engines
also publish once before deciding and again inside select_step. Resolve
keys while publishing, reuse that publication and rebuild ordering only
when its inputs change. Check long takes, replacement, undo and selection
offsets. Measure poll time separately from MIDI delivery.

### 15. Browser rebuild changes played order and velocity

`web/music.mjs::HeldKeys.notes` sorts by pitch. `web/app.mjs::rebuild`
replays that list at the current velocity. Hold G then C at different
velocities and change step in As played mode. The rebuilt player receives
C then G at one velocity. Keep the original attack order and velocity per
held note, including shared pointer and keyboard ownership. Sort only for
display.

### 16. Browser recovery can fail a second time

`web/text.mjs::perform` calls stop on an error. After a long stall,
`TokenPlayer.advance` can reject more than 4,096 due steps. Its stop calls
the same catch-up path. The finally block frees the player but the second
throw bypasses UI reset and hides the original error. Ensure UI restoration
even when stop fails. Test a stalled timer, then a successful restart.

The instrument has a separate recovery risk. `web/app.mjs::rebuild` disposes
the old player before constructing its replacement. If construction throws,
report can call free on the disposed player again. Detach the old reference
first and check one disposal per player even if initial dispatch fails.

### 17. Batched external clock pulses lose beats

`arpeg/midi.py:212–239` and `midi/live.rs:190–213` assign the same time to
all messages from one packet. Both clocks discard pulses at the previous
timestamp. Compare Start plus 25 pulses individually and grouped. Count
distinct pulses separately from measuring a positive interpolation interval.

### 18. Random draws can hang or diverge

`arpeg/chance.py::draw_below` never accepts a draw with bound zero or less.
`core/chance.rs::draw_below` underflows on zero and can loop in release
builds. Reject invalid bounds before entering the mixer. Validated presets
normally avoid this public helper edge case.

For density near one third, `arpeg/envelfo.py::observe` uses the decimal
fraction while `crates/arpeg-envelfo/src/lib.rs` can recover 1/3. Different
denominators change the seeded draw bound. Check a shared non-binary sample
and specify whether cross-language hit parity is promised before changing
the conversion or existing sequences.

## P3 · Maintainability, naming and user guidance

19. **Separate responsibilities at existing boundaries.** `arpeg/midi.py`
    mixes native connections, console handling and the reusable player.
    Separate the CLI as Rust does. `midi/lib.rs` contains a roughly 1,000-line
    parse_profile. Extract selection and bank parsing alongside existing
    rhythm parsing. Parse lane body tables directly instead of cloning,
    serializing and reparsing the entire score per lane.
20. **Remove repeated validation and scheduling work.** Both Python port
    classes implement the fractional density seed check. Share that rule
    without widening token controls. In each engine isolate selector-specific
    state from attack scheduling. Reuse shared fixtures across languages.
    uFor already validates Python control ranges and middy handles stream
    decoding. Neither replaces arpeg's musical selection rules.
21. **Clarify names and units.** `Performance` and `performance` in
    `web/performance.mjs` and `web/app.mjs` shadow browser timing names.
    Use a playback-specific name. `core/gesture.rs::Tick` represents both
    source ticks and fitted beats. Indicate the timebase at conversion sites.
    Label ExpressionObservation.controls as expression controls alongside
    step_controls in both bridge examples. Avoid changing wire names.
22. **Make the sample usable.** `doc/index.md` points to
    `doc/sample-config.toml`, whose top-level bank, rhythm and gate fail
    the MIDI preset header check. Label it as engine settings with a loading
    example or direct players to `conformance/up.toml`. Verify examples
    against the loader they advertise.
23. **Shorten the route to first sound.** README buries native startup below
    hundreds of lines of preset details. Put installation, one playable
    example, Stop and recovery first. Link to the preset guide and API for
    field lists. Remove test-fixture commentary from the browser controls
    guide. README line 705 promises dense-capture regressions missing from
    `doc/performance.md`. Link to the actual checks and target the hardware
    section below from the native checklist link. Correct the release-only
    claim in `crates/arpeg-wasm/README.md:166`. Manual dispatch also tests
    and packages candidates without publishing them.
24. **Make checksum files portable.** `tools/package_native.py` uses default
    text newlines. Windows can emit CRLF, leaving a carriage return in the
    filename for some Unix checksum readers. Write LF explicitly and check
    a Windows-produced sidecar with a Unix verifier.

## Hardware qualification still open

On macOS, Linux and Windows check worker startup and exit, Ctrl-C during
delivery, stalled sends and close, clock loss and reacquisition, dense input,
and unplug/replug of separate controller, clock and synth. Record residual
notes, port identity changes, diagnostics and timing. See
[host checks](../doc/performance.md#remaining-limitations-and-hardware-checks).

No direct unsafe Rust operations, dangling pointer or native use-after-free
were identified in arpeg's own source. Checked-index panics, resource
growth and shutdown races above remain actionable. This review does not
establish native driver or dependency memory safety.

## Additional work beyond the prompt

None.
