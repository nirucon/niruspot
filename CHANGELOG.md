# Changelog

## 0.3.0 (2026-12-11)

- **The heard position.** `--status-socket PATH` serves the receiver's state,
  track and position as JSON lines on a Unix socket (mode 0600, same user
  only): the position as it is heard, corrected by the measured output
  latency, also right after a seek, a pause, a resume and a gapless change
  of track. NPLAY 2.3 shows it instead of the Web API's position. Protocol
  and rules: docs/STATUS.md. In a private PipeWire the position matches the
  clicks reaching the null sink within 2 to 3 ms on average (at most 20 ms,
  on the first click after a start); librespot's own position was 125 ms
  ahead of what was heard.
- **A 40 ms output buffer.** NIRUSPOT has its own PulseAudio output (the
  same libpulse as before) and asks for a 40 ms buffer with a 10 ms refill
  instead of the server's default (about 145 ms, and a 105 ms PipeWire
  quantum that also made the rest of the audio graph, visualisers included,
  run in 105 ms blocks). `--output-buffer MS` (10 to 500; 0 = the server's
  default) changes it; NPLAY's `spotify_local_output_buffer`. No dropouts in
  the null-sink tone test, also with every core busy (docs/LATENCY.md).
- `--test-clicks SECONDS`: a click track with a seek, a pause, a resume and
  a gapless track change through the real output and position clock, for
  `tests/position-sync.sh` (no login).
- The ALSA fallback is unchanged and serves positions without a latency
  correction (`latency_ms` 0).

## 0.2.0 (2026-12-10)

- Volume normalisation is on by default: Spotify's loudness data evens out
  the level between tracks. `auto` uses album gain while an album plays in
  order and track gain otherwise; the default method `basic` applies one gain
  per track capped by the track's peak, so a loud master is never pushed into
  clipping and nothing extra runs per sample. Flags (librespot spelling):
  `--enable-volume-normalisation`, `--disable-volume-normalisation`,
  `--normalisation-gain-type auto|track|album`, `--normalisation-method
  basic|dynamic`, `--normalisation-pregain DB` (-10 to 10, default 0),
  `--normalisation-threshold DBFS` (dynamic only). Before 0.2.0
  `--enable-volume-normalisation` was accepted and ignored.
- Sleep after a long pause: after `--idle-sleep SECONDS` (default 600, 0 =
  never) without playback NIRUSPOT leaves Spotify (the device disappears from
  Spotify's device list), closes its connection and waits on signals only:
  no network traffic, no timers, no wakeups. `niruspot.asleep` (the pid)
  sits beside the credentials while it sleeps; SIGUSR1 wakes it and it
  reconnects with the cached login in about a second, with the volume it had.
  NPLAY 2.2 sends that signal when you press play. SIGUSR1 never stops
  NIRUSPOT.
- The audio output is closed while paused (PipeWire/PulseAudio can suspend
  the device); as before, it opens again on play.
- The 30 s check for a dead player thread is gone: the player's event
  channel closing says so, without a wakeup.
- After a reconnect the volume stays where it was (it went back to the
  start volume before).
- `--check-login`: one sign-in with the cached login under this device name
  and exit (0 ok, 3 refused, 1 unreachable); no Connect device appears and
  nothing is written. NPLAY's `--share-spotify-login` uses it to check a
  shared login on the other machine before keeping it.

## 0.1.1 (2026-12-09)

- `--version` prints only `niruspot 0.1.1`. NIRUX checks the pinned version
  as the last word of that line, so the 0.1.0 line (which ended in the
  librespot version) kept NIRUSPOT out of the NIRUX 0.15.5 generation. The
  librespot version is now in `--help` and the startup log.

## 0.1.0 (2026-12-09)

- First release: a lean Spotify Connect receiver for NPLAY on the librespot
  0.8.0 crates. PulseAudio/PipeWire-pulse output with ALSA fallback, the
  librespot command line NPLAY uses, OAuth sign-in that prints the consent URL
  for NPLAY to open, reusable credentials cached with mode 0600, no zeroconf
  and no listening port, reconnect with backoff, clean SIGTERM, one receiver
  per cache, clear errors and exit status 3 when Spotify needs a new
  authorization. Diagnostics: `--test-tone`, `--self-test TRACK`.
