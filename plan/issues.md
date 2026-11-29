# Arpeg code audit

Reviewed 2026-11-29 against `afa052b`. This is a static review of the Python
reference, Rust core and MIDI hosts, WebAssembly adapters, browser examples,
and release workflow. The P1 update records the fixes and their device-free
regressions. Findings that depend on native MIDI behavior still need hardware
qualification.

## P1 · Crashes, stuck output, and loss of progress

### Fixes delivered

- **1. External clock history.** Both clocks retain the first million
   observations and continue processing transport after the diagnostic cap.
   Tests fill the ledger and verify phase advancement and Stop past the cap.
- **2. Release failures.** Both delivery ledgers attempt releases for other
   owned keys after a send fails and report the affected channel and key.
   Native hosts still attempt ledger cleanup when player Stop fails. A fake
   Python host verifies that cleanup preserves the original playback failure.
- **3. Scheduled MIDI realization.** Both players roll back ownership,
   expression, and lifecycle changes when batch assembly fails, keeping the
   pending batch available for correction or cancellation. The bend regression
   verifies that Stop returns the previously delivered note's release.
- **4. Rhythm catch-up.** Held and captured engines reject calls spanning more
   than 4,096 rhythm steps per lane. Held-engine Stop locates the new rhythm
   position directly. Offline rendering rejects horizons beyond one million
   rhythm steps. Device-free tests cover an oversized live advance followed by
   release, and an oversized silent file render.
- **6. Malformed Rust inputs.** The portable Rust player validates MIDI before
   accessing message bytes. The transport clock rejects missing or short Song
   Position data, and the file renderer rejects zero ticks per beat. These
   cases are covered by device-free tests.

### 3. Keep direct MIDI operations consistent when a later conversion fails

Scheduled realization now rolls back failed batches. Direct operations still
need a common failure contract. For example, accepting a live bend can render
due transitions before validating the bend against the sounding pitch. If the
bend fails, the earlier transitions can be lost to the caller. Extend the
ownership guarantee to whole public calls without rolling back the transport
or replaying consumed input implicitly.
[Python accept](../arpeg/midi.py#L484) and
[Rust accept](../crates/arpeg-midi/src/player.rs#L169).

### 5. History gets more expensive even when its playable window stays small

History snapshots still walk the entire capture on every rhythm step. The
first pass removed nested linear scans for reported note IDs. Rust still
clones the entire raw event ledger, and both banks rebuild the candidate list
before trimming it to the history size.
`clear` advances the history floor but retains the ledger and event counter.
History mode therefore slows with session age and eventually requires a
restart at the one-million-event cap. Measure step cost with a fixed selectable
window and a growing ledger. A bounded design needs a decision about how long
to retain the raw ledger separately from the live window, and which controller
and source state must survive eviction or reset.
[Python snapshot](../arpeg/capture.py#L144),
[Rust snapshot](../crates/arpeg-core/src/capture.rs#L235),
[History clear](../arpeg/bank.py#L129), and
[Capture limit](../arpeg/history.py#L71).

### 7. A blocked native MIDI call can prevent Stop and cleanup

The Rust host performs native sends and closes on the playback thread.
Ctrl-C only sets a flag, which that thread observes after the current call
returns. Python's in-process mode has the same exposure. This limitation is
already documented. Qualification should establish how an operator recovers
when an output send or close stalls and whether that mode can meet the
intended deployment's shutdown requirements. There is no source-proven
application lock cycle here. The risk is a call into the driver that does not
return. [Rust signal handler](../crates/arpeg-midi/src/live.rs#L155),
[Rust send and close](../crates/arpeg-midi/src/live.rs#L315), and
[Native host limits](../doc/performance.md#remaining-limitations-and-hardware-checks).

## P2 · Incorrect behavior and missing operational coverage

### 8. Separate note and clock streams have an ordering race

Each callback timestamps before it acquires the shared queue lock. A newer
clock packet can enqueue first if the earlier note callback is preempted.
Even with one callback stream, a packet can arrive after the loop sees an
empty queue but before it advances playback. The next pass silently clamps
that packet's timestamp to the player's later time. This can move a note to
the far side of an already emitted step. Define a delivery watermark or an
explicit late-input policy, then test both interleavings with fake callbacks.
[Python timestamp and enqueue](../arpeg/midi.py#L122),
[Python clock clamp](../arpeg/midi.py#L1014),
[Rust callbacks](../crates/arpeg-midi/src/live.rs#L108), and
[Rust clock clamp](../crates/arpeg-midi/src/player.rs#L866).

### 9. Rust and Python recover differently from damaged MIDI byte streams

The Rust framer discards an incomplete short message on a new status, ignores
data without running status, and continues collecting SysEx through unexpected
non-realtime status bytes. Rust also has no end-of-stream check for unfinished
messages. Python terminates playback on decoder diagnostics and checks for
truncation on orderly exit. In Rust, a dropped or swallowed release can leave
a held source active. Give both hosts one documented error policy and shared
vectors for interrupted releases, interrupted SysEx, and truncated input.
[Rust framer](../crates/arpeg-midi/src/live.rs#L361) and
[Python decoder checks](../arpeg/midi.py#L221).

### 10. Both native consoles reject Clear for a mixed held/latched profile

The console checks only the primary lane's bank. A held primary lane with a
latched child therefore cannot be cleared from either native CLI, even though
the player can clear the latched child and preserve the held lane. There is
already a regression for the intended behavior at the Rust player boundary.
Use the player capability when handling the command and verify console
dispatch for that profile.
[Python console](../arpeg/midi.py#L243),
[Rust console](../crates/arpeg-midi/src/live.rs#L260), and
[Mixed-lane regression](../crates/arpeg-midi/tests/strums_lanes.rs#L266).

### 11. A blank console line is Quit, and input errors are inconsistently reported

Pressing Enter on a blank line terminates either host. Rust converts a stdin
read error to zero bytes and handles malformed UTF-8 as a clean stop. Python
lets a read or decode exception escape the daemon reader, leaving playback
running without console controls. Distinguish blank input, EOF, explicit Quit,
and a failed reader. Keep playback failure and note cleanup observable.
[Python reader](../arpeg/midi.py#L1033) and
[Rust reader](../crates/arpeg-midi/src/live.rs#L170).

### 12. Computed tuning still differs after the common uFor parsing upgrade

With a denominator limit, Python raises on overflow in uFor's exact arithmetic.
Rust reconstructs a floating-point ratio from semitones and approximates it
locally. For example, with one note per octave and a period written as
`1.000000000000000001`, moving two degrees above the root overflows the exact
square in Python. Rust rounds the period to 1.0 and can play the root pitch.
Decide whether playback should follow the uFor arithmetic contract or a shared
playback-specific approximation, then cover both near-unison and ordinary
ratios in one conformance fixture.
[Python tuning](../arpeg/tuning.py#L70) and
[Rust tuning](../crates/arpeg-core/src/tuning.rs#L14).

### 13. The browser can miss typing-key releases on window focus loss

The instrument listens for typing Key Up on its own document and stops on
visibility change or page hide. A window can lose focus while the document
remains visible. Releasing a typing key then can leave its owner active when
the user returns. Release typing owners on blur and test that intentional latch
and pointer ownership behave as specified.
[Keyboard events](../web/app.mjs#L181) and
[Page lifecycle](../web/app.mjs#L242).

### 14. The browser synthesizer applies each channel's bend to every voice

`Synth` has a single bend value and updates every active voice regardless
of the status byte's channel. This is masked by the instrument UI's
single-channel profile. Exposing existing multi-lane or tuned profiles in the
browser would let one lane retune the other lanes. Make the supported boundary
explicit before exposing those profiles. If the synth is meant to consume
multi-channel player output, verify entry and live bends independently per
channel. [Dispatch](../web/performance.mjs#L16) and
[Synth bend](../web/synth.mjs#L71).

### 15. MIDI file output can replace a good file with a partial result

The CLI completes rendering in memory, then writes directly to the destination,
truncating any existing file before the write succeeds. Disk-full or write
failure can leave partial output, including when the requested output path is
the input file. Define replacement semantics and test a failed write with an
existing destination. [Render CLI](../crates/arpeg-midi/src/main.rs#L25).

### 16. Native MIDI has diagnostics for some loss cases but no qualified recovery

Port selection is by enumeration index on each invocation. A device reconnect
or order change can make a previously recorded index identify a different device.
The Rust steady-state loop checks drops and callback panic, and Python also checks
for a closed input. The arpeg hosts provide no qualified reconnect and ownership
reconciliation path. Decide whether to support explicit restart with stable
selection or controlled reconnection. Investigate the behavior with the intended
controller and synth before claiming either policy.
[Rust device selection](../crates/arpeg-midi/src/live.rs#L88),
[Rust loss checks](../crates/arpeg-midi/src/live.rs#L210),
[Python loss checks](../arpeg/midi.py#L195), and
[Hardware checks](../doc/performance.md#remaining-limitations-and-hardware-checks).

### 17. Release verification can first fail after the release is public

The platform and WebAssembly workflow runs on release publication. A packaging
or platform failure can leave a published release without downloads. A focused
pre-publication candidate check would catch that class of failure while
preserving the choice to avoid running the full matrix on every commit.
[Workflow trigger](../.github/workflows/test.yml#L1) and
[Attachment gate](../.github/workflows/test.yml#L80).

## P3 · Complexity, ownership, and naming

### 18. Live capture does avoidable work after a gesture is prepared

Both history players consume scheduled gesture events by removing the first
element of a list or vector. Draining a long fitted controller gesture shifts
the remaining events on every pop. This compounds the snapshot costs in item 5.
Measure cost against the existing dense breath test and retain exact tie-breaking
order when choosing a queue representation.
[Python gesture drain](../arpeg/history.py#L235) and
[Rust gesture drain](../crates/arpeg-core/src/history.rs#L281).

### 19. The text demo retains released payloads and repeatedly rewrites its output

The token map retains strings for every key press until Stop, even for released
notes in held mode. Clearing the visible output does not clear that map.
`textContent +=` also rereads and replaces the whole visible string each poll
with output. Define when the engine can no longer emit a released handle,
accounting for latch mode, and bound or incrementally append the visible output.
[Token map](../web/text_keyboard.mjs#L3) and
[Text output](../web/text.mjs#L9).

### 20. Too many unrelated policies share the same files and control paths

`arpeg/midi.py` owns console parsing, device connections, host queues, transport,
capture, expression conversion, scheduling and player ownership. Rust's
`arpeg-midi/src/lib.rs` combines the large profile decoder and SMF renderer.
Both hosts duplicate a text command grammar, while string errors in Rust double
as signals for deciding whether a command error is fatal. The existing bugs in
items 9–11 give concrete boundaries for future changes. Preserve the Python/Rust
conformance model and start with command validation independent of device setup,
or with profile validation independent of file rendering.
[Python host and player](../arpeg/midi.py#L58),
[Rust profile parser](../crates/arpeg-midi/src/lib.rs#L88),
[Rust file renderer](../crates/arpeg-midi/src/lib.rs#L1312), and
[Rust error classification](../crates/arpeg-midi/src/live.rs#L246).

### 21. Stop, Pause, and time-unit names obscure what survives an operation

`MidiPlayer.stop` halts transport and calls the pause path, preserving the
input bank for continuation. Engine-level `stop` and browser Stop have different
reset behavior. The captured path also uses `at` for a beat coordinate while
`tick` can refer to capture-ledger time derived from host microseconds. Clarify
these contracts at the call sites that compose the APIs, especially for callers
resuming playback or supplying enveLFO observations.
[Player stop and capture](../arpeg/midi.py#L672),
[Held-engine stop](../crates/arpeg-core/src/engine.rs#L392),
[Captured-engine processing](../arpeg/history.py#L184), and
[Browser stop](../web/app.mjs#L56).

## Additional work beyond the prompt

None.
