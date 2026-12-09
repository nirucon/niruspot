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
niruspot --name NPLAY --device-type computer --bitrate 320 \
  --cache ~/.local/share/nplay/spotify-local/cache \
  --system-cache ~/.local/share/nplay/spotify-local/system-cache \
  --backend pulseaudio --initial-volume 70 --quiet
```

and controls playback through the Spotify Web API. The first time, NPLAY's
Spotify → Local playback → AUTHORIZE adds `--enable-oauth`: NIRUSPOT prints
`Browse to: https://accounts.spotify.com/authorize?...`, NPLAY opens that page,
and after your consent the reusable credentials are cached in
`system-cache/credentials.json` (0600). Credentials that librespot cached there
before keep working unchanged, and the device id is the same as librespot's
(SHA-1 of the name), so Spotify sees one device.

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
-j, --enable-oauth          sign in with OAuth when no credentials are cached
-K, --oauth-port PORT       local OAuth redirect port (default 5588)
    --enable-audio-cache    keep downloaded audio under CACHE/files
    --self-test TRACK       log in, play the first seconds of TRACK without
                            Spotify Connect (no other device is taken over)
    --test-tone SECONDS     play a quiet 440 Hz tone (no Spotify login)
-q, --quiet / -v, --verbose
-V, --version / -h, --help
```

Some librespot flags are accepted and ignored so older command lines keep
working: `--disable-discovery`, `--zeroconf-port`, `--zeroconf-interface`,
`--zeroconf-backend`, `--mixer`, `--autoplay`, `--enable-volume-normalisation`,
`--disable-gapless`, `--cache-size-limit`. Anything else is refused with a
clear message (exit 2). The audio cache is off by default: tracks stream and
nothing grows on disk.

Exit status: 0 clean stop (SIGTERM, SIGINT), 1 other errors, 2 usage,
3 Spotify needs a new authorization (no or rejected credentials, or no
Premium).

## Diagnostics

```
niruspot --test-tone 2                     # is the audio output working?
niruspot --system-cache ~/.local/share/nplay/spotify-local/system-cache \
  --self-test spotify:track:4uLU6hMCjMI75M1A2tKUQC   # login + real playback
```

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
