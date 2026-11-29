//! Portable MIDI host using the device-independent transport player.

use crate::input::{Inbox, InputFailure, InputLimits};
use crate::output::MidiDelivery;
use crate::{
    Profile,
    player::{InputSource, MidiPlayer},
};
use arpeg_core::ports::REGISTER_RANGE_ERROR;
use arpeg_core::tuning::TUNING_ERROR;
use arpeg_core::{Bank, clock::ClockMode, ports::InputPort};
use middy::transport::{
    Input, InputOptions, Output, OutputConnection, OutputOptions, Packet, TimestampMode,
    subprocess::SubprocessOptions,
};
use std::{
    io::{self, BufRead, Read},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub struct PlayOptions {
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

pub fn play(
    profile: Profile,
    source_index: usize,
    destination_index: usize,
    bpm: u32,
    options: PlayOptions,
    worker: SubprocessOptions,
) -> Result<(), String> {
    let PlayOptions {
        mode,
        clock_source,
        timeout_us,
        input: limits,
        output_bytes_per_second,
        output_burst_bytes,
    } = options;
    let mut delivery =
        MidiDelivery::new(output_bytes_per_second, output_burst_bytes).map_err(str::to_owned)?;
    if limits.packets == 0 || limits.bytes == 0 || limits.max_message_bytes == 0 {
        return Err("input limits must be positive".into());
    }
    if clock_source.is_some() && mode != ClockMode::External {
        return Err("clock source requires external clock".into());
    }
    let held = matches!(&profile, Profile::Classic(p) if p.bank == Bank::Held);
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
            let arrival = Instant::now();
            let Packet::Bytes(data) = packet.packet else {
                return;
            };
            let source = if separate {
                InputSource::Notes
            } else {
                InputSource::Both
            };
            sender.put(data.len(), || (arrival, data, source));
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
                    let arrival = Instant::now();
                    let Packet::Bytes(data) = packet.packet else {
                        return;
                    };
                    clock_sender.put(data.len(), || (arrival, data, InputSource::Clock));
                })
                .map_err(|e| format!("connect MIDI clock: {e}"))?,
        )
    } else {
        None
    };
    let mut output = output
        .connect(destination)
        .map_err(|e| format!("connect MIDI destination: {e}"))?;
    let stopped = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&stopped);
    ctrlc::set_handler(move || signal.store(true, Ordering::SeqCst)).map_err(|e| e.to_string())?;
    let keyboard = Arc::clone(&stopped);
    let commands = Arc::new(Inbox::new(
        InputLimits {
            packets: 32,
            bytes: 32768,
            max_message_bytes: 1024,
        },
        "Console input",
        Arc::clone(&failure),
    ));
    let command_sender = Arc::clone(&commands);
    let command_failure = Arc::clone(&failure);
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut reader = stdin.lock();
        loop {
            let mut line = Vec::new();
            if (&mut reader)
                .take(1025)
                .read_until(b'\n', &mut line)
                .unwrap_or(0)
                == 0
            {
                break;
            }
            if line.len() > 1024 {
                command_failure.fail("Console input overflow; play session ended".into());
                return;
            }
            let Ok(line) = String::from_utf8(line) else {
                break;
            };
            let command = line.trim();
            if command.is_empty() || command == "quit" {
                break;
            }
            command_sender.put(line.len(), || command.to_owned());
            if command_failure.check().is_err() {
                return;
            }
        }
        keyboard.store(true, Ordering::SeqCst);
    });
    println!(
        "Playing with {mode:?} clock. Enter start, pause, continue, tempo BPM, gate FRACTION, density FRACTION, transposition SEMITONES, selection_offset RANKS, breath FRACTION, bend FRACTION, pressure FRACTION, record, commit, overdub, undo, clear, or quit."
    );
    let origin = Instant::now();
    let elapsed = |now: Instant| {
        i64::try_from(now.saturating_duration_since(origin).as_micros()).unwrap_or(i64::MAX)
    };
    let mut notes = MidiMessages::new(limits.max_message_bytes);
    let mut clocks = MidiMessages::new(limits.max_message_bytes);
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
            for _ in 0..limits.packets {
                let Some((arrival, data, source)) = receiver.pop()? else {
                    break;
                };
                let parser = if matches!(source, InputSource::Clock) {
                    &mut clocks
                } else {
                    &mut notes
                };
                for data in parser.feed(&data)? {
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
            for _ in 0..32 {
                let Some(command) = commands.pop()? else {
                    break;
                };
                let at = elapsed(Instant::now());
                let messages = match command.as_str() {
                    "start" => player.accept(at, &[0xfa], InputSource::Both),
                    "pause" => player.accept(at, &[0xfc], InputSource::Both),
                    "continue" => player.accept(at, &[0xfb], InputSource::Both),
                    "record" | "commit" | "overdub" | "undo" => match player.capture(at, &command) {
                        Ok(messages) => {
                            if let Some((recording, notes, revision)) = player.capture_state() {
                                println!("{command}: recording={recording}, notes={notes}, revision={revision}. Committed edits publish at the next step.");
                            }
                            Ok(messages)
                        }
                        Err(error) if error == REGISTER_RANGE_ERROR || error == TUNING_ERROR => return Err(error.into()),
                        Err(error) => {
                            eprintln!("{error}");
                            continue;
                        }
                    },
                    "clear" if !held => player.clear(at),
                    "clear" => {
                        eprintln!("clear requires a latched, history or phrase bank");
                        continue;
                    }
                    _ => {
                        if let Some((name, value)) = command.split_once(' ') {
                            let port = match name { "gate" => Some(InputPort::Gate), "density" => Some(InputPort::Density), "transposition" => Some(InputPort::Transposition), "selection_offset" => Some(InputPort::SelectionOffset), "breath" => Some(InputPort::Breath), "bend" => Some(InputPort::Bend), "pressure" => Some(InputPort::Pressure), _ => None };
                            if let Some(port) = port {
                                match value.parse() {
                                    Ok(value) => match player.control(at, port, value) {
                                        Ok(messages) => send(&mut output, &mut delivery, origin, messages)?,
                                        Err(error) if error == REGISTER_RANGE_ERROR || error == TUNING_ERROR => return Err(error.into()),
                                        Err(error) => eprintln!("{error}"),
                                    },
                                    Err(_) => eprintln!("controls require an exact rational value; transposition and selection_offset require whole numbers"),
                                }
                                continue;
                            }
                        }
                        if let Some(bpm) =
                            command.strip_prefix("tempo ").and_then(|s| s.parse().ok())
                        {
                            match player.set_tempo(at, bpm) {
                                Ok(messages) => Ok(messages),
                                Err(error) if error == REGISTER_RANGE_ERROR || error == TUNING_ERROR => return Err(error.into()),
                                Err(error) => {
                                    eprintln!("{error}");
                                    continue;
                                }
                            }
                        } else {
                            eprintln!("enter start, pause, continue, tempo BPM, gate FRACTION, density FRACTION, transposition SEMITONES, selection_offset RANKS, breath FRACTION, bend FRACTION, pressure FRACTION, record, commit, overdub, undo, clear, or quit");
                            continue;
                        }
                    }
                }
                .map_err(str::to_owned)?;
                send(&mut output, &mut delivery, origin, messages)?;
            }
            failure.check()?;
            send(
                &mut output,
                &mut delivery,
                origin,
                player
                    .advance(elapsed(Instant::now()))
                    .map_err(str::to_owned)?,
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

struct MidiMessages {
    status: u8,
    data: Vec<u8>,
    sysex: Option<Vec<u8>>,
    max_message_bytes: usize,
}

impl MidiMessages {
    fn new(max_message_bytes: usize) -> Self {
        Self {
            status: 0,
            data: Vec::new(),
            sysex: None,
            max_message_bytes,
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        let mut messages = Vec::new();
        for &byte in bytes {
            if byte >= 0xf8 {
                messages.push(vec![byte]);
                continue;
            }
            if let Some(sysex) = &mut self.sysex {
                if sysex.len() == self.max_message_bytes {
                    return Err("MIDI SysEx overflow; play session ended".into());
                }
                sysex.push(byte);
                if byte == 0xf7 {
                    messages.push(self.sysex.take().expect("active SysEx"));
                }
                continue;
            }
            if byte == 0xf0 {
                self.sysex = Some(vec![byte]);
                self.status = 0;
                self.data.clear();
                continue;
            }
            if byte >= 0x80 {
                self.status = match byte {
                    0x80..=0xef | 0xf1..=0xf3 => byte,
                    _ => 0,
                };
                self.data.clear();
                if self.status == 0 {
                    messages.push(vec![byte]);
                }
                continue;
            }
            if self.status == 0 {
                continue;
            }
            self.data.push(byte);
            let needed = match self.status {
                0xc0..=0xdf | 0xf1 | 0xf3 => 1,
                _ => 2,
            };
            if self.data.len() == needed {
                messages.push([&[self.status], self.data.as_slice()].concat());
                self.data.clear();
                if self.status >= 0xf0 {
                    self.status = 0;
                }
            }
        }
        if messages.iter().any(|m| m.len() > self.max_message_bytes) {
            return Err("MIDI message overflow; play session ended".into());
        }
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::MidiMessages;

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
    fn decodes_running_status_and_velocity_zero_releases() {
        let mut parser = MidiMessages::new(65536);
        assert!(parser.feed(&[0x90, 60]).unwrap().is_empty());
        assert_eq!(
            parser.feed(&[100, 64, 90, 60, 0]).unwrap(),
            [vec![0x90, 60, 100], vec![0x90, 64, 90], vec![0x90, 60, 0]]
        );
    }

    #[test]
    fn keeps_controller_bend_system_and_realtime_messages() {
        let mut parser = MidiMessages::new(65536);
        assert_eq!(
            parser.feed(&[0xb2, 2, 13, 0xe2, 64, 81]).unwrap(),
            [vec![0xb2, 2, 13], vec![0xe2, 64, 81]]
        );
        assert_eq!(
            parser.feed(&[0xf8, 0xc2, 7, 0xf0, 1]).unwrap(),
            [vec![0xf8], vec![0xc2, 7]]
        );
        assert_eq!(
            parser.feed(&[0xf8, 2, 0xf7]).unwrap(),
            [vec![0xf8], vec![0xf0, 1, 2, 0xf7]]
        );
    }

    #[test]
    fn sysex_limit_includes_delimiters_and_spans_packets() {
        let mut parser = MidiMessages::new(4);
        assert!(parser.feed(&[0xf0, 1]).unwrap().is_empty());
        assert_eq!(
            parser.feed(&[0xf8, 2, 0xf7]).unwrap(),
            [vec![0xf8], vec![0xf0, 1, 2, 0xf7]]
        );
        assert!(parser.feed(&[0xf0, 1, 2, 3]).unwrap().is_empty());
        assert!(parser.feed(&[0xf7]).unwrap_err().contains("SysEx overflow"));
    }

    #[test]
    fn fragmented_short_messages_also_obey_message_limit() {
        let mut parser = MidiMessages::new(2);
        assert!(parser.feed(&[0x90, 60]).unwrap().is_empty());
        assert!(
            parser
                .feed(&[100])
                .unwrap_err()
                .contains("message overflow")
        );
    }
}
