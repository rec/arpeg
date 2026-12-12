//! Portable MIDI host using the device-independent transport player.

use crate::input::{Inbox, InputFailure, InputLimits};
use crate::output::MidiDelivery;
use crate::{
    Profile,
    player::{CommandError, InputSource, MidiPlayer},
};
use arpeg_core::{clock::ClockMode, ports::InputPort};
use middy::codecs::{self, DecodeItem, Decoder};
use middy::transport::{
    Input, InputOptions, Output, OutputConnection, OutputOptions, Packet, TimestampMode,
    subprocess::SubprocessOptions,
};
use std::{
    io::{BufRead, Read},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub struct PlayOptions {
    pub stopped: Arc<AtomicBool>,
    pub mode: ClockMode,
    pub clock_source: Option<usize>,
    pub timeout_us: i64,
    pub input: InputLimits,
    pub output_bytes_per_second: Option<u64>,
    pub output_burst_bytes: usize,
}

pub fn list_ports(worker: SubprocessOptions) -> Result<(), String> {
    let input = Input::new_subprocess(InputOptions::default(), worker.clone())
        .map_err(|e| format!("MIDI input: {e}"))?;
    let output = Output::new_subprocess(OutputOptions::default(), worker)
        .map_err(|e| format!("MIDI output: {e}"))?;
    println!("Sources:");
    for (index, port) in input
        .ports()
        .map_err(|e| format!("MIDI sources: {e}"))?
        .iter()
        .enumerate()
    {
        println!("  {index}: {}", port.name());
    }
    println!("Destinations:");
    for (index, port) in output
        .ports()
        .map_err(|e| format!("MIDI destinations: {e}"))?
        .iter()
        .enumerate()
    {
        println!("  {index}: {}", port.name());
    }
    Ok(())
}

/// Run one session. Set `options.stopped` to request shutdown between writes.
/// After connection, `start_console` may start a command producer and must
/// return promptly. The caller owns its lifetime and any signal handlers.
pub fn play(
    profile: Profile,
    source_index: usize,
    destination_index: usize,
    bpm: u32,
    options: PlayOptions,
    worker: SubprocessOptions,
    start_console: impl FnOnce(Arc<Inbox<Option<String>>>, Arc<InputFailure>),
) -> Result<(), String> {
    let PlayOptions {
        stopped,
        mode,
        clock_source,
        timeout_us,
        input: limits,
        output_bytes_per_second,
        output_burst_bytes,
    } = options;
    let mut delivery = MidiDelivery::new(
        output_bytes_per_second,
        output_burst_bytes,
        Arc::clone(&stopped),
    )
    .map_err(str::to_owned)?;
    if limits.packets == 0 || limits.bytes == 0 || limits.max_message_bytes == 0 {
        return Err("input limits must be positive".into());
    }
    if clock_source.is_some() && mode != ClockMode::External {
        return Err("clock source requires external clock".into());
    }
    let mut player = MidiPlayer::new(profile, mode, bpm, timeout_us).map_err(str::to_owned)?;
    let input_options = InputOptions {
        timestamps: TimestampMode::Off,
        receive_byte_limit: limits.bytes,
        ..InputOptions::default()
    };
    let input = Input::new_subprocess(input_options, worker.clone())
        .map_err(|e| format!("MIDI input: {e}"))?;
    let output = Output::new_subprocess(OutputOptions::default(), worker.clone())
        .map_err(|e| format!("MIDI output: {e}"))?;
    let sources = input.ports().map_err(|e| format!("MIDI sources: {e}"))?;
    let source = sources
        .get(source_index)
        .ok_or("MIDI source index is unavailable")?;
    if clock_source.is_some_and(|i| i >= sources.len()) {
        return Err("MIDI clock source index is unavailable".into());
    }
    let destinations = output
        .ports()
        .map_err(|e| format!("MIDI destinations: {e}"))?;
    let destination = destinations
        .get(destination_index)
        .ok_or("MIDI destination index is unavailable")?;
    let separate = clock_source.is_some_and(|i| i != source_index);
    let failure = Arc::new(InputFailure::default());
    let receiver = Arc::new(Inbox::new(limits, "MIDI input", Arc::clone(&failure)));
    let sender = Arc::clone(&receiver);
    let clock_sender = Arc::clone(&receiver);
    let input_connection = input
        .connect(source, move |packet| {
            let Packet::Bytes(data) = packet.packet else {
                return;
            };
            let source = if separate {
                InputSource::Notes
            } else {
                InputSource::Both
            };
            sender.put(data.len(), (data, source));
        })
        .map_err(|e| format!("connect MIDI source: {e}"))?;
    let clock_connection = if separate {
        let input = Input::new_subprocess(input_options, worker)
            .map_err(|e| format!("MIDI clock input: {e}"))?;
        let ports = input
            .ports()
            .map_err(|e| format!("MIDI clock sources: {e}"))?;
        let index = clock_source.expect("separate clock input");
        let port = ports
            .get(index)
            .ok_or("MIDI clock source index is unavailable")?;
        let selected = &sources[index];
        if port.name() != selected.name()
            || port.backend_id() != selected.backend_id()
            || port.backend() != selected.backend()
        {
            return Err("MIDI clock source changed during discovery; select ports again".into());
        }
        Some(
            input
                .connect(port, move |packet| {
                    let Packet::Bytes(data) = packet.packet else {
                        return;
                    };
                    clock_sender.put(data.len(), (data, InputSource::Clock));
                })
                .map_err(|e| format!("connect MIDI clock: {e}"))?,
        )
    } else {
        None
    };
    let mut output = output
        .connect(destination)
        .map_err(|e| format!("connect MIDI destination: {e}"))?;
    let commands = Arc::new(Inbox::new(
        CONSOLE_LIMITS,
        "Console input",
        Arc::clone(&failure),
    ));
    start_console(Arc::clone(&commands), Arc::clone(&failure));
    println!("Playing with {mode:?} clock. {COMMAND_HELP}");
    let origin = Instant::now();
    let elapsed = |now: Instant| {
        i64::try_from(now.saturating_duration_since(origin).as_micros()).unwrap_or(i64::MAX)
    };
    let mut notes = Decoder::new(limits.max_message_bytes.saturating_sub(2).max(1))
        .expect("positive SysEx limit");
    let mut clocks = Decoder::new(notes.sysex_limit()).expect("positive SysEx limit");
    let mut result = (|| -> Result<(), String> {
        while !stopped.load(Ordering::SeqCst) {
            for connection in std::iter::once(&input_connection).chain(clock_connection.as_ref()) {
                if let Some(error) = connection.worker_failure() {
                    return Err(format!("MIDI input worker: {error}"));
                }
                if connection.dropped_packets() != 0 || connection.callback_panicked() {
                    return Err("MIDI transport input lost; play session ended".into());
                }
            }
            if let Some(error) = output.worker_failure() {
                return Err(format!("MIDI output worker: {error}"));
            }
            let (through, count, pending) = receiver.watermark(&commands)?;
            for _ in 0..count {
                if stopped.load(Ordering::Acquire) {
                    return failure.check();
                }
                let Some((arrival, (data, source))) = receiver.pop()? else {
                    break;
                };
                let parser = if matches!(source, InputSource::Clock) {
                    &mut clocks
                } else {
                    &mut notes
                };
                for item in parser.feed(&data) {
                    if stopped.load(Ordering::Acquire) {
                        return failure.check();
                    }
                    let data = decode_item(item, limits.max_message_bytes)?;
                    send(
                        &mut output,
                        &mut delivery,
                        origin,
                        player
                            .accept(elapsed(arrival), &data, source)
                            .map_err(str::to_owned)?,
                    )?;
                }
            }
            for _ in 0..pending {
                if stopped.load(Ordering::Acquire) {
                    return failure.check();
                }
                let Some((_, command)) = commands.pop()? else {
                    break;
                };
                let Some(command) = command.filter(|c| c != "quit") else {
                    for item in notes.finish().into_iter().chain(clocks.finish()) {
                        decode_item(item, limits.max_message_bytes)?;
                    }
                    return failure.check();
                };
                let at = elapsed(through);
                match apply_command(&mut player, at, &command) {
                    Ok(messages) => send(&mut output, &mut delivery, origin, messages)?,
                    Err(CommandError::Rejected(error)) => eprintln!("{error}"),
                    Err(CommandError::Playback(error)) => return Err(error.into()),
                }
            }
            failure.check()?;
            if stopped.load(Ordering::Acquire) {
                break;
            }
            send(
                &mut output,
                &mut delivery,
                origin,
                player.advance(elapsed(through)).map_err(str::to_owned)?,
            )?;
            if player.take_events().exhausted {
                eprintln!("Arpeggiator event buffers exhausted; skipped attacks or steps");
            }
            thread::sleep(Duration::from_millis(1));
        }
        failure.check()
    })();
    let mut messages = Vec::new();
    let player_stop = player
        .stop(elapsed(Instant::now()))
        .map(|releases| messages = releases)
        .map_err(|error| format!("stop MIDI player: {error}"));
    let cleanup = delivery.cleanup(&messages, |data| {
        output
            .send(&Packet::Bytes(data.to_vec()))
            .map_err(|e| format!("MIDI send: {e}"))
    });
    // Evaluate every close, even when musical cleanup or another close fails.
    let input_close = input_connection
        .close()
        .map(|_| ())
        .map_err(|e| format!("close MIDI source: {e}"));
    let clock_close = clock_connection.map_or(Ok(()), |connection| {
        connection
            .close()
            .map(|_| ())
            .map_err(|e| format!("close MIDI clock: {e}"))
    });
    let output_close = output
        .close()
        .map(|_| ())
        .map_err(|e| format!("close MIDI destination: {e}"));
    for operation in [player_stop, cleanup, input_close, clock_close, output_close] {
        if let Err(error) = operation {
            eprintln!("MIDI cleanup failed: {error}");
            result = result.and(Err(error));
        }
    }
    result
}

fn send(
    port: &mut OutputConnection,
    delivery: &mut MidiDelivery,
    origin: Instant,
    messages: Vec<Vec<u8>>,
) -> Result<(), String> {
    delivery.send(&messages, origin.elapsed().as_nanos(), |data| {
        port.send(&Packet::Bytes(data.to_vec()))
            .map_err(|e| format!("MIDI send: {e}"))
    })
}

fn decode_item(item: DecodeItem, max_message_bytes: usize) -> Result<Vec<u8>, String> {
    let data = match item {
        DecodeItem::Message(message) => codecs::encode(&message).map_err(|e| e.to_string())?,
        DecodeItem::Diagnostic(diagnostic) => {
            return Err(format!(
                "MIDI decode {:?} at byte {}; play session ended",
                diagnostic.kind, diagnostic.offset
            ));
        }
    };
    if data.len() > max_message_bytes {
        return Err("MIDI message overflow; play session ended".into());
    }
    Ok(data)
}

pub fn read_commands(
    mut reader: impl BufRead,
    commands: &Inbox<Option<String>>,
    failure: &InputFailure,
) {
    loop {
        let mut line = Vec::new();
        let size = match (&mut reader)
            .take(CONSOLE_LIMITS.max_message_bytes as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(size) => size,
            Err(error) => {
                failure.fail(format!("Console input failed: {error}; play session ended"));
                return;
            }
        };
        if size > CONSOLE_LIMITS.max_message_bytes {
            failure.fail("Console input overflow; play session ended".into());
            return;
        }
        if size == 0 {
            commands.put(0, None);
            return;
        }
        let Ok(line) = String::from_utf8(line) else {
            failure.fail("Console input failed: invalid UTF-8; play session ended".into());
            return;
        };
        let command = line.trim();
        if command.is_empty() {
            continue;
        }
        commands.put(size, Some(command.to_owned()));
        if command == "quit" || failure.check().is_err() {
            return;
        }
    }
}

fn apply_command(
    player: &mut MidiPlayer,
    at_us: i64,
    command: &str,
) -> Result<Vec<Vec<u8>>, CommandError> {
    let status = match command {
        "start" => 0xfa,
        "pause" => 0xfc,
        "continue" => 0xfb,
        "record" | "commit" | "overdub" | "undo" => {
            let messages = player.capture_command(at_us, command)?;
            if let Some((recording, notes, revision)) = player.capture_state() {
                println!(
                    "{command}: recording={recording}, notes={notes}, revision={revision}. Committed edits publish at the next step."
                );
            }
            return Ok(messages);
        }
        "clear" if player.can_clear() => {
            return player.clear(at_us).map_err(CommandError::Playback);
        }
        "clear" => {
            return Err(CommandError::Rejected(
                "clear requires a latched, history or phrase bank",
            ));
        }
        _ => {
            let mut words = command.split_whitespace();
            let (Some(name), Some(value), None) = (words.next(), words.next(), words.next()) else {
                return Err(CommandError::Rejected(COMMAND_HELP));
            };
            if name == "tempo" {
                let bpm = value
                    .parse()
                    .map_err(|_| CommandError::Rejected(COMMAND_HELP))?;
                return player.tempo_command(at_us, bpm);
            }
            let port = match name {
                "gate" => InputPort::Gate,
                "density" => InputPort::Density,
                "transposition" => InputPort::Transposition,
                "selection_offset" => InputPort::SelectionOffset,
                "breath" => InputPort::Breath,
                "bend" => InputPort::Bend,
                "pressure" => InputPort::Pressure,
                _ => return Err(CommandError::Rejected(COMMAND_HELP)),
            };
            let value = arpeg_core::parse_ratio(value).map_err(|_| CommandError::Rejected(
                "controls require an exact rational value; transposition and selection_offset require whole numbers",
            ))?;
            return player.control_command(at_us, port, value);
        }
    };
    player
        .accept(at_us, &[status], InputSource::Both)
        .map_err(CommandError::Playback)
}

const COMMAND_HELP: &str = "enter start, pause, continue, tempo BPM, gate FRACTION, density FRACTION, transposition SEMITONES, selection_offset RANKS, breath FRACTION, bend FRACTION, pressure FRACTION, record, commit, overdub, undo, clear, or quit.";

const CONSOLE_LIMITS: InputLimits = InputLimits {
    packets: 32,
    bytes: 32768,
    max_message_bytes: 1024,
};

#[cfg(test)]
mod tests {
    use super::{
        CONSOLE_LIMITS, ClockMode, CommandError, Inbox, InputFailure, InputSource, MidiPlayer,
        apply_command, decode_item, read_commands,
    };
    use middy::codecs::Decoder;
    use std::sync::Arc;

    fn feed(decoder: &mut Decoder, bytes: &[u8], limit: usize) -> Result<Vec<Vec<u8>>, String> {
        decoder
            .feed(bytes)
            .into_iter()
            .map(|item| decode_item(item, limit))
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn subprocess_midi_discovery_times_out_when_the_worker_stalls() {
        use super::{SubprocessOptions, list_ports};
        use std::time::{Duration, Instant};

        let started = Instant::now();
        let error = list_ports(SubprocessOptions {
            program: "/bin/sleep".into(),
            args: vec!["10".into()],
            timeout: Duration::from_millis(100),
        })
        .unwrap_err();
        assert!(error.contains("exceeded"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn decodes_running_status_and_realtime_across_packets() {
        let mut parser = Decoder::new(2).unwrap();
        assert!(feed(&mut parser, &[0x90, 60], 4).unwrap().is_empty());
        assert_eq!(
            feed(&mut parser, &[100, 64, 90, 60, 0, 0xf0, 1], 4).unwrap(),
            [vec![0x90, 60, 100], vec![0x90, 64, 90], vec![0x90, 60, 0]]
        );
        assert_eq!(
            feed(&mut parser, &[0xf8, 2, 0xf7], 4).unwrap(),
            [vec![0xf8], vec![0xf0, 1, 2, 0xf7]]
        );
        assert!(
            feed(&mut parser, &[0xf0, 1, 2, 3], 4)
                .unwrap_err()
                .contains("SysExTooLarge")
        );
    }

    #[test]
    fn fragmented_short_messages_also_obey_message_limit() {
        let mut parser = Decoder::new(1).unwrap();
        assert!(feed(&mut parser, &[0x90, 60], 2).unwrap().is_empty());
        assert!(
            feed(&mut parser, &[100], 2)
                .unwrap_err()
                .contains("message overflow")
        );
    }

    #[test]
    fn damaged_streams_report_the_shared_diagnostics() {
        for line in include_str!("../../../conformance/damaged-midi-stream.tsv").lines() {
            let mut fields = line.split('\t');
            let boundary = fields.next().unwrap();
            let bytes: Vec<_> = fields
                .next()
                .unwrap()
                .split_whitespace()
                .map(|s| u8::from_str_radix(s, 16).unwrap())
                .collect();
            let diagnostic = fields.next().unwrap();
            let mut parser = Decoder::new(65534).unwrap();
            let result = feed(&mut parser, &bytes, 65536);
            let error = if boundary == "finish" {
                assert!(result.unwrap().is_empty());
                decode_item(parser.finish().pop().unwrap(), 65536).unwrap_err()
            } else {
                result.unwrap_err()
            };
            assert!(error.contains(diagnostic), "{error}");
        }
    }

    #[test]
    fn console_ignores_blank_lines_and_delivers_commands_before_quit_or_eof() {
        for tail in [b"quit\n".as_slice(), b""] {
            let failure = Arc::new(InputFailure::default());
            let commands = Inbox::new(CONSOLE_LIMITS, "Console input", Arc::clone(&failure));
            let input = [b" \t\nclear\n", tail].concat();
            read_commands(input.as_slice(), &commands, &failure);
            assert_eq!(
                commands.pop().unwrap().map(|(_, v)| v),
                Some(Some("clear".into()))
            );
            assert_eq!(
                commands.pop().unwrap().map(|(_, v)| v),
                Some((!tail.is_empty()).then(|| "quit".into()))
            );
            assert_eq!(commands.pop().unwrap().map(|(_, v)| v), None);
        }
    }

    #[test]
    fn invalid_console_utf8_reports_a_failed_reader() {
        let failure = Arc::new(InputFailure::default());
        let commands = Inbox::new(CONSOLE_LIMITS, "Console input", Arc::clone(&failure));
        read_commands(&b"\xff\n"[..], &commands, &failure);
        assert!(commands.pop().unwrap_err().contains("Console input failed"));
    }

    #[test]
    fn console_distinguishes_invalid_tempo_from_playback_failure() {
        let profile =
            crate::parse_profile(include_str!("../../../conformance/up.toml"), None).unwrap();
        let mut player = MidiPlayer::new(profile, ClockMode::Internal, 120, 500_000).unwrap();
        assert!(matches!(
            apply_command(&mut player, 0, "tempo 0"),
            Err(CommandError::Rejected(_))
        ));
        player
            .accept(0, &[0x90, 60, 100], InputSource::Both)
            .unwrap();
        player.advance(0).unwrap();
        assert!(matches!(
            apply_command(&mut player, 1_000_000_000, "tempo 90"),
            Err(CommandError::Playback(_))
        ));
    }
}
