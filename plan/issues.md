# Arpeg code audit

Reviewed 2026-11-29 against `afa052b`. This is a static review of the Python
reference, Rust core and MIDI hosts, WebAssembly adapters, browser examples,
and release workflow. The P1 and P2 updates record fixes and device-free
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
- **3. MIDI output ownership.** Both players roll back ownership, expression,
   and note lifecycle changes when a scheduled or direct operation fails.
   Scheduled output remains available for correction or cancellation. Direct
   calls retain transport and capture progress. Stop releases the last
   successfully returned notes. Device-free bend regressions cover a failure
   after assembling a due note handoff.
- **4. Rhythm catch-up.** Held and captured engines reject calls spanning more
   than 4,096 rhythm steps per lane. Held-engine Stop locates the new rhythm
   position directly. Offline rendering rejects horizons beyond one million
   rhythm steps. Device-free tests cover an oversized live advance followed by
   release, and an oversized silent file render.
- **5. Live history retention.** History automatically compacts the raw
   ledger in batches. It retains the playable window, incomplete and held
   notes, and controller entry events they still refer to. Evicted events
   no longer count against the one-million-event limit. A retained window
   that itself fills that limit still fails explicitly. Phrase recording
   keeps its full ledger and existing limits. Device-free tests cross the
   compaction threshold while a note is held and verify release data,
   controller provenance, and note identity after eviction.
- **6. Malformed Rust inputs.** The portable Rust player validates MIDI before
   accessing message bytes. The transport clock rejects missing or short Song
   Position data, and the file renderer rejects zero ticks per beat. These
   cases are covered by device-free tests.
- **7. Rust native driver stalls.** The Rust executable now runs discovery,
   sends, and closes through middy's subprocess transport. The worker uses
   the same executable, with a five-second deadline per request. A fake
   stalled worker verifies the discovery timeout without MIDI endpoints.

### Hardware verification still open

Verify Rust worker startup, child exit, Ctrl-C, and ordinary Stop cleanup on
the supported host platforms. Test send and close stalls, disconnect and reconnect, timeout
diagnostics, and whether the destination leaves notes sounding after an
uncertain send. The worker deadline bounds the parent's wait for a response.
After a failed send, the destination's state may still require manual
reconciliation. Python's explicit `--no-isolated` mode remains dependent on
the driver returning.
[Native host limitations](../doc/performance.md#remaining-limitations-and-hardware-checks).

## P2 · Incorrect behavior and missing operational coverage

### Fixes delivered

- **8. Note and clock ordering.** Both hosts timestamp when a callback admits
  a packet to the shared queue. Each poll takes a time and packet-count
  watermark under the same lock, then advances only through that time.
  Fake callbacks cover an earlier-started producer delayed past the watermark.
- **9. Damaged MIDI streams.** Both hosts use middy's bounded decoder per
  input. Decoder diagnostics terminate playback and trigger owned-note cleanup.
  EOF and Quit check for unfinished messages. Shared fixtures cover interrupted
  releases, interrupted SysEx, undefined status, stray data, and truncation.
- **10. Clear with mixed banks.** Both consoles use the player's Clear
  capability. A latched child can be cleared while the held lane continues.
- **11. Console input failures.** Blank lines are ignored. EOF and Quit are
  separate signals and follow earlier queued controls. Read and UTF-8 errors
  surface through playback failure and use normal cleanup.
- **12. Computed tuning with a denominator limit.** Rust uses the same checked
  uFor arithmetic contract as Python. Shared tuning cases cover a normal
  approximated ratio and a near-unison exact overflow.
- **13. Browser focus loss.** Window blur releases typing ownership while
  preserving pointer-owned notes and intentional latch state.
- **14. Browser channel bends.** Entry and live bends affect only their MIDI
  channel. The demo still supplies a single-channel profile and the synth uses
  a fixed two-semitone bend range.
- **15. Safe MIDI file replacement.** The render CLI writes and syncs a
  temporary sibling before replacing the destination. A simulated partial write
  verifies that the previous file survives and the temporary file is removed.
- **17. Pre-publication release verification.** The release matrix also runs
  by manual dispatch against the intended tag. It builds and archives native
  and WebAssembly downloads in Actions. Only release runs can attach downloads
  to a published release. The first manual GitHub candidate run is still pending.
  [Release workflow](../.github/workflows/test.yml).

### Still open and hardware verification

- **16. Native MIDI recovery.** Test unplug and reconnect with the intended
  controller, separate clock source, and synth while notes are sounding. Check
  which diagnostics each backend provides, whether indices change, and what
  state is left at the destination after a failed send. The documented interim
  procedure is an explicit restart after re-enumerating and confirming port names
  and reconciling any residual notes at the destination. Hardware results are
  needed to choose stable selection for restarts or controlled reconnection.
  The [native host integration test](../crates/arpeg-midi/tests/native_host.rs)
  uses virtual MIDI endpoints and remains outside device-free verification.
- **8 and 9. Native input qualification.** Check note delivery around clock
  boundaries and cleanup after damaged or interrupted input using the intended
  native backends. The device-free regressions cover queue interleavings and
  decoder behavior.
- **13 and 14. Browser qualification.** Check window focus changes and
  audible bend behavior in a browser. The device-free tests cover key ownership,
  latch, scheduling, and oscillator parameter updates.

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
