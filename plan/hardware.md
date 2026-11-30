# Raspberry Pi MIDI appliance

Build a small box that boots into arpeg with one 3.5 mm TRS MIDI input and one
output. UART integration, electronics, Pi qualification, boot setup, and the
enclosure remain unfinished. This is a plan, not an electrical schematic.

## Decisions before buying parts

- Confirm the instruments and their TRS wiring. Proposed: Type A, clearly
  labelled on both sockets.
- Confirm the Pi. Proposed: Zero 2 W with a soldered GPIO header, microSD, and
  external regulated 5 V micro-USB power.
- Choose fixed internal tempo or immediate external-clock support, and one
  profile or physical/remote controls.
- Decide quantity and assembly route: an assembled interface board, local
  soldering help, or a commissioned PCB.

## Interface and UART host

Select a Pi-compatible MIDI board with a published schematic, isolated input,
3.3 V receiver output, and driven MIDI output. Have its wiring and power
reviewed before connecting GPIO. Check dimensions and socket clearance before
choosing an enclosure. If commissioning it, obtain editable schematics, PCB
files, a bill of materials, and assembly/test instructions.

Reuse `arpeg-core` and the existing MIDI framing and clock semantics. Raw GPIO
UART does not automatically appear as an ALSA MIDI port. The adapter must:

- Configure 31,250 baud, 8N1, raw bytes, and no flow control. Verify the selected
  UART and actual baud rate; disable its login console. Prefer PL011 and resolve
  its Bluetooth assignment on the selected Pi.
- Preserve running status, velocity-zero releases, and interleaved realtime
  bytes across partial reads; timestamp input with a monotonic clock.
- Schedule from engine deadlines, handle partial writes, and define routing
  for notes, controllers, channels, system messages, and external clock.
- Release owned output on orderly shutdown and test synth recovery after a
  power cut. No audio renderer is needed.

Measure scheduling and serial delivery separately. A three-byte MIDI message
takes 960 microseconds on the wire without running status; dense controllers
and simultaneous notes can exhaust the link.

## Bench, boot, and enclosure

1. Boot Raspberry Pi OS Lite and prove UART bytes in both directions with the
   intended controller and synth before connecting the live engine.
2. Verify shared fixtures, notes/releases, expression, latch, dense repeats,
   disconnects, and external-clock changes/loss on the real interface.
3. Add an unattended boot service, file-based profile/BPM, readiness indication,
   and useful startup errors. Playback must work without Wi-Fi.
4. Define updates and configuration persistence, then use a read-only root with
   a RAM overlay and keep a restorable SD image. Test repeated power cycles.
5. Fit the proven assembly into an enclosure with secured boards/sockets,
   accessible power and SD card, and electrical/thermal clearance. Measure
   boot-to-ready time and closed-box reliability under load.

Next: identify the instruments and select or commission the MIDI interface.
Design the final enclosure after the bench prototype works.
