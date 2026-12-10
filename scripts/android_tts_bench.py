#!/usr/bin/env python3
"""
Fast E2E Android Custom Qwen3 TTS Benchmark & Bottleneck Telemetry Harness.

Triggers real in-process Qwen3 TTS narration on a USB-connected Android device via ADB,
streams live stage transitions and RSS memory from the pure-Rust LAN diagnostics server
(port 8787 forwarded over USB), and prints an actionable bottleneck breakdown.

Usage:
  uv run python3 scripts/android_tts_bench.py --voice dawkins
  uv run python3 scripts/android_tts_bench.py --voice scourby --runs 2 --cold
  uv run python3 scripts/android_tts_bench.py --voice dawkins --text "In the beginning God created the heaven and the earth."
"""

from __future__ import annotations

import argparse
import json
import shlex
import subprocess
import sys
import time
import urllib.error
import urllib.request
from typing import Any

PKG = "com.bytecats.metanoia"
ACTIVITY = f"{PKG}/.reader.ReaderActivity"
DIAG_PORT = 8787
DIAG_URL = f"http://127.0.0.1:{DIAG_PORT}/status"

DEFAULT_TEXT = (
    "In the beginning God created the heaven and the earth. "
    "And the earth was without form, and void."
)


def adb(*args: str, check: bool = True) -> str:
    cmd = ["adb", *args]
    res = subprocess.run(cmd, capture_output=True, text=True)
    if check and res.returncode != 0:
        raise RuntimeError(f"adb {' '.join(args)} failed:\n{res.stderr.strip()}")
    return res.stdout.strip()


def fetch_status(timeout: float = 2.0) -> dict[str, Any] | None:
    try:
        with urllib.request.urlopen(DIAG_URL, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError, OSError):
        return None


def read_thermal_status() -> str:
    out = adb("shell", "dumpsys", "thermalservice", check=False)
    for line in out.splitlines():
        if "Thermal Status:" in line:
            return line.strip()
    return "Thermal Status: unknown"


def ensure_device_and_forward() -> str:
    out = adb("devices")
    lines = [l for l in out.splitlines()[1:] if l.strip() and "\tdevice" in l]
    if not lines:
        raise RuntimeError("No Android device attached via adb.")
    serial = lines[0].split("\t")[0]
    adb("forward", f"tcp:{DIAG_PORT}", f"tcp:{DIAG_PORT}")
    return serial


def trigger_synthesis(voice: str, text: str, clear_cache: bool) -> None:
    parts = [
        "am",
        "start",
        "-W",
        "-n",
        ACTIVITY,
        "--es",
        "bench_voice",
        shlex.quote(voice),
        "--es",
        "bench_text",
        shlex.quote(text),
    ]
    if clear_cache:
        parts.extend(["--ez", "bench_clear_cache", "true"])
    adb("shell", " ".join(parts))


def run_benchmark(args: argparse.Namespace) -> int:
    serial = ensure_device_and_forward()
    model = adb("shell", "getprop", "ro.product.model", check=False)
    print(f"=== Metanoia Android E2E Qwen3 TTS Benchmark ===")
    print(f"Device : {model} ({serial})")
    print(f"Voice  : {args.voice} | Runs: {args.runs} | Cold: {args.cold}")
    print(f"Thermal: {read_thermal_status()}")

    if args.cold:
        print("Cold start requested: stopping app...")
        adb("shell", "am", "force-stop", PKG, check=False)
        time.sleep(0.6)

    # Ensure app is alive so :8787 comes up before we snapshot baseline segments
    if fetch_status() is None:
        adb("shell", "am", "start", "-W", "-n", ACTIVITY)
        for _ in range(40):
            if fetch_status() is not None:
                break
            time.sleep(0.25)

    results: list[dict[str, Any]] = []
    for run_idx in range(1, args.runs + 1):
        baseline = fetch_status() or {}
        prev_segs = baseline.get("recent_segments", [])
        last_ts = prev_segs[-1]["ts_ms"] if prev_segs else 0

        run_text = args.text
        if args.runs > 1 and not args.allow_cache:
            run_text = f"{args.text} Pass {run_idx}."

        print(f"\n--- Run {run_idx}/{args.runs} ---")
        t0 = time.monotonic()
        trigger_synthesis(args.voice, run_text, clear_cache=(not args.allow_cache and run_idx == 1))

        last_stage = ""
        peak_rss = 0.0
        stall_count = 0
        matched_seg: dict[str, Any] | None = None
        hw_info: dict[str, Any] = {}

        while time.monotonic() - t0 < args.timeout:
            snap = fetch_status()
            if snap is None:
                time.sleep(0.2)
                continue
            hw_info = snap.get("hardware", hw_info)
            rss = float(snap.get("rss_mb", 0.0))
            if rss > peak_rss:
                peak_rss = rss
            stage = f"{snap.get('active_stage', '')}: {snap.get('active_detail', '')}"
            if stage != last_stage:
                elapsed = time.monotonic() - t0
                print(f"  [{elapsed:6.2f}s] {stage}  (RSS {rss:.0f} MB)")
                last_stage = stage
            if snap.get("stalled"):
                stall_count += 1
            segs = snap.get("recent_segments", [])
            new_segs = [s for s in segs if int(s.get("ts_ms", 0)) > last_ts]
            if new_segs:
                matched_seg = new_segs[-1]
                break
            time.sleep(0.2)

        wall_s = time.monotonic() - t0
        if matched_seg is None:
            print(f"  TIMEOUT after {wall_s:.1f}s waiting for SegmentDone.")
            return 2

        ttfa_ms = int(matched_seg.get("first_chunk_ms", 0))
        audio_s = float(matched_seg.get("audio_secs", 0.0))
        elapsed_s = float(matched_seg.get("elapsed_secs", 0.0))
        total_rtf = float(matched_seg.get("rtf", 0.0))
        steady_rtf = float(matched_seg.get("steady_rtf", 0.0))
        chunks = int(matched_seg.get("chunks", 0))

        print(f"  RESULT : audio={audio_s:.2f}s | elapsed={elapsed_s:.2f}s | wall={wall_s:.2f}s")
        print(f"  METRICS: TTFA={ttfa_ms} ms | steady_RTF={steady_rtf:.2f}x | total_RTF={total_rtf:.2f}x | chunks={chunks} | peak_RSS={peak_rss:.0f} MB | stalls={stall_count}")
        ref_ms = float(matched_seg.get("ref_ms", 0.0))
        prefill_ms = float(matched_seg.get("prefill_ms", 0.0))
        talker_ms = float(matched_seg.get("talker_ms", 0.0))
        predictor_ms = float(matched_seg.get("predictor_ms", 0.0))
        codec_ms = float(matched_seg.get("codec_ms", 0.0))
        if prefill_ms > 0 or talker_ms > 0 or predictor_ms > 0 or codec_ms > 0:
            print(
                f"  PHASES : ref={ref_ms:.0f}ms | prefill={prefill_ms:.0f}ms | "
                f"talker={talker_ms:.0f}ms ({talker_ms/1000/max(audio_s,0.01):.2f}x) | "
                f"predictor={predictor_ms:.0f}ms ({predictor_ms/1000/max(audio_s,0.01):.2f}x) | "
                f"codec={codec_ms:.0f}ms ({codec_ms/1000/max(audio_s,0.01):.2f}x)"
            )
        results.append(
            {
                "run": run_idx,
                "voice": matched_seg.get("voice"),
                "audio_secs": audio_s,
                "elapsed_secs": elapsed_s,
                "wall_secs": round(wall_s, 3),
                "first_chunk_ms": ttfa_ms,
                "steady_rtf": round(steady_rtf, 3),
                "total_rtf": round(total_rtf, 3),
                "chunks": chunks,
                "peak_rss_mb": round(peak_rss, 1),
                "stalls": stall_count,
                "hardware": hw_info,
            }
        )

    print("\n=== Bottleneck Diagnosis ===")
    last = results[-1]
    hw = last.get("hardware", {})
    if hw:
        print(
            f"SoC: {hw.get('soc')} | P-cores: {hw.get('perf_cores')}/{hw.get('total_cores')} "
            f"{hw.get('perf_core_ids')} | Backend: {hw.get('backend')}"
        )
    ttfa = last["first_chunk_ms"]
    steady = last["steady_rtf"]
    total = last["total_rtf"]
    if ttfa > 2000:
        print(f"- [HIGH] Time-to-first-audio is {ttfa} ms (>2000 ms): prefill / cold voice prep or model load dominates latency.")
    elif ttfa > 1000:
        print(f"- [MED]  Time-to-first-audio is {ttfa} ms (target <1000 ms): optimize prefill matmul / chunk-1 flush.")
    else:
        print(f"- [OK]   Sub-second TTFA achieved ({ttfa} ms)!")

    if steady > 1.0:
        print(f"- [HIGH] Steady decode RTF is {steady:.2f}x (>1.0x realtime): Talker+Predictor+Codec decode cannot keep up with playback without buffering.")
    elif steady > 0.75:
        print(f"- [MED]  Steady decode RTF is {steady:.2f}x (realtime, modest headroom under thermal load).")
    else:
        print(f"- [OK]   Faster-than-realtime steady decode ({steady:.2f}x RTF, strong thermal headroom).")

    print(f"- Thermal after run: {read_thermal_status()}")
    if args.json:
        print("\n" + json.dumps(results, indent=2))
    return 0


def main() -> int:
    p = argparse.ArgumentParser(description="Metanoia Android E2E Custom Qwen3 TTS Benchmark")
    p.add_argument("--voice", default="dawkins", help="Cloned voice name (default: dawkins)")
    p.add_argument("--text", default=DEFAULT_TEXT, help="Text to synthesize")
    p.add_argument("--runs", type=int, default=1, help="Number of benchmark passes")
    p.add_argument("--cold", action="store_true", help="Force-stop app before run 1")
    p.add_argument("--allow-cache", action="store_true", help="Allow verse PCM cache hits")
    p.add_argument("--timeout", type=float, default=120.0, help="Per-run timeout in seconds")
    p.add_argument("--json", action="store_true", help="Print JSON summary at end")
    return run_benchmark(p.parse_args())


if __name__ == "__main__":
    sys.exit(main())
