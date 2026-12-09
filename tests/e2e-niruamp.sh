#!/bin/sh
# NIRUAMP -> NPLAY -> NIRUSPOT in a private Xvfb and sandboxed HOME, no
# network login: NIRUAMP connects to an NPLAY service that finds niruspot,
# its Settings show the local engine, and AUTHORIZE (the request NIRUAMP
# sends) starts niruspot --enable-oauth, whose consent URL reaches the
# browser NPLAY opens (a fake that records it). Stopping NPLAY stops the
# receiver: no orphan. With a 10 s authorization timeout nothing is cached.
#
# Usage: tests/e2e-niruamp.sh NIRUSPOT NPLAY NIRUAMP [DISPLAY-NUMBER]
set -eu
SPOT=$(readlink -f "$1"); NPLAY=$(readlink -f "$2"); AMP=$(readlink -f "$3"); DN=${4:-721}
SB=$(mktemp -d "${TMPDIR:-/tmp}/niruspot-e2e.XXXXXX")
PIDS=""
cleanup() { for p in $PIDS; do kill "$p" 2>/dev/null || :; done; sleep 0.5; rm -rf "$SB"; }
trap cleanup EXIT INT TERM
fail() { echo "FAIL: $*" >&2; tail -5 "$SB/serve.log" >&2 2>/dev/null || :; exit 1; }
export HOME="$SB/home" XDG_CONFIG_HOME="$SB/config" XDG_DATA_HOME="$SB/data" \
  XDG_STATE_HOME="$SB/state" XDG_CACHE_HOME="$SB/cache" XDG_RUNTIME_DIR="$SB/run"
mkdir -p "$HOME/Music" "$SB/bin" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/nplay" "$XDG_CONFIG_HOME/niruamp"
chmod 700 "$XDG_RUNTIME_DIR"
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS NPLAY_SERVICE_SOCKET || :
ln -s "$SPOT" "$SB/bin/niruspot"
printf '#!/bin/sh\nexit 0\n' > "$SB/bin/mpv"; chmod +x "$SB/bin/mpv"
printf '#!/bin/sh\nprintf "%%s\\n" "$1" >> "%s/opened"\n' "$SB" > "$SB/bin/fake-browser"; chmod +x "$SB/bin/fake-browser"
export PATH="$SB/bin:/usr/bin:/bin" BROWSER="$SB/bin/fake-browser"
cat > "$XDG_CONFIG_HOME/nplay/config.ini" <<CFG
[general]
music_dirs = $HOME/Music
spotify_enabled = true
spotify_playback = local
youtube_enabled = false
sr_enabled = false
custom_radio_enabled = false
navidrome_enabled = false
statistics_enabled = false
track_notifications = false
mpris_enabled = false
CFG
printf 'startup_sound = false\ntray_enabled = false\nactive_tab = "settings"\n' > "$XDG_CONFIG_HOME/niruamp/config.toml"
SOCK="$XDG_RUNTIME_DIR/nplay/control.sock"
"$NPLAY" --serve --service-socket "$SOCK" >"$SB/serve.log" 2>&1 &
SRV=$!; PIDS="$PIDS $SRV"
i=0; while [ ! -S "$SOCK" ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i + 1)); done
[ -S "$SOCK" ] || fail "NPLAY service did not start"
rpc() {
  python3 -I - "$SOCK" "$@" <<'PY'
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rw")
f.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[2], "params": json.loads(sys.argv[3])}) + "\n"); f.flush()
while True:
    r = json.loads(f.readline())
    if r.get("id") == 1:
        print(json.dumps(r.get("result", r.get("error")))); break
PY
}
caps=$(rpc state.snapshot '{}')
echo "$caps" | grep -q '"spotify_local": *true' || fail "NPLAY does not see niruspot: $caps"
echo "$caps" | grep -q '"spotify_local_authorized": *false' || fail "unexpected authorization: $caps"
echo "NPLAY sees the engine: spotify_local=true, not authorized"
# NIRUAMP in the private X server, on its Settings tab.
Xvfb ":$DN" -screen 0 1280x900x24 -nolisten tcp >/dev/null 2>&1 &
PIDS="$PIDS $!"; export DISPLAY=":$DN"; sleep 1
NPLAY_SERVICE_SOCKET="$SOCK" "$AMP" >"$SB/amp.log" 2>&1 &
AMPPID=$!; PIDS="$PIDS $AMPPID"
sleep 4
kill -0 "$AMPPID" || fail "NIRUAMP exited: $(tail -3 "$SB/amp.log")"
# Scroll Settings down to Sources -> Spotify for the screenshot.
if command -v xdotool >/dev/null; then
  xdotool mousemove 300 450; for _ in $(seq ${E2E_SCROLL:-12}); do xdotool click 5; sleep 0.05; done; sleep 0.8
fi
if command -v import >/dev/null; then import -window root "${E2E_SHOT:-$SB/shot.png}" 2>/dev/null || :; fi
[ -n "${E2E_SHOT:-}" ] && echo "screenshot: $E2E_SHOT"
# AUTHORIZE: E2E_CLICK="X Y" clicks NIRUAMP's AUTHORIZE LOCAL button (its
# place depends on fonts and scale); otherwise the request that button sends.
if [ -n "${E2E_CLICK:-}" ]; then
  # shellcheck disable=SC2086
  xdotool mousemove $E2E_CLICK click 1
  echo "clicked AUTHORIZE LOCAL in NIRUAMP"
else
  rpc spotify.local_authorize '{"timeout": 10}' >/dev/null
fi
i=0; while [ ! -s "$SB/opened" ] && [ $i -lt 80 ]; do sleep 0.1; i=$((i + 1)); done
[ -s "$SB/opened" ] || fail "no consent page opened"
grep -q '^https://accounts.spotify.com/authorize?' "$SB/opened" || fail "unexpected URL"
pid=$(pgrep -u "$(id -u)" -f "$SB/bin/niruspot .*--enable-oauth" | head -1)
[ -n "$pid" ] || fail "niruspot --enable-oauth not running"
tr '\0' ' ' < "/proc/$pid/cmdline" | grep -q -- "--name NPLAY --device-type computer --bitrate 320 --cache $XDG_DATA_HOME/nplay/spotify-local/cache --system-cache $XDG_DATA_HOME/nplay/spotify-local/system-cache --backend pulseaudio" || fail "argv"
echo "AUTHORIZE: niruspot pid $pid printed the consent URL, NPLAY opened it once ($(wc -l < "$SB/opened") line)"
if [ -z "${E2E_CLICK:-}" ]; then
# Without consent the 10 s authorization times out: receiver stopped, nothing cached.
i=0; while kill -0 "$pid" 2>/dev/null && [ $i -lt 200 ]; do sleep 0.1; i=$((i + 1)); done
kill -0 "$pid" 2>/dev/null && fail "receiver still running after the authorization timed out"
[ ! -e "$XDG_DATA_HOME/nplay/spotify-local/system-cache/credentials.json" ] || fail "credentials without consent"
echo "timeout: receiver stopped, nothing cached"
# NPLAY stops: no niruspot left.
rpc spotify.local_authorize '{"timeout": 30}' >/dev/null
sleep 1.5
pid=$(pgrep -u "$(id -u)" -f "$SB/bin/niruspot" | head -1)
[ -n "$pid" ] || fail "second authorization did not start niruspot"
fi
kill "$AMPPID" 2>/dev/null || :
kill -TERM "$SRV"; wait "$SRV" 2>/dev/null || :
sleep 1
kill -0 "$pid" 2>/dev/null && fail "orphan niruspot $pid after NPLAY stopped"
echo "NPLAY stop: receiver gone (no orphan)"
echo "e2e-niruamp: ok"
