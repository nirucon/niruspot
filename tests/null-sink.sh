#!/usr/bin/env bash
# Plays through a private PipeWire (with its pulse server) into a null sink
# and checks that real audio arrived. Never touches the user's own audio
# server: everything runs in a fresh XDG_RUNTIME_DIR without a session bus.
#
#   tests/null-sink.sh BINARY                 --test-tone (no Spotify needed)
#   tests/null-sink.sh BINARY --self-test TRACK [niruspot options]
#                                             a real track (needs cached
#                                             credentials; pass --system-cache)
set -euo pipefail
BIN=$(readlink -f "$1"); shift
MODE=(--test-tone 3)
[ "$#" -gt 0 ] && MODE=("$@")
for t in pipewire pw-link pw-cat python3; do
  command -v "$t" >/dev/null || { echo "SKIP: $t missing"; exit 0; }
done
RT=$(mktemp -d "${TMPDIR:-/tmp}/niruspot-pw.XXXXXX")
PIDS=()
cleanup() {
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || :; done
  wait 2>/dev/null || :
  rm -rf "$RT"
}
trap cleanup EXIT
chmod 700 "$RT"
cat > "$RT/pw.conf" <<'CONF'
context.properties = {
  core.daemon = true
  core.name = pipewire-0
  support.dbus = false
  default.clock.rate = 44100
  module.x11.bell = false
}
context.spa-libs = {
  audio.convert.* = audioconvert/libspa-audioconvert
  support.*       = support/libspa-support
}
context.modules = [
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-access }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-metadata }
  { name = libpipewire-module-link-factory }
  { name = libpipewire-module-spa-node-factory }
  { name = libpipewire-module-protocol-pulse
    args = { server.address = [ "unix:native" ] } }
]
context.objects = [
  { factory = adapter
    args = {
      factory.name   = support.null-audio-sink
      node.name      = niruspot_null
      media.class    = Audio/Sink
      audio.position = [ FL FR ]
      node.driver    = true
      priority.driver = 30000
    }
  }
]
CONF
env -i PATH="$PATH" HOME="$RT" XDG_RUNTIME_DIR="$RT" PIPEWIRE_RUNTIME_DIR="$RT" \
  PULSE_RUNTIME_PATH="$RT/pulse" PIPEWIRE_CONFIG_DIR="$RT" \
  pipewire -c "$RT/pw.conf" >"$RT/pw.log" 2>&1 &
PIDS+=($!)
for _ in $(seq 50); do [ -S "$RT/pulse/native" ] && break; sleep 0.1; done
[ -S "$RT/pulse/native" ] || { cat "$RT/pw.log"; echo "FAIL: private pulse server did not start"; exit 1; }
# A private WirePlumber gives the streams their ports and links them to the
# only sink there is. Every hardware monitor is off: no device is opened.
mkdir -p "$RT/cfg/wireplumber/wireplumber.conf.d" "$RT/state"
cat > "$RT/cfg/wireplumber/wireplumber.conf.d/90-niruspot-test.conf" <<'CONF'
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
    support.dbus = disabled
    support.reserve-device = disabled
    support.portal-permissionstore = disabled
    support.logind = disabled
  }
}
CONF
if command -v wireplumber >/dev/null; then
  env -i PATH="$PATH" HOME="$RT" XDG_RUNTIME_DIR="$RT" PIPEWIRE_RUNTIME_DIR="$RT" \
    XDG_CONFIG_HOME="$RT/cfg" XDG_STATE_HOME="$RT/state" \
    wireplumber >"$RT/wp.log" 2>&1 &
  PIDS+=($!)
  sleep 1
fi
export PIPEWIRE_RUNTIME_DIR="$RT" PULSE_SERVER="unix:$RT/pulse/native"
# ALSA (the fallback) goes nowhere: never to a real device or the user's server.
printf 'pcm.!default { type null }\nctl.!default { type hw card 0 }\n' > "$RT/asound.conf"
export ALSA_CONFIG_PATH="$RT/asound.conf"
unset PIPEWIRE_REMOTE
# Capture the sink monitor.
env XDG_RUNTIME_DIR="$RT" pw-cat --record --rate 44100 --channels 2 --format s16 \
  -P '{ node.name = niruspot_cap node.autoconnect = false }' "$RT/cap.wav" >"$RT/cap.log" 2>&1 &
CAP=$!
PIDS+=($CAP)
# No session manager here: link every new playback stream to the null sink
# and its monitor to the capture.
linker() {
  while :; do
    pw-link niruspot_null:monitor_FL niruspot_cap:input_FL 2>/dev/null || :
    pw-link niruspot_null:monitor_FR niruspot_cap:input_FR 2>/dev/null || :
    pw-link -o 2>/dev/null | grep -v '^niruspot_null:' | grep -E ':output_(FL|FR)$' | while read -r port; do
      ch=${port##*_}
      pw-link "$port" "niruspot_null:playback_$ch" 2>/dev/null || :
    done
    sleep 0.2
  done
}
env XDG_RUNTIME_DIR="$RT" bash -c "$(declare -f linker); linker" &
PIDS+=($!)
sleep 0.5
if [ -n "${NULL_SINK_DEBUG:-}" ]; then
  (sleep 3; XDG_RUNTIME_DIR="$RT" pw-link -io; XDG_RUNTIME_DIR="$RT" pw-link -l; XDG_RUNTIME_DIR="$RT" pw-dump | grep -E '"node.name"|"state"' | head -40) &
fi
set +e
env XDG_RUNTIME_DIR="$RT" "PULSE_PROP_application.name=niruspot test" "$BIN" "${MODE[@]}" 2>&1 | tee "$RT/run.log"
rc=${PIPESTATUS[0]}
set -e
sleep 0.5
kill -INT "$CAP" 2>/dev/null || :
for _ in $(seq 20); do kill -0 "$CAP" 2>/dev/null || break; sleep 0.1; done
[ "$rc" = 0 ] || { echo "FAIL: niruspot exited $rc"; exit 1; }
if [ "${MODE[*]}" = "--test-tone 3" ] || [ -n "${NULL_SINK_PULSE_ONLY:-}" ]; then
  grep -q "through alsa" "$RT/run.log" && { echo "FAIL: fell back to ALSA (pulse server not used)"; exit 1; }
fi
python3 -I - "$RT/cap.wav" <<'PY'
import sys, wave, array, math
w = wave.open(sys.argv[1]); n = w.getnframes()
a = array.array("h", w.readframes(n))
peak = max((abs(x) for x in a), default=0)
rms = math.sqrt(sum(x * x for x in a) / len(a)) if a else 0
loud = sum(1 for x in a[::2] if abs(x) > 300) / 44100
print("captured %.2f s, peak %d, rms %.0f, %.2f s audible" % (n / 44100, peak, rms, loud))
sys.exit(0 if loud > 1.0 else 1)
PY
echo "null-sink: ok"
