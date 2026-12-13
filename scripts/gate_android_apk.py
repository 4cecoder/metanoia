#!/usr/bin/env python3
"""
Metanoia Android APK Pre-Launch Performance, Stability & Parity Gate.

Run this BEFORE shipping or sideloading ANY Android APK:
  1. Verifies ARM64 `libmetanoia_jni.so` inside the APK (presence, non-trivial size,
     required JNI symbols including Qwen4 memory trim & P-core rayon pinning).
  2. Runs Kotlin unit tests (`./gradlew testDebugUnitTest --no-daemon`).
  3. Runs Rust release speed, parity, <=3.5 GB RSS memory, compat & realtime gates.
  4. If an Android device is attached via ADB, installs the APK and verifies clean
     launch, <= 3.5 GB RSS (`dumpsys meminfo`), and zero native/Java crashes in `logcat`.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

REQUIRED_JNI_SYMBOLS = [
    b"Java_com_bytecats_metanoia_bridge_NativeCore_nativeTrimLlmExpertCache",
    b"Java_com_bytecats_metanoia_bridge_NativeCore_nativeQwen4MemoryStatsJson",
    b"Java_com_bytecats_metanoia_bridge_NativeCore_nativeEdgeLlmReply",
    b"Java_com_bytecats_metanoia_core_NativeCore_nativeGreekTutorReply",
    b"metanoia-pcore-",
]


def run(cmd: list[str], cwd: Path | None = None, env: dict[str, str] | None = None) -> None:
    print(f"[apk-gate] $ {' '.join(cmd)}")
    subprocess.run(cmd, cwd=cwd, env=env, check=True)


def verify_apk_jni(apk: Path) -> None:
    if not apk.is_file():
        raise FileNotFoundError(f"APK not found: {apk}")
    size_mb = apk.stat().st_size / (1024 * 1024)
    print(f"[apk-gate] Inspecting APK: {apk} ({size_mb:.1f} MB)")
    with zipfile.ZipFile(apk, "r") as zf:
        jni_entry = "lib/arm64-v8a/libmetanoia_jni.so"
        if jni_entry not in zf.namelist():
            raise RuntimeError(f"Missing {jni_entry} inside APK!")
        data = zf.read(jni_entry)
        jni_mb = len(data) / (1024 * 1024)
        print(f"[apk-gate] Found {jni_entry} ({jni_mb:.1f} MB)")
        if jni_mb < 5.0:
            raise RuntimeError(f"{jni_entry} suspiciously small ({jni_mb:.1f} MB)")
        missing = [s.decode() for s in REQUIRED_JNI_SYMBOLS if s not in data]
        if missing:
            raise RuntimeError(f"Missing required symbols in {jni_entry}: {missing}")
    print("[apk-gate] PASS: ARM64 libmetanoia_jni.so symbols & P-core rayon pool verified.")


def run_kotlin_tests(repo: Path) -> None:
    env = os.environ.copy()
    jbr = Path("/Applications/Android Studio.app/Contents/jbr/Contents/Home")
    if jbr.is_dir():
        env["JAVA_HOME"] = str(jbr)
    run(["./gradlew", "testDebugUnitTest", "--no-daemon"], cwd=repo / "mobile", env=env)
    print("[apk-gate] PASS: Android Kotlin unit tests green.")


def run_rust_release_gates(repo: Path) -> None:
    env = os.environ.copy()
    env["RAYON_NUM_THREADS"] = "4"
    rust_dir = repo / "rust"
    run(
        [
            "cargo",
            "test",
            "--release",
            "-p",
            "metanoia-qwen",
            "--test",
            "perf_tdd",
            "--test",
            "qwen4_perf_tdd",
            "--test",
            "qwen4_parity_tdd",
            "--test",
            "qwen4_memory_tdd",
            "--",
            "--test-threads=1",
        ],
        cwd=rust_dir,
        env=env,
    )
    run(
        [
            "cargo",
            "test",
            "-p",
            "metanoia-tutor",
            "--test",
            "realtime_call_tdd",
            "--test",
            "qwen4_compat_tdd",
        ],
        cwd=rust_dir,
        env=env,
    )
    run(
        [
            "cargo",
            "test",
            "-p",
            "metanoia-desktop",
            "--lib",
            "habakkuk_short_verse_one_releases_immediately_without_holding_for_long_chapter",
        ],
        cwd=rust_dir,
        env=env,
    )
    print("[apk-gate] PASS: All Rust release speed, parity, <=3.5 GB RSS & realtime gates green.")


def run_adb_device_gate(apk: Path) -> None:
    adb = shutil.which("adb")
    if not adb:
        sdk_adb = Path.home() / "Library/Android/sdk/platform-tools/adb"
        if sdk_adb.is_file():
            adb = str(sdk_adb)
    if not adb:
        print("[apk-gate] SKIP ADB: adb binary not found.")
        return
    out = subprocess.check_output([adb, "devices"], text=True)
    devices = [
        line.split()[0]
        for line in out.splitlines()[1:]
        if line.strip() and len(line.split()) >= 2 and line.split()[1] == "device"
    ]
    if not devices:
        print("[apk-gate] SKIP ADB: no active Android device attached.")
        return

    dev = devices[0]
    print(f"[apk-gate] Running live ADB stability & RSS gate on {dev}...")
    run([adb, "-s", dev, "logcat", "-c"])
    run([adb, "-s", dev, "install", "-r", str(apk)])
    run(
        [
            adb,
            "-s",
            dev,
            "shell",
            "am",
            "start",
            "-W",
            "-n",
            "com.bytecats.metanoia/.reader.ReaderActivity",
        ]
    )
    mem = subprocess.check_output(
        [adb, "-s", dev, "shell", "dumpsys", "meminfo", "com.bytecats.metanoia"], text=True
    )
    for line in mem.splitlines():
        if "TOTAL PSS:" in line or "TOTAL:" in line:
            print(f"[apk-gate] Device meminfo: {line.strip()}")
            parts = line.split()
            for tok in parts:
                if tok.isdigit():
                    kb = int(tok)
                    if kb > 3_584 * 1024:
                        raise RuntimeError(f"RSS/PSS exceeded 3.5 GB ceiling: {kb / 1024:.1f} MB")
                    break
            break

    log = subprocess.check_output([adb, "-s", dev, "logcat", "-d", "-v", "brief"], text=True)
    for bad in ("FATAL EXCEPTION", "SIGSEGV", "lowmemorykiller"):
        if bad in log and "com.bytecats.metanoia" in log:
            raise RuntimeError(f"Detected {bad} in device logcat!")
    print("[apk-gate] PASS: Live ADB launch, <=3.5 GB RSS, and zero-crash logcat verified.")


def main() -> int:
    ap = argparse.ArgumentParser(description="Metanoia Android APK pre-launch performance & stability gate")
    ap.add_argument(
        "--apk",
        default="mobile/app/build/outputs/apk/debug/app-debug.apk",
        help="Path to APK to verify",
    )
    ap.add_argument("--skip-adb", action="store_true", help="Skip live ADB device checks")
    args = ap.parse_args()

    repo = Path(__file__).resolve().parent.parent
    apk = Path(args.apk)
    if not apk.is_absolute():
        apk = repo / apk

    verify_apk_jni(apk)
    run_kotlin_tests(repo)
    run_rust_release_gates(repo)
    if not args.skip_adb:
        run_adb_device_gate(apk)

    print("\n=== ANDROID APK PRE-LAUNCH PERFORMANCE & STABILITY GATE PASSED ===")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
