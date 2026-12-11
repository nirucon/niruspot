//! `--test-clicks SECONDS`: a timing diagnostic without a Spotify login.
//!
//! A thread plays the part of librespot's player: it writes 1024-frame
//! packets (as the Vorbis decoder does) through the real output, as fast as
//! the output takes them, and sends the player's events in librespot's
//! order (Playing before the output starts, a position every 250 ms before
//! the packet is written, Seeked before the new audio, Paused after the
//! output drained). The events reach the real position clock and status
//! socket through a channel, as in the receiver.
//!
//! The audio is silence with a click at every whole second of the track's
//! time line; the click at second k has the amplitude 0.15 + 0.1 * (k mod 5),
//! so a listener on the sink's monitor knows which second it heard
//! (tests/position-sync.sh). The script: track A from 0 s for 6 s, a seek to
//! 30 s, 4 s, a pause of 1.5 s, 4 s, then track B from 0 s until the end.

use crate::cli::Args;
use crate::clock::Ev;
use crate::pulse::Timing;
use crate::sink::Output;
use librespot_playback::audio_backend::Sink;
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const TRACK_A: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";
pub const TRACK_B: &str = "spotify:track:6rqhFgbbKwnb9MLmUQDhG6";
const PACKET: u64 = 1024;
const CLICK_FRAMES: u64 = (SAMPLE_RATE as u64) * 4 / 1000;

/// The click amplitude at second `k`.
pub fn amplitude(k: u64) -> f64 {
    0.15 + 0.1 * (k % 5) as f64
}

/// The sample at frame `n` of the track's time line.
fn sample(n: u64) -> f64 {
    let rate = SAMPLE_RATE as u64;
    let k = n / rate;
    let i = n % rate;
    if i >= CLICK_FRAMES {
        return 0.0;
    }
    let t = i as f64 / CLICK_FRAMES as f64;
    let env = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * t).cos();
    amplitude(k) * env * (2.0 * std::f64::consts::PI * 2000.0 * i as f64 / rate as f64).sin()
}

fn frames(ms: u64) -> u64 {
    SAMPLE_RATE as u64 * ms / 1000
}

struct Player {
    out: Output,
    conv: Converter,
    tx: mpsc::Sender<Ev>,
    last_position: Instant,
}

impl Player {
    fn send(&self, e: Ev) {
        let _ = self.tx.send(e);
    }

    /// Play `track` from `from_ms` for `len_ms`, reporting positions.
    fn play(&mut self, track: &str, from_ms: u64, len_ms: u64) -> Result<(), String> {
        let start = frames(from_ms);
        let end = start + frames(len_ms);
        let mut n = start;
        while n < end {
            let now = Instant::now();
            if now.duration_since(self.last_position) > Duration::from_millis(250) {
                self.last_position = now;
                self.send(Ev::Position(
                    track.into(),
                    (n * 1000 / SAMPLE_RATE as u64) as u32,
                ));
            }
            let len = PACKET.min(end - n);
            let mut v = Vec::with_capacity((len * NUM_CHANNELS as u64) as usize);
            for i in n..n + len {
                let x = sample(i);
                for _ in 0..NUM_CHANNELS {
                    v.push(x);
                }
            }
            self.out
                .write(AudioPacket::Samples(v), &mut self.conv)
                .map_err(|e| e.to_string())?;
            n += len;
        }
        Ok(())
    }
}

pub fn run(args: &Args, secs: u64) -> Result<(), String> {
    let timing = Timing::new(args.output_buffer);
    let (backend, device, buffer) = (args.backend, args.device.clone(), args.output_buffer);
    Output::new(backend, device.clone(), buffer, timing.clone())?;
    let out_timing = timing.clone();
    let mut positions = crate::Positions::new(args, timing).map_err(|(_, e)| e)?;
    let (tx, rx) = mpsc::channel::<Ev>();
    let tail = secs.saturating_sub(15).max(3) * 1000;
    let player = std::thread::Builder::new()
        .name("niruspot-clicks".into())
        .spawn(move || -> Result<(), String> {
            let out = Output::new(backend, device, buffer, out_timing)?;
            let mut p = Player {
                out,
                conv: Converter::new(None),
                tx,
                last_position: Instant::now(),
            };
            let started = Instant::now();
            p.send(Ev::Track(TRACK_A.into(), 60_000));
            p.send(Ev::Playing(TRACK_A.into(), 0));
            p.out.start().map_err(|e| e.to_string())?;
            p.play(TRACK_A, 0, 6000)?;
            p.send(Ev::Seeked(TRACK_A.into(), 30_000));
            p.play(TRACK_A, 30_000, 4000)?;
            p.out.stop().map_err(|e| e.to_string())?;
            p.send(Ev::Paused(TRACK_A.into(), 34_000));
            std::thread::sleep(Duration::from_millis(1500));
            p.send(Ev::Playing(TRACK_A.into(), 34_000));
            p.out.start().map_err(|e| e.to_string())?;
            p.play(TRACK_A, 34_000, 4000)?;
            // Gapless: the output keeps running into the next track.
            p.send(Ev::Track(TRACK_B.into(), 60_000));
            p.send(Ev::Playing(TRACK_B.into(), 0));
            p.play(TRACK_B, 0, tail)?;
            p.out.stop().map_err(|e| e.to_string())?;
            p.send(Ev::Paused(TRACK_B.into(), tail as u32));
            println!("test-clicks: ok ({:.1} s)", started.elapsed().as_secs_f64());
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    println!(
        "test-clicks: buffer {} ms",
        match args.output_buffer {
            0 => "server default".to_string(),
            n => n.to_string(),
        }
    );
    // The receiver's side: events into the clock and out to the readers.
    for e in rx {
        positions.clock_event(&e);
    }
    let res = player
        .join()
        .map_err(|_| "player thread panicked".to_string())?;
    // Give readers a moment to take the last line.
    std::thread::sleep(Duration::from_millis(200));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_on_whole_seconds_with_coded_amplitude() {
        let rate = SAMPLE_RATE as u64;
        let peak = |k: u64| {
            (k * rate..k * rate + CLICK_FRAMES)
                .map(|n| sample(n).abs())
                .fold(0.0, f64::max)
        };
        for k in 0..7 {
            assert!((peak(k) - amplitude(k)).abs() < 0.02, "{k}: {}", peak(k));
        }
        assert_eq!(sample(rate / 2), 0.0);
        assert_eq!(sample(rate + CLICK_FRAMES), 0.0);
    }
}
