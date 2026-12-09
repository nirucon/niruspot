#!/usr/bin/env bash
# No pulse server: NIRUSPOT must fall back to ALSA (here a private null PCM,
# never a real device) and say so.
set -euo pipefail
BIN=$(readlink -f "$1")
RT=$(mktemp -d "${TMPDIR:-/tmp}/niruspot-alsa.XXXXXX"); trap 'rm -rf "$RT"' EXIT
chmod 700 "$RT"
printf 'pcm.!default { type null }\n' > "$RT/asound.conf"
out=$(env -i PATH="$PATH" HOME="$RT" XDG_RUNTIME_DIR="$RT" PULSE_SERVER="unix:$RT/none" \
  ALSA_CONFIG_PATH="$RT/asound.conf" timeout 20 "$BIN" --test-tone 1 2>&1)
echo "$out"
grep -q "playing through alsa" <<<"$out" || { echo "FAIL: no ALSA fallback"; exit 1; }
grep -q "test-tone: ok" <<<"$out" || { echo "FAIL: tone"; exit 1; }
# ALSA only, with a PCM that does not exist: a clear error and exit 1.
if env -i PATH="$PATH" HOME="$RT" ALSA_CONFIG_PATH="$RT/asound.conf" timeout 20 "$BIN" --backend alsa --device nosuchpcm --test-tone 1 >"$RT/err" 2>&1; then
  echo "FAIL: a missing device succeeded"; exit 1
fi
grep -q "no audio output" "$RT/err" || { cat "$RT/err"; echo "FAIL: unclear error"; exit 1; }
echo "alsa-fallback: ok"
