# Performance and verification

## Player timing probes

These probes exercise the players without MIDI ports. Each two-second run
uses a latched note, 120 BPM, sixteenth-note steps, a 150% gate, and repeated
breath samples. Run them separately after builds finish:

```sh
uv run --frozen --no-editable python tools/check_performance.py --controller-hz 1000
uv run --frozen --no-editable python tools/check_performance.py --controller-hz 4000
uv run --frozen --no-editable python tools/check_performance.py --controller-hz 1000 --stall-ms 200
cargo run -p arpeg-midi --example check_performance --release --locked
```

The Rust command runs all three workloads. Probes check matching attacks and
releases, Stop cleanup, and event-buffer exhaustion. `batch_p99_us` excludes
the 1 ms poll sleep; note lateness includes wake-up jitter and processing.
Byte rate counts MIDI message bytes, without transport framing. These numbers
do not measure driver, cable, synth, or audible latency.

For committed phrase playback, run
`uv run --frozen --no-editable python tools/check_performance.py --phrase-notes 1024`.
After recording and publishing the take, the probe measures CPU time over
128 steps and peak Python allocations over the next 128. It uses simulated
time and no MIDI ports.

## Remaining limitations and hardware checks

Both hosts use middy/libremidi with subprocess isolation by default. Rust has a
five-second deadline per worker request; Python's `--no-isolated` mode can block
on a driver. A timeout or failed send leaves the instrument's state uncertain.

Hosts timestamp queue admission, poll every millisecond, and send due batches
immediately. They provide no future output timestamps, pacing, or controller
thinning. Stalls can cause late bursts. Input overflow, decoder diagnostics,
observed receive loss, and output-budget overload end playback and attempt
owned-note cleanup. Cleanup failures are reported; disconnected destinations
cannot receive releases.

Defaults are 4,096 queued packets, 1 MiB of payload, and 64 KiB per packet or
assembled SysEx. The optional output byte budget admits whole batches and
defaults to a 64-byte burst allowance. Cleanup bypasses that budget and uses
the notes accepted by the port. See the [standalone guide](../packaging/README-NATIVE.md)
for flags and recovery instructions. Neither budget measures driver queues or
proves instrument delivery.

Physical qualification remains open on macOS, Linux, and Windows:

- Measure loopback order and timing under dense notes, breath, and bend.
- Check the intended controller/synth's entry expression and release articulation.
- Exercise Stop, Clear, clock loss/reacquisition, worker stalls, and unplug/replug
  while notes sound; check residual notes and re-enumerated port names.
- Check clean native installations without a development environment. Pi UART
  operation needs separate qualification.

See the [native qualification checklist](../plan/issues.md#hardware-qualification-still-open).

## Browser checks

```sh
cargo test --workspace --no-default-features --target wasm32-unknown-unknown --tests --locked
node web/build.mjs
node --test crates/arpeg-wasm/tests/browser.mjs web/test/*.mjs
```

These execute Rust inside WebAssembly and check the generated JavaScript API,
lane channels, strum cleanup, and instrument scheduling. See the
[build setup](../crates/arpeg-wasm/README.md) and [browser guide](../web/README.md).

To repeat the Chrome focus and per-channel bend checks, build first, then install
the check's browser tooling:

```sh
npm install --prefix dist/browser-check-tools --cache dist/browser-check-tools/cache --no-package-lock --no-save playwright-core@1.65.1
```

With Chrome installed, serve the build and run the check in separate terminals:

```sh
python3 -m http.server 8001 --bind 127.0.0.1 --directory dist/web
node tools/check_browser.mjs
```

On Windows, use `py` in place of `python3` for the server command.

The check opens an isolated Chrome session and writes `dist/browser-bends.wav`,
a two-second 48 kHz offline Web Audio render. It checks channel-specific bends
and typing/pointer ownership on blur. It does not measure live audio latency
or scheduling jitter with an audio device.

## Release checks

The [release workflow](../.github/workflows/test.yml) tests and packages Linux
x64, Windows x64, Intel macOS, Apple Silicon macOS, and WebAssembly. Run it
manually against the intended tag before publishing; manual runs retain
artifacts without attaching release downloads. Mac builds target macOS 11.
The [passing candidate](https://github.com/rec/arpeg/actions/runs/46302814816)
at `8f74d6a` covered that matrix. Hosted checks do not qualify physical MIDI.
