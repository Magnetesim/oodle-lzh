# oodle-lzh

[![CI](https://github.com/Magnetesim/oodle-lzh/actions/workflows/ci.yml/badge.svg)](https://github.com/Magnetesim/oodle-lzh/actions/workflows/ci.yml)

An independent, clean-room decoder for **Oodle LZH** compressed data — the
`decode type 7, subcode 0` format used by some older games' package files
(for example Destiny 1 package blocks).

This repository contains:

* a dependency-free Rust crate (`oodle-lzh`) with a library and a command-line
  front end;
* a single-file, standard-library-only Python decoder that doubles as an
  executable description of the format, plus an optional faster adapter;
* the public test-vector corpus under `tests/vectors/`.

The decoder was written from `spec/LZH_FORMAT.md` and the vectors only. It is
**not** affiliated with, sponsored by, or endorsed by RAD Game Tools or Epic
Games. "Oodle" is a trademark of its respective owner.

## What it supports

* modern two-byte block headers and the legacy one-byte `0xB7`-class header;
* uncompressed (stored) blocks;
* multi-block streams (a new block header every 262144 output bytes);
* normal data quanta, including table reuse and table replacement;
* memset, stored and whole-match special quanta;
* whole-stream match history for token matches, with restart-aware whole-match
  distance bounds (whole-match distances are not limited to 131072);
* checksum bytes on data and stored quanta (consumed and skipped; memset and
  whole-match quanta carry none);
* both Huffman table encodings, including one-symbol tables whose symbol is a
  literal or a match code, and the distinct `gamma`/`rice` unary-prefix
  bounds of the complex encoding;
* the recent-distance list, explicit distances up to 131072, the length
  escape, overlapping LZ copies, and zero-length output requests;
* rejection of malformed input with an error rather than a panic, hang, or
  unbounded allocation.

The Rust crate has no dependencies, uses edition 2021, and builds with
Rust 1.75. It is `#![forbid(unsafe_code)]`.

## Build and use (Rust)

```sh
cargo build --release
cargo test --release
```

Library:

```rust
use oodle_lzh::decompress;

let compressed: Vec<u8> = /* ... */;
let decompressed = decompress(&compressed, 262144)?;
```

`decompress_into(input, output)` decodes into a caller-supplied slice and
returns the number of input bytes consumed.

Command line:

```sh
# decompressed size first; stdin/stdout by default
oodle-lzh decompress 262144 < block.lzh > block.raw

# or with file names
target/release/oodle-lzh decompress 262144 block.lzh block.raw
```

The stream does not contain the decompressed size: the caller supplies it
(it is part of the container that stores the block).

## Python fallback

`python/oodle_lzh.py` is one file, standard library only, and implements the
same behaviour and CLI. It is written for readability rather than speed. It
requires Python 3.7 or newer and is tested on 3.10 and 3.13.

`python/oodle_lzh_fast.py` is an optional adapter for callers that need more
speed. It imports the readable decoder and swaps in a buffered bit reader and
an inlined Huffman decode path, while reusing the same block, table and token
logic. It is roughly 1.3x faster on decode-heavy vectors.

```sh
python3 python/oodle_lzh.py decompress 262144 block.lzh block.raw

# or from Python
from oodle_lzh import decompress, LZHError
raw = decompress(compressed, 262144)
```

`LZHError` is a `ValueError` subclass.

## Tests

Verify the corpus itself (sizes, plus SHA-1s of both `.raw` and `.lzh` files):

```sh
python3 tests/check_vectors.py
```

Check the Rust decoder against all 53 vectors:

```sh
cargo build --release
python3 tests/check_vectors.py --decoder "target/release/oodle-lzh decompress {size}"
```

Check the Python decoder:

```sh
python3 tests/check_vectors.py --decoder "python3 python/oodle_lzh.py decompress {size}"
```

Check the optional fast Python adapter:

```sh
python3 tests/check_vectors.py --decoder "python3 python/oodle_lzh_fast.py decompress {size}"
```

Compare the readable and fast decoders on every vector, the LZHLW negatives,
truncations, bit flips and random malformed input:

```sh
python3 tests/compare_decoders.py
```

`cargo test --release` runs the Rust integration tests in `tests/vectors.rs`:
all manifest vectors, the LZHLW negative corpus, truncation and bit-flip
robustness checks, and a small self-contained mutation loop.

The negative corpus in `tests/vectors/lzhlw/` is **not** LZH (it is decode
type 0, LZHLW). It exists to confirm that an LZH decoder rejects it or produces
wrong bytes rather than silently accepting a different entropy layer.

## Performance

The Rust decoder uses a 16-bit first-level Huffman lookup table, a bit reader
that extracts up to 32 bits from an eight-byte window, and overlapping copies
inside a single `Vec`. In an in-process `--release` benchmark on the large
vectors here, it decodes roughly 130–420 MB/s of output for text/mixed data
(the exact figure depends on the data and machine). Reproduce it with:

```sh
cargo run --release --example bench
```

The benchmark measures `decompress` in-process, excluding process startup and
file I/O.

## How this was written

The format specification was written separately by a different party from
black-box and reverse-engineering study of the reference implementation. This
code was written from that specification and the public vectors alone, without
consulting another decoder's source. See [CLEANROOM.md](CLEANROOM.md) for the
provenance and for the few places where the specification needed a decision;
those are itemised in [SPEC_QUESTIONS.md](SPEC_QUESTIONS.md).

## Layout

```
Cargo.toml
LICENSE-MIT, LICENSE-APACHE
src/lib.rs                 Rust decoder
src/bin/oodle-lzh.rs       Rust CLI
examples/bench.rs          in-process throughput benchmark
tests/vectors.rs           Rust corpus/robustness tests
python/oodle_lzh.py         readable Python decoder and CLI
python/oodle_lzh_fast.py    optional faster Python adapter
spec/LZH_FORMAT.md         the format specification
tests/vectors/             public vectors (and the lzhlw negatives)
tests/check_vectors.py     corpus/decoder checker
tests/compare_decoders.py  readable-vs-fast differential test
```

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
The specification and test vectors are covered by the same terms.
