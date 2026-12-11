//! The heard position: what NPLAY shows while this receiver plays.
//!
//! librespot reports the position of the packet it decodes; that packet is
//! heard one output latency later (the buffer plus the server and device).
//! The clock keeps an anchor, `position_ms` heard at `at_ns`
//! (CLOCK_MONOTONIC), from the player's events and the measured latency:
//!
//! - `Playing` (start, resume, after a stall): the first sample is heard one
//!   start latency later (the buffer is empty then).
//! - `Seeked`, `PositionChanged`, `PositionCorrection`: the packet is heard
//!   one full latency later. A periodic position that agrees with the
//!   anchor within [`TOLERANCE_MS`] changes nothing (no message).
//! - `Paused`: librespot drains the output before it reports the pause, so
//!   the position is exactly what was heard last.
//!
//! A consumer computes `position_ms + (now - at_ns)` while playing, never
//! less than `position_ms`: `at_ns` may lie up to one latency in the future
//! (the new position is shown at once and starts to run when it is heard).

use librespot_playback::player::PlayerEvent;
use std::time::Duration;

/// A periodic position this close to the running anchor is not news.
pub const TOLERANCE_MS: i64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Loading,
    Playing,
    Paused,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Stopped => "stopped",
            State::Loading => "loading",
            State::Playing => "playing",
            State::Paused => "paused",
        }
    }
}

/// One status line's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    /// `spotify:track:ID` (empty when stopped).
    pub track: String,
    pub position_ms: u64,
    pub at_ns: u64,
    /// The output latency the anchor was corrected by (0 = not known).
    pub latency_ms: u32,
    /// 0 = not known yet.
    pub duration_ms: u32,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            state: State::Stopped,
            track: String::new(),
            position_ms: 0,
            at_ns: 0,
            latency_ms: 0,
            duration_ms: 0,
        }
    }
}

impl Status {
    /// The heard position at `now_ns` (what a reader computes).
    #[cfg(test)]
    pub fn position_at(&self, now_ns: u64) -> u64 {
        let mut p = self.position_ms;
        if self.state == State::Playing && now_ns > self.at_ns {
            p += (now_ns - self.at_ns) / 1_000_000;
        }
        if self.duration_ms > 0 {
            p = p.min(self.duration_ms as u64);
        }
        p
    }

    /// One JSON line (no escaping needed: the track is a Spotify URI).
    pub fn line(&self) -> String {
        let track: String = self
            .track
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
            .collect();
        format!(
            "{{\"niruspot\":1,\"state\":\"{}\",\"track\":\"{}\",\"position_ms\":{},\"at_ns\":{},\"latency_ms\":{},\"duration_ms\":{}}}\n",
            self.state.as_str(),
            track,
            self.position_ms,
            self.at_ns,
            self.latency_ms,
            self.duration_ms
        )
    }
}

/// The player events the clock needs, without librespot's types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ev {
    Playing(String, u32),
    Paused(String, u32),
    Loading(String, u32),
    Seeked(String, u32),
    /// PositionChanged or PositionCorrection.
    Position(String, u32),
    /// TrackChanged: the track and its length.
    Track(String, u32),
    Stopped,
}

impl Ev {
    pub fn from_player(ev: &PlayerEvent) -> Option<Ev> {
        let u = |t: &librespot_core::SpotifyUri| t.to_uri().unwrap_or_default();
        Some(match ev {
            PlayerEvent::Playing {
                track_id,
                position_ms,
                ..
            } => Ev::Playing(u(track_id), *position_ms),
            PlayerEvent::Paused {
                track_id,
                position_ms,
                ..
            } => Ev::Paused(u(track_id), *position_ms),
            PlayerEvent::Loading {
                track_id,
                position_ms,
                ..
            } => Ev::Loading(u(track_id), *position_ms),
            PlayerEvent::Seeked {
                track_id,
                position_ms,
                ..
            } => Ev::Seeked(u(track_id), *position_ms),
            PlayerEvent::PositionChanged {
                track_id,
                position_ms,
                ..
            }
            | PlayerEvent::PositionCorrection {
                track_id,
                position_ms,
                ..
            } => Ev::Position(u(track_id), *position_ms),
            PlayerEvent::TrackChanged { audio_item } => {
                Ev::Track(u(&audio_item.track_id), audio_item.duration_ms)
            }
            PlayerEvent::Stopped { .. } => Ev::Stopped,
            _ => return None,
        })
    }
}

#[derive(Debug, Default)]
pub struct Clock {
    status: Status,
    /// The latest announced track and its length.
    known: Option<(String, u32)>,
}

fn ms(d: Duration) -> u32 {
    d.as_millis() as u32
}

impl Clock {
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Apply one player event at `now_ns`, given the current output
    /// `latency` and the `start` latency (empty buffer). True when the
    /// status changed and should be sent.
    pub fn event(
        &mut self,
        ev: &Ev,
        now_ns: u64,
        latency: Option<Duration>,
        start: Duration,
    ) -> bool {
        let lat = latency.unwrap_or(Duration::ZERO);
        let before = self.status.clone();
        match ev {
            Ev::Playing(track, p) => {
                self.set_track(track);
                let s = &mut self.status;
                s.state = State::Playing;
                s.position_ms = *p as u64;
                s.at_ns = now_ns + start.as_nanos() as u64;
                s.latency_ms = ms(start);
            }
            Ev::Paused(track, p) | Ev::Loading(track, p) => {
                self.set_track(track);
                let s = &mut self.status;
                s.state = if matches!(ev, Ev::Paused(..)) {
                    State::Paused
                } else {
                    State::Loading
                };
                s.position_ms = *p as u64;
                s.at_ns = now_ns;
            }
            Ev::Seeked(track, p) => {
                self.set_track(track);
                let s = &mut self.status;
                s.position_ms = *p as u64;
                if s.state == State::Playing {
                    s.at_ns = now_ns + lat.as_nanos() as u64;
                    s.latency_ms = ms(lat);
                } else {
                    s.at_ns = now_ns;
                }
            }
            Ev::Position(track, p) => {
                let s = &self.status;
                if s.state != State::Playing {
                    return false;
                }
                let at = now_ns + lat.as_nanos() as u64;
                // Where the running anchor puts the moment this packet is
                // heard, against where it really is.
                let running = s.position_ms as i64 + (at as i64 - s.at_ns as i64) / 1_000_000;
                if *track == s.track && (running - *p as i64).abs() <= TOLERANCE_MS {
                    return false;
                }
                self.set_track(track);
                let s = &mut self.status;
                s.position_ms = *p as u64;
                s.at_ns = at;
                s.latency_ms = ms(lat);
            }
            Ev::Track(track, d) => {
                // May come before or after the track's Playing: kept until
                // the track is the one playing.
                self.known = Some((track.clone(), *d));
                if *track == self.status.track {
                    self.status.duration_ms = *d;
                }
            }
            Ev::Stopped => {
                self.status = Status {
                    at_ns: now_ns,
                    ..Status::default()
                };
            }
        }
        self.status != before
    }

    fn set_track(&mut self, uri: &str) {
        if uri != self.status.track {
            self.status.duration_ms = match &self.known {
                Some((k, d)) if k == uri => *d,
                _ => 0,
            };
            self.status.track = uri.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";
    const B: &str = "spotify:track:6rqhFgbbKwnb9MLmUQDhG6";
    const MS: u64 = 1_000_000;

    fn playing(t: &str, p: u32) -> Ev {
        Ev::Playing(t.into(), p)
    }
    fn pos(t: &str, p: u32) -> Ev {
        Ev::Position(t.into(), p)
    }
    fn changed(t: &str, d: u32) -> Ev {
        Ev::Track(t.into(), d)
    }

    #[test]
    fn start_seek_pause_and_track_change() {
        let mut c = Clock::default();
        let lat = Some(Duration::from_millis(60));
        let start = Duration::from_millis(20);
        // Start at 0: heard 20 ms later, and the position does not run
        // before that.
        assert!(c.event(&playing(A, 0), 1000 * MS, lat, start));
        let s = c.status().clone();
        assert_eq!(s.state, State::Playing);
        assert_eq!(s.track, A);
        assert_eq!(s.at_ns, 1020 * MS);
        assert_eq!(s.position_at(1010 * MS), 0);
        assert_eq!(s.position_at(1520 * MS), 500);
        // The decoder runs one buffer ahead: a periodic position that fits
        // is no news.
        assert!(!c.event(&pos(A, 540), 1500 * MS, lat, start));
        // A stall: the packet at 1 s is heard later than the anchor says.
        assert!(c.event(&pos(A, 1000), 2200 * MS, lat, start));
        assert_eq!(c.status().position_at(2260 * MS), 1000);
        // Seek: shown at once, runs when the new audio is heard.
        assert!(c.event(&Ev::Seeked(A.into(), 30_000), 3000 * MS, lat, start));
        assert_eq!(c.status().position_at(3030 * MS), 30_000);
        assert_eq!(c.status().position_at(3160 * MS), 30_100);
        // Pause: exactly where the drained output stopped.
        assert!(c.event(&Ev::Paused(A.into(), 31_234), 4000 * MS, lat, start));
        assert_eq!(c.status().state, State::Paused);
        assert_eq!(c.status().position_at(9000 * MS), 31_234);
        // The next track: its own position from 0, the length forgotten.
        assert!(c.event(&playing(B, 0), 5000 * MS, lat, start));
        assert_eq!(c.status().track, B);
        assert_eq!(c.status().duration_ms, 0);
        assert!(c.event(&changed(B, 1000), 5100 * MS, lat, start));
        assert_eq!(c.status().position_at(9000 * MS), 1000);
        // Announced before it plays: the length comes with the track.
        assert!(!c.event(&changed(A, 2000), 5200 * MS, lat, start));
        assert!(c.event(&playing(A, 0), 5300 * MS, lat, start));
        assert_eq!(c.status().duration_ms, 2000);
        // Stopped clears everything.
        assert!(c.event(&Ev::Stopped, 6000 * MS, lat, start));
        assert_eq!(c.status().state, State::Stopped);
        assert!(c.status().track.is_empty());
    }

    #[test]
    fn periodic_positions_are_ignored_unless_playing() {
        let mut c = Clock::default();
        assert!(!c.event(&pos(A, 500), MS, None, Duration::ZERO));
        assert_eq!(c.status().state, State::Stopped);
        assert!(Ev::from_player(&PlayerEvent::VolumeChanged { volume: 3 }).is_none());
    }

    #[test]
    fn line_format() {
        let s = Status {
            state: State::Playing,
            track: format!("{A}\"\n"),
            position_ms: 12,
            at_ns: 34,
            latency_ms: 5,
            duration_ms: 6,
        };
        assert_eq!(
            s.line(),
            format!("{{\"niruspot\":1,\"state\":\"playing\",\"track\":\"{A}\",\"position_ms\":12,\"at_ns\":34,\"latency_ms\":5,\"duration_ms\":6}}\n")
        );
    }
}
