# Play a MIDI instrument

Connect your controller and synth. From the arpeg checkout, list the ports,
then replace `0` and `1` with the controller and synth indices.

```sh
uv sync --frozen --no-editable --extra midi
uv run --no-sync arpeg-python list-ports
uv run --no-sync arpeg-python play --profile conformance/up.toml --source 0 --destination 1
```

Hold a chord on channel 1. You should hear the notes rise at 120 BPM.
Type `tempo 90` and press Enter to slow down. Use `pause`, `continue`
or `quit` to control playback.

## Record a phrase

Run the same command with `conformance/phrase-wind.toml`. Type `record`,
play a phrase, then type `commit`. Playback starts on the next step.
To add notes, use `record` again and finish with `overdub`. Use `undo`
to remove the last take or `clear` to discard all takes.

## Recover from interruptions

If a port disconnects, silence lingering notes on the synth. Reconnect,
list the ports again and check their names before restarting. Port numbers
can change.

If dense playing causes bursts, check timing without the devices.

```sh
uv run --no-sync python tools/check_performance.py --controller-hz 1000
```

Compare `note_lateness_p99_us` with your step length. At 120 BPM a
sixteenth note lasts 125,000 µs. This check excludes MIDI and audio latency.
