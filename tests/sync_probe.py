#!/usr/bin/env python3
"""Timing probe for tests/position-sync.sh (inside a private PipeWire only).

  sync_probe.py clicks SECONDS STATUS_SOCKET OUT.json
      Listen on the null sink's monitor for the clicks of
      `niruspot --test-clicks` and read the status socket at the same time;
      report, for every click heard, where the status put the position at
      that moment against the second the click belongs to.
  sync_probe.py tone SECONDS OUT.json
      Listen to `niruspot --test-tone` and count dropouts (2.7 ms windows
      without the tone between its first and last sound).

The time a sample reaches the monitor is the read time minus the record
latency PulseAudio reports: "heard" in a null sink.
"""
import ctypes
import json
import math
import socket
import sys
import threading
import time
from array import array

RATE = 48000
CH = 2
FRAG = 128  # frames per read: 2.7 ms


class Spec(ctypes.Structure):
    _fields_ = [("format", ctypes.c_int), ("rate", ctypes.c_uint32), ("channels", ctypes.c_uint8)]


class Attr(ctypes.Structure):
    _fields_ = [(n, ctypes.c_uint32) for n in ("maxlength", "tlength", "prebuf", "minreq", "fragsize")]


def now_ns():
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC)


class Monitor:
    def __init__(self, device="niruspot_null.monitor"):
        self.lib = ctypes.CDLL("libpulse-simple.so.0")
        self.lib.pa_simple_new.restype = ctypes.c_void_p
        self.lib.pa_simple_get_latency.restype = ctypes.c_uint64
        self.lib.pa_simple_get_latency.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_int)]
        self.lib.pa_simple_read.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int)]
        spec = Spec(5, RATE, CH)  # float32le
        attr = Attr(0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, FRAG * CH * 4)
        err = ctypes.c_int(0)
        self.s = self.lib.pa_simple_new(None, b"sync-probe", 2, device.encode(), b"probe",
                                        ctypes.byref(spec), None, ctypes.byref(attr), ctypes.byref(err))
        if not self.s:
            raise SystemExit(f"probe: cannot record {device} (error {err.value})")
        self.buf = (ctypes.c_float * (FRAG * CH))()

    def read(self):
        """One fragment: (time the first sample reached the monitor, samples L)."""
        err = ctypes.c_int(0)
        if self.lib.pa_simple_read(self.s, self.buf, FRAG * CH * 4, ctypes.byref(err)) < 0:
            raise SystemExit("probe: read failed")
        t = now_ns()
        lat = self.lib.pa_simple_get_latency(self.s, ctypes.byref(err))
        first = t - lat * 1000 - FRAG * 1_000_000_000 // RATE
        return first, self.buf[0::CH]


def status_reader(path, out, stop):
    for _ in range(100):
        try:
            s = socket.socket(socket.AF_UNIX)
            s.connect(path)
            break
        except OSError:
            time.sleep(0.05)
    else:
        return
    f = s.makefile("r")
    for line in f:
        out.append((now_ns(), json.loads(line)))
        if stop.is_set():
            break


def shown(st, t):
    """Position (ms) the status says at monotonic time t."""
    p = st["position_ms"]
    if st["state"] == "playing" and t > st["at_ns"]:
        p += (t - st["at_ns"]) / 1e6
    if st["duration_ms"]:
        p = min(p, st["duration_ms"])
    return p


def clicks(secs, sock, out_path):
    mon = Monitor()
    lines = []
    stop = threading.Event()
    th = threading.Thread(target=status_reader, args=(sock, lines, stop), daemon=True)
    th.start()
    onsets = []
    quiet = 1.0
    pending = None
    end = time.monotonic() + secs
    while time.monotonic() < end:
        t0, x = mon.read()
        for i, v in enumerate(x):
            a = abs(v)
            if pending is not None:
                pending[1] = max(pending[1], a)
                pending[2] -= 1
                if pending[2] == 0:
                    onsets.append((pending[0], pending[1]))
                    pending = None
                continue
            if a > 0.03 and quiet > 0.3:
                pending = [t0 + i * 1_000_000_000 // RATE, a, RATE // 100]
                quiet = 0.0
            elif a < 0.01:
                quiet += 1 / RATE
    stop.set()
    rows = []
    for t, peak in onsets:
        k5 = max(0, min(4, round((peak - 0.15) / 0.1)))
        known = [st for (tr, st) in lines if tr <= t]
        if not known:
            continue
        st = known[-1]
        pred = shown(st, t)
        raw = dict(st, at_ns=st["at_ns"] - st["latency_ms"] * 1_000_000)
        pred_raw = shown(raw, t)
        # The click's own second: the nearest whole second with its code.
        j = round(pred / 1000)
        best = min((c for c in range(j - 3, j + 4) if c >= 0 and c % 5 == k5),
                   key=lambda c: abs(c * 1000 - pred))
        rows.append({"t": t, "track": st["track"][-6:], "second": best, "shown_ms": round(pred, 1),
                     "error_ms": round(pred - best * 1000, 1), "raw_error_ms": round(pred_raw - best * 1000, 1),
                     "latency_ms": st["latency_ms"], "peak": round(peak, 3)})
    print(f"probe: {len(onsets)} clicks heard, {len(rows)} with a status", file=sys.stderr)
    errs = [abs(r["error_ms"]) for r in rows]
    raws = [abs(r["raw_error_ms"]) for r in rows]

    def stats(v):
        if not v:
            return {}
        v = sorted(v)
        return {"n": len(v), "mean": round(sum(v) / len(v), 1), "p50": v[len(v) // 2],
                "p95": v[min(len(v) - 1, int(len(v) * 0.95))], "max": v[-1]}

    lat = [st["latency_ms"] for _, st in lines if st["state"] == "playing"]
    rep = {"clicks": rows, "status_lines": len(lines), "abs_error": stats(errs), "abs_raw_error": stats(raws),
           "latency_ms": sorted(lat)[len(lat) // 2] if lat else None}
    json.dump(rep, open(out_path, "w"), indent=1)
    print(json.dumps({k: rep[k] for k in ("status_lines", "abs_error", "abs_raw_error", "latency_ms")}))


def tone(secs, out_path):
    mon = Monitor()
    win = []
    end = time.monotonic() + secs
    while time.monotonic() < end:
        _, x = mon.read()
        win.append(math.sqrt(sum(v * v for v in x) / len(x)))
    loud = [i for i, r in enumerate(win) if r > 0.05]
    gaps = 0
    if loud:
        run = 0
        for r in win[loud[0]:loud[-1] + 1]:
            if r < 0.02:
                run += 1
            else:
                gaps += run > 0
                run = 0
    rep = {"windows": len(win), "tone_s": round((loud[-1] - loud[0]) * FRAG / RATE, 2) if loud else 0,
           "dropouts": gaps}
    json.dump(rep, open(out_path, "w"))
    print(json.dumps(rep))


if __name__ == "__main__":
    if sys.argv[1] == "clicks":
        clicks(float(sys.argv[2]), sys.argv[3], sys.argv[4])
    else:
        tone(float(sys.argv[2]), sys.argv[3])
