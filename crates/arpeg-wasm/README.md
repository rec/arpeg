# arpeg in WebAssembly

This crate exports the existing `arpeg-midi` profile parser and device-independent
MIDI player to JavaScript. Selection, rhythm, probability, expression, capture,
and transport use the same Rust implementation as the native executable. Python
remains the reference implementation. There is no JavaScript arpeggiator.

## Build

Install Rust through rustup and put its tools on your shell's PATH (for a
POSIX shell, `. "$HOME/.cargo/env"`). The checked-in `rust-toolchain.toml`
selects Rust 1.87.0, matching CI, and installs the WebAssembly target. The
toolchain and binding tools are installed persistently and reused across
restarts; Cargo reuses compiled dependencies between builds.

From the repository root:

```sh
cargo install wasm-bindgen-cli --version 0.2.129 --locked
cargo build -p arpeg-wasm --no-default-features --target wasm32-unknown-unknown --release --locked
wasm-bindgen --target web --out-dir dist/web/wasm target/wasm32-unknown-unknown/release/arpeg_wasm.wasm
```

The binding generator must match the crate's pinned `wasm-bindgen` version.
`dist/web/wasm/` contains the WebAssembly module, JavaScript loader, and TypeScript
declarations. The native MIDI drivers are disabled for this build. For native
builds, the existing `device-host` feature remains enabled by default.

## JavaScript API

Serve the generated files with the webpage, then import the loader:

```javascript
import init, { MidiPlayer } from './wasm/arpeg_wasm.js';

await init();
const profile = await (await fetch('./profiles/up.toml')).text();
const player = new MidiPlayer(profile, 'internal', 120, 500_000n);

player.accept(0n, new Uint8Array([0x90, 60, 100]), 'both');
player.accept(0n, new Uint8Array([0x90, 64, 90]), 'both');
const messages = player.advance(0n);
// messages is an array of Uint8Array MIDI messages.
console.log(messages, player.beat, player.active);

const releases = player.stop(50_000n);
// Send releases before freeing the player.
player.free();
```

Constructor arguments are TOML profile text, clock mode (`internal` or `external`),
integer BPM, and external-clock timeout in microseconds. Input must contain one
complete MIDI message with its status byte, as supplied by Web MIDI, rather than
a partial serial stream. `accept` takes a source of `notes`, `clock`, or `both`,
matching the native player's input/clock routing.

All times are monotonic microseconds represented as JavaScript **BigInt**, so
integer timing survives the language boundary. The host chooses a time origin
and uses it consistently; for example, convert elapsed `performance.now()`
milliseconds with `BigInt(Math.round(elapsed * 1000))`.

`accept`, `advance`, `control`, `capture`, `clear`, `stop`, and `set_tempo` return an array of complete
MIDI messages to emit, in order. The `beat` property is an exact rational string;
`active` reports transport state. Invalid profiles or operations throw errors.
`clear` follows the native engine's bank restrictions. `stop` pauses and releases
owned output; `free` only disposes the object and does not send MIDI releases.

With a `bank = { kind = "phrase", publish = "step" }` profile, use
`capture(time, "record")` to begin a take, `"commit"` to replace the bank,
`"overdub"` to add it, or `"undo"` to remove the latest committed take.
Recording starts and ends immediately; committed bank edits publish at the
next grid step. Existing material plays during recording. `clear` also discards
the recording. Capturing while transport is paused is supported.
`capture_state` returns `[recording, publishedNoteCount, bankRevision]` for
captured banks and an empty array for held or latched banks.

Envelfo hosts use `control(time, "gate", "1/2")`,
`control(time, "density", "2/3")`, or `control(time, "transposition", "-12")`.
Transposition requires whole signed 64-bit semitones. Presets configure
`body.transposition = { semitones = 0, boundary = "drop" }`; boundary may also be
`fold` (minimal octave folding into MIDI 0–127) or `error` (stop playback on a
reported pitch error to release the last delivered note). Source identity and
recorded expression are retained. Sounding notes and pending repeats keep
their realized pitches. Values are exact rational strings. Fractional
density requires a preset seed; it replaces the preset probability. Queued
changes publish at the next step, preserve already realized gates and repeats,
survive pause, and are cancelled by Start or song-position relocation.

Selection offset uses `control(time, "selection_offset", "-1")` and preset
`body.selection_offset = { ranks = 0, boundary = "wrap" }`. It shifts each
selector result in ascending pitch/source-identity order while preserving the
selector's own progression, then applies transposition. The target supplies its
velocity and recorded expression. `rest` is the other boundary policy; it skips
out-of-bank targets while advancing selection. Whole signed 64-bit ranks publish
at the next step; sounding notes and pending repeats retain their target.

Call `take_events()` after each operation to collect
`{ events, notes, exhausted }`. Each decision event is
`{ at, channel, port, index, revision }`: `channel` is 1-based and `at` is
an exact beat string, `port` is `capture_ready`, `cycle`, `step`, `hit`, or `rest`, and the counters are
BigInt values. Each step emits `step` before its `hit` or `rest`; ties emit only
`step`, and repeats share one hit event. History and phrase banks emit
`capture_ready` before `step` when a changed, nonempty bank becomes eligible.
Commit alone does not notify; unchanged and empty banks do not notify. Several
captures published together emit one readiness event, even when density is zero.
It carries that step's time, index, and new bank revision.
`cycle` precedes `step` at the first cell of each Euclidean or custom rhythm
loop, including the first loop. Euclidean rotation changes hits rather than
boundaries; custom cell durations determine exact cycle times. Plain grids have
no explicit loop and emit no cycle. Rests, ties, empty banks, and density
rejection preserve cycle phase. Pause preserves it; Start and seeks relocate
the rhythm without replaying crossed boundaries. Events carry the boundary
step's time, index, and revision. Selector traversal is independent.
The 4096-event buffer reserves two slots per step, plus one for each readiness or cycle notification, and stops admitting
new steps when full while retaining release obligations; draining reports the
exhaustion and permits future steps. Skipped attacks and notifications are not replayed;
publication still updates the bank revision reported by subsequent steps.
Expression lanes declare their source through `body.expression.lanes`, for
example `{ breath = "envelfo", bend = "recorded", pressure = "current" }`.
Unspecified lanes inherit `body.expression.source`. Recorded lanes require a
history or phrase bank. `control(time, "breath", "1/2")`,
`control(time, "bend", "-1/4")`, and `control(time, "pressure", "1")` update
Envelfo-owned lanes immediately. Breath/pressure range from 0 to 1; bend ranges
from -1 to 1 with center 0, leaving the musical interval to the synth. Values
round to the nearest MIDI integer, ties upward. Samples are held through rests
and pauses, restored before the next note-on, and never added to the input
recording. An unknown lane has no invented initial value. Controls for lanes
owned by current or recorded expression throw before changing playback state.
The `notes` list reports actual output `note_start`/`note_end` with exact beat
`at`, 1-based `channel`, BigInt `occurrence`, string `source`, and numeric MIDI
`key`/`velocity`.
Held/latched sources use `input:ID`; captured sources use `CAPTURE:NOTE`.
Repeated pitches and attacks have distinct occurrences. Handoffs end the old
occurrence before starting another; zero gates start then end at the same beat.
Pause, clear, empty bank, and seeks retire owned notes once. An end means a
returned MIDI release, not the end of a synth's audible tail or confirmation of
physical delivery. Each undrained start reserves room for its end in this
4096-event list; exhaustion suppresses new attacks and gestures while releases
continue. `exhausted` covers either list. Draining permits future attacks without
replaying skipped ones. The webpage owns Envelfo sampling, event routing, and any
delayed feedback.

The [browser instrument](../../web/README.md) supplies controls, clock polling,
and a built-in Web Audio synth. This crate itself does not open MIDI ports or
produce audio. Returned messages are due at the supplied time; the API
does not provide a future-timestamped audio queue. Browser playback timing still
requires its own host implementation and measurement.

## Tests and release workflow

Install Node.js and the matching `wasm-bindgen-cli`, then run:

```sh
cargo test --workspace --no-default-features --target wasm32-unknown-unknown --tests --locked
node --test crates/arpeg-wasm/tests/browser.mjs
```

The Cargo runner configuration executes the existing core and portable MIDI
tests inside WebAssembly using Node.js. They reuse the same fixtures as native
tests, including seeded selections, expression, and transport. Browser binding
tests additionally check JavaScript MIDI byte arrays and input errors. Fixture
data is embedded, so the tests need no browser filesystem.
The Node test additionally loads the generated release module through its web
loader and calls the exported JavaScript API. Build `dist/web/wasm/` first.

Run **Release builds and tests** manually to test and package a candidate.
Only publishing a release or prerelease attaches downloads to it.
The workflow builds the native executable and tests Python and Rust on Mac,
Linux, and Windows, then separately tests and builds WebAssembly. The browser
module and generated bindings are retained as the `arpeg-webassembly` workflow
artifact. The playable static site is also retained as `arpeg-web-instrument`.
Publishing a release does not deploy a website.
