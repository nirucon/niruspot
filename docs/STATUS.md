# The status socket

`niruspot --status-socket PATH` serves what the receiver plays, as the
listener hears it, on a Unix stream socket. NPLAY 2.3 and later start
NIRUSPOT 0.3.0 and later with a socket in its private runtime directory and
show this position while the local receiver is the active Spotify device,
instead of interpolating the Web API's position (which lags behind pauses,
jumps with every poll and knows nothing of the local output buffer).

## Access

- The socket is created with mode 0600; only the receiver's own user can
  connect (checked again with `SO_PEERCRED`).
- An old socket left at `PATH` by a receiver that died is replaced. Anything
  else at that path (a regular file, a link) is refused.
- The socket is removed when NIRUSPOT stops.
- Nothing is read from clients. At most 8 readers; a reader that does not
  keep up is dropped rather than slowing the receiver down.

## Lines

A reader gets the current status at once and then one line per change, as
JSON:

```
{"niruspot":1,"state":"playing","track":"spotify:track:4uLU6hMCjMI75M1A2tKUQC","position_ms":12000,"at_ns":5000000000,"latency_ms":22,"duration_ms":200000}
```

| Field | Meaning |
|---|---|
| `niruspot` | protocol version, 1 |
| `state` | `playing`, `paused`, `loading` or `stopped` |
| `track` | `spotify:track:ID` (empty when stopped) |
| `position_ms` | the position in the track that is heard at `at_ns` |
| `at_ns` | CLOCK_MONOTONIC nanoseconds |
| `latency_ms` | the output latency the anchor was corrected by (0: not known, as with the ALSA fallback) |
| `duration_ms` | the track's length (0: not known yet) |

While `state` is `playing`, the heard position at time `t` is
`position_ms + (t - at_ns)`, never less than `position_ms`: `at_ns` may lie up
to one output latency in the future, because a new position (a seek, a new
track) is reported at once and starts to run when its audio is heard. In
every other state the position stands still.

## How the position is found

librespot reports the position of the packet it decodes. That packet is heard
one output latency later: the samples buffered in the sound server, plus the
server's and the device's own latency. NIRUSPOT's PulseAudio output measures
that latency after every write (`pa_simple_get_latency`) and the clock turns
the player's events into heard positions:

- `Playing` (a start, a resume): heard after the start latency, the measured
  latency less the buffer (the buffer is empty when the output opens); a
  gapless change of track, where the output keeps running, uses the full
  latency.
- `Seeked`, and the position the player reports every 250 ms (only while a
  status socket is served): heard one full latency later. A periodic position
  within 8 ms of the running anchor is not news and sends nothing, so a
  playing receiver sends a line only on a change, a stall or drift.
- `Paused`: librespot plays out the buffer before it reports the pause, so the
  reported position is exactly the last one heard.
- `Stopped`, and the receiver going to sleep: `stopped`.

## The output buffer

`--output-buffer MS` (default 40, 10 to 500; 0 = the sound server's default,
as librespot) sets the target length of the PulseAudio stream's buffer, with a
quarter of it as the refill size. The server's default on PipeWire-pulse is
about 145 ms of buffer and a 105 ms node latency, which also makes the whole
audio graph run in 105 ms blocks when nothing asks for less (visualisers then
get their audio in coarse steps). With 40 ms the stream asks for a 10 ms
quantum. NPLAY passes `spotify_local_output_buffer` (default 40).

Measurements: docs/LATENCY.md. `tests/position-sync.sh` checks the whole path
against what reaches a null sink.
