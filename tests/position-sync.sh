#!/usr/bin/env bash
# Measures what NPLAY would show against what is heard, in a private
# PipeWire with a null sink (tests/pw-env.sh; the user's audio is never
# touched). niruspot --test-clicks plays a click every second of a track's
# time line, with a seek, a pause and a track change; tests/sync_probe.py
# hears the clicks on the sink's monitor and reads the status socket.
#
#   tests/position-sync.sh BINARY [BUFFER_MS] [OUT_DIR]
#       BUFFER_MS: --output-buffer (default 40; 0 = the server's default)
#   tests/position-sync.sh BINARY --tone [BUFFER_MS] [OUT_DIR]
#       dropouts of a 20 s tone (run it beside a CPU load to stress it)
#
# Fails when a click is heard more than 100 ms from the shown position.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
BIN=$(readlink -f "$1"); shift
MODE=clicks
if [ "${1:-}" = --tone ]; then MODE=tone; shift; fi
BUF=${1:-40}
OUT=${2:-$(mktemp -d "${TMPDIR:-/tmp}/position-sync.XXXXXX")}
mkdir -p "$OUT"
export BIN BUF OUT HERE MODE
"$HERE/pw-env.sh" bash -c '
  set -e
  sock="$PW_ENV_DIR/status.sock"
  if [ "$MODE" = tone ]; then
    python3 -I "$HERE/sync_probe.py" tone 23 "$OUT/tone-$BUF.json" & P=$!
    sleep 0.5
    "$BIN" --test-tone 20 --output-buffer "$BUF" >/dev/null
    wait $P
    exit 0
  fi
  python3 -I "$HERE/sync_probe.py" clicks 24 "$sock" "$OUT/clicks-$BUF.json" & P=$!
  sleep 0.3
  ( sleep 3; pw-dump 2>/dev/null | python3 -I -c "
import json, sys
for o in json.load(sys.stdin):
    p = (o.get(\"info\") or {}).get(\"props\") or {}
    if p.get(\"media.class\") == \"Stream/Output/Audio\":
        print(\"stream node.latency\", p.get(\"node.latency\"))
" ) &
  "$BIN" --test-clicks 21 --output-buffer "$BUF" --status-socket "$sock" -q
  wait $P
'
if [ "$MODE" = clicks ]; then
  python3 -I - "$OUT/clicks-$BUF.json" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
e = r["abs_error"]
if not e or e["n"] < 15:
    sys.exit(f"FAIL: only {e.get('n', 0)} clicks heard")
if e["max"] > 100:
    sys.exit(f"FAIL: a click was heard {e['max']} ms from the shown position")
print(f"PASS: {e['n']} clicks, shown position within {e['max']} ms of the heard one (mean {e['mean']} ms)")
PY
fi
