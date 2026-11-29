# Arpeg code audit

Reviewed 2026-11-29 against `afa052b`. This is a static review of the Python
reference, Rust core and MIDI hosts, WebAssembly adapters, browser examples,
and release workflow. The P1, P2, and P3 updates record fixes and device-free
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
  preserving pointer-owned notes and intentional latch state. Chrome
  159.0.8154.34 dispatched a trusted window blur while the page stayed visible
  when focus moved into an iframe. The captured pointer retained its note,
  typing owners were released, and a latched chord sounded again afterward.
- **14. Browser channel bends.** Entry and live bends affect only their MIDI
  channel. The demo still supplies a single-channel profile and the synth uses
  a fixed two-semitone bend range. Chrome rendered a two-second, 48 kHz WAV
  with two voices. The frequency pairs were 493.88/783.99 Hz at entry,
  392.00/783.99 Hz after bending channel 1, and 392.00/987.77 Hz after bending
  channel 2. Playback verification used an offline Web Audio render.
  [Browser check](../tools/check_browser.mjs).
- **15. Safe MIDI file replacement.** The render CLI writes and syncs a
  temporary sibling before replacing the destination. A simulated partial write
  verifies that the previous file survives and the temporary file is removed.
- **17. Pre-publication release verification.** The release matrix also runs
  by manual dispatch against the intended tag. It builds and archives native
  and WebAssembly downloads in Actions. Only release runs can attach downloads
  to a published release. The Mac jobs set `MACOSX_DEPLOYMENT_TARGET=11.0`
  before installing Python dependencies or building the standalone player.
  [Release workflow](../.github/workflows/test.yml).

### Hosted release-candidate results

The manual run at `8f74d6a` passed Windows x64, Intel macOS, Apple Silicon
macOS, Linux x64, and WebAssembly. Both dependency lockfiles use middy
`145a480`, which fixes MSVC 19.52 compilation of the vendored libremidi
error callbacks while preserving their exception specifications. The Windows
job built middy from source, passed the Python and Rust suites, and validated
the standalone executable. The uploaded Windows ZIP contains `arpeg.exe`
and matches its SHA-256 sidecar. Actions retained all six artifacts, and the
publish job was skipped.
[Middy fix](https://github.com/rec/middy/commit/145a4808b4829782f260ed5afced53793f6a030f) ·
[Passing candidate run](https://github.com/rec/arpeg/actions/runs/46302814816).

The first candidate at `9032419` failed on middy's source build for Windows
and Intel macOS. MSVC reported C2065 and C2057 in `system_error2.hpp`.
Intel macOS targeted 10.12, below middy's minimum. The rerun at `fa8ece7`
resolved the Intel macOS deployment target and verified `minos 11.0` and
the SHA-256 checksums of both Mac packages. Windows still reproduced the
compiler errors in that run.
[First candidate](https://github.com/rec/arpeg/actions/runs/46300299416) ·
[macOS 11 candidate](https://github.com/rec/arpeg/actions/runs/46301288600).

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

### Repeat the browser check

Build the browser instrument with `node web/build.mjs`. From the repository
root, run the following from separate terminals with Chrome installed:

```sh
npm install --prefix dist/browser-check-tools --cache dist/browser-check-tools/cache --no-package-lock --no-save playwright-core@1.65.1
python3 -m http.server 8001 --bind 127.0.0.1 --directory dist/web
node tools/check_browser.mjs
```

Run the install before starting the check. The check opens and closes an
isolated Chrome session. It writes the disposable recording to
`dist/browser-bends.wav`.

## P3 · Complexity, ownership, and naming

### Fixes delivered

- **18. Gesture drain.** Python removes events from the end of a reverse-ordered
  list, and Rust uses a FIFO deque. Both remove each event in constant time
  without changing tie order. Python snapshots still save pending events in
  emission order. The dense recorded-breath regressions cover delivery and
  Stop cleanup. Python also resumes the same dense gesture from a snapshot.
- **19. Text payload lifetime.** The browser discards held-mode payloads after
  decoding release output. Latch keeps the current chord through physical
  releases, then discards it after decoding output due before replacement.
  The display appends new text without reading or rewriting prior output.
- **20. MIDI file and console boundaries.** Rust SMF rendering lives in its
  own module, with the existing public API. Rust console dispatch can run
  without device setup. It distinguishes invalid commands from playback
  failures by where the error occurred, with a regression for tempo rejection
  and rhythm catch-up failure.
- **21. Transport and capture terminology.** The player, engine, browser, and
  enveLFO documentation now say what Stop retains and specify the host time,
  capture time, and playback beat units. Internal capture variables carry
  their units in context, and existing caller signatures retain their behavior.

## Additional work beyond the prompt

None.
