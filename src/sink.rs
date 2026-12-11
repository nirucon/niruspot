//! Audio output: PulseAudio (also PipeWire-pulse) first, ALSA as the fallback
//! when no pulse server answers. The choice is made again at every start, so
//! a pulse server that comes back is used from the next track or resume.
//!
//! The pulse output is NIRUSPOT's own (`pulse.rs`: a small buffer and the
//! measured latency); ALSA is librespot's sink, whose latency is not known.

use crate::cli::Backend;
use crate::pulse::{PulseSink, Timing};
use librespot_playback::audio_backend::{self, Sink, SinkBuilder, SinkError, SinkResult};
use librespot_playback::config::AudioFormat;
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Candidate {
    Pulse,
    Librespot(SinkBuilder),
}

pub struct Output {
    candidates: Vec<(&'static str, Candidate)>,
    device: Option<String>,
    format: AudioFormat,
    buffer_ms: u32,
    timing: Arc<Timing>,
    active: Option<(&'static str, Box<dyn Sink>)>,
    last_error: Option<String>,
}

/// Backend names in the order they are tried.
pub fn order(backend: Backend) -> Vec<&'static str> {
    let mut v = Vec::new();
    if backend == Backend::Pulse {
        v.push("pulseaudio");
    }
    if cfg!(feature = "alsa") {
        v.push("alsa");
    }
    v
}

impl Output {
    pub fn new(
        backend: Backend,
        device: Option<String>,
        buffer_ms: u32,
        timing: Arc<Timing>,
    ) -> Result<Output, String> {
        let candidates: Vec<_> = order(backend)
            .into_iter()
            .filter_map(|n| match n {
                "pulseaudio" => Some((n, Candidate::Pulse)),
                _ => audio_backend::find(Some(n.to_string())).map(|b| (n, Candidate::Librespot(b))),
            })
            .collect();
        if candidates.is_empty() {
            return Err(match backend {
                Backend::Alsa => {
                    "this niruspot was built without ALSA; use --backend pulseaudio".into()
                }
                Backend::Pulse => "no audio backend compiled in".into(),
            });
        }
        Ok(Output {
            candidates,
            device,
            format: AudioFormat::default(),
            buffer_ms,
            timing,
            active: None,
            last_error: None,
        })
    }
}

impl Sink for Output {
    fn start(&mut self) -> SinkResult<()> {
        if let Some((_, s)) = self.active.as_mut() {
            return s.start();
        }
        let mut errors = Vec::new();
        for (i, (name, cand)) in self.candidates.iter().enumerate() {
            // A pulse sink name is not an ALSA PCM name: the device only goes
            // to the first (preferred) backend.
            let dev = if i == 0 { self.device.clone() } else { None };
            let mut sink: Box<dyn Sink> = match cand {
                Candidate::Pulse => {
                    Box::new(PulseSink::new(dev, self.buffer_ms, self.timing.clone()))
                }
                Candidate::Librespot(build) => {
                    // Its latency is not measured: the clock goes uncorrected.
                    self.timing.set_latency(None);
                    build(dev, self.format)
                }
            };
            match sink.start() {
                Ok(()) => {
                    if i > 0 {
                        log::warn!(
                            "audio: {} unavailable, playing through {name}",
                            self.candidates[0].0
                        );
                    } else if self.last_error.take().is_some() {
                        log::info!("audio: {name} is back");
                    }
                    self.active = Some((name, sink));
                    return Ok(());
                }
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        let msg = format!(
            "no audio output (is PipeWire-pulse or PulseAudio running?) · {}",
            errors.join(" · ")
        );
        log::error!("audio: {msg}");
        self.last_error = Some(msg.clone());
        Err(SinkError::ConnectionRefused(msg))
    }

    fn stop(&mut self) -> SinkResult<()> {
        // Stopping closes the stream; the next start picks the backend anew.
        match self.active.take() {
            Some((_, mut s)) => s.stop(),
            None => Ok(()),
        }
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        match self.active.as_mut() {
            Some((_, s)) => s.write(packet, converter),
            None => Err(SinkError::NotConnected("audio output not started".into())),
        }
    }
}

/// `--test-tone`: a quiet 440 Hz tone through the same output path as music.
pub fn test_tone(
    backend: Backend,
    device: Option<String>,
    buffer_ms: u32,
    secs: u64,
) -> Result<(), String> {
    use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};
    let mut out = Output::new(backend, device, buffer_ms, Timing::new(buffer_ms))?;
    out.start().map_err(|e| e.to_string())?;
    let used = out.active.as_ref().map(|(n, _)| *n).unwrap_or("?");
    println!("test-tone: {secs} s through {used}");
    let mut conv = Converter::new(None);
    // Packets of 1024 frames, as the Vorbis decoder delivers them.
    let chunk = 1024usize;
    let total = secs * SAMPLE_RATE as u64;
    let mut n: u64 = 0;
    while n < total {
        let len = chunk.min((total - n) as usize);
        let mut v = Vec::with_capacity(len * NUM_CHANNELS as usize);
        for _ in 0..len {
            let x =
                0.2 * (2.0 * std::f64::consts::PI * 440.0 * n as f64 / SAMPLE_RATE as f64).sin();
            n += 1;
            for _ in 0..NUM_CHANNELS {
                v.push(x);
            }
        }
        out.write(AudioPacket::Samples(v), &mut conv)
            .map_err(|e| e.to_string())?;
    }
    out.stop().map_err(|e| e.to_string())?;
    println!("test-tone: ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_first_then_alsa() {
        let o = order(Backend::Pulse);
        assert_eq!(o[0], "pulseaudio");
        if cfg!(feature = "alsa") {
            assert_eq!(o, vec!["pulseaudio", "alsa"]);
            assert_eq!(order(Backend::Alsa), vec!["alsa"]);
        }
    }

    #[test]
    fn backends_are_compiled_in() {
        assert!(Output::new(Backend::Pulse, None, 40, Timing::new(40)).is_ok());
    }
}
