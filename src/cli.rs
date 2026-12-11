//! Command line: the subset of librespot's flags that NPLAY passes, plus a
//! few that are useful by hand. Hand-rolled to keep the binary small.
//!
//! Accepted forms: `--flag value`, `--flag=value`, `-f value`. Flags that
//! librespot has but NIRUSPOT does not need are refused with a clear message,
//! except a few harmless ones that are accepted and ignored (listed in
//! `IGNORED`), so an older NPLAY command line keeps working.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    Quiet,
    Normal,
    Verbose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// PulseAudio or PipeWire-pulse; falls back to ALSA when no server answers.
    Pulse,
    /// ALSA only.
    Alsa,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub name: String,
    pub device_type: String,
    pub bitrate: u16,
    pub cache: Option<PathBuf>,
    pub system_cache: Option<PathBuf>,
    pub backend: Backend,
    pub device: Option<String>,
    /// 0..=100
    pub initial_volume: Option<u16>,
    pub verbosity: Verbosity,
    pub enable_oauth: bool,
    pub oauth_port: u16,
    pub audio_cache: bool,
    /// `--self-test TRACK`: play the first seconds of one track and exit.
    pub self_test: Option<String>,
    pub self_test_seconds: u64,
    /// `--test-tone SECONDS`: play a 440 Hz tone through the output and exit.
    pub test_tone: Option<u64>,
    /// Volume normalisation (on by default; `--disable-volume-normalisation`).
    pub normalisation: bool,
    pub normalisation_type: NormType,
    pub normalisation_method: NormMethod,
    /// dB, -10..=10.
    pub normalisation_pregain: f64,
    /// dBFS, -10..=0: where the dynamic limiter starts (method dynamic only).
    pub normalisation_threshold: f64,
    /// Close the Spotify connection after this long without playback
    /// (seconds, 0 = never). SIGUSR1 wakes it.
    pub idle_sleep: u64,
    /// `--check-login`: log in once with the cached credentials and exit.
    pub check_login: bool,
    /// The pulse output buffer in milliseconds (0 = the server's default).
    pub output_buffer: u32,
    /// `--status-socket PATH`: the heard position as JSON lines.
    pub status_socket: Option<PathBuf>,
    /// `--test-clicks SECONDS`: a click track with scripted seeks, a pause
    /// and a track change through the output and the position clock.
    pub test_clicks: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormType {
    /// Album gain while an album plays in order, else track gain.
    Auto,
    Track,
    Album,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormMethod {
    /// One gain per track, capped by the track's peak: never clips, no
    /// extra processing per sample.
    Basic,
    /// The gain plus a soft limiter above the threshold (louder quiet
    /// tracks, costs a little CPU while playing).
    Dynamic,
}

/// Default sleep after this long without playback: 10 minutes.
pub const IDLE_SLEEP_DEFAULT: u64 = 600;

impl Default for Args {
    fn default() -> Self {
        Args {
            name: "NIRUSPOT".into(),
            device_type: "computer".into(),
            bitrate: 320,
            cache: None,
            system_cache: None,
            backend: Backend::Pulse,
            device: None,
            initial_volume: None,
            verbosity: Verbosity::Normal,
            enable_oauth: false,
            oauth_port: 5588,
            audio_cache: false,
            self_test: None,
            self_test_seconds: 8,
            test_tone: None,
            normalisation: true,
            normalisation_type: NormType::Auto,
            normalisation_method: NormMethod::Basic,
            normalisation_pregain: 0.0,
            normalisation_threshold: -2.0,
            idle_sleep: IDLE_SLEEP_DEFAULT,
            check_login: false,
            output_buffer: crate::pulse::DEFAULT_BUFFER_MS,
            status_socket: None,
            test_clicks: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Command {
    Run(Box<Args>),
    Version,
    Help,
}

/// Device types Spotify knows (librespot spelling).
pub const DEVICE_TYPES: &[&str] = &[
    "unknown",
    "computer",
    "tablet",
    "smartphone",
    "speaker",
    "tv",
    "avr",
    "stb",
    "audiodongle",
    "gameconsole",
    "castaudio",
    "castvideo",
    "automobile",
    "smartwatch",
    "chromebook",
    "carthing",
];

/// librespot flags accepted and ignored: (long, short, takes a value).
/// NIRUSPOT has no zeroconf discovery (nothing listens) and a fixed mixer.
const IGNORED: &[(&str, &str, bool)] = &[
    ("disable-discovery", "", false),
    ("zeroconf-port", "z", true),
    ("zeroconf-interface", "i", true),
    ("zeroconf-backend", "", true),
    ("mixer", "m", true),
    ("autoplay", "A", true),
    ("disable-gapless", "", false),
    ("normalisation-attack", "", true),
    ("normalisation-release", "", true),
    ("normalisation-knee", "", true),
    ("cache-size-limit", "M", true),
];

pub const USAGE: &str = "\
niruspot: a lean Spotify Connect receiver for NPLAY (built on librespot 0.8.0)

Usage: niruspot [OPTIONS]

  -n, --name NAME             device name shown in Spotify (default NIRUSPOT)
  -d, --device-type TYPE      computer, speaker, ... (default computer)
  -b, --bitrate 96|160|320    stream bitrate (default 320)
  -c, --cache DIR             cache directory (credentials when no --system-cache)
  -C, --system-cache DIR      credentials and volume (mode 0600 files)
  -B, --backend pulseaudio|alsa
                              audio output (default pulseaudio, ALSA fallback)
  -D, --device NAME           output device (pulse sink or ALSA PCM)
  -R, --initial-volume 0-100  volume at start
  -N, --enable-volume-normalisation
                              even out loudness between tracks (the default)
      --disable-volume-normalisation
                              play every track at its mastered level
      --normalisation-gain-type auto|track|album
                              auto (default): album gain while an album plays
                              in order, track gain otherwise
      --normalisation-method basic|dynamic
                              basic (default): one gain per track, capped by
                              its peak so it never clips; dynamic: a limiter
                              above the threshold instead of the cap
      --normalisation-pregain DB
                              -10 to 10 dB added to Spotify's gain (default 0)
      --normalisation-threshold DBFS
                              -10 to 0, where the dynamic limiter starts
                              (default -2)
      --idle-sleep SECONDS    close the Spotify connection after this long
                              without playback (default 600, 0 = never); the
                              device leaves Spotify's list until SIGUSR1 wakes
                              it (NPLAY does that when you press play)
      --output-buffer MS      pulse output buffer, 10 to 500 ms (default 40;
                              0 = the server's default, as librespot)
      --status-socket PATH    serve the heard position (state, track,
                              position, output latency) as JSON lines on a
                              Unix socket, mode 0600 (NPLAY uses it)
  -j, --enable-oauth          sign in with OAuth when no credentials are cached
                              (prints \"Browse to: URL\"; never opens a browser)
  -K, --oauth-port PORT       local OAuth redirect port (default 5588)
      --enable-audio-cache    keep downloaded audio under CACHE/files
      --self-test TRACK       log in, play the first seconds of TRACK (a
                              spotify:track: URI or link) without Spotify
                              Connect, report and exit
      --self-test-seconds N   how long the self-test plays (default 8)
      --test-tone SECONDS     play a quiet 440 Hz tone through the audio output
                              (no Spotify login) and exit
      --test-clicks SECONDS   play a click track (a click every second, with a
                              seek, a pause and a track change) through the
                              output and the position clock, no login; with
                              --status-socket, for timing measurements
      --check-login           log in once with the cached credentials (no
                              Connect device, nothing written) and exit: 0 ok,
                              3 rejected, 1 Spotify unreachable
  -q, --quiet                 warnings and errors only
  -v, --verbose               debug log
  -V, --version               print the version
  -h, --help                  this help

Exit status: 0 clean stop (SIGTERM, SIGINT), 2 usage, 3 not authorized or
rejected by Spotify, 1 other errors. Spotify Premium is required.
";

fn spec(long: &str) -> Option<(&'static str, bool)> {
    // (canonical long name, takes a value)
    const FLAGS: &[(&str, &str, bool)] = &[
        ("name", "n", true),
        ("device-type", "d", true),
        ("bitrate", "b", true),
        ("cache", "c", true),
        ("system-cache", "C", true),
        ("backend", "B", true),
        ("device", "D", true),
        ("initial-volume", "R", true),
        ("enable-oauth", "j", false),
        ("oauth-port", "K", true),
        ("enable-audio-cache", "", false),
        ("disable-audio-cache", "G", false),
        ("self-test", "", true),
        ("self-test-seconds", "", true),
        ("test-tone", "", true),
        ("enable-volume-normalisation", "N", false),
        ("disable-volume-normalisation", "", false),
        ("normalisation-gain-type", "", true),
        ("normalisation-method", "", true),
        ("normalisation-pregain", "", true),
        ("normalisation-threshold", "", true),
        ("idle-sleep", "", true),
        ("check-login", "", false),
        ("output-buffer", "", true),
        ("status-socket", "", true),
        ("test-clicks", "", true),
        ("quiet", "q", false),
        ("verbose", "v", false),
        ("version", "V", false),
        ("help", "h", false),
    ];
    FLAGS
        .iter()
        .chain(IGNORED.iter())
        .find(|(l, s, _)| *l == long || (!s.is_empty() && *s == long))
        .map(|(l, _, v)| (*l, *v))
}

pub fn parse<I: IntoIterator<Item = String>>(argv: I) -> Result<Command, String> {
    let mut a = Args::default();
    let mut it = argv.into_iter();
    while let Some(raw) = it.next() {
        let (key, inline) = if let Some(rest) = raw.strip_prefix("--") {
            match rest.split_once('=') {
                Some((k, v)) => (k.to_string(), Some(v.to_string())),
                None => (rest.to_string(), None),
            }
        } else if let Some(rest) = raw.strip_prefix('-').filter(|r| r.len() == 1) {
            (rest.to_string(), None)
        } else {
            return Err(format!("unexpected argument '{raw}'"));
        };
        let Some((long, takes)) = spec(&key) else {
            return Err(format!("unknown option '{raw}' (see niruspot --help)"));
        };
        let value = if takes {
            match inline {
                Some(v) => Some(v),
                None => Some(
                    it.next()
                        .ok_or_else(|| format!("option '--{long}' needs a value"))?,
                ),
            }
        } else {
            if inline.is_some() {
                return Err(format!("option '--{long}' takes no value"));
            }
            None
        };
        let v = value.unwrap_or_default();
        match long {
            "name" => {
                if v.trim().is_empty() {
                    return Err("--name must not be empty".into());
                }
                a.name = v;
            }
            "device-type" => {
                let t = v.to_ascii_lowercase();
                if !DEVICE_TYPES.contains(&t.as_str()) {
                    return Err(format!(
                        "invalid --device-type '{v}' (one of {})",
                        DEVICE_TYPES.join(", ")
                    ));
                }
                a.device_type = t;
            }
            "bitrate" => {
                a.bitrate = match v.as_str() {
                    "96" => 96,
                    "160" => 160,
                    "320" => 320,
                    _ => return Err(format!("invalid --bitrate '{v}' (96, 160 or 320)")),
                }
            }
            "cache" => a.cache = Some(nonempty_path("cache", &v)?),
            "system-cache" => a.system_cache = Some(nonempty_path("system-cache", &v)?),
            "backend" => {
                a.backend = match v.as_str() {
                    "pulseaudio" | "pulse" | "pipewire" => Backend::Pulse,
                    "alsa" => Backend::Alsa,
                    _ => return Err(format!("unsupported --backend '{v}' (pulseaudio or alsa)")),
                }
            }
            "device" => a.device = Some(v).filter(|d| !d.is_empty()),
            "initial-volume" => match v.trim().parse::<u16>() {
                Ok(n) if n <= 100 => a.initial_volume = Some(n),
                _ => return Err(format!("invalid --initial-volume '{v}' (0 to 100)")),
            },
            "enable-oauth" => a.enable_oauth = true,
            "oauth-port" => match v.parse::<u16>() {
                Ok(p) if p != 0 => a.oauth_port = p,
                _ => return Err(format!("invalid --oauth-port '{v}'")),
            },
            "self-test" => a.self_test = Some(v),
            "self-test-seconds" => match v.parse::<u64>() {
                Ok(n) if (1..=600).contains(&n) => a.self_test_seconds = n,
                _ => return Err(format!("invalid --self-test-seconds '{v}' (1 to 600)")),
            },
            "test-tone" => match v.parse::<u64>() {
                Ok(n) if (1..=60).contains(&n) => a.test_tone = Some(n),
                _ => return Err(format!("invalid --test-tone '{v}' (1 to 60 seconds)")),
            },
            "enable-volume-normalisation" => a.normalisation = true,
            "disable-volume-normalisation" => a.normalisation = false,
            "normalisation-gain-type" => {
                a.normalisation_type = match v.to_ascii_lowercase().as_str() {
                    "auto" => NormType::Auto,
                    "track" => NormType::Track,
                    "album" => NormType::Album,
                    _ => {
                        return Err(format!(
                            "invalid --normalisation-gain-type '{v}' (auto, track or album)"
                        ))
                    }
                }
            }
            "normalisation-method" => {
                a.normalisation_method = match v.to_ascii_lowercase().as_str() {
                    "basic" => NormMethod::Basic,
                    "dynamic" => NormMethod::Dynamic,
                    _ => {
                        return Err(format!(
                            "invalid --normalisation-method '{v}' (basic or dynamic)"
                        ))
                    }
                }
            }
            "normalisation-pregain" => match v.trim().parse::<f64>() {
                Ok(n) if (-10.0..=10.0).contains(&n) => a.normalisation_pregain = n,
                _ => {
                    return Err(format!(
                        "invalid --normalisation-pregain '{v}' (-10 to 10 dB)"
                    ))
                }
            },
            "normalisation-threshold" => match v.trim().parse::<f64>() {
                Ok(n) if (-10.0..=0.0).contains(&n) => a.normalisation_threshold = n,
                _ => {
                    return Err(format!(
                        "invalid --normalisation-threshold '{v}' (-10 to 0 dBFS)"
                    ))
                }
            },
            "idle-sleep" => match v.trim().parse::<u64>() {
                Ok(n) if n <= 7 * 24 * 3600 => a.idle_sleep = n,
                _ => return Err(format!("invalid --idle-sleep '{v}' (seconds, 0 = never)")),
            },
            "check-login" => a.check_login = true,
            "output-buffer" => match v.trim().parse::<u32>() {
                Ok(n) if n == 0 || (10..=500).contains(&n) => a.output_buffer = n,
                _ => {
                    return Err(format!(
                        "invalid --output-buffer '{v}' (10 to 500 ms, 0 = server default)"
                    ))
                }
            },
            "status-socket" => a.status_socket = Some(nonempty_path("status-socket", &v)?),
            "test-clicks" => match v.parse::<u64>() {
                Ok(n) if (5..=120).contains(&n) => a.test_clicks = Some(n),
                _ => return Err(format!("invalid --test-clicks '{v}' (5 to 120 seconds)")),
            },
            "enable-audio-cache" => a.audio_cache = true,
            "disable-audio-cache" => a.audio_cache = false,
            "quiet" => a.verbosity = Verbosity::Quiet,
            "verbose" => a.verbosity = Verbosity::Verbose,
            "version" => return Ok(Command::Version),
            "help" => return Ok(Command::Help),
            _ => {} // IGNORED
        }
    }
    Ok(Command::Run(Box::new(a)))
}

fn nonempty_path(flag: &str, v: &str) -> Result<PathBuf, String> {
    if v.is_empty() {
        return Err(format!("--{flag} must not be empty"));
    }
    Ok(PathBuf::from(v))
}

/// Volume 0..=100 % to librespot's 0..=65535.
pub fn volume_to_u16(pct: u16) -> u16 {
    ((pct.min(100) as u32 * u16::MAX as u32) / 100) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Command, String> {
        parse(v.iter().map(|s| s.to_string()))
    }

    fn run(v: &[&str]) -> Args {
        match p(v).unwrap() {
            Command::Run(a) => *a,
            c => panic!("not run: {c:?}"),
        }
    }

    /// The exact argv NPLAY 2.1 builds in src/spotify/local.rs spawn_locked.
    #[test]
    fn nplay_command_line() {
        let a = run(&[
            "--name",
            "NPLAY",
            "--device-type",
            "computer",
            "--bitrate",
            "320",
            "--cache",
            "/h/.local/share/nplay/spotify-local/cache",
            "--system-cache",
            "/h/.local/share/nplay/spotify-local/system-cache",
            "--backend",
            "pulseaudio",
            "--initial-volume",
            "70",
            "--quiet",
        ]);
        assert_eq!(a.name, "NPLAY");
        assert_eq!(a.device_type, "computer");
        assert_eq!(a.bitrate, 320);
        assert_eq!(
            a.system_cache.as_deref(),
            Some(std::path::Path::new(
                "/h/.local/share/nplay/spotify-local/system-cache"
            ))
        );
        assert_eq!(a.backend, Backend::Pulse);
        assert_eq!(a.initial_volume, Some(70));
        assert_eq!(a.verbosity, Verbosity::Quiet);
        assert!(!a.enable_oauth);
    }

    #[test]
    fn nplay_oauth_command_line() {
        let a = run(&[
            "--name",
            "NPLAY",
            "--cache",
            "/c",
            "--system-cache",
            "/s",
            "--backend",
            "alsa",
            "--initial-volume",
            "0",
            "--quiet",
            "--enable-oauth",
        ]);
        assert!(a.enable_oauth);
        assert_eq!(a.backend, Backend::Alsa);
        assert_eq!(a.initial_volume, Some(0));
    }

    #[test]
    fn short_and_inline_forms() {
        let a = run(&[
            "-n",
            "X",
            "--bitrate=160",
            "-R",
            "100",
            "-v",
            "-j",
            "-K",
            "8898",
        ]);
        assert_eq!(a.name, "X");
        assert_eq!(a.bitrate, 160);
        assert_eq!(a.initial_volume, Some(100));
        assert_eq!(a.verbosity, Verbosity::Verbose);
        assert!(a.enable_oauth);
        assert_eq!(a.oauth_port, 8898);
    }

    #[test]
    fn version_and_help() {
        assert_eq!(p(&["--version"]).unwrap(), Command::Version);
        assert_eq!(p(&["-V"]).unwrap(), Command::Version);
        assert_eq!(p(&["--help"]).unwrap(), Command::Help);
    }

    #[test]
    fn ignored_librespot_flags() {
        let a = run(&[
            "--disable-discovery",
            "--mixer",
            "softvol",
            "--zeroconf-port=1234",
        ]);
        assert_eq!(a.name, "NIRUSPOT");
    }

    #[test]
    fn errors_are_clear() {
        assert!(p(&["--bitrate", "128"])
            .unwrap_err()
            .contains("96, 160 or 320"));
        assert!(p(&["--initial-volume", "101"])
            .unwrap_err()
            .contains("0 to 100"));
        assert!(p(&["--backend", "rodio"])
            .unwrap_err()
            .contains("pulseaudio or alsa"));
        assert!(p(&["--device-type", "toaster"])
            .unwrap_err()
            .contains("device-type"));
        assert!(p(&["--bogus"]).unwrap_err().contains("unknown option"));
        assert!(p(&["--name"]).unwrap_err().contains("needs a value"));
        assert!(p(&["--quiet=1"]).unwrap_err().contains("takes no value"));
        assert!(p(&["stray"]).unwrap_err().contains("unexpected"));
        assert!(p(&["--username", "x"])
            .unwrap_err()
            .contains("unknown option"));
    }

    #[test]
    fn normalisation_defaults_and_flags() {
        let a = run(&[]);
        assert!(a.normalisation);
        assert_eq!(a.normalisation_type, NormType::Auto);
        assert_eq!(a.normalisation_method, NormMethod::Basic);
        assert_eq!(a.normalisation_pregain, 0.0);
        assert_eq!(a.idle_sleep, IDLE_SLEEP_DEFAULT);
        // librespot's spelling still works.
        assert!(run(&["--enable-volume-normalisation"]).normalisation);
        assert!(run(&["-N"]).normalisation);
        let a = run(&[
            "--disable-volume-normalisation",
            "--normalisation-gain-type",
            "album",
            "--normalisation-method=dynamic",
            "--normalisation-pregain",
            "-3.5",
            "--normalisation-threshold",
            "-1",
            "--idle-sleep",
            "0",
            "--normalisation-attack",
            "5",
        ]);
        assert!(!a.normalisation);
        assert_eq!(a.normalisation_type, NormType::Album);
        assert_eq!(a.normalisation_method, NormMethod::Dynamic);
        assert_eq!(a.normalisation_pregain, -3.5);
        assert_eq!(a.normalisation_threshold, -1.0);
        assert_eq!(a.idle_sleep, 0);
        assert!(p(&["--normalisation-pregain", "11"])
            .unwrap_err()
            .contains("-10 to 10"));
        assert!(p(&["--normalisation-gain-type", "loud"])
            .unwrap_err()
            .contains("auto, track or album"));
        assert!(p(&["--normalisation-threshold", "1"])
            .unwrap_err()
            .contains("-10 to 0"));
        assert!(p(&["--idle-sleep", "-1"])
            .unwrap_err()
            .contains("0 = never"));
        assert!(run(&["--check-login"]).check_login);
    }

    #[test]
    fn output_buffer_and_status_socket() {
        let a = run(&[]);
        assert_eq!(a.output_buffer, 40);
        assert!(a.status_socket.is_none());
        let a = run(&[
            "--output-buffer",
            "80",
            "--status-socket=/r/s.sock",
            "--test-clicks",
            "20",
        ]);
        assert_eq!(a.output_buffer, 80);
        assert_eq!(
            a.status_socket.as_deref(),
            Some(std::path::Path::new("/r/s.sock"))
        );
        assert_eq!(a.test_clicks, Some(20));
        assert_eq!(run(&["--output-buffer", "0"]).output_buffer, 0);
        assert!(p(&["--output-buffer", "5"])
            .unwrap_err()
            .contains("10 to 500"));
        assert!(p(&["--status-socket", ""])
            .unwrap_err()
            .contains("must not be empty"));
    }

    #[test]
    fn volume_scale() {
        assert_eq!(volume_to_u16(0), 0);
        assert_eq!(volume_to_u16(100), u16::MAX);
        assert_eq!(volume_to_u16(50), 32767);
        assert_eq!(volume_to_u16(250), u16::MAX);
    }
}
