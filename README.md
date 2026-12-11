# NIRUSPOT

A lean, fast Spotify Connect receiver for [NPLAY](https://github.com/nirucon/nplay),
built on the [librespot](https://github.com/librespot-org/librespot) crates.
It is the engine behind NPLAY's local Spotify playback on Arch, Debian and Void
alike, and part of the NIRUX suite (`nirux update` installs it together with
NPLAY).

One small program, `niruspot`, that:

- shows up as a Spotify Connect device (NPLAY names it `NPLAY`) and plays
  through PulseAudio or PipeWire-pulse, with ALSA as the fallback;
- accepts the librespot command line that NPLAY uses, so NPLAY runs it as a
  drop-in for `librespot` (NPLAY 2.1.1 and later prefer it);
- keeps nothing open to the network: no zeroconf discovery, no listening port
  (a 127.0.0.1 listener exists only while you authorize it once);
- evens out the loudness between tracks (volume normalisation, on by
  default) without ever clipping a loud master;
- sleeps after a long pause: it leaves Spotify and waits without any network
  traffic or wakeups until NPLAY wakes it at the next play, and it closes the
  audio output whenever it is paused, so PipeWire can suspend the device;
- reconnects by itself when Spotify drops the connection (1, 2, 4 ... 60 s
  backoff) and stops cleanly on SIGTERM, leaving Spotify at once so no device
  lingers and no audio plays twice;
- writes its credentials and lock files with mode 0600 (directories 0700) and
  never logs credentials or tokens;
- ends with one clear error line and a meaningful exit status that NPLAY shows.

**Unofficial client.** NIRUSPOT is not made or endorsed by Spotify. Like
librespot, it uses Spotify's undocumented protocol and needs a **Spotify
Premium** account. It stands exactly where librespot stands: use it with your
own account, for your own listening.

## Size and cost

Measured on othala (Debian 13, x86_64) against a stock librespot 0.8.0 built
with the same audio backends (pulseaudio, alsa) and zeroconf discovery as
librespot runs by default:

| | NIRUSPOT 0.1.0 | librespot 0.8.0 |
|---|---|---|
| Binary (stripped) | 6.2 MB | 15.5 MB |
| Download (gzip -9) | 3.0 MB | 6.3 MB |
| RSS / PSS waiting for authorization | 7.1 / 3.5 MB | 10.6 / 6.7 MB |
| Threads waiting for authorization | 1 | 2 |
| Listening sockets | 127.0.0.1:5588 during authorization only | mDNS 5353 + a zeroconf TCP port, always |

The binary is built with LTO, one codegen unit, `panic = "abort"`, stripped and
optimised for size, except the audio path (decryption, Vorbis decoding,
conversion, volume), which keeps full optimisation.

## How NPLAY uses it

NPLAY starts `niruspot` (or `librespot` when NIRUSPOT is absent, or when
`spotify_local_engine = librespot`) with:

```
niruspot --name "NPLAY othala" --device-type computer --bitrate 320 \
  --cache ~/.local/share/nplay/spotify-local/cache \
  --system-cache ~/.local/share/nplay/spotify-local/system-cache \
  --backend pulseaudio --initial-volume 70 --quiet \
  --enable-volume-normalisation --normalisation-gain-type auto \
  --normalisation-pregain 0 --idle-sleep 600
```

(NPLAY 2.2 names the device after the machine, so every machine is its own
Spotify Connect device and a NIRULINK handoff can move playback between
them.)

and controls playback through the Spotify Web API. NPLAY 2.3 adds
`--status-socket` (in its private runtime directory) and `--output-buffer 40`
when NIRUSPOT is 0.3.0 or newer: it then shows the position the receiver
reports, which is what you hear, rather than the Web API's (see
[docs/STATUS.md](docs/STATUS.md)).

The first time, NPLAY's
Spotify → Local playback → AUTHORIZE adds `--enable-oauth`: NIRUSPOT prints
`Browse to: https://accounts.spotify.com/authorize?...`, NPLAY opens that page,
and after your consent the reusable credentials are cached in
`system-cache/credentials.json` (0600). Credentials that librespot cached there
before keep working unchanged, and the device id is the same as librespot's
(SHA-1 of the name), so Spotify sees one device per name.

## Command line

```
-n, --name NAME             device name shown in Spotify (default NIRUSPOT)
-d, --device-type TYPE      computer, speaker, ... (default computer)
-b, --bitrate 96|160|320    stream bitrate (default 320)
-c, --cache DIR             cache directory (credentials when no --system-cache)
-C, --system-cache DIR      credentials and volume (mode 0600 files)
-B, --backend pulseaudio|alsa
                            audio output (default pulseaudio, ALSA fallback)
-D, --device NAME           output device (pulse sink or ALSA PCM)
-R, --initial-volume 0-100  volume at start
-N, --enable-volume-normalisation   (the default)
    --disable-volume-normalisation
    --normalisation-gain-type auto|track|album   (default auto)
    --normalisation-method basic|dynamic         (default basic)
    --normalisation-pregain DB                   (-10 to 10, default 0)
    --normalisation-threshold DBFS               (dynamic only, default -2)
    --idle-sleep SECONDS        sleep after this long without playback
                                (default 600, 0 = never); SIGUSR1 wakes it
    --output-buffer MS          pulse output buffer, 10 to 500 ms (default 40;
                                0 = the server's default, as librespot)
    --status-socket PATH        the heard position as JSON lines on a Unix
                                socket, mode 0600 (docs/STATUS.md)
-j, --enable-oauth          sign in with OAuth when no credentials are cached
-K, --oauth-port PORT       local OAuth redirect port (default 5588)
    --enable-audio-cache    keep downloaded audio under CACHE/files
    --self-test TRACK       log in, play the first seconds of TRACK without
                            Spotify Connect (no other device is taken over)
    --test-tone SECONDS     play a quiet 440 Hz tone (no Spotify login)
    --test-clicks SECONDS   a click track with a seek, a pause and a track
                            change through the output and the position
                            clock (no login; timing measurements)
    --check-login           sign in once with the cached login (no Connect
                            device, nothing written) and exit 0, 3 or 1
-q, --quiet / -v, --verbose
-V, --version / -h, --help
```

Some librespot flags are accepted and ignored so older command lines keep
working: `--disable-discovery`, `--zeroconf-port`, `--zeroconf-interface`,
`--zeroconf-backend`, `--mixer`, `--autoplay`, `--disable-gapless`,
`--cache-size-limit`, `--normalisation-attack`, `--normalisation-release`,
`--normalisation-knee`. Anything else is refused with a
clear message (exit 2). The audio cache is off by default: tracks stream and
nothing grows on disk.

Exit status: 0 clean stop (SIGTERM, SIGINT), 1 other errors, 2 usage,
3 Spotify needs a new authorization (no or rejected credentials, or no
Premium).

## Position and latency

The audio goes to PulseAudio or PipeWire-pulse through NIRUSPOT's own output
with a 40 ms buffer (librespot's asks for the server's default: about 145 ms
plus a 105 ms node latency on PipeWire, which also makes the whole audio graph
run in 105 ms blocks). After every write it measures how long the newest
sample takes to be heard, and the position it serves on `--status-socket`
is corrected by that: within a few milliseconds of what reaches the sink,
also right after a seek, a pause, a resume and a change of track.
[docs/LATENCY.md](docs/LATENCY.md) has the measurements; `--output-buffer`
changes the buffer (NPLAY: `spotify_local_output_buffer`).

## Volume normalisation

Spotify ships loudness data with every track. NIRUSPOT uses it by default, so
a quiet folk record and a loud modern master play at about the same level:

- `--normalisation-gain-type auto` (default) uses the album gain while an
  album plays in order, so the album keeps its own dynamics between songs,
  and the track gain for playlists, shuffle and radio. `track` and `album`
  force one of them.
- `--normalisation-method basic` (default) applies one gain per track and
  caps it by the track's peak: a track is never raised into clipping, and
  nothing extra runs per sample. `dynamic` lets the gain go higher and runs a
  soft limiter above `--normalisation-threshold` (default -2 dBFS) instead.
- `--normalisation-pregain` adds -10 to 10 dB to Spotify's gain (default 0,
  Spotify's "normal" level). With `basic` a higher pregain still never clips.

NPLAY turns it on and off with its own `normalization` setting (the same
switch as for local files) and passes `normalization_mode` and
`spotify_normalization_pregain`.

## Sleeping when nothing plays

A Spotify Connect device has to keep a connection to Spotify open to be
seen by other apps, and that means a little network traffic and a few
wakeups a minute even while paused. NIRUSPOT therefore sleeps after a long
pause: after `--idle-sleep` seconds without playback (NPLAY's
`spotify_local_sleep_after`, 10 minutes by default) it leaves Spotify,
closes the connection and then only waits for signals: no traffic, no
timers, zero wakeups. While it sleeps `niruspot.asleep` (its pid) sits in the
credentials folder, and the device is not in Spotify's device list.

SIGUSR1 wakes it: it reconnects with the cached login in about a second and
the device is back, with the volume it had. NPLAY does that by itself when
you press play (or seek, change the volume and so on), so nothing changes in
use. From a phone you only see the device while it is awake; set
`--idle-sleep 0` (NPLAY: `spotify_local_sleep_after = 0`) to keep it
reachable at all times.

The audio output is closed whenever playback pauses (also before the sleep),
so PipeWire or PulseAudio can suspend the sound card.

## Diagnostics

```
niruspot --test-tone 2                     # is the audio output working?
niruspot --system-cache ~/.local/share/nplay/spotify-local/system-cache \
  --self-test spotify:track:4uLU6hMCjMI75M1A2tKUQC   # login + real playback
```

`--check-login` signs in once with the cached login under the given
`--name` (another device id) and exits: 0 ok, 3 refused, 1 Spotify
unreachable. It writes nothing and no device appears in Spotify. NPLAY's
`--share-spotify-login` runs it on the other machine.

NPLAY writes the engine log to `~/.local/state/nplay/librespot.log` (the file
name is kept from earlier versions) and shows it under Spotify → Local
playback → Diagnostics; `nplay --doctor` reports the engine in use.

## Requirements

x86_64 Linux with glibc 2.34 or newer and the PulseAudio client library
(`libpulse0` on Debian, `libpulse` on Arch, `libpulseaudio` on Void) plus ALSA
(`libasound2`, `alsa-lib`). Every desktop with PipeWire or PulseAudio has them;
NIRUX installs them with NPLAY.

## Building and testing

```
cargo build --release                       # needs libpulse-dev, libasound2-dev
cargo test
tests/cli-compat.sh target/release/niruspot # NPLAY's argv, OAuth URL, offline
                                            # retry, SIGTERM, one per cache
tests/alsa-fallback.sh target/release/niruspot
tests/null-sink.sh target/release/niruspot  # private PipeWire + null sink,
                                            # checks that audio arrived
tests/position-sync.sh target/release/niruspot [BUFFER_MS]
                                            # private PipeWire: clicks heard on
                                            # the null sink against the status
                                            # socket's position (fails > 100 ms)
tests/position-sync.sh target/release/niruspot --tone [BUFFER_MS]
                                            # dropouts of a 20 s tone
tests/e2e-niruamp.sh niruspot nplay niruamp # NIRUAMP -> NPLAY -> NIRUSPOT in a
                                            # private Xvfb: engine found,
                                            # AUTHORIZE opens the consent URL,
                                            # no orphan after NPLAY stops
```

`tests/null-sink.sh` runs its own PipeWire, pulse server and WirePlumber (all
hardware monitors off) in a fresh runtime directory: it never touches your
audio. With `--self-test TRACK --system-cache DIR` it plays a real track into
the null sink.

Releases are built by GitHub Actions on Ubuntu 22.04 and signed with the NIRUX
release key (`SHA256SUMS.minisig`).

## Credits and licence

NIRUSPOT is MIT licensed (see LICENSE). It is a thin program around the
librespot crates (librespot-core, -connect, -playback, -oauth), Copyright (c)
2015 Paul Liétar and the librespot contributors, MIT licensed. All the hard
work of speaking Spotify's protocol is theirs.
