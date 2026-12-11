//! NIRUSPOT: a lean Spotify Connect receiver for NPLAY, built on the
//! librespot crates (MIT, https://github.com/librespot-org/librespot).
//!
//! One process, no listening sockets while running (no zeroconf discovery;
//! the OAuth redirect listener on 127.0.0.1 exists only during
//! `--enable-oauth`), files created 0600/0700, credentials never logged.

mod cli;
mod clicks;
mod clock;
mod logger;
mod pulse;
mod sink;
mod status;

use cli::{Args, Command};
use librespot_connect::{ConnectConfig, Spirc};
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::DeviceType;
use librespot_core::error::ErrorKind;
use librespot_core::{Error, Session, SessionConfig};
use librespot_playback::config::{Bitrate, NormalisationMethod, NormalisationType, PlayerConfig};
use librespot_playback::mixer::{self, MixerConfig};
use librespot_playback::player::{Player, PlayerEvent};
use log::{error, info, warn};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};
use tokio::signal::unix::{signal, SignalKind};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LIBRESPOT_VERSION: &str = "0.8.0";

const EXIT_OTHER: i32 = 1;
const EXIT_USAGE: i32 = 2;
const EXIT_AUTH: i32 = 3;

/// librespot's scope list for its own client id (as the librespot binary).
const OAUTH_SCOPES: &[&str] = &[
    "app-remote-control",
    "playlist-modify",
    "playlist-modify-private",
    "playlist-modify-public",
    "playlist-read",
    "playlist-read-collaborative",
    "playlist-read-private",
    "streaming",
    "ugc-image-upload",
    "user-follow-modify",
    "user-follow-read",
    "user-library-modify",
    "user-library-read",
    "user-modify",
    "user-modify-playback-state",
    "user-modify-private",
    "user-personalized",
    "user-read-birthdate",
    "user-read-currently-playing",
    "user-read-email",
    "user-read-play-history",
    "user-read-playback-position",
    "user-read-playback-state",
    "user-read-private",
    "user-read-recently-played",
    "user-top-read",
];

const NOT_AUTHORIZED: &str = "not authorized: no cached Spotify credentials · in NPLAY: Spotify → Local playback → AUTHORIZE (or run niruspot --enable-oauth)";

fn main() {
    let cmd = match cli::parse(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("niruspot: {e}");
            std::process::exit(EXIT_USAGE);
        }
    };
    let args = match cmd {
        Command::Version => {
            // One line whose last word is the version: NIRUX checks the pinned
            // version that way. The librespot version is in --help and the log.
            println!("niruspot {VERSION}");
            return;
        }
        Command::Help => {
            print!("{}", cli::USAGE);
            return;
        }
        Command::Run(a) => *a,
    };
    // NPLAY wakes a sleeping receiver with SIGUSR1; until the receiver
    // listens for it (and in the diagnostic modes) it must not kill.
    unsafe {
        libc::signal(libc::SIGUSR1, libc::SIG_IGN);
    }
    logger::init(args.verbosity);
    if let Some(secs) = args.test_clicks {
        std::process::exit(match clicks::run(&args, secs) {
            Ok(()) => 0,
            Err(e) => {
                error!("test-clicks: {e}");
                EXIT_OTHER
            }
        });
    }
    if let Some(secs) = args.test_tone {
        std::process::exit(
            match sink::test_tone(args.backend, args.device.clone(), args.output_buffer, secs) {
                Ok(()) => 0,
                Err(e) => {
                    error!("test-tone: {e}");
                    EXIT_OTHER
                }
            },
        );
    }
    // Credentials, volume and lock files: owner only.
    unsafe {
        libc::umask(0o077);
    }
    std::process::exit(match run(args) {
        Ok(()) => 0,
        Err((code, msg)) => {
            error!("{msg}");
            code
        }
    });
}

type Fail = (i32, String);

fn fail(code: i32, msg: impl Into<String>) -> Fail {
    (code, msg.into())
}

/// SHA-1 of the name, hex: the same device id as the librespot binary, so
/// Spotify keeps seeing one device when NPLAY switches engines.
fn device_id(name: &str) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(name.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn private_dir(p: &Path) -> Result<(), Fail> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| fail(EXIT_OTHER, format!("cannot create {}: {e}", p.display())))?;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    Ok(())
}

/// One receiver per credentials directory. Waits up to 3 s, because NPLAY
/// may still be stopping the previous one.
fn single_instance(dir: &Path) -> Result<File, Fail> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let p = dir.join("niruspot.lock");
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&p)
        .map_err(|e| fail(EXIT_OTHER, format!("cannot open {}: {e}", p.display())))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(f);
        }
        if Instant::now() >= deadline {
            return Err(fail(
                EXIT_OTHER,
                format!(
                    "another niruspot is already running for {} · stop it first",
                    dir.display()
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Make sure the cached credentials stay private even when an older engine
/// wrote them with a wider mode.
fn tighten(cred_dir: Option<&Path>) {
    use std::os::unix::fs::PermissionsExt;
    if let Some(d) = cred_dir {
        let p = d.join("credentials.json");
        if let Ok(m) = std::fs::metadata(&p) {
            if m.permissions().mode() & 0o077 != 0 {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

fn oauth(client_id: &str, port: u16) -> Result<Credentials, Fail> {
    info!("authorization: waiting for the browser consent");
    let client = librespot_oauth::OAuthClientBuilder::new(
        client_id,
        &format!("http://127.0.0.1:{port}/login"),
        OAUTH_SCOPES.to_vec(),
    )
    .with_custom_message("NIRUSPOT is authorized. You can close this tab and return to NPLAY.")
    .build()
    .map_err(|e| fail(EXIT_AUTH, format!("authorization could not start: {e}")))?;
    // Prints "Browse to: URL" on stdout (NPLAY reads it from the log and
    // opens the browser itself). Blocks until the redirect arrives.
    let token = client
        .get_access_token()
        .map_err(|e| fail(EXIT_AUTH, format!("authorization failed: {e}")))?;
    info!("authorization: token received");
    Ok(Credentials::with_access_token(token.access_token))
}

/// Login errors that a retry cannot fix.
fn auth_failure(e: &Error) -> Option<String> {
    let text = format!("{e:?}");
    if text.contains("PremiumAccountRequired") {
        return Some("Spotify Premium is required for local playback".into());
    }
    if e.kind == ErrorKind::PermissionDenied || text.contains("BadCredentials") {
        return Some(format!(
            "Spotify rejected the cached credentials ({e}) · authorize again: Spotify → Local playback → AUTHORIZE"
        ));
    }
    None
}

struct Engine {
    args: Args,
    session_config: SessionConfig,
    connect_config: ConnectConfig,
    cache: Option<Cache>,
    cred_dir: Option<PathBuf>,
}

fn run(args: Args) -> Result<(), Fail> {
    let cred_dir = args.system_cache.clone().or_else(|| args.cache.clone());
    for d in [&args.cache, &args.system_cache].into_iter().flatten() {
        private_dir(d)?;
    }
    let _lock = match &cred_dir {
        // A login check runs beside the receiver and writes nothing.
        Some(_) if args.check_login => None,
        Some(d) => Some(single_instance(d)?),
        None => {
            warn!("no --cache/--system-cache: credentials are not kept");
            None
        }
    };
    tighten(cred_dir.as_deref());
    let audio_dir = if args.audio_cache {
        args.cache.as_ref().map(|c| c.join("files"))
    } else {
        None
    };
    info!("niruspot {VERSION} on librespot {LIBRESPOT_VERSION}");
    let cache = Cache::new(cred_dir.clone(), cred_dir.clone(), audio_dir, None)
        .map_err(|e| fail(EXIT_OTHER, format!("cannot use the cache: {e}")))?;

    let session_config = SessionConfig {
        device_id: device_id(&args.name),
        ..SessionConfig::default()
    };

    let credentials = match cache.credentials() {
        Some(c) => {
            info!("using cached credentials");
            c
        }
        None if args.enable_oauth && !args.check_login => {
            oauth(&session_config.client_id, args.oauth_port)?
        }
        None => return Err(fail(EXIT_AUTH, NOT_AUTHORIZED)),
    };
    if args.enable_oauth && cache.credentials().is_some() {
        info!("--enable-oauth ignored: credentials are cached");
    }

    let initial_volume = args
        .initial_volume
        .map(cli::volume_to_u16)
        .or_else(|| cache.volume())
        .unwrap_or(ConnectConfig::default().initial_volume);
    let connect_config = ConnectConfig {
        name: args.name.clone(),
        device_type: DeviceType::from_str(&args.device_type).unwrap_or(DeviceType::Computer),
        initial_volume,
        ..ConnectConfig::default()
    };

    // Two workers are plenty: decoding runs on librespot's player thread.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("niruspot-rt")
        .enable_all()
        .build()
        .map_err(|e| fail(EXIT_OTHER, format!("runtime: {e}")))?;
    let engine = Engine {
        args,
        session_config,
        connect_config,
        cache: Some(cache),
        cred_dir,
    };
    let res = if engine.args.check_login {
        rt.block_on(engine.check_login(credentials))
    } else {
        match engine.args.self_test.clone() {
            Some(uri) => rt.block_on(engine.self_test(credentials, &uri)),
            None => rt.block_on(engine.serve(credentials)),
        }
    };
    // Do not wait for stray tasks (a hanging HTTP request) on the way out.
    rt.shutdown_timeout(Duration::from_millis(200));
    res
}

/// How often the player reports its position while a status socket is
/// served (the clock corrects itself from these).
const POSITION_INTERVAL: Duration = Duration::from_millis(250);

/// CLOCK_MONOTONIC in nanoseconds (the clock NPLAY reads too).
pub fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// The position clock and its readers, fed with the player's events.
pub struct Positions {
    clock: clock::Clock,
    timing: std::sync::Arc<pulse::Timing>,
    server: Option<status::StatusServer>,
}

impl Positions {
    pub fn new(args: &Args, timing: std::sync::Arc<pulse::Timing>) -> Result<Positions, Fail> {
        let server = match &args.status_socket {
            Some(p) => Some(status::StatusServer::bind(p).map_err(|e| fail(EXIT_OTHER, e))?),
            None => None,
        };
        Ok(Positions {
            clock: clock::Clock::default(),
            timing,
            server,
        })
    }

    pub fn wanted(&self) -> bool {
        self.server.is_some()
    }

    pub fn event(&mut self, ev: &PlayerEvent) {
        let Some(server) = &self.server else { return };
        let Some(e) = clock::Ev::from_player(ev) else {
            return;
        };
        if self.clock.event(
            &e,
            monotonic_ns(),
            self.timing.latency(),
            self.timing.start_latency(),
        ) {
            server.publish(self.clock.status());
        }
    }

    pub fn clock_event(&mut self, e: &clock::Ev) {
        let Some(server) = &self.server else { return };
        if self.clock.event(
            e,
            monotonic_ns(),
            self.timing.latency(),
            self.timing.start_latency(),
        ) {
            server.publish(self.clock.status());
        }
    }
}

/// The player settings: bitrate and volume normalisation.
fn player_config(args: &Args) -> PlayerConfig {
    let d = PlayerConfig::default();
    PlayerConfig {
        position_update_interval: args.status_socket.as_ref().map(|_| POSITION_INTERVAL),
        bitrate: Bitrate::from_str(&args.bitrate.to_string()).unwrap_or_default(),
        normalisation: args.normalisation,
        normalisation_type: match args.normalisation_type {
            cli::NormType::Auto => NormalisationType::Auto,
            cli::NormType::Track => NormalisationType::Track,
            cli::NormType::Album => NormalisationType::Album,
        },
        normalisation_method: match args.normalisation_method {
            cli::NormMethod::Basic => NormalisationMethod::Basic,
            cli::NormMethod::Dynamic => NormalisationMethod::Dynamic,
        },
        normalisation_pregain_db: args.normalisation_pregain,
        normalisation_threshold_dbfs: args.normalisation_threshold,
        ..d
    }
}

fn normalisation_line(args: &Args) -> String {
    if !args.normalisation {
        return "volume normalisation off".into();
    }
    format!(
        "volume normalisation {:?}/{:?}, pregain {:+.1} dB",
        args.normalisation_type, args.normalisation_method, args.normalisation_pregain
    )
    .to_lowercase()
}

/// While NIRUSPOT sleeps this file exists beside the credentials, so NPLAY
/// knows to wake it (SIGUSR1) before it sends play.
pub const ASLEEP_FILE: &str = "niruspot.asleep";

fn mark_asleep(dir: Option<&Path>, asleep: bool) {
    if let Some(d) = dir {
        let p = d.join(ASLEEP_FILE);
        if asleep {
            let _ = std::fs::write(&p, format!("{}\n", std::process::id()));
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Whether playback is going on, from the player's events. Anything but
/// playing counts as idle; every event restarts the idle clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Activity {
    Playing,
    Idle,
}

fn activity_after(ev: &PlayerEvent, before: Activity) -> Activity {
    match ev {
        PlayerEvent::Playing { .. } => Activity::Playing,
        PlayerEvent::Paused { .. }
        | PlayerEvent::Stopped { .. }
        | PlayerEvent::Unavailable { .. } => Activity::Idle,
        // Loading, seeking, track changes, volume: the state stays.
        _ => before,
    }
}

/// `spotify:track:ID`, an open.spotify.com track link or a bare base62 id.
fn track_uri(s: &str) -> Option<librespot_core::SpotifyUri> {
    let s = s.trim();
    let id = s
        .strip_prefix("spotify:track:")
        .or_else(|| {
            s.split("open.spotify.com/track/")
                .nth(1)
                .map(|r| r.split(['?', '/']).next().unwrap_or(r))
        })
        .unwrap_or(s);
    let id = librespot_core::SpotifyId::from_base62(id).ok()?;
    Some(librespot_core::SpotifyUri::Track { id })
}

/// Reconnect delays: 1, 2, 4 ... 60 s; back to 1 s after a minute connected.
struct Backoff {
    next: Duration,
}

impl Backoff {
    const MAX: Duration = Duration::from_secs(60);
    fn new() -> Self {
        Backoff {
            next: Duration::from_secs(1),
        }
    }
    fn take(&mut self) -> Duration {
        let d = self.next;
        self.next = (self.next * 2).min(Self::MAX);
        d
    }
    fn reset(&mut self) {
        self.next = Duration::from_secs(1);
    }
}

impl Engine {
    async fn serve(self, mut credentials: Credentials) -> Result<(), Fail> {
        let mut sigterm =
            signal(SignalKind::terminate()).map_err(|e| fail(EXIT_OTHER, e.to_string()))?;
        let mut sigint =
            signal(SignalKind::interrupt()).map_err(|e| fail(EXIT_OTHER, e.to_string()))?;
        let mut sighup =
            signal(SignalKind::hangup()).map_err(|e| fail(EXIT_OTHER, e.to_string()))?;

        let mixer = mixer::find(Some("softvol"))
            .ok_or_else(|| fail(EXIT_OTHER, "softvol mixer missing"))?(
            MixerConfig::default()
        )
        .map_err(|e| fail(EXIT_OTHER, format!("mixer: {e}")))?;

        let mut sigusr1 =
            signal(SignalKind::user_defined1()).map_err(|e| fail(EXIT_OTHER, e.to_string()))?;
        let player_config = player_config(&self.args);
        info!("{}", normalisation_line(&self.args));
        let idle_sleep = match self.args.idle_sleep {
            0 => None,
            n => Some(Duration::from_secs(n)),
        };
        mark_asleep(self.cred_dir.as_deref(), false);
        let backend = self.args.backend;
        let device = self.args.device.clone();
        let buffer = self.args.output_buffer;
        let timing = pulse::Timing::new(buffer);
        // Fail fast on a build without the requested backend.
        sink::Output::new(backend, device.clone(), buffer, timing.clone())
            .map_err(|e| fail(EXIT_USAGE, e))?;
        let mut positions = Positions::new(&self.args, timing.clone())?;

        let mut session = Session::new(self.session_config.clone(), self.cache.clone());
        let player = Player::new(
            player_config,
            session.clone(),
            mixer.get_soft_volume(),
            move || {
                Box::new(
                    sink::Output::new(backend, device, buffer, timing)
                        .expect("audio backend checked at start"),
                )
            },
        );

        // Player events: idle tracking, and the channel closes when the
        // player thread dies (no polling for that).
        let mut events = player.get_player_event_channel();
        let mut backoff = Backoff::new();
        let mut first = true;
        loop {
            if session.is_invalid() {
                session = Session::new(self.session_config.clone(), self.cache.clone());
                player.set_session(session.clone());
            }
            // After the first login the reusable credentials are in the cache;
            // an OAuth access token would expire within the hour.
            if let Some(c) = self.cache.as_ref().and_then(Cache::credentials) {
                credentials = c;
            }
            // Spirc sets the mixer to its initial volume: after a reconnect
            // or a nap that is the volume the user had.
            let mut connect_config = self.connect_config.clone();
            if !first {
                connect_config.initial_volume = mixer.volume();
            }
            let connect = Spirc::new(
                connect_config,
                session.clone(),
                credentials.clone(),
                player.clone(),
                mixer.clone(),
            );
            let started = Instant::now();
            let attempt = tokio::select! {
                r = connect => Some(r),
                _ = sigterm.recv() => None,
                _ = sigint.recv() => None,
            };
            let Some(attempt) = attempt else {
                info!("stopping (signal during connect)");
                player.stop();
                return Ok(());
            };
            let (spirc, task) = match attempt {
                Ok(x) => x,
                Err(e) => {
                    if let Some(msg) = auth_failure(&e) {
                        return Err(fail(EXIT_AUTH, msg));
                    }
                    let d = backoff.take();
                    warn!("cannot reach Spotify ({e}) · retrying in {}s", d.as_secs());
                    if !session.is_invalid() {
                        session.shutdown();
                    }
                    if self.sleep_or_signal(d, &mut sigterm, &mut sigint).await {
                        player.stop();
                        return Ok(());
                    }
                    continue;
                }
            };
            tighten(self.cred_dir.as_deref());
            if first {
                info!(
                    "ready: Spotify Connect device \"{}\"",
                    self.connect_config.name
                );
                first = false;
            } else {
                info!("reconnected to Spotify");
            }
            let mut task = Box::pin(task);
            enum Why {
                Stop,
                Lost,
                PlayerDied,
                Sleep,
            }
            // A fresh connection starts idle: nothing plays until Spotify
            // says so.
            let mut activity = Activity::Idle;
            let mut idle_since = Instant::now();
            let why = loop {
                let nap = async {
                    match (idle_sleep, activity) {
                        (Some(d), Activity::Idle) => {
                            tokio::time::sleep_until((idle_since + d).into()).await
                        }
                        _ => std::future::pending().await,
                    }
                };
                tokio::select! {
                    _ = &mut task => break Why::Lost,
                    _ = sigterm.recv() => break Why::Stop,
                    _ = sigint.recv() => break Why::Stop,
                    _ = sighup.recv() => info!("SIGHUP ignored (use SIGTERM to stop)"),
                    _ = sigusr1.recv() => {}
                    ev = events.recv() => match ev {
                        Some(ev) => {
                            positions.event(&ev);
                            activity = activity_after(&ev, activity);
                            idle_since = Instant::now();
                        }
                        None => break Why::PlayerDied,
                    },
                    _ = nap => break Why::Sleep,
                }
            };
            match why {
                Why::Stop => {
                    info!("stopping");
                    // Leave Spotify cleanly (the device disappears at once),
                    // but never take longer than NPLAY's 3 s grace period.
                    let _ = spirc.shutdown();
                    let _ = tokio::time::timeout(Duration::from_millis(1500), &mut task).await;
                    player.stop();
                    session.shutdown();
                    return Ok(());
                }
                Why::PlayerDied => {
                    let _ = spirc.shutdown();
                    return Err(fail(EXIT_OTHER, "the audio player stopped unexpectedly"));
                }
                Why::Sleep => {
                    // Leave Spotify like at a stop; the audio output is
                    // already closed (librespot stops the sink on pause).
                    let _ = spirc.shutdown();
                    let _ = tokio::time::timeout(Duration::from_millis(1500), &mut task).await;
                    player.stop();
                    session.shutdown();
                    drop(task);
                    positions.clock_event(&clock::Ev::Stopped);
                    mark_asleep(self.cred_dir.as_deref(), true);
                    info!(
                        "asleep: no playback for {} s, Spotify connection closed · SIGUSR1 (play in NPLAY) wakes it",
                        idle_sleep.map(|d| d.as_secs()).unwrap_or(0)
                    );
                    let woke = tokio::select! {
                        _ = sigusr1.recv() => true,
                        _ = sigterm.recv() => false,
                        _ = sigint.recv() => false,
                    };
                    mark_asleep(self.cred_dir.as_deref(), false);
                    if !woke {
                        info!("stopping");
                        return Ok(());
                    }
                    info!("waking: connecting to Spotify");
                    backoff.reset();
                    // Drop player events from before the nap.
                    while events.try_recv().is_ok() {}
                }
                Why::Lost => {
                    if started.elapsed() > Duration::from_secs(60) {
                        backoff.reset();
                    }
                    let d = backoff.take();
                    warn!(
                        "connection to Spotify lost · reconnecting in {}s",
                        d.as_secs()
                    );
                    if !session.is_invalid() {
                        session.shutdown();
                    }
                    if self.sleep_or_signal(d, &mut sigterm, &mut sigint).await {
                        player.stop();
                        return Ok(());
                    }
                }
            }
        }
    }

    /// `--check-login`: one login with the cached credentials under this
    /// device id; no Connect device appears, nothing is written.
    async fn check_login(self, credentials: Credentials) -> Result<(), Fail> {
        let session = Session::new(self.session_config.clone(), None);
        let t0 = Instant::now();
        let r = tokio::time::timeout(Duration::from_secs(20), session.connect(credentials, false))
            .await;
        let res = match r {
            Err(_) => Err(fail(
                EXIT_OTHER,
                "check-login: Spotify did not answer within 20 s",
            )),
            Ok(Err(e)) => Err(match auth_failure(&e) {
                Some(m) => fail(EXIT_AUTH, format!("check-login: {m}")),
                None => fail(
                    EXIT_OTHER,
                    format!("check-login: cannot reach Spotify ({e})"),
                ),
            }),
            Ok(Ok(())) => {
                println!(
                    "check-login: ok ({} ms, device id {}…)",
                    t0.elapsed().as_millis(),
                    &self.session_config.device_id[..8]
                );
                Ok(())
            }
        };
        if !session.is_invalid() {
            session.shutdown();
        }
        res
    }

    /// `--self-test TRACK`: log in, play the first seconds of one track
    /// through the normal output (no Spotify Connect, so no other device is
    /// taken over), report and exit.
    async fn self_test(self, credentials: Credentials, track: &str) -> Result<(), Fail> {
        let uri = track_uri(track)
            .ok_or_else(|| fail(EXIT_USAGE, format!("--self-test: not a track: {track}")))?;
        let secs = self.args.self_test_seconds;
        let session = Session::new(self.session_config.clone(), self.cache.clone());
        let t0 = Instant::now();
        if let Err(e) = session.connect(credentials, true).await {
            return Err(match auth_failure(&e) {
                Some(m) => fail(EXIT_AUTH, m),
                None => fail(EXIT_OTHER, format!("self-test: cannot reach Spotify ({e})")),
            });
        }
        tighten(self.cred_dir.as_deref());
        println!("self-test: logged in ({} ms)", t0.elapsed().as_millis());
        let mixer = mixer::find(Some("softvol")).expect("softvol")(MixerConfig::default())
            .map_err(|e| fail(EXIT_OTHER, format!("mixer: {e}")))?;
        mixer.set_volume(self.connect_config.initial_volume);
        let backend = self.args.backend;
        let device = self.args.device.clone();
        let buffer = self.args.output_buffer;
        let timing = pulse::Timing::new(buffer);
        let mut positions = Positions::new(&self.args, timing.clone())?;
        let player_config = player_config(&self.args);
        println!("self-test: {}", normalisation_line(&self.args));
        let player = Player::new(
            player_config,
            session.clone(),
            mixer.get_soft_volume(),
            move || Box::new(sink::Output::new(backend, device, buffer, timing).expect("backend")),
        );
        let mut events = player.get_player_event_channel();
        let t1 = Instant::now();
        player.load(uri, true, 0);
        let deadline = tokio::time::sleep(Duration::from_secs(20));
        tokio::pin!(deadline);
        let res = loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    Some(ev @ PlayerEvent::Playing { .. }) => {
                        positions.event(&ev);
                        println!("self-test: playing after {} ms", t1.elapsed().as_millis());
                        break Ok(());
                    }
                    Some(PlayerEvent::Unavailable { .. }) => break Err(fail(EXIT_OTHER, "self-test: track unavailable")),
                    Some(ev) => positions.event(&ev),
                    None => break Err(fail(EXIT_OTHER, "self-test: player stopped")),
                },
                _ = &mut deadline => break Err(fail(EXIT_OTHER, "self-test: no playback within 20 s")),
            }
        };
        if res.is_ok() {
            let end = tokio::time::sleep(Duration::from_secs(secs));
            tokio::pin!(end);
            loop {
                tokio::select! {
                    _ = &mut end => break,
                    ev = events.recv() => match ev {
                        Some(ev) if positions.wanted() && !matches!(ev, PlayerEvent::Paused { .. } | PlayerEvent::EndOfTrack { .. }) => positions.event(&ev),
                        Some(PlayerEvent::Paused { .. }) => {
                            player.stop();
                            session.shutdown();
                            return Err(fail(EXIT_OTHER, "self-test: playback paused (audio output failed, see log)"));
                        }
                        Some(PlayerEvent::EndOfTrack { .. }) | None => break,
                        Some(_) => {}
                    },
                }
            }
            println!("self-test: ok ({secs} s played)");
        }
        player.stop();
        session.shutdown();
        res
    }

    /// True when a stop signal arrived while waiting.
    async fn sleep_or_signal(
        &self,
        d: Duration,
        sigterm: &mut tokio::signal::unix::Signal,
        sigint: &mut tokio::signal::unix::Signal,
    ) -> bool {
        tokio::select! {
            _ = tokio::time::sleep(d) => false,
            _ = sigterm.recv() => { info!("stopping"); true }
            _ = sigint.recv() => { info!("stopping"); true }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_matches_librespot() {
        // librespot: HEXLOWER(sha1(name))
        assert_eq!(device_id("NPLAY"), {
            use sha1::{Digest, Sha1};
            let d = Sha1::digest(b"NPLAY");
            d.iter().map(|b| format!("{b:02x}")).collect::<String>()
        });
        assert_eq!(device_id("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn track_uris() {
        let want = track_uri("spotify:track:4uLU6hMCjMI75M1A2tKUQC").unwrap();
        assert_eq!(track_uri("4uLU6hMCjMI75M1A2tKUQC").unwrap(), want);
        assert_eq!(
            track_uri("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=x").unwrap(),
            want
        );
        assert!(track_uri("spotify:album:nope!").is_none());
    }

    #[test]
    fn only_playing_keeps_it_awake() {
        use librespot_core::SpotifyUri;
        let uri = track_uri("4uLU6hMCjMI75M1A2tKUQC").unwrap();
        let playing = PlayerEvent::Playing {
            play_request_id: 1,
            track_id: uri.clone(),
            position_ms: 0,
        };
        let paused = PlayerEvent::Paused {
            play_request_id: 1,
            track_id: uri.clone(),
            position_ms: 10,
        };
        let stopped = PlayerEvent::Stopped {
            play_request_id: 1,
            track_id: uri.clone(),
        };
        let volume = PlayerEvent::VolumeChanged { volume: 1 };
        let _: Option<SpotifyUri> = None;
        assert_eq!(activity_after(&playing, Activity::Idle), Activity::Playing);
        assert_eq!(
            activity_after(&volume, Activity::Playing),
            Activity::Playing
        );
        assert_eq!(activity_after(&paused, Activity::Playing), Activity::Idle);
        assert_eq!(activity_after(&volume, Activity::Idle), Activity::Idle);
        assert_eq!(activity_after(&stopped, Activity::Playing), Activity::Idle);
    }

    #[test]
    fn normalisation_reaches_the_player() {
        let a = match cli::parse(Vec::<String>::new()).unwrap() {
            Command::Run(a) => *a,
            _ => unreachable!(),
        };
        let c = player_config(&a);
        assert!(c.normalisation);
        assert_eq!(c.normalisation_type, NormalisationType::Auto);
        assert_eq!(c.normalisation_method, NormalisationMethod::Basic);
        assert_eq!(c.normalisation_pregain_db, 0.0);
        assert_eq!(
            normalisation_line(&a),
            "volume normalisation auto/basic, pregain +0.0 db"
        );
        let off = Args {
            normalisation: false,
            ..a
        };
        assert!(!player_config(&off).normalisation);
    }

    #[test]
    fn asleep_marker() {
        let d = std::env::temp_dir().join(format!("niruspot-asleep-{}", std::process::id()));
        private_dir(&d).unwrap();
        mark_asleep(Some(&d), true);
        assert!(d.join(ASLEEP_FILE).exists());
        mark_asleep(Some(&d), false);
        assert!(!d.join(ASLEEP_FILE).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let mut b = Backoff::new();
        let v: Vec<u64> = (0..8).map(|_| b.take().as_secs()).collect();
        assert_eq!(v, vec![1, 2, 4, 8, 16, 32, 60, 60]);
        b.reset();
        assert_eq!(b.take().as_secs(), 1);
    }

    #[test]
    fn single_instance_lock() {
        let d = std::env::temp_dir().join(format!("niruspot-lock-{}", std::process::id()));
        private_dir(&d).unwrap();
        let a = single_instance(&d).unwrap();
        let t = Instant::now();
        assert!(single_instance(&d).is_err());
        assert!(t.elapsed() >= Duration::from_secs(3));
        drop(a);
        assert!(single_instance(&d).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
