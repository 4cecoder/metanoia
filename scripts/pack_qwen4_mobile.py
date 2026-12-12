#!/usr/bin/env python3
"""Offline repacker for Qwen4-35B-A3B (qwen4exp) GGUF -> expert-major 4 KB-aligned .mmoe shards.

Runnable via:
    uv run --no-project python3 scripts/pack_qwen4_mobile.py --synthetic-tiny --out-dir /tmp/mmoe_tiny
    uv run --no-project python3 scripts/pack_qwen4_mobile.py --gguf path/to/qwen4.gguf --out-dir path/to/out

Binary .mmoe format (MMOE0001, little-endian):
    [0..8]   magic                 : b"MMOE0001"
    [8..10]  num_layers            : u16
    [10..12] num_experts           : u16
    [12..16] hidden_size           : u32
    [16..20] moe_intermediate_size : u32
    [20..21] quant                 : u8  (1=IQ2_S, 2=IQ2_XS, 3=Q2_K, 4=Q4_K, 5=Q8_0)
    [21..24] reserved              : [u8; 3] (zeros)
    [24..28] expert_raw_bytes      : u32 (raw gate+up+down byte size)
    [28..32] expert_aligned_bytes  : u32 (4 KB-aligned slot byte size)
    [32..]   index table           : num_layers * num_experts entries, 16 bytes each:
               shard_id : u16
               reserved : u16
               byte_len : u32
               offset   : u64
    [pad to 4096-byte boundary]
    [data]   expert blobs in [layer][expert] order, each 4 KB-aligned (gate + up + down)
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import struct
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional, Tuple

MMOE_MAGIC = b"MMOE0001"
MMOE_ALIGNMENT = 4096
QK_K = 256

# ExpertQuant enum values matching rust/engines/metanoia-qwen/src/qwen4_moe/mod.rs
QUANT_INFO: Dict[str, Tuple[int, int]] = {
    "IQ2_S": (1, 82),
    "IQ2_XS": (2, 74),
    "Q2_K": (3, 84),
    "Q4_K": (4, 144),
    "Q8_0": (5, 272),
}

# GGML dtype id -> (name, block_size, type_size)
GGML_DTYPE_INFO: Dict[int, Tuple[str, int, int]] = {
    0: ("F32", 1, 4),
    1: ("F16", 1, 2),
    2: ("Q4_0", 32, 18),
    3: ("Q4_1", 32, 20),
    6: ("Q5_0", 32, 22),
    7: ("Q5_1", 32, 24),
    8: ("Q8_0", 32, 34),
    9: ("Q8_1", 32, 36),
    10: ("Q2_K", 256, 84),
    11: ("Q3_K", 256, 110),
    12: ("Q4_K", 256, 144),
    13: ("Q5_K", 256, 176),
    14: ("Q6_K", 256, 210),
    15: ("Q8_K", 256, 292),
    16: ("IQ2_XXS", 256, 66),
    17: ("IQ2_XS", 256, 74),
    18: ("IQ3_XXS", 256, 98),
    19: ("IQ1_S", 256, 50),
    20: ("IQ4_NL", 32, 18),
    21: ("IQ3_S", 256, 110),
    22: ("IQ2_S", 256, 82),
    23: ("IQ4_XS", 256, 136),
}

GGUF_TYPE_SIZES: Dict[int, int] = {
    0: 1,  # UINT8
    1: 1,  # INT8
    2: 2,  # UINT16
    3: 2,  # INT16
    4: 4,  # UINT32
    5: 4,  # INT32
    6: 4,  # FLOAT32
    7: 1,  # BOOL
    10: 8,  # UINT64
    11: 8,  # INT64
    12: 8,  # FLOAT64
}


def align_up(value: int, alignment: int) -> int:
    return ((value + alignment - 1) // alignment) * alignment


def expert_raw_bytes(hidden_size: int, moe_intermediate_size: int, quant_name: str) -> int:
    _, bytes_per_256 = QUANT_INFO[quant_name]
    params = 3 * hidden_size * moe_intermediate_size
    if params % QK_K != 0:
        raise ValueError(f"expert param count {params} is not divisible by {QK_K}")
    return (params // QK_K) * bytes_per_256


@dataclass
class GgufTensorInfo:
    name: str
    dims: List[int]
    ggml_type: int
    offset: int

    def byte_size(self) -> int:
        if self.ggml_type not in GGML_DTYPE_INFO:
            raise ValueError(f"Unsupported GGML dtype id {self.ggml_type} for {self.name}")
        _, block_size, type_size = GGML_DTYPE_INFO[self.ggml_type]
        elems = 1
        for d in self.dims:
            elems *= d
        return (elems // block_size) * type_size


def _read_gguf_string(f) -> str:
    (length,) = struct.unpack("<Q", f.read(8))
    return f.read(length).decode("utf-8", errors="replace")


def _read_gguf_value(f, vtype: int):
    if vtype == 8:  # STRING
        return _read_gguf_string(f)
    if vtype == 9:  # ARRAY
        elem_type, count = struct.unpack("<IQ", f.read(12))
        return [_read_gguf_value(f, elem_type) for _ in range(count)]
    fmt_map = {
        0: "<B",
        1: "<b",
        2: "<H",
        3: "<h",
        4: "<I",
        5: "<i",
        6: "<f",
        7: "<?",
        10: "<Q",
        11: "<q",
        12: "<d",
    }
    if vtype not in fmt_map:
        raise ValueError(f"Unknown GGUF metadata value type {vtype}")
    size = GGUF_TYPE_SIZES[vtype]
    return struct.unpack(fmt_map[vtype], f.read(size))[0]


def parse_gguf(path: Path) -> Tuple[Dict[str, object], Dict[str, GgufTensorInfo], int]:
    metadata: Dict[str, object] = {}
    tensors: Dict[str, GgufTensorInfo] = {}
    with path.open("rb") as f:
        magic = f.read(4)
        if magic != b"GGUF":
            raise ValueError(f"{path} is not a GGUF file (magic={magic!r})")
        version, tensor_count, kv_count = struct.unpack("<IQQ", f.read(20))
        if version not in (2, 3):
            raise ValueError(f"Unsupported GGUF version {version}")
        for _ in range(kv_count):
            key = _read_gguf_string(f)
            (vtype,) = struct.unpack("<I", f.read(4))
            metadata[key] = _read_gguf_value(f, vtype)
        for _ in range(tensor_count):
            name = _read_gguf_string(f)
            (n_dims,) = struct.unpack("<I", f.read(4))
            dims = list(struct.unpack(f"<{n_dims}Q", f.read(8 * n_dims)))
            ggml_type, offset = struct.unpack("<IQ", f.read(12))
            tensors[name] = GgufTensorInfo(name=name, dims=dims, ggml_type=ggml_type, offset=offset)
        alignment = int(metadata.get("general.alignment", 32))
        data_offset = align_up(f.tell(), alignment)
    return metadata, tensors, data_offset


def build_synthetic_expert_blob(
    layer: int,
    expert: int,
    raw_bytes: int,
    quant_name: str,
) -> bytes:
    """Deterministic valid quantized expert payload for CI / TDD verification."""
    _, block_bytes = QUANT_INFO[quant_name]
    num_blocks = raw_bytes // block_bytes
    buf = bytearray(raw_bytes)
    # Valid small positive fp16 scale ~0.03125 (0x2800) so dequantization is finite and non-zero.
    fp16_scale = 0x2800
    fp16_min = 0x2400
    seed = ((layer + 1) * 131 + (expert + 1) * 17) & 0xFF
    for b in range(num_blocks):
        base = b * block_bytes
        for i in range(block_bytes):
            buf[base + i] = (seed + b * 7 + i * 13) & 0xFF
        if quant_name in ("IQ2_S", "IQ2_XS"):
            struct.pack_into("<H", buf, base, fp16_scale)
        elif quant_name == "Q2_K":
            struct.pack_into("<HH", buf, base + 80, fp16_scale, fp16_min)
        elif quant_name == "Q4_K":
            struct.pack_into("<HH", buf, base, fp16_scale, fp16_min)
    return bytes(buf)


def write_mmoe_package(
    out_dir: Path,
    num_layers: int,
    num_experts: int,
    hidden_size: int,
    moe_intermediate_size: int,
    quant_name: str,
    blob_provider,
    source_label: str,
) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    quant_id, _ = QUANT_INFO[quant_name]
    raw_bytes = expert_raw_bytes(hidden_size, moe_intermediate_size, quant_name)
    aligned_bytes = align_up(raw_bytes, MMOE_ALIGNMENT)

    total_experts = num_layers * num_experts
    header_bytes = 32
    index_bytes = total_experts * 16
    data_start = align_up(header_bytes + index_bytes, MMOE_ALIGNMENT)

    shard_name = "experts_shard_00.mmoe"
    shard_path = out_dir / shard_name

    header = struct.pack(
        "<8sHHIIB3xII",
        MMOE_MAGIC,
        num_layers,
        num_experts,
        hidden_size,
        moe_intermediate_size,
        quant_id,
        raw_bytes,
        aligned_bytes,
    )
    assert len(header) == header_bytes

    index_buf = bytearray()
    for layer in range(num_layers):
        for expert in range(num_experts):
            slot = layer * num_experts + expert
            offset = data_start + slot * aligned_bytes
            index_buf += struct.pack("<HHIQ", 0, 0, raw_bytes, offset)

    pad_len = data_start - (header_bytes + len(index_buf))
    blob_pad = b"\x00" * (aligned_bytes - raw_bytes)

    sha = hashlib.sha256()
    total_written = 0
    with shard_path.open("wb") as out_f:
        for chunk in (header, bytes(index_buf), b"\x00" * pad_len):
            out_f.write(chunk)
            sha.update(chunk)
            total_written += len(chunk)

        for layer in range(num_layers):
            for expert in range(num_experts):
                blob = blob_provider(layer, expert, raw_bytes)
                if len(blob) != raw_bytes:
                    raise ValueError(
                        f"Expert (l={layer}, e={expert}) blob len {len(blob)} != {raw_bytes}"
                    )
                out_f.write(blob)
                sha.update(blob)
                total_written += len(blob)
                if blob_pad:
                    out_f.write(blob_pad)
                    sha.update(blob_pad)
                    total_written += len(blob_pad)

    manifest = {
        "format": "MMOE0001",
        "source": source_label,
        "num_layers": num_layers,
        "num_experts": num_experts,
        "hidden_size": hidden_size,
        "moe_intermediate_size": moe_intermediate_size,
        "quant": quant_name,
        "quant_id": quant_id,
        "expert_raw_bytes": raw_bytes,
        "expert_aligned_bytes": aligned_bytes,
        "alignment": MMOE_ALIGNMENT,
        "total_experts": total_experts,
        "total_bytes": total_written,
        "shards": [
            {
                "shard_id": 0,
                "filename": shard_name,
                "bytes": total_written,
                "sha256": sha.hexdigest(),
            }
        ],
    }
    manifest_path = out_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return manifest_path


def pack_from_gguf(gguf_path: Path, out_dir: Path, quant_override: Optional[str]) -> Path:
    metadata, tensors, data_offset = parse_gguf(gguf_path)
    arch = str(metadata.get("general.architecture", "qwen4exp"))
    num_layers = int(metadata.get(f"{arch}.block_count", 40))
    num_experts = int(metadata.get(f"{arch}.expert_count", 256))
    hidden_size = int(metadata.get(f"{arch}.embedding_length", 2048))
    moe_inter = int(metadata.get(f"{arch}.expert_feed_forward_length", 512))

    # Detect quant format from layer 0 gate expert tensor if not overridden
    probe_names = [
        "blk.0.ffn_gate_exps.weight",
        "blk.0.ffn_gate.0.weight",
    ]
    detected_quant: Optional[str] = quant_override
    for pname in probe_names:
        if pname in tensors and detected_quant is None:
            dtype_name = GGML_DTYPE_INFO[tensors[pname].ggml_type][0]
            if dtype_name in QUANT_INFO:
                detected_quant = dtype_name
    if detected_quant is None:
        detected_quant = "IQ2_S"

    with gguf_path.open("rb") as gf:
        def read_expert_blob(layer: int, expert: int, expected_raw: int) -> bytes:
            parts: List[bytes] = []
            for proj in ("ffn_gate", "ffn_up", "ffn_down"):
                packed_name = f"blk.{layer}.{proj}_exps.weight"
                single_name = f"blk.{layer}.{proj}.{expert}.weight"
                if packed_name in tensors:
                    info = tensors[packed_name]
                    per_expert_bytes = info.byte_size() // num_experts
                    gf.seek(data_offset + info.offset + expert * per_expert_bytes)
                    parts.append(gf.read(per_expert_bytes))
                elif single_name in tensors:
                    info = tensors[single_name]
                    gf.seek(data_offset + info.offset)
                    parts.append(gf.read(info.byte_size()))
                else:
                    raise KeyError(
                        f"Missing expert tensor for layer={layer} expert={expert} proj={proj}"
                    )
            blob = b"".join(parts)
            if len(blob) != expected_raw:
                raise ValueError(
                    f"GGUF expert (l={layer}, e={expert}) size {len(blob)} != {expected_raw}"
                )
            return blob

        return write_mmoe_package(
            out_dir=out_dir,
            num_layers=num_layers,
            num_experts=num_experts,
            hidden_size=hidden_size,
            moe_intermediate_size=moe_inter,
            quant_name=detected_quant,
            blob_provider=read_expert_blob,
            source_label=str(gguf_path),
        )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Pack Qwen4-35B-A3B (qwen4exp) GGUF experts into 4 KB-aligned .mmoe shards."
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--gguf", type=Path, help="Input qwen4exp GGUF file path")
    mode.add_argument(
        "--synthetic-tiny",
        action="store_true",
        help="Generate a deterministic tiny 4-layer x 16-expert .mmoe shard for CI/TDD",
    )
    parser.add_argument("--out-dir", type=Path, required=True, help="Output directory for .mmoe + manifest.json")
    parser.add_argument(
        "--quant",
        choices=sorted(QUANT_INFO.keys()),
        default=None,
        help="Quantization format (default: auto-detect for GGUF, IQ2_S for --synthetic-tiny)",
    )
    parser.add_argument("--num-layers", type=int, default=4, help="Layers for --synthetic-tiny")
    parser.add_argument("--num-experts", type=int, default=16, help="Experts/layer for --synthetic-tiny")
    parser.add_argument("--hidden-size", type=int, default=256, help="Hidden size for --synthetic-tiny")
    parser.add_argument(
        "--moe-intermediate-size",
        type=int,
        default=256,
        help="MoE intermediate size for --synthetic-tiny",
    )
    args = parser.parse_args(argv)

    if args.synthetic_tiny:
        quant_name = args.quant or "IQ2_S"
        manifest_path = write_mmoe_package(
            out_dir=args.out_dir,
            num_layers=args.num_layers,
            num_experts=args.num_experts,
            hidden_size=args.hidden_size,
            moe_intermediate_size=args.moe_intermediate_size,
            quant_name=quant_name,
            blob_provider=lambda l, e, n: build_synthetic_expert_blob(l, e, n, quant_name),
            source_label="synthetic-tiny",
        )
    else:
        manifest_path = pack_from_gguf(args.gguf, args.out_dir, args.quant)

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    shard = manifest["shards"][0]
    print(
        f"Packed {manifest['total_experts']} experts ({manifest['quant']}, "
        f"{manifest['expert_aligned_bytes']} B aligned) -> {manifest_path} "
        f"[sha256={shard['sha256'][:16]}..., bytes={shard['bytes']}]"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
