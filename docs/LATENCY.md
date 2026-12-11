# Output latency and the heard position

Measured on othala (12 threads) on 2026-12-11 in a private PipeWire 1.x with a
null sink at 48 kHz, quantum 512 (`tests/pw-env.sh`; the machine's own audio
is not involved). `tests/position-sync.sh` plays `--test-clicks 30`: a click
on every whole second of the track's time line, a seek from 6 s to 30 s, a
1.5 s pause, a resume and a gapless change of track. `tests/sync_probe.py`
records the null sink's monitor in 128-frame blocks, dates every click onset
by CLOCK_MONOTONIC minus the recording latency, and compares it with the
position the status socket gave for that moment.

## Position error (20 clicks per run)

| Output buffer | Output latency | Shown position vs heard: mean / max | librespot's position vs heard: mean / max |
|---|---|---|---|
| server default (0) | 137 ms | 3.1 / 17.9 ms | 125.3 / 141.9 ms |
| 40 ms (default) | 22 ms | 2.2 to 3.3 / 13.1 to 19.5 ms | 23.4 / 36.9 ms |
| 40 ms, 14 busy loops on 12 threads | 23 ms | 2.9 / 8.3 ms | |

"librespot's position" is the uncorrected position of the decoded packet,
which is what a player built on librespot events would show. The largest
error is always the first click after a start, when the output's latency is
estimated before the first measurement; every later click, including those
right after the seek, the resume and the track change, is within a few ms.

## Dropouts (20 s tone)

| Output buffer | Idle | 14 busy loops on 12 threads (load 12) |
|---|---|---|
| 20 ms | 0 | 0 |
| 40 ms | 0 | 0 |
| 60 ms | 0 | 0 |

The default is 40 ms, twice the smallest buffer that held under full load, so
there is room on slower laptops. The stream then asks PipeWire for a 10 ms
quantum (`node.latency` 441/44100) instead of 4630/44100 (105 ms) with the
server's default.

## What NIRUAMP shows

NIRUAMP 0.10.0's `tests/vis-sync.sh` measures the spectrum and the LED clock
against heard clicks (see NIRUAMP's CHANGELOG).
