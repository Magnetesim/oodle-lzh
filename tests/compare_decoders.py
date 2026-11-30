#!/usr/bin/env python3
"""Compare the readable Python decoder with the optional fast adapter.

Every vector must decode identically through both implementations.  The LZHLW
negative corpus, truncations, bit flips and random malformed inputs are also
compared: both decoders must produce the same bytes, or raise the same
``LZHError``.

    python3 tests/compare_decoders.py
    python3 tests/compare_decoders.py --full   # more mutation positions
"""

from __future__ import annotations

import argparse
import importlib.util
import os
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PYDIR = ROOT / "python"
sys.path.insert(0, str(PYDIR))

import oodle_lzh_fast as fast  # noqa: E402  (patches the normal oodle_lzh module)


def load_readable():
    """Load an independent, unpatched copy of the readable decoder."""
    path = PYDIR / "oodle_lzh.py"
    spec = importlib.util.spec_from_file_location("oodle_lzh_readable", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


readable = load_readable()


def decode(module, data: bytes, size: int):
    try:
        return ("ok", module.decompress(data, size))
    except module.LZHError as exc:
        return ("error", type(exc).__name__, str(exc))
    except Exception as exc:  # noqa: BLE001 - an unexpected error is a failure
        return ("unexpected", type(exc).__name__, str(exc))


def fail(label: str, message: str) -> None:
    sys.stderr.write("FAIL %s: %s\n" % (label, message))
    raise SystemExit(1)


def compare(data: bytes, size: int, label: str) -> None:
    expected = decode(readable, data, size)
    actual = decode(fast, data, size)
    if expected[0] == "unexpected":
        fail(label, "readable decoder raised %s: %s" % (expected[1], expected[2]))
    if actual[0] == "unexpected":
        fail(label, "fast decoder raised %s: %s" % (actual[1], actual[2]))
    if expected == actual:
        return
    if expected[0] != actual[0]:
        fail(label, "readable=%s fast=%s" % (expected[0], actual[0]))
    if expected[0] == "ok":
        left, right = expected[1], actual[1]
        offset = next((i for i, (a, b) in enumerate(zip(left, right)) if a != b), None)
        if offset is None:
            fail(label, "output lengths differ: %d vs %d" % (len(left), len(right)))
        fail(label, "output differs at byte %d" % offset)
    fail(label, "errors differ: %r vs %r" % (expected, actual))


def manifest_rows(directory: Path):
    with open(directory / "manifest.tsv", encoding="utf-8") as f:
        lines = f.read().splitlines()
    header = lines[0].split("\t")
    out = []
    for line in lines[1:]:
        if not line.strip():
            continue
        columns = line.split("\t")
        if len(columns) != len(header):
            raise SystemExit("%s: malformed manifest row: %r" % (directory, line))
        out.append(dict(zip(header, columns)))
    return out


def read_pair(directory: Path, row):
    name = row["name"]
    with open(directory / (name + ".raw"), "rb") as f:
        raw = f.read()
    with open(directory / (name + ".lzh"), "rb") as f:
        compressed = f.read()
    return name, raw, compressed


def mutation_positions(length: int, full: bool):
    if length == 0:
        return []
    if full:
        positions = [
            0, 1, 2, 3, 4, 5, 6, 7,
            length // 8, length // 4, length // 3, length // 2,
            (length * 2) // 3, (length * 3) // 4,
            length - 2, length - 1,
        ]
    else:
        positions = [0, 1, 2, 3, 5, length // 8, length // 2, length - 2, length - 1]
    return sorted({p for p in positions if 0 <= p < length})


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--full",
        action="store_true",
        help="use the same mutation positions and masks as the Rust robustness test",
    )
    parser.add_argument(
        "--random",
        type=int,
        default=2000,
        metavar="N",
        help="number of random malformed inputs to compare (default: 2000)",
    )
    parser.add_argument(
        "--seed",
        type=int,
        default=0x9E3779B9,
        help="seed for random malformed inputs",
    )
    args = parser.parse_args(argv)

    vectors = ROOT / "tests" / "vectors"
    rows = manifest_rows(vectors)
    for row in rows:
        name, raw, compressed = read_pair(vectors, row)
        if len(raw) != int(row["raw"]) or len(compressed) != int(row["compressed"]):
            fail(name, "vector size does not match manifest")
        compare(compressed, len(raw), name)
    print("vectors: %d ok" % len(rows))

    negatives = vectors / "lzhlw"
    negative_rows = manifest_rows(negatives)
    for row in negative_rows:
        name, raw, compressed = read_pair(negatives, row)
        compare(compressed, len(raw), "lzhlw/" + name)
    print("lzhlw negatives: %d ok" % len(negative_rows))

    masks = (0x01, 0x80, 0xFF) if args.full else (0x01, 0xFF)
    mutations = 0
    for row in rows:
        name, raw, compressed = read_pair(vectors, row)
        size = len(raw)
        truncations = [0, 1, 2, 3, 5, 8, len(compressed) // 4, len(compressed) // 2,
                       max(0, len(compressed) - 1), len(compressed)]
        for length in sorted({n for n in truncations if 0 <= n <= len(compressed)}):
            compare(compressed[:length], size, "%s truncation %d" % (name, length))
            mutations += 1
        for position in mutation_positions(len(compressed), args.full):
            for mask in masks:
                mutated = bytearray(compressed)
                mutated[position] ^= mask
                compare(bytes(mutated), size,
                        "%s mutation pos=%d mask=0x%02x" % (name, position, mask))
                mutations += 1
    print("mutations/truncations: %d ok" % mutations)

    rng = random.Random(args.seed)
    sizes = [0, 1, 2, 3, 7, 16, 100, 16384, 262144]
    for index in range(args.random):
        data = os.urandom(rng.randrange(0, 64))
        size = rng.choice(sizes + [rng.randrange(0, 300000)])
        compare(data, size, "random input %d" % index)
    print("random inputs: %d ok" % args.random)
    return 0


if __name__ == "__main__":
    sys.exit(main())
