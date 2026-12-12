# Open issues

Static review of `6ac955b`. The examples below are proposed regression cases.
No device or runtime tests were run. Rust paths are relative to `crates/`.

## Fix first

1. **Optimized Python can leave a note sounding.** In `arpeg/output.py:54–55,78,95`,
   both assignments to `channel` are inside assertions. Under `python -O` the
   first Note On reaches the writer, then tracking raises `UnboundLocalError`.
   Cleanup cannot recover that key. Assign outside the assertions and verify
   one attack and one cleanup release with a collecting writer under optimization.

2. **The Rust player can silently discard MIDI and retain arbitrary payloads.**
   `arpeg-midi/src/player.rs:190–224` discards the parsed midly event and uses
   the original slice. A real-time status such as `F8` passes parsing even with
   trailing bytes. A following Stop is lost and `arpeg-core/src/clock.rs:90–95`
   copies the whole slice into each of up to a million observations. This affects
   direct and WASM callers. Require exactly one complete message before changing
   state. Check that `[F8, FC]` is rejected and leaves the clock unchanged.
   Native streams already use middy's decoder to split messages.

3. **Python treats playback failure as bad console input.** The handlers at
   `arpeg/midi.py:264–307` catch `ValueError` around player operations. A valid
   tempo change can fail during catch-up, or a control can fail during pitch
   realization. The output transaction at line 636 restores bookkeeping only.
   Continuing can lose due events after the engine has moved on. Separate
   command rejection from playback failure and enter cleanup on the latter.
   Mirror the invalid-tempo and delayed-valid-tempo cases in
   `arpeg-midi/src/live.rs:526`.

4. **A failed browser rebuild can dispose the same player twice.**
   `web/app.mjs:67–78,94–103` disposes the old player before evaluating the
   replacement. If construction throws, `report` still sees the freed player
   and calls `free` again, risking a second exception during recovery.
   Clear the old reference before replacement and release any new player if
   its initial dispatch fails (`web/performance.mjs:7–14`). Exercise a failed
   rebuild followed by Start and count frees per instance.

## Timing and liveness

5. **Batched clock pulses lose beats.** The native loops give every message
   in a packet the same arrival time (`arpeg/midi.py:212–239`,
   `arpeg-midi/src/live.rs:190–213`). Both clocks ignore pulses at or before
   the last timestamp (`arpeg/clock.py:95–106`, `arpeg-core/src/clock.rs:127–141`).
   Compare Start followed by 25 pulses individually and in groups. Count
   distinct pulses separately from estimating a positive time interval.

6. **Console commands can overtake MIDI.** Both loops snapshot the MIDI count,
   drain that batch, then poll a still-live command queue using the earlier
   timestamp. A note admitted during the drain followed by Commit can miss
   the take. Quit can finish a decoder while its continuation is already queued.
   Snapshot both queue lengths at one cutoff under their shared lock. Test
   arrivals either side of the cutoff with a paused consumer.

7. **The stdin reader can outlive playback.** `arpeg/midi.py:143,1062` starts
   a daemon before connections succeed. A failed open or interrupted session
   can leave it blocked, consuming the next session's input. Rust's detached
   reader holds the stdin lock (`arpeg-midi/src/live.rs:168–170`) until input
   or process exit. Start after setup and give the reader a defined lifetime.
   Check shutdown with an open, idle input stream. Joining a blocked read
   without a way to interrupt it would hang.

8. **Queue callbacks can deadlock on re-entry.** `arpeg/inbox.py:40–60` and
   `arpeg-midi/src/input.rs:70–106` invoke supplied factories and clocks under
   the shared failure lock. A factory that puts into a sibling queue tries to
   acquire the same lock again. Current host callbacks are simple. Restrict
   these hooks to internal timestamp and packet operations, preserving atomic
   admission and capacity checks.

## Input boundaries and reproducibility

9. **Invalid draw bounds can hang.** `arpeg/chance.py:63` retries forever for
   zero or negative bounds. `arpeg-core/src/chance.rs:133` underflows on zero
   and can loop forever in release builds. Reject invalid bounds before the
   mixer or make zero unrepresentable. Keep the seeded sequence unchanged.

10. **Public Rust helpers panic on malformed input.**
    `arpeg-core/src/ports.rs:28–57` allows a zero scale period or empty
    intervals, then divides by zero or unwraps a missing interval.
    `arpeg-midi/src/expression.rs:87–99` indexes empty or truncated bend data
    when tuning is enabled. Enforce scale invariants at construction and
    match complete message shapes before indexing. These are safe Rust
    panics. No raw pointer lifetime defect was identified in project Rust.

11. **Exact time arithmetic can overflow before limits apply.**
    `arpeg-core/src/clock.rs:65–67` multiplies elapsed microseconds by BPM
    in `i64` before reduction. At 1000 BPM, advancing from zero to
    `10_000_000_000_000_000` microseconds overflows before catch-up checks.
    `arpeg-midi/src/file.rs:253–264` also doubles a remainder for rounding.
    Use checked or wider intermediates and test debug and release agreement.

12. **Equivalent density samples can produce different seeded rhythms.**
    For a floating third, `arpeg/envelfo.py:90–100` uses the decimal fraction
    while `arpeg-envelfo/src/lib.rs:154–160` can recover 1/3. The denominator
    determines the random draw bound (`arpeg/history.py:296–310`,
    `arpeg-core/src/chance.rs:115–130`). Decide whether parity includes float
    inputs and demonstrate the result with a shared non-dyadic trace.
    The loops at `test/test_envelfo.py:204` and
    `arpeg-envelfo/tests/composition.rs:371` also pass for no controls.
    Check both expected port names and values.

## Simplify costly or confusing code

- **Live banks.** `arpeg/history.py:273–316` and `arpeg-core/src/history.rs:326–356`
  publish the bank, then selection publishes it again. Both `bank` modules
  search the phrase for every sort key, making a single large take quadratic
  per step. Publish once and derive keys while traversing the source notes.
  Compare unchanged takes, overdub and undo with identical output.
- **File rendering.** `arpeg/held.py:102–140` and `arpeg-core/src/lib.rs:196–232`
  repeatedly scan all notes and rebuild banks at gate boundaries. Sweep
  ordered boundaries once and reuse empty-bank times. Index source IDs once
  for `arpeg-midi/src/file.rs:166–170` instead of searching per occurrence.
- **Profile parsing.** `arpeg-midi/src/lib.rs:84–1079` puts nearly a thousand
  lines in `parse_profile`. Extract selection parsing alongside the existing
  rhythm parser. Reuse the same rational parsing rules for groove and gate.
- **Control validation and names.** `arpeg/ports.py:24–38` repeats the density
  seed rule in `arpeg/timing_ports.py:22–37`. Delegate shared ports to the
  base class. In both bridges, `ExpressionObservation.controls` means only
  expression controls. Call it “expression controls” in examples alongside
  `step_controls` to make delivery order clear without an API rename.

## User documentation

- `README.md:705` promises dense-capture regression details absent from
  `doc/performance.md`. Link directly to the checks that remain. Condense
  the long port reference around lines 933–1113 to a setup example, timing
  rules and a link to the API reference.
- `crates/arpeg-wasm/README.md:166` says CI runs only on releases.
  `.github/workflows/test.yml:4–5,86` also allows manual runs. Distinguish
  testing a candidate from attaching published downloads.

## Native qualification checklist

On macOS, Linux and Windows, check startup and worker exit, Ctrl-C and Stop,
stalled sends and closes, disconnects of each endpoint, and note cleanup after
interrupted input. Record timing at clock boundaries, changed port indices,
diagnostics and residual notes at the destination. See
[host limits and hardware checks](../doc/performance.md#remaining-limitations-and-hardware-checks).

## Additional work beyond the prompt

None.
