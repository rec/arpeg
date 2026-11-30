# Native MIDI qualification

Native delivery and recovery still need qualification on macOS, Linux, and Windows.

- Verify Rust worker startup, child exit, Ctrl-C, and ordinary Stop cleanup.
- Test send/close stalls and timeout diagnostics. Check the destination after
  an uncertain send; Python's `--no-isolated` mode still depends on the driver
  returning.
- Unplug and reconnect the controller, separate clock source, and synth while
  notes sound. Record backend diagnostics, changed port indices, and residual
  notes. Use the results to choose stable port selection or reconnection behavior.
- Check note delivery around clock boundaries and cleanup after damaged or
  interrupted input on each native backend.

Until recovery is qualified, re-enumerate ports, confirm their names, reconcile
residual notes at the synth, and restart explicitly after a disconnect.
Virtual-endpoint tests do not establish physical delivery or recovery.
See [host limitations and checks](../doc/performance.md#remaining-limitations-and-hardware-checks).
