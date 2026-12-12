# Remaining work

## Qualify playback and releases

- On macOS, Linux and Windows, test a clean install with separate controller,
  clock and synth ports. Check startup, exit, a second session, Stop, Clear,
  Ctrl-C during dense output, stalled sends and close. Confirm releases for
  accepted attacks and test the synth’s panic control.
- Unplug and reconnect each port during playback. Check clock loss and
  reacquisition. Record OS, driver, device names, port changes, shutdown
  time, diagnostics and lingering notes.
- Measure host scheduling and loopback delivery separately under dense notes,
  breath and bend. Listen for entry expression and release articulation.
  Measure browser input-to-audio latency and jitter with a real audio device.
  Record browser, platform, audio settings and load.
- Run the release matrix on the next candidate. Verify the Windows archive
  on Unix with `shasum -a 256 -c *.zip.sha256`. Once a compatible middy wheel
  ships, switch Python to it and repeat the clean-install checks.

## Raspberry Pi MIDI appliance

1. Confirm the instruments, TRS wiring, Pi model, power, clock source,
   controls and assembly route. Choose a board with one 3.5 mm MIDI input
   and output, isolated input, 3.3 V receiver output and driven MIDI output.
   Review its schematic and power before connecting GPIO.
2. On Raspberry Pi OS Lite, disable the serial console and verify the UART
   in both directions at 31,250 baud, 8N1, without flow control. Check
   Bluetooth assignment and test the actual controller and synth.
3. Connect the UART to arpeg-core. Timestamp input, preserve running status
   and interleaved realtime bytes, handle partial reads and writes, route
   clock and channel messages, and schedule output from engine deadlines.
4. Test expression, latch, repeats, disconnects, clock loss and shutdown
   releases. Measure serial delivery separately from scheduling.
5. Boot unattended without Wi-Fi. Load profile and tempo from disk, indicate
   readiness and startup errors, persist updates and keep a restorable image.
   Test a read-only root with RAM overlay and recovery after power cuts.
6. Enclose the tested assembly. Check socket clearance, cooling, boot time
   and reliability under load.

## Live sample playback

- Schedule selected regions on frame boundaries through enge’s prepared
  sampler. Define gate endings and seam fades. Test exact source-order
  playback, reordering and repetition with 48 kHz WAVs of at least one second.
- Map regions to keys for external samplers. Report missing mappings before
  playback.

## Captured phrases and timing

- Add fixed notes and drums, and map recorded phrases to a separately played
  chord. Define chord grouping for inversion and voicing. Preserve each
  note’s identity, entry controls, expression and release velocity.
- Add captured strums, multiple lanes and rhythms beyond the grid. Define
  bar and count boundaries, time-limited history and capture editing.
  Bound any silence-triggered recording by duration.
- Support live swing and groove changes and timing templates for custom
  patterns. Specify when changes take effect and test phase, queued repeats,
  strums, gates and ties.

## Expression and playback state

- Allocate channels for independent overlapping gestures, reserve release
  tails and handle channel exhaustion. Track sustain and repeated keys
  separately. Preserve paired controllers and parameter changes as groups.
- Define bounded operations for combining expression sources.
- Save and restore Rust player and enveLFO state together, including clock,
  random state, pending events, controllers and delivered notes. Reconcile
  restored state with the instrument before resuming.

## Additional work beyond the prompt

None.
