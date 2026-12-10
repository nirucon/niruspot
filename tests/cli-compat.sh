#!/usr/bin/env bash
# NIRUSPOT as NPLAY runs it (the argv of nplay src/spotify/local.rs), without
# a Spotify account: authorization gate, OAuth URL, offline retry, SIGTERM,
# one receiver per cache, file modes. Needs no network.
set -euo pipefail
BIN=$(readlink -f "$1")
SB=$(mktemp -d "${TMPDIR:-/tmp}/niruspot-cli.XXXXXX"); trap 'kill $(jobs -p) 2>/dev/null || :; rm -rf "$SB"' EXIT
fail() { echo "FAIL: $*" >&2; [ -f "$SB/log" ] && sed 's/^/  log: /' "$SB/log" >&2; exit 1; }
C="$SB/spotify-local/cache"; S="$SB/spotify-local/system-cache"
NPLAY_ARGS=(--name NPLAY --device-type computer --bitrate 320 --cache "$C" --system-cache "$S"
  --backend pulseaudio --initial-volume 70 --quiet)

# 1. No credentials: exit 3 at once with the AUTHORIZE hint.
set +e; "$BIN" "${NPLAY_ARGS[@]}" >"$SB/log" 2>&1; rc=$?; set -e
[ "$rc" = 3 ] || fail "no credentials: rc=$rc (want 3)"
grep -q "ERROR niruspot: not authorized.*AUTHORIZE" "$SB/log" || fail "no clear not-authorized line"
[ "$(stat -c %a "$C")" = 700 ] && [ "$(stat -c %a "$S")" = 700 ] || fail "cache dirs not 0700"

# 2. --enable-oauth: prints the consent URL (as librespot does) and listens on
#    127.0.0.1 only; SIGTERM ends it.
"$BIN" "${NPLAY_ARGS[@]}" --enable-oauth >"$SB/log" 2>&1 &
pid=$!
for _ in $(seq 50); do grep -q "Browse to: https://accounts.spotify.com/authorize" "$SB/log" && break; sleep 0.1; done
grep -q "Browse to: https://accounts.spotify.com/authorize?" "$SB/log" || fail "no consent URL"
grep -q "redirect_uri=http%3A%2F%2F127.0.0.1%3A5588%2Flogin" "$SB/log" || fail "unexpected redirect uri"
if command -v ss >/dev/null; then
  ss -ltnp 2>/dev/null | grep "pid=$pid," | grep -vq "127.0.0.1:5588" && fail "listens beyond 127.0.0.1:5588"
fi
kill -TERM "$pid"; for _ in $(seq 30); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
kill -0 "$pid" 2>/dev/null && fail "OAuth wait ignored SIGTERM"
wait "$pid" 2>/dev/null || :
[ ! -e "$S/credentials.json" ] || fail "credentials written without consent"

# 3. Cached (fake) credentials and no network: retries with backoff, nothing
#    listens, SIGTERM stops it within 2 s with exit 0.
if unshare -rn true 2>/dev/null; then
  printf '{"username":"x","auth_type":1,"auth_data":"eA=="}' > "$S/credentials.json"
  chmod 644 "$S/credentials.json"
  unshare -rn "$BIN" "${NPLAY_ARGS[@]/--quiet/-v}" >"$SB/log" 2>&1 &
  pid=$!
  for _ in $(seq 100); do grep -q "retrying in" "$SB/log" && break; sleep 0.1; done
  grep -q "cannot reach Spotify .* retrying in 1s" "$SB/log" || fail "no retry message"
  grep -q "using cached credentials" "$SB/log" || fail "cached credentials not used"
  [ "$(stat -c %a "$S/credentials.json")" = 600 ] || fail "credentials.json not tightened to 0600"
  # 4. A second receiver for the same cache is refused.
  set +e; "$BIN" "${NPLAY_ARGS[@]}" >"$SB/log2" 2>&1; rc=$?; set -e
  [ "$rc" = 1 ] && grep -q "another niruspot is already running" "$SB/log2" || fail "second instance: rc=$rc"
  # 4b. SIGUSR1 (NPLAY's wake) never kills a receiver that is not asleep.
  kill -USR1 "$pid"; sleep 0.3
  kill -0 "$pid" 2>/dev/null || fail "SIGUSR1 killed the receiver"
  grep -q "volume normalisation auto/basic, pregain +0.0 db" "$SB/log" || fail "normalisation not on by default"
  t0=$(date +%s%N); kill -TERM "$pid"; wait "$pid"; rc=$?
  ms=$(( ($(date +%s%N) - t0) / 1000000 ))
  [ "$rc" = 0 ] || fail "SIGTERM exit $rc"
  [ "$ms" -lt 2000 ] || fail "SIGTERM took ${ms} ms"
  grep -q "auth_data\|eA==" "$SB/log" && fail "credential content in the log"
  echo "offline retry + SIGTERM: ok (${ms} ms)"
  # 3b. A restart with cached credentials never asks for OAuth, even when
  #     NPLAY passes --enable-oauth: the stored blob is reused.
  unshare -rn "$BIN" "${NPLAY_ARGS[@]/--quiet/-v}" --enable-oauth >"$SB/log" 2>&1 &
  pid=$!
  for _ in $(seq 100); do grep -q "retrying in" "$SB/log" && break; sleep 0.1; done
  grep -q "Browse to:" "$SB/log" && fail "OAuth asked again although credentials are cached"
  grep -q "using cached credentials" "$SB/log" || fail "restart did not reuse cached credentials"
  [ -s "$S/credentials.json" ] || fail "cached credentials removed"
  kill -TERM "$pid"; wait "$pid" || fail "SIGTERM exit"
  echo "restart reuses cached credentials (no OAuth): ok"
  # 3c. --check-login offline: exit 1 (unreachable), beside a running
  #     receiver (no lock), nothing written, no credential content printed.
  unshare -rn "$BIN" "${NPLAY_ARGS[@]/--quiet/-v}" >"$SB/log" 2>&1 &
  pid=$!
  for _ in $(seq 100); do grep -q "retrying in" "$SB/log" && break; sleep 0.1; done
  sum=$(sha256sum "$S/credentials.json")
  set +e; unshare -rn "$BIN" --system-cache "$S" --name "NIRUSPOT check" --check-login >"$SB/log2" 2>&1; rc=$?; set -e
  [ "$rc" = 1 ] || fail "check-login offline rc=$rc (want 1)"
  grep -q "check-login: cannot reach Spotify\|did not answer" "$SB/log2" || fail "check-login: no clear line"
  [ "$(sha256sum "$S/credentials.json")" = "$sum" ] || fail "check-login changed credentials.json"
  grep -q "auth_data\|eA==" "$SB/log2" && fail "credential content in the check-login output"
  kill -TERM "$pid"; wait "$pid" || fail "SIGTERM exit"
  echo "check-login offline: ok"
  # 3d. Flags NPLAY passes for normalisation and sleep are accepted.
  unshare -rn "$BIN" "${NPLAY_ARGS[@]/--quiet/-v}" --enable-volume-normalisation \
    --normalisation-gain-type track --normalisation-pregain -2 --idle-sleep 60 >"$SB/log" 2>&1 &
  pid=$!
  for _ in $(seq 100); do grep -q "retrying in" "$SB/log" && break; sleep 0.1; done
  grep -q "volume normalisation track/basic, pregain -2.0 db" "$SB/log" || fail "normalisation flags not applied"
  kill -TERM "$pid"; wait "$pid" || fail "SIGTERM exit"
  echo "normalisation flags: ok"
else
  echo "SKIP offline test: unshare -rn not permitted"
fi

# 4c. --check-login without credentials: exit 3, never OAuth.
set +e; "$BIN" --system-cache "$SB/empty" --check-login --enable-oauth >"$SB/log" 2>&1; rc=$?; set -e
[ "$rc" = 3 ] || fail "check-login without credentials rc=$rc (want 3)"
grep -q "Browse to:" "$SB/log" && fail "check-login started OAuth"

# 5. Usage errors exit 2.
set +e; "$BIN" --bitrate 128 >/dev/null 2>&1; rc=$?; set -e
[ "$rc" = 2 ] || fail "usage rc=$rc"
"$BIN" --version | grep -Eqx 'niruspot [0-9]+\.[0-9]+\.[0-9]+' || fail "version line (NIRUX reads the last word)"
echo "cli-compat: ok"
