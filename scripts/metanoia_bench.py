#!/usr/bin/env python3
"""
Metanoia Universal TTS Performance & Bottleneck Feedback Machine.

Works on macOS, Linux, Windows (local `metanoia-tts` worker), and Android (USB or Wireless ADB).
Auto-detects installed quant (Q4_K_M vs Q8_0), hardware, power mode / thermal throttling,
and prints a crystal-clear phase breakdown + bottleneck diagnosis.

Usage:
  uv run --no-project python3 scripts/metanoia_bench.py --target desktop --voice scourby
  uv run --no-project python3 scripts/metanoia_bench.py --target android --voice dawkins
  uv run --no-project python3 scripts/metanoia_bench.py --target android --adb 192.168.1.42:37891 --voice dawkins
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

DEFAULT_TEXTS = [
    "In the beginning God created the heaven and the earth.",
    "For God so loved the world, that he gave his only begotten Son.",
]


def detect_macos_low_power() -> str | None:
    if platform.system() != "Darwin":
        return None
    try:
        out = subprocess.check_output(["pmset", "-g"], text=True, stderr=subprocess.DEVNULL)
        for line in out.splitlines():
            if "lowpowermode" in line.lower() and "1" in line:
                return "WARNING: macOS Low Power Mode is ON (P-cores throttled ~2x slower!)"
    except Exception:
        pass
    return None


def detect_quants(model_dir: Path) -> list[str]:
    if not model_dir.is_dir():
        return []
    return sorted(f.name for f in model_dir.iterdir() if f.suffix == ".gguf")


def find_desktop_worker() -> Path:
    candidates = [
        Path("/Applications/Metanoia.app/Contents/MacOS/metanoia-tts"),
        Path(__file__).resolve().parent.parent / "rust/target/release/metanoia-tts",
        Path(__file__).resolve().parent.parent / "rust/target/release/metanoia-tts.exe",
    ]
    for c in candidates:
        if c.is_file():
            return c
    raise FileNotFoundError(
        "Could not find `metanoia-tts` binary. Build with `cargo build --release -p metanoia-tts-worker`."
    )


def default_base_dir() -> Path:
    if platform.system() == "Darwin":
        return Path.home() / "Library/Application Support/Metanoia"
    if platform.system() == "Windows":
        return Path(os.environ.get("APPDATA", Path.home())) / "Metanoia"
    return Path.home() / ".local/share/metanoia"


def bench_desktop(args: argparse.Namespace) -> int:
    worker = Path(args.worker) if args.worker else find_desktop_worker()
    base = Path(args.base_dir) if args.base_dir else default_base_dir()
    model_dir = Path(args.model_dir) if args.model_dir else (base / "models/qwen3")
    voices_json = base / "voices.json"

    print("=== Metanoia Universal TTS Feedback Machine (Desktop) ===")
    print(f"Host   : {platform.system()} {platform.machine()} ({os.cpu_count()} logical CPUs)")
    print(f"Worker : {worker}")
    print(f"Models : {', '.join(detect_quants(model_dir)) or 'none found'}")
    lp = detect_macos_low_power()
    if lp:
        print(f"Power  : {lp}")

    cmd = [str(worker), "--model-dir", str(model_dir), "--base-dir", str(base)]
    if voices_json.is_file():
        cmd += ["--voices", str(voices_json)]
    if args.threads:
        cmd += ["--threads", str(args.threads)]

    t0 = time.monotonic()
    proc = subprocess.Popen(
        cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    assert proc.stdin and proc.stdout
    hello = proc.stdout.readline().strip()
    load_s = time.monotonic() - t0
    print(f"Load   : {load_s:.2f}s | {hello}")

    last_metrics: dict[str, Any] = {}
    for idx, text in enumerate(DEFAULT_TEXTS, 1):
        req = {
            "op": "synthesize",
            "id": f"fb-{idx}",
            "voice": args.voice,
            "text": text,
            "language": "en",
            "stream": False,
        }
        ts = time.monotonic()
        proc.stdin.write(json.dumps(req) + "\n")
        proc.stdin.flush()
        resp = json.loads(proc.stdout.readline())
        wall_s = time.monotonic() - ts
        sr = resp.get("sample_rate", 24000)
        audio_s = resp.get("samples", 0) / max(sr, 1)
        tm = resp.get("timings_ms", {})
        total_ms = tm.get("total", wall_s * 1000.0)
        rtf = (total_ms / 1000.0) / max(audio_s, 0.01)
        fa = tm.get("first_audio", 0.0)
        pf = tm.get("prefill", 0.0)
        tk = tm.get("talker", 0.0)
        pr = tm.get("predictor", 0.0)
        cd = tm.get("codec", 0.0)

        label = "Pass 1 (cold voice)" if idx == 1 else "Pass 2 (warm steady)"
        print(f"\n--- {label}: {audio_s:.2f}s audio | wall={wall_s:.2f}s | TOTAL_RTF={rtf:.2f}x ---")
        print(
            f"  first_audio={fa:.0f}ms | prefill={pf:.0f}ms | "
            f"talker={tk:.0f}ms ({tk/1000/max(audio_s,0.01):.2f}x) | "
            f"predictor={pr:.0f}ms ({pr/1000/max(audio_s,0.01):.2f}x) | "
            f"codec={cd:.0f}ms ({cd/1000/max(audio_s,0.01):.2f}x)"
        )
        last_metrics = {
            "load_s": round(load_s, 2),
            "audio_s": round(audio_s, 2),
            "first_audio_ms": round(fa, 1),
            "prefill_ms": round(pf, 1),
            "talker_ms": round(tk, 1),
            "predictor_ms": round(pr, 1),
            "codec_ms": round(cd, 1),
            "total_rtf": round(rtf, 3),
        }

    proc.stdin.write(json.dumps({"op": "shutdown"}) + "\n")
    proc.stdin.flush()
    proc.wait(timeout=10)

    print("\n=== Bottleneck Diagnosis ===")
    rtf = last_metrics.get("total_rtf", 99.0)
    fa = last_metrics.get("first_audio_ms", 9999.0)
    grade = "A+ (Sub-second & Faster than Realtime)" if (fa < 1000 and rtf < 1.0) else (
        "B (Realtime-capable)" if rtf <= 1.15 else "C (Slower than realtime - check bottlenecks)"
    )
    print(f"Grade  : {grade}")
    phases = {
        "predictor": last_metrics.get("predictor_ms", 0.0),
        "talker": last_metrics.get("talker_ms", 0.0),
        "codec": last_metrics.get("codec_ms", 0.0),
        "prefill": last_metrics.get("prefill_ms", 0.0),
    }
    top_phase, top_ms = max(phases.items(), key=lambda kv: kv[1])
    print(f"Top bottleneck: {top_phase} ({top_ms:.0f} ms)")
    if lp:
        print(f"Action : Turn off macOS Low Power Mode or plug in power for ~2x faster RTF.")
    if args.json:
        print(json.dumps(last_metrics, indent=2))
    return 0


def bench_android(args: argparse.Namespace) -> int:
    if args.adb:
        print(f"Connecting wireless ADB to {args.adb}...")
        subprocess.run(["adb", "connect", args.adb], check=False)
    script = Path(__file__).resolve().parent / "android_tts_bench.py"
    cmd = [sys.executable, str(script), "--voice", args.voice, "--runs", "2"]
    if args.cold:
        cmd.append("--cold")
    if args.json:
        cmd.append("--json")
    return subprocess.call(cmd)


def main() -> int:
    p = argparse.ArgumentParser(description="Metanoia Universal TTS Feedback & Benchmark Machine")
    p.add_argument("--target", choices=["desktop", "android"], default="desktop")
    p.add_argument("--voice", default="scourby")
    p.add_argument("--threads", type=int, default=None)
    p.add_argument("--worker", default=None)
    p.add_argument("--base-dir", default=None)
    p.add_argument("--model-dir", default=None)
    p.add_argument("--adb", default=None, help="Wireless ADB address ip:port (for --target android)")
    p.add_argument("--cold", action="store_true")
    p.add_argument("--json", action="store_true")
    args = p.parse_args()
    return bench_android(args) if args.target == "android" else bench_desktop(args)


if __name__ == "__main__":
    sys.exit(main())
