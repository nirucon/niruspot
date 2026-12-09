//! Audio output: PulseAudio (also PipeWire-pulse) first, ALSA as the fallback
//! when no pulse server answers. The choice is made again at every start, so
//! a pulse server that comes back is used from the next track or resume.

use crate::cli::Backend;
use librespot_playback::audio_backend::{self, Sink, SinkBuilder, SinkError, SinkResult};
use librespot_playback::config::AudioFormat;
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;

pub struct Output {
    candidates: Vec<(&'static str, SinkBuilder)>,
    device: Option<String>,
    format: AudioFormat,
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
        format: AudioFormat,
    ) -> Result<Output, String> {
        let candidates: Vec<_> = order(backend)
            .into_iter()
            .filter_map(|n| audio_backend::find(Some(n.to_string())).map(|b| (n, b)))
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
            format,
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
        for (i, (name, build)) in self.candidates.iter().enumerate() {
            // A pulse sink name is not an ALSA PCM name: the device only goes
            // to the first (preferred) backend.
            let dev = if i == 0 { self.device.clone() } else { None };
            let mut sink = build(dev, self.format);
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
pub fn test_tone(backend: Backend, device: Option<String>, secs: u64) -> Result<(), String> {
    use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};
    let mut out = Output::new(backend, device, AudioFormat::default())?;
    out.start().map_err(|e| e.to_string())?;
    let used = out.active.as_ref().map(|(n, _)| *n).unwrap_or("?");
    println!("test-tone: {secs} s through {used}");
    let mut conv = Converter::new(None);
    let chunk = (SAMPLE_RATE / 10) as usize; // 100 ms
    let mut n: u64 = 0;
    for _ in 0..secs * 10 {
        let mut v = Vec::with_capacity(chunk * NUM_CHANNELS as usize);
        for _ in 0..chunk {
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
        assert!(audio_backend::find(Some("pulseaudio".into())).is_some());
        assert!(Output::new(Backend::Pulse, None, AudioFormat::default()).is_ok());
    }
}
