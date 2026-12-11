#!/usr/bin/env python3
"""
Hard pre-push speed & runaway gate across ALL packaged voices.

Boots one resident `metanoia-tts` worker and synthesizes a real verse for every
voice in `voices.json`. Fails the push if ANY packaged voice:
  - errors or produces empty/corrupt audio
  - misses EOS and hits a runaway (audio > 14.0 s for a 1-sentence verse)
  - exceeds the latency / RTF budget (power-aware for macOS Low Power Mode)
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

TEST_VERSE = "In the beginning God created the heaven and the earth."


def is_macos_low_power() -> bool:
    if platform.system() != "Darwin":
        return False
    try:
        out = subprocess.check_output(["pmset", "-g"], text=True, stderr=subprocess.DEVNULL)
        return any("lowpowermode" in line.lower() and "1" in line for line in out.splitlines())
    except Exception:
        return False


def default_base_dir() -> Path:
    if platform.system() == "Darwin":
        return Path.home() / "Library/Application Support/Metanoia"
    if platform.system() == "Windows":
        return Path(os.environ.get("APPDATA", Path.home())) / "Metanoia"
    return Path.home() / ".local/share/metanoia"


def find_worker() -> Path:
    repo_root = Path(__file__).resolve().parent.parent
    candidates = [
        repo_root / "rust/target/release/metanoia-tts",
        repo_root / "rust/target/release/metanoia-tts.exe",
        Path("/Applications/Metanoia.app/Contents/MacOS/metanoia-tts"),
    ]
    existing = [c for c in candidates if c.is_file()]
    if not existing:
        raise FileNotFoundError(
            "Could not find `metanoia-tts`. Build with `cargo build --release -p metanoia-tts-worker`."
        )
    # Prefer the most recently built binary so local fixes are always tested.
    existing.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    return existing[0]


def main() -> int:
    ap = argparse.ArgumentParser(description="Gate all packaged Metanoia voices on speed & EOS")
    ap.add_argument("--worker", help="Path to metanoia-tts binary")
    ap.add_argument("--base-dir", help="Path to Metanoia data dir containing voices.json")
    ap.add_argument("--model-dir", help="Path to Qwen3 GGUF models dir")
    ap.add_argument("--threads", type=int, help="Explicit thread count override")
    args = ap.parse_args()

    base = Path(args.base_dir) if args.base_dir else default_base_dir()
    model_dir = Path(args.model_dir) if args.model_dir else (base / "models/qwen3")
    voices_json = base / "voices.json"

    if not voices_json.is_file() or not model_dir.is_dir():
        print(
            f"[all-voices-gate] SKIP: local voices/models not found at {base} "
            "(CI/fresh host without local GGUF pack)."
        )
        return 0

    voices_map: dict[str, Any] = json.loads(voices_json.read_text(encoding="utf-8"))
    voices = sorted(voices_map.keys())
    if not voices:
        print("[all-voices-gate] FAIL: voices.json contains 0 voices.", file=sys.stderr)
        return 1

    worker = Path(args.worker) if args.worker else find_worker()
    low_power = is_macos_low_power()
    cpus = os.cpu_count() or 4
    try:
        load1 = os.getloadavg()[0]
    except OSError:
        load1 = 0.0
    # If unrelated host processes are saturating the CPU (e.g. parallel builds), scale only the
    # wall-clock budgets proportionally to run-queue oversubscription while keeping EOS runaway
    # & audio validity strictly unchanged.
    contention_scale = max(1.0, min(8.0, load1 / max(cpus * 0.5, 1.0))) if load1 > cpus * 0.75 else 1.0

    # Steady-state streaming throughput (talker + predictor + codec) gates multi-verse smoothness;
    # prefill_ms gates one-shot voice-switch latency independently of verse duration.
    # macOS Low Power Mode throttles P-cores ~2x-2.5x under sustained 10-voice load.
    max_steady_rtf = (2.80 if low_power else 1.15) * contention_scale
    max_prefill_ms = (3500.0 if low_power else 1500.0) * contention_scale
    max_pred_rtf = (1.45 if low_power else 0.65) * contention_scale

    print("=== Metanoia All-Packaged-Voices Speed & Runaway Gate ===")
    print(f"Worker : {worker}")
    print(f"Voices : {len(voices)} ({', '.join(voices)})")
    mode_tag = " [macOS Low Power Mode ON]" if low_power else " [Full Power]"
    if contention_scale > 1.01:
        mode_tag += f" [Host load {load1:.1f}/{cpus} -> x{contention_scale:.2f} wall scale]"
    print(
        f"Budget : steady <= {max_steady_rtf:.2f}x | pred <= {max_pred_rtf:.2f}x | "
        f"prefill <= {max_prefill_ms:.0f}ms | audio in [1.2s, 14.0s]{mode_tag}"
    )

    cmd = [
        str(worker),
        "--model-dir",
        str(model_dir),
        "--base-dir",
        str(base),
        "--voices",
        str(voices_json),
    ]
    if args.threads:
        cmd += ["--threads", str(args.threads)]

    proc = subprocess.Popen(
        cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    assert proc.stdin and proc.stdout
    hello = proc.stdout.readline().strip()
    if not hello:
        print("[all-voices-gate] FAIL: worker exited before hello.", file=sys.stderr)
        return 1

    print(
        f"\n{'Voice':<10} {'Audio':>7} {'Wall':>7} {'RTF':>7} {'1stAud':>8} "
        f"{'Talker':>8} {'Pred':>8} {'Codec':>8}  Status"
    )
    print("-" * 82)

    failures: list[str] = []
    for idx, voice in enumerate(voices, 1):
        req = {
            "op": "synthesize",
            "id": f"gate-{idx}-{voice}",
            "voice": voice,
            "text": TEST_VERSE,
            "language": "en",
            "stream": False,
        }
        t0 = time.monotonic()
        proc.stdin.write(json.dumps(req) + "\n")
        proc.stdin.flush()
        line = proc.stdout.readline()
        wall_s = time.monotonic() - t0
        if not line:
            failures.append(f"{voice}: worker crashed / EOF")
            print(f"{voice:<10} {'--':>7} {wall_s:>6.2f}s {'--':>7} {'--':>8} {'--':>8} {'--':>8} {'--':>8}  FAIL (EOF)")
            break

        resp = json.loads(line)
        if resp.get("event") != "done":
            msg = resp.get("message", str(resp))
            failures.append(f"{voice}: {msg}")
            print(f"{voice:<10} {'--':>7} {wall_s:>6.2f}s {'--':>7} {'--':>8} {'--':>8} {'--':>8} {'--':>8}  FAIL ({msg})")
            continue

        sr = resp.get("sample_rate", 24000)
        audio_s = resp.get("samples", 0) / max(sr, 1)
        tm = resp.get("timings_ms", {})
        first_ms = float(tm.get("first_audio", 0.0))
        prefill_ms = float(tm.get("prefill", 0.0))
        talker_ms = float(tm.get("talker", 0.0))
        pred_ms = float(tm.get("predictor", 0.0))
        codec_ms = float(tm.get("codec", 0.0))
        rtf = wall_s / max(audio_s, 1e-6)
        pred_rtf = (pred_ms / 1000.0) / max(audio_s, 1e-6)
        steady_rtf = ((talker_ms + pred_ms + codec_ms) / 1000.0) / max(audio_s, 1e-6)

        reasons: list[str] = []
        if audio_s < 1.2:
            reasons.append(f"audio too short ({audio_s:.2f}s)")
        if audio_s > 14.0:
            reasons.append(f"EOS runaway ({audio_s:.2f}s > 14.0s)")
        if steady_rtf > max_steady_rtf:
            reasons.append(f"steady {steady_rtf:.2f}x > {max_steady_rtf:.2f}x")
        if pred_rtf > max_pred_rtf:
            reasons.append(f"pred {pred_rtf:.2f}x > {max_pred_rtf:.2f}x")
        if prefill_ms > max_prefill_ms:
            reasons.append(f"prefill {prefill_ms:.0f}ms > {max_prefill_ms:.0f}ms")

        status = "PASS" if not reasons else "FAIL (" + "; ".join(reasons) + ")"
        if reasons:
            failures.append(f"{voice}: " + "; ".join(reasons))

        print(
            f"{voice:<10} {audio_s:>6.2f}s {wall_s:>6.2f}s {rtf:>6.2f}x "
            f"{first_ms:>6.0f}ms {talker_ms/1000/max(audio_s,1e-6):>6.2f}x "
            f"{pred_rtf:>6.2f}x {codec_ms/1000/max(audio_s,1e-6):>6.2f}x  {status}"
        )

    proc.stdin.write(json.dumps({"op": "shutdown"}) + "\n")
    proc.stdin.flush()
    proc.wait(timeout=10)

    print("-" * 82)
    if failures:
        print(f"[all-voices-gate] FAILED ({len(failures)}/{len(voices)} voices failed):")
        for f in failures:
            print(f"  - {f}")
        return 1

    print(f"[all-voices-gate] PASSED ({len(voices)}/{len(voices)} packaged voices green!)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
