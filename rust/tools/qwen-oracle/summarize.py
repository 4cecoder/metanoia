#!/usr/bin/env python3
"""Turn a qwen-tts oracle dump dir + output WAV into golden files for one case.

Run with `python3 -I summarize.py --dump DIR --wav WAV --out CASE_DIR --case NAME
--text FILE [--ref-text FILE]`. Standard library only.

Input dump files (written by dump.patch / existing debug dumper):
  bpe-text.json, bpe-ref.json, philox-seed42.json   (dump.patch)
  prompt-ids.bin, codes-full.bin, spk-emb.bin, talker-hidden-*.bin, output-audio.bin, ...
  .bin layout: int32 ndims, int32 shape[ndims], float32 data (little endian)

Outputs in CASE_DIR:
  codes.json        frames x 16 codebook matrix from codes-full.bin (exact ints)
  prompt-ids.json   assembled talker prompt ids (exact ints)
  tensors.json      every dumped tensor: shape, first 8 values, L2 norm, sha256 of the
                    .bin, last-row first8/L2 for 2-D tensors (= last prefill position)
  bpe-*.json, philox-seed42.json, prompt-ref-ids.json (ICL only)   copied verbatim
  small .bin files (<= 16 KiB) copied verbatim so Rust tests can read raw f32 data
  case.json         text, transcript, WAV sample count, WAV sha256, output-audio stats
"""
import argparse
import glob
import hashlib
import json
import math
import os
import shutil
import struct
import wave

KEEP_BIN_MAX = 16 * 1024


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def read_bin(path):
    with open(path, "rb") as f:
        raw = f.read()
    (ndims,) = struct.unpack_from("<i", raw, 0)
    shape = list(struct.unpack_from("<%di" % ndims, raw, 4))
    off = 4 + 4 * ndims
    numel = 1
    for d in shape:
        numel *= d
    data = list(struct.unpack_from("<%df" % numel, raw, off))
    return shape, data


def l2(xs):
    return math.sqrt(sum(float(x) * float(x) for x in xs))


def summarize_tensor(path):
    shape, data = read_bin(path)
    entry = {
        "shape": shape,
        "numel": len(data),
        "first8": data[:8],
        "l2": l2(data),
        "sha256_bin": sha256_file(path),
    }
    if len(shape) == 2 and shape[0] > 0:
        cols = shape[1]
        last = data[(shape[0] - 1) * cols:]
        entry["last_row_first8"] = last[:8]
        entry["last_row_l2"] = l2(last)
    return entry


def write_json(path, obj):
    with open(path, "w", encoding="utf-8") as f:
        json.dump(obj, f, indent=1, sort_keys=True)
        f.write("\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dump", required=True)
    ap.add_argument("--wav", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--case", required=True)
    ap.add_argument("--text", required=True)
    ap.add_argument("--ref-text", default=None)
    a = ap.parse_args()

    os.makedirs(a.out, exist_ok=True)
    tensors = {}
    for path in sorted(glob.glob(os.path.join(a.dump, "*.bin"))):
        name = os.path.basename(path)[:-4]
        tensors[name] = summarize_tensor(path)
        if os.path.getsize(path) <= KEEP_BIN_MAX:
            shutil.copyfile(path, os.path.join(a.out, os.path.basename(path)))
    write_json(os.path.join(a.out, "tensors.json"), tensors)

    for name in ("bpe-text.json", "bpe-ref.json", "philox-seed42.json", "prompt-ref-ids.json"):
        src = os.path.join(a.dump, name)
        if os.path.exists(src):
            shutil.copyfile(src, os.path.join(a.out, name))

    if "prompt-ids" in tensors:
        _, ids = read_bin(os.path.join(a.dump, "prompt-ids.bin"))
        write_json(os.path.join(a.out, "prompt-ids.json"), {"n": len(ids), "ids": [int(x) for x in ids]})

    codes_path = os.path.join(a.dump, "codes-full.bin")
    codes_info = None
    if os.path.exists(codes_path):
        shape, data = read_bin(codes_path)
        T, K = shape[0], shape[1]
        rows = [[int(data[t * K + k]) for k in range(K)] for t in range(T)]
        codes_info = {"frames": T, "codebooks": K, "codes": rows, "first3_frames": rows[:3]}
        write_json(os.path.join(a.out, "codes.json"), codes_info)

    with wave.open(a.wav, "rb") as w:
        n_samples = w.getnframes()
        sr = w.getframerate()
        ch = w.getnchannels()
        sw = w.getsampwidth()

    case = {
        "case": a.case,
        "text": open(a.text, encoding="utf-8").read(),
        "wav": {
            "samples": n_samples,
            "sample_rate": sr,
            "channels": ch,
            "sample_width_bytes": sw,
            "sha256": sha256_file(a.wav),
        },
        "codes_frames": codes_info["frames"] if codes_info else 0,
        "codes_codebooks": codes_info["codebooks"] if codes_info else 0,
    }
    if a.ref_text:
        case["ref_text"] = open(a.ref_text, encoding="utf-8").read()
    if "output-audio" in tensors:
        case["output_audio_f32"] = {
            "numel": tensors["output-audio"]["numel"],
            "first8": tensors["output-audio"]["first8"],
            "l2": tensors["output-audio"]["l2"],
            "sha256_bin": tensors["output-audio"]["sha256_bin"],
        }
    write_json(os.path.join(a.out, "case.json"), case)
    print("[summarize] %s: %d tensors, %d samples, %d frames" %
          (a.case, len(tensors), n_samples, codes_info["frames"] if codes_info else 0))


if __name__ == "__main__":
    main()
