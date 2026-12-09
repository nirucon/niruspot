# Changelog

## 0.1.0 (2026-12-09)

- First release: a lean Spotify Connect receiver for NPLAY on the librespot
  0.8.0 crates. PulseAudio/PipeWire-pulse output with ALSA fallback, the
  librespot command line NPLAY uses, OAuth sign-in that prints the consent URL
  for NPLAY to open, reusable credentials cached with mode 0600, no zeroconf
  and no listening port, reconnect with backoff, clean SIGTERM, one receiver
  per cache, clear errors and exit status 3 when Spotify needs a new
  authorization. Diagnostics: `--test-tone`, `--self-test TRACK`.
