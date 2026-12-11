//! The PulseAudio (and PipeWire-pulse) output, with a small buffer and the
//! measured output latency.
//!
//! librespot's own pulse sink opens the stream with the server's default
//! buffering: on PipeWire-pulse about 145 ms of buffer and a 105 ms node
//! latency, so the whole graph may run in 105 ms blocks and the music is
//! heard a quarter of a second after it was decoded. This sink asks for a
//! small buffer (`--output-buffer`, 40 ms by default: target length, a
//! quarter of it as the refill size) and after every write records how long
//! it takes until the newest sample is heard ([`Timing`]), which the
//! position clock (`clock.rs`) uses to report what is heard rather than what
//! was decoded. Samples are converted exactly as librespot does (16 bit with
//! its converter and dither), so the sound is the same.

use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;
use librespot_playback::audio_backend::{Sink, SinkError, SinkResult};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The default buffer: small enough that the graph runs in short blocks,
/// large enough for a busy laptop (measured in docs/LATENCY.md).
pub const DEFAULT_BUFFER_MS: u32 = 40;

/// The output's timing, shared between the player thread (which writes)
/// and the position clock (which reads).
#[derive(Debug, Default)]
pub struct Timing {
    /// Microseconds from a sample's write until it is heard (buffer plus
    /// server and device latency), measured after the latest write; 0 =
    /// not known (ALSA fallback, or nothing written yet).
    latency_us: AtomicU64,
    /// The requested buffer in microseconds (0 = the server's default).
    buffer_us: AtomicU64,
    /// The output is open (a gapless track change keeps it running).
    running: AtomicBool,
}

impl Timing {
    pub fn new(buffer_ms: u32) -> Arc<Timing> {
        let t = Timing::default();
        t.buffer_us
            .store(buffer_ms as u64 * 1000, Ordering::Relaxed);
        Arc::new(t)
    }

    /// The latest measured output latency.
    pub fn latency(&self) -> Option<Duration> {
        match self.latency_us.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }

    pub fn set_latency(&self, d: Option<Duration>) {
        self.latency_us.store(
            d.map_or(0, |d| d.as_micros().max(1) as u64),
            Ordering::Relaxed,
        );
    }

    pub fn set_running(&self, on: bool) {
        self.running.store(on, Ordering::Relaxed);
    }

    /// The latency of the first sample of a Playing: one full latency when
    /// the output runs on (a gapless change of track); else the buffer is
    /// still empty, so only the server and device part counts.
    pub fn start_latency(&self) -> Duration {
        if self.running.load(Ordering::Relaxed) {
            if let Some(l) = self.latency() {
                return l;
            }
        }
        let buffer = Duration::from_micros(self.buffer_us.load(Ordering::Relaxed));
        match self.latency() {
            Some(l) => l.saturating_sub(buffer).max(Duration::from_millis(5)),
            None => Duration::from_millis(20),
        }
    }
}

/// Bytes per frame of the stream: 16 bit stereo.
const FRAME_BYTES: u32 = 2 * NUM_CHANNELS as u32;

/// Buffer attributes for a target buffer of `ms` (None: server defaults).
pub fn buffer_attr(ms: u32) -> Option<BufferAttr> {
    if ms == 0 {
        return None;
    }
    let frames = (SAMPLE_RATE as u64 * ms as u64 / 1000) as u32;
    let tlength = frames.max(64) * FRAME_BYTES;
    Some(BufferAttr {
        maxlength: u32::MAX,
        tlength,
        // Refill in quarter buffers: small writes, still few wake-ups.
        minreq: (tlength / 4 / FRAME_BYTES).max(32) * FRAME_BYTES,
        // Start once the buffer is full (the server's default).
        prebuf: u32::MAX,
        fragsize: u32::MAX,
    })
}

pub struct PulseSink {
    stream: Option<Simple>,
    device: Option<String>,
    buffer_ms: u32,
    timing: Arc<Timing>,
    last_latency: Option<Instant>,
}

impl PulseSink {
    pub fn new(device: Option<String>, buffer_ms: u32, timing: Arc<Timing>) -> Self {
        PulseSink {
            stream: None,
            device,
            buffer_ms,
            timing,
            last_latency: None,
        }
    }

    fn write_bytes(&mut self, data: &[u8]) -> SinkResult<()> {
        let s = self
            .stream
            .as_ref()
            .ok_or_else(|| SinkError::NotConnected("<PulseAudioSink> not started".into()))?;
        s.write(data)
            .map_err(|e| SinkError::OnWrite(format!("<PulseAudioSink> {e}")))?;
        // The latency right after a write: the next packet starts behind
        // what is buffered now. Measured every 10 ms at most; the call only
        // reads the stream's interpolated timing.
        let now = Instant::now();
        if self
            .last_latency
            .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(10))
        {
            self.last_latency = Some(now);
            if let Ok(us) = s.get_latency() {
                if us.0 > 0 && us.0 < 10_000_000 {
                    self.timing.set_latency(Some(Duration::from_micros(us.0)));
                }
            }
        }
        Ok(())
    }
}

impl Sink for PulseSink {
    fn start(&mut self) -> SinkResult<()> {
        if self.stream.is_some() {
            return Ok(());
        }
        let spec = Spec {
            format: Format::S16NE,
            channels: NUM_CHANNELS,
            rate: SAMPLE_RATE,
        };
        // As librespot: names from PULSE_PROP_* when NPLAY sets them (libpulse
        // also adds every PULSE_PROP_* to the stream itself).
        let app = std::env::var("PULSE_PROP_application.name").unwrap_or_default();
        let desc = std::env::var("PULSE_PROP_stream.description").unwrap_or_default();
        let attr = buffer_attr(self.buffer_ms);
        let s = Simple::new(
            None,
            &app,
            Direction::Playback,
            self.device.as_deref(),
            &desc,
            &spec,
            None,
            attr.as_ref(),
        )
        .map_err(|e| SinkError::ConnectionRefused(format!("<PulseAudioSink> {e}")))?;
        self.stream = Some(s);
        self.last_latency = None;
        self.timing.set_running(true);
        Ok(())
    }

    fn stop(&mut self) -> SinkResult<()> {
        self.timing.set_running(false);
        // Play out what is buffered (a pause is heard where it is shown).
        let s = self
            .stream
            .take()
            .ok_or_else(|| SinkError::NotConnected("<PulseAudioSink> not started".into()))?;
        s.drain()
            .map_err(|e| SinkError::OnWrite(format!("<PulseAudioSink> drain: {e}")))?;
        Ok(())
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        match packet {
            AudioPacket::Samples(samples) => {
                let v = converter.f64_to_s16(&samples);
                // SAFETY: i16 has no padding; the byte view covers exactly
                // the vector's initialised elements.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        v.as_ptr().cast::<u8>(),
                        std::mem::size_of_val(&v[..]),
                    )
                };
                self.write_bytes(bytes)
            }
            AudioPacket::Raw(bytes) => self.write_bytes(&bytes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_attributes() {
        assert!(buffer_attr(0).is_none());
        let a = buffer_attr(40).unwrap();
        // 40 ms of 44.1 kHz 16-bit stereo, refilled in quarters.
        assert_eq!(a.tlength, 1764 * 4);
        assert_eq!(a.minreq, 441 * 4);
        assert_eq!(a.prebuf, u32::MAX);
        assert_eq!(a.tlength % FRAME_BYTES, 0);
        assert_eq!(a.minreq % FRAME_BYTES, 0);
    }

    #[test]
    fn start_latency_leaves_out_the_buffer() {
        let t = Timing::new(40);
        assert_eq!(t.start_latency(), Duration::from_millis(20));
        t.set_latency(Some(Duration::from_millis(62)));
        assert_eq!(t.start_latency(), Duration::from_millis(22));
        t.set_latency(Some(Duration::from_millis(30)));
        assert_eq!(t.start_latency(), Duration::from_millis(5));
        // Running on into the next track: the whole latency.
        t.set_latency(Some(Duration::from_millis(62)));
        t.set_running(true);
        assert_eq!(t.start_latency(), Duration::from_millis(62));
        t.set_running(false);
        t.set_latency(None);
        assert!(t.latency().is_none());
    }
}
