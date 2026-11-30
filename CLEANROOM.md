# Clean-room provenance

This repository is an independent implementation of the Oodle LZH data
format. It is not derived from any Oodle source code, SDK, DLL, disassembly,
decompilation, or from another LZH decoder or reimplementation.

## What was used

The implementation was written from exactly these inputs:

* `spec/LZH_FORMAT.md` — version 1.2 of the format specification in prose and
  pseudocode, including its "Changes in 1.1" and "Changes in 1.2" answers;
* `tests/vectors/` — the 53 `.lzh` / `.raw` pairs, `manifest.tsv`, and the
  `lzhlw/` negative corpus;
* `tests/check_vectors.py` — the corpus checker;
* general programming knowledge (Rust, Python, canonical Huffman coding,
  bit-reader implementation, LZ copy semantics).

No network access was needed. No web search was used for format details. No
file outside this repository was opened for format research, in particular
not the specification author's working files, any Oodle DLL/`.so`, any leaked SDK
code, or the source of ooz, its forks, or any game-modding tool.

The specification itself was written separately, by a different party, from
black-box and reverse-engineering study of the reference implementation. The
vectors were produced with the reference encoder from synthetic inputs, plus a
few explicitly labelled `derived:` and `crafted:` vectors; they contain no
Oodle code and no game data. `tests/vectors/lzhlw/` is a different codec
(decode type 0) and is used only as a negative test.

## What was implemented

The Rust crate and the Python fallback were written from the specification:

* block headers, both the modern two-byte form and the legacy one-byte
  `0xB7`-class form;
* uncompressed blocks and multi-block streams;
* the quantum layer (data, memset, stored, whole-match);
* both Huffman table encodings, canonical code construction and Kraft
  validation, including one-symbol tables whose symbol is a literal, a
  recent-distance match, or an explicit-distance match;
* the distinct unary-prefix bounds of the complex table encoding: `gamma`
  (run lengths) is capped at `z <= 9`, while `rice` (code-length deltas) is
  capped at `z <= (30 >> k)` with `u <= 30` (spec 1.2 §3.2/§3.3);
* the 713-symbol alphabet, recent-distance list, explicit distance slots,
  length classes and the length escape;
* whole-stream match history for token matches, with `restart` governing only
  the whole-match history bound (spec 1.1 §2.3/§2.4);
* checksum bytes on data and stored quanta only (spec 1.1 §1.4/§2.2);
* zero-length output, including the spec 1.1 rule that a zero-byte request
  succeeds without inspecting a stream of at least two bytes but rejects an
  empty or one-byte input;
* the error conditions of specification §7.

The two implementations were developed against the same vector corpus. The
Python file is intentionally readable and is also an executable description of
the format. An optional ``python/oodle_lzh_fast.py`` adapter reuses that file
and replaces only the bit reader and Huffman hot path; it does not duplicate
the block, table or token logic. The Rust crate is the fast implementation,
using a 16-bit first-level Huffman lookup table, a small multi-byte bit window,
and overlapping copies inside one output vector.

## Questions answered by specification 1.1

The five questions raised by the 1.0 clean-room implementation are recorded in
[`SPEC_QUESTIONS.md`](SPEC_QUESTIONS.md). Version 1.1 answers each one and
provides a vector; this implementation follows those answers:

1. **Block-to-block match history.** The 1.0 text said "current block" in
   §5.3/§7. Spec 1.1 (§2.4/§5.3) says token-match distances are resolved
   against the whole output produced so far; `restart = 1` is an encoder
   promise the reference decoder does not enforce. Implemented with
   whole-stream token history. Whole-match quanta are the exception: their
   limit is the block's own output for `restart = 1` and the whole stream for
   `restart = 0` (§2.3). Evidence: `crossblock_restart0`, `multi_text_600000`,
   `multi_repeat_300000`.
2. **Checksum placement.** Spec 1.1 (§1.4/§2.2) says checksums are present on
   data and stored quanta only; memset and whole-match carry none. Implemented
   exactly that. Evidence: `cks_data_16k`, `cks_mixed_64k`, plus crafted
   checksum-placement tests.
3. **Whole-match distance limit.** Spec 1.1 (§2.3/§7) says the 131072 limit is
   a token-match limit only. A whole-match distance must be at least 2 and no
   farther than the block output (`restart = 1`) or stream output
   (`restart = 0`). Implemented without a 131072 whole-match cap. Evidence:
   `wholematch_far` (distance 262144), `wholematch_32k`, crafted 131073 case.
4. **One-symbol match tables.** Spec 1.1 (§3.1/§5.1) says the single symbol
   consumes no bits and, if it is a match, the usual distance/length extra bits
   follow. Implemented for literal, recent-distance and explicit-distance
   symbols. Evidence: `onesym_match_32k`, crafted literal case.
5. **Zero-length output.** Spec 1.1 (§2.5) says a zero-byte request succeeds
   without decoding, the stream is not inspected, and empty input is rejected.
   Implemented in both APIs with a minimum input length of two bytes. Evidence:
   unit tests for empty, one-byte and two-byte inputs.

### Specification 1.2 erratum (found on real data)

Spec 1.1 was silent about the `rice()` unary-prefix bound, and the 1.1-era
implementation capped both unary prefixes at 24 zero bits. That was wrong:
`rice` codes a code-length delta, not a run length, so a 25-zero prefix is
valid. Spec 1.2 fixes the rule: `gamma` is bounded at `z <= 9`; `rice` is
bounded at `u <= 30` (`z <= 30` for `k = 0`, `z <= (30 >> k)` otherwise), and
`codelen_delta_16k` is the vector. Spec 1.2 records four real 2016-era package
blocks among 42,096 that need the 25-zero prefix. The implementation now uses
these separate bounds and has a direct unit test for the 25/30/31 boundaries.

All 53 reference vectors now decode byte-for-byte, including the worked
examples in §8 and §9.1.

## Verification

* `cargo test --release` runs the unit and integration tests: all 53 manifest
  vectors, the 38 LZHLW negative files, spec 1.1 and 1.2 edge cases,
  truncation and bit-flip robustness, and a deterministic mutation loop.
* `python3 tests/check_vectors.py --decoder "target/release/oodle-lzh decompress {size}"`
  reports 53/53.
* `python3 tests/check_vectors.py --decoder "python3 python/oodle_lzh.py decompress {size}"`
  reports 53/53.
* `python3 tests/compare_decoders.py` checks the optional fast adapter against
  the readable decoder on every vector, the LZHLW negative corpus, truncations,
  bit flips and random malformed inputs; both must produce identical output or
  the same `LZHError`.
* The Python implementation was additionally exercised on every truncation
  and bit-flip variant used by the Rust robustness test, and on random
  malformed inputs; no case raised an exception other than `LZHError` (some
  mutated streams decode to some output, which is expected for a corruption
  that happens not to break the grammar).

The code was not committed by the implementer; the maintainer reviews and
commits it.
