# Oodle "LZH" compressed data — data format and decoding process

Version 1.2. This document describes the *data format* produced by Oodle's LZH compressor
(decode type 7, subcode 0) and the process that turns it back into bytes. It was written for an
implementer who has never seen the original encoder or decoder: everything needed to write a byte-exact
decoder is here or in the test vectors (`tests/vectors/`, see §10).

## Changes in 1.2

Version 1.2 fixes one rule that 1.1 stated too vaguely, found by decoding every compressed block of the
2016-era game packages (42,096 blocks) with a decoder written from 1.1: four blocks were rejected as an
"invalid Huffman table" although the reference decoder accepts them. The cause was the *unary prefix of
`rice`*, which codes a **delta between code lengths**, not a run length: 1.1 never said how long it may
get, and the reader of the old text reasonably assumed the alphabet-size bound that does apply to
`gamma`. Real 2016 streams need up to 25 zero bits there (30 is the bound implied by the value range).
(vector: `codelen_delta_16k`)

* **Unary-prefix bounds** (§3.2, §3.3, §7). The `gamma` prefix (run lengths) has `z <= 9`; the `rice`
  prefix (code-length deltas) is **not bounded by the alphabet size** and reaches `z = 30` for `k = 0`
  (delta -15..+15). It can be as long as 25 in real data, so a decoder must accept it (do not cap it at
  `log2(713) = 10`, at 16, or at 24). Longer prefixes cannot occur in a valid stream.
* **Evidence and a new vector** (§10, §11). `codelen_delta_16k` is our own data (`0x04` repeated 16384
  times), crafted so that the table jumps from four 16-bit codes to a 1-bit code; its fifth delta is
  -13 and needs 25 zero bits in the `rice` prefix. The reference decoder accepts it (`checkCRC = 0` and
  `2`) and the prototype decodes it byte-exactly; a decoder that caps the prefix below 25 bits fails on
  it (and on the four real blocks that motivated the rule).

## Changes in 1.1

Version 1.1 answers five questions raised by a clean-room implementation. Nothing below changes how a
conforming stream is decoded; the answers pin down edge cases and correct two too-strong statements of
1.0. New test vectors accompany every answer (names in parentheses).

* **Block-to-block match history and the `restart` flag** (§2.4, §5.3, §6, §7). Match distances are
  resolved against the whole output produced so far, not just the current block; `restart = 1` is an
  encoder promise that the block is self-contained, and the reference decoder does not enforce it for
  token matches. (vectors: `crossblock_restart0`, plus the existing `multi_*`)
* **Checksums are present on data *and stored* quanta only** (§1.4, §2.1, §2.2, §6). memset and
  whole-match quanta carry no checksum bytes. (vectors: `cks_data_16k`, `cks_mixed_64k`)
* **The 131072 limit is a token-match limit, not a whole-match one** (§2.3, §7). A whole-match distance
  may exceed 128 KiB; it is bounded only by the available history (and must be at least 2).
  (vector: `wholematch_far`)
* **A one-symbol table may name a match code** (§3.1, §5.1). The symbol consumes no bits; if it is a
  match, the distance/length extra bits still follow. (vector: `onesym_match_32k`)
* **Zero-length output** (§2.5): a request for 0 bytes succeeds without reading the stream.

The format is a classic LZ + Huffman scheme wrapped in Oodle's shared "LZ block/quantum" container:

```
stream   := block+
block    := block-header quantum+                     (one block decodes to <= 256 KiB)
quantum  := quantum-header [huffman-table] token*     (one quantum decodes to <= 16 KiB)
```

Nothing in the stream records the decompressed size: the caller supplies it (it is part of the
container that stores the block, e.g. a package block-table entry, or the output-length argument of the
public `OodleLZ_Decompress` API).

Conventions in this document: `u8`/`u16`/`u32` little- or big-endian as stated, bits are numbered from
the most significant bit of a byte (`bit 0` = `0x80` of the first byte), and "read(n)" means "take the
next n bits of the current bit stream, most significant bit first, as an unsigned number". All `+`
arithmetic is unbounded; all `*` on byte offsets is exact.

---

## 1. Block header

A block describes *at most* 262144 (= 0x40000) decompressed bytes. Streams longer than that repeat the
whole block structure — a new block header starts at every 262144-byte boundary of the decompressed
output. Everything below is about one block.

Two header encodings exist. They are distinguished by the low nibble of the first byte.

### 1.1 Modern two-byte header

If `(b0 & 0x0F) == 0x0C` the header is two bytes:

| bits | meaning |
|---|---|
| `b0[7]` | restart decoder (1 = reset decoder state at this block) |
| `b0[6]` | uncompressed block (1 = the block body is stored verbatim) |
| `b0[5:4]` | must be 0 (header class 0); any other value is an invalid header |
| `b0[3:0]` | header marker `0x0C` |
| `b1[5:0]` | decode type |
| `b1[6]` | reserved, ignored |
| `b1[7]` | use checksums |

Decode type 7 = LZH. Types 8 and 9 are *LZH subcodes* 1 and 2 (they remap to decode type 7 with
`subcode = type - 7`); only subcode 0 exists in real data and only subcode 0 is described here — a
decoder should reject subcodes 1..3. Types 0..6 and 10..11 are other codecs (LZHLW, LZNA, Kraken,
Mermaid, BitKnit, ...) and are not LZH. Types 12..63 are invalid. The payload starts after the two
header bytes.

Examples: `8c 07` = restart=1, uncompressed=0, no checksums, LZH subcode 0; `cc 07` = the same but an
uncompressed block; `8c 00` = decode type 0, i.e. **not** LZH (this is what Oodle writes when asked for
"LZHLW", which is the compressor one enum step away from LZH — a useful sanity check if a file you
thought was LZH does not decode).

### 1.2 Legacy one-byte header

If `(b0 & 0x0F) != 0x0C` the header is the old one-byte "V3" form. The low two bits are the header
class. Only class 3 occurs in practice, and it is the only one a decoder needs:

```
class = b0 & 3
if class == 3:
    z = b0 >> 2
    if z < 16:                      # uncompressed block (restart/type are irrelevant here)
        uncompressed = 1; checksums = 0
    else:
        z -= 16
        uncompressed = 0
        restart      = z & 1
        checksums    = (z >> 1) & 1
        type         = z >> 2
        if type >= 7: subcode = type - 7; type = 7
```

`0xB7` (the byte that occurs in every compressed Destiny 1 package block) is class 3, z = 45,
z' = 29 → restart=1, checksums=0, type=7, uncompressed=0. It is *exactly* equivalent to the modern
header `8C 07`: replacing `B7` with `8C 07` at the front of a block leaves the rest of the block
untouched and decodes identically (verified the other way round too). So a decoder can normalise the
old header away and only implement the modern one. Classes 0, 1 and 2 describe even older layouts for
other codecs; reject them.

### 1.3 Uncompressed blocks

If `uncompressed` is set, the block body is *not* compressed: the body is exactly the decompressed
bytes of this block (as many as remain, at most 262144). No quantum headers follow, and the next block
header (if any) starts immediately after those bytes. A checksum (if the bit is set) is not present for
stored blocks.

### 1.4 Checksums

When the block header has `use checksums = 1`, each **data** quantum and each **stored** quantum is
followed by three big-endian checksum bytes before its payload (see §2.1 and the table in §2.2).
memset and whole-match quanta carry **no** checksum bytes, and neither do uncompressed blocks. This
asymmetry is deliberate (it is how the reference decoder is built) and is exercised by
`tests/vectors/cks_mixed_64k`.

The three bytes are the low 24 bits of a wider checksum value computed over the quantum's *compressed*
bytes (for a data quantum: the `compressed_size` payload bytes that follow the checksum; for a stored
quantum: the `qsize` stored bytes). The reference computes that checksum with a table-driven CRC-like function, but
its exact algorithm is not specified by Oodle's public documentation and is deliberately not described
here. It matters only to decoders that *verify*: the reference API verifies checksums only when the
caller asks it to (`OodleLZ_Decompress`'s `checkCRC` argument, 1 or 2); with the default (0) the bytes
are ignored. A decoder that does not verify must still consume them, and a decoder that does verify can
only check streams produced with the same checksum function. No real 2016-era data in the corpus sets
the flag; the vectors that do set it carry checksums computed by the reference itself, so `checkCRC = 2`
also accepts them.

---

## 2. Quantum layer

Each quantum decodes to between 1 and 16384 (0x4000) bytes. The exact quantum output size is
`min(0x4000, bytes_left_in_block, bytes_left_in_output)`; the encoder sizes its quanta accordingly, so
the *last* quantum of a block can be short, and the last block of a stream can be very short.

A quantum starts with a big-endian u16 `v`. Let `size = v & 0x3FFF`.

### 2.1 Normal (data) quantum

If `size != 0x3FFF` the quantum is a data quantum:

```
compressed_size = size + 1
flag_new_table  = (v >> 14) & 1     # this quantum carries a Huffman table description
flag_reserved   = (v >> 15) & 1     # ignored by the reference decoder
[checksum: 3 bytes, big-endian, if the block header says use-checksums = 1]
```

The checksum (when present) is *not* part of `compressed_size`; the payload of `compressed_size` bytes
follows it and decodes to exactly the quantum's output size (§2.1.1).
`flag_reserved` has no observed effect (setting it on real data decodes identically); write it as 0.

`flag_new_table` says whether the Huffman table description (§3) precedes the token stream in this
quantum's payload. The first data quantum of every block must have `flag_new_table = 1`; later quanta
of the same block set it to 0 to reuse the previous table, or to 1 to replace it with a table that fits
their own statistics better. (In the corpus the replacement pattern is regular: e.g. the 16 quanta of
`text_262144` carry a table in quanta 1, 5, 9 and 13 and reuse it in between; `text_50000` carries one
in its first quantum only. Real package blocks behave the same way.) The table does *not* survive a
block boundary: a stream whose next block starts with `flag_new_table = 0` is rejected by the reference
decoder, even with `restart = 0` in that block header.

### 2.1.1 Payload layout

```
payload := [huffman-table-description] token-stream-bit
```

The table description is a bit stream starting at the first payload byte. When it ends, the reader
skips the remaining bits of the current byte (0..7 bits of padding, value ignored) and the token stream
starts at the next byte boundary. The token stream ends when the quantum's output size has been
produced; the decoder must have consumed no more than the payload (the last byte may have unused bits,
which are ignored — see §5.4).

### 2.2 Special quanta

If `size == 0x3FFF`, look at the top two bits of `v`, `f = v >> 14`, and read:

| `f` | kind | bytes after the 2-byte header | checksum bytes? | output |
|---|---|---|---|---|
| 0 | whole-match | a distance (§2.3) | **no** | copy `qsize` bytes from that distance back |
| 1 | memset | 1 fill byte `c` | **no** | `c` repeated `qsize` times |
| 2 | stored | 3 checksum bytes (if use-checksums) then `qsize` raw bytes | **yes** | those bytes verbatim |
| 3 | invalid | — | — | error |

(`qsize` is the quantum's output size as defined above.) Special quanta carry no Huffman table and are
not part of the token stream; the current table state is left alone (nothing in the format resets it,
although the real corpus never needs to reuse a table immediately after a special quantum). The LZH
encoder never emits whole-match quanta (§11), but the reference decoder accepts them. A *stored* quantum
therefore occupies `2 + 3 + qsize` bytes when checksums are enabled, a memset quantum 3, a whole-match
quantum 2 + the distance encoding.

### 2.3 Whole-match distance

The distance of a whole-match quantum uses the LZNA encoding (big-endian u16 `w` first):

```
w = u16be
if w >= 0x8000:
    distance = w - 0x8000 + 1
    bytes consumed = 2
else:
    x = 0; shift = 0
    loop:
        b = u8
        if b & 0x80: break
        x += (b + 0x80) << shift
        shift += 7
    x += (b - 128) << shift
    distance = 0x8000 + w + (x << 15) + 1
```

The copy is a normal overlapping copy of `qsize` bytes from `output_pos - distance`.

Distance range: the encoding itself is unbounded (the continuation bytes can express arbitrarily large
values), and unlike token-stream matches it is **not** limited to 131072 — a whole-match quantum may
reach back further (`tests/vectors/wholematch_far` uses 262144). What *is* required, and checked by the
reference decoder, is

```
2 <= distance <= (bytes produced in this block)     if the block header has restart = 1
2 <= distance <= (bytes produced in the stream)     if the block header has restart = 0
```

The lower bound of 2 is a quirk of the reference implementation (it adds 1 to the decoded value and
rejects the result 1). A distance outside the range makes the reference decoder reject the stream; a
decoder should do the same.

### 2.4 Block-to-block history and the `restart` flag

The decoder's match history is the **whole output produced so far by the stream**, not just the current
block: a match in block *n* may copy bytes written by block *n-1* (as long as the distance does not
exceed the window, see §5.3). The block header's `restart` bit expresses an *encoder promise*:

* `restart = 1` — the encoder guarantees that nothing in this block refers to output before the block's
  first byte. Every block produced by the reference encoder's normal one-shot path, and every block of
  the real 2016 data, is `restart = 1`.
* `restart = 0` — the encoder may refer to earlier blocks; the decoder must keep enough history. The
  reference encoder emits this for blocks after the first when it finds cross-block matches (the
  `multi_*` vectors are examples: in `multi_text_600000` blocks 2 and 3 contain 510 and 494 matches whose
  distance reaches into a previous block).

The reference *decoder*, however, does **not** enforce the promise: in its one-shot API it resolves
every token-stream distance against one contiguous output buffer, so a `restart = 1` block whose match
reaches into the previous block decodes "successfully" (the bytes come from the previous block). Only
whole-match quanta are range-checked against the block (§2.3). Encoders never produce such streams, so
both behaviours — resolving against the whole stream (byte-exact with the reference) or refusing
distances that cross a `restart = 1` block boundary (safe, and what a strict decoder should do) — accept
every conforming stream. A decoder that implements the strict rule must apply it to token matches only;
whole-match quanta are already checked against the block by the format.

The Huffman table is *not* carried across block boundaries (§2.1), even when `restart = 0`.

### 2.5 Zero-length output

The decompressed size is supplied by the caller, and 0 is a valid value. A request for 0 bytes
succeeds and produces nothing, without decoding any quantum (the reference returns success for any input
of at least two bytes — the empty stream aside — and does not inspect it; a zero-length *input* is
rejected even when 0 bytes are requested). Implementations should short-circuit on a 0-byte request.

---

## 3. The Huffman table description

LZH uses a single Huffman table over an alphabet of **713 symbols** (§4.1). The table is transmitted
per quantum (when `flag_new_table = 1`) as a bit stream with its own small grammar. Two encodings exist;
the encoder picks whichever is cheaper.

Let `NB = 10 = ceil(log2(713))` (the number of bits needed for a symbol index, i.e. bits such that
713 <= 2^NB).

A description starts with one bit:

* `0` — **simple** encoding: an explicit list of (symbol, code length) pairs.
* `1` — **complex** encoding: run-length/delta compressed code lengths.

Both produce an array `len[0..712]` of code lengths (0 = symbol has no code). Code lengths are at most
16.

### 3.1 Simple encoding

```
got = read(NB)                       # number of symbols that have a code

if got == 0:                         # degenerate: no codes at all
    all len[] = 0                    # any attempt to decode a token is an error
elif got == 1:                       # one-symbol table
    sym = read(NB)
    require sym < 713
    len[sym] = 0                     # special: the single symbol consumes **no** bits
    every token decodes to `sym`
else:
    k = read(3)                      # bits per code length, minus one
    require k <= 5                   # code lengths are 1..32, and <= 16 after the check below
    prev = -1
    for i in 0 .. got-1:
        sym = read(NB)
        l   = read(k) + 1
        require sym < 713 and sym > prev   # symbols are listed in strictly increasing order
        require 1 <= l <= 16
        len[sym] = l
        prev = sym
    all other len[] = 0
```

The one-symbol form is legal and decodable: the table has a single symbol whose code is empty, so
decoding a token consumes **no bits for the symbol**. What the token then does depends on the symbol:

* a **literal** (`symbol < 256`): every token is that literal byte, so the quantum's payload is just the
  table description (no token bits at all) and the quantum is the byte repeated `qsize` times. This is a
  useful 3-byte smoke test (it decodes to 100 identical bytes);
* a **recent-distance match** (`256 <= symbol < 276`): every token reads its 2-bit index and its length
  bits as usual (§5.2), then copies; the payload is not empty;
* an **explicit-distance match** (`symbol >= 276`): every token reads its distance extra bits and length
  bits as usual, then copies.

The reference encoder never emits the one-symbol form in normal operation (its tables always have at
least two codes), but the reference decoder accepts all three cases above, including for match symbols
(`tests/vectors/onesym_match_32k` uses a one-symbol explicit-match table and a one-symbol
recent-distance table). A decoder must therefore not assume that the single symbol is a literal.

### 3.2 Complex encoding

This encoding describes the same array with runs of zeros and delta-coded code lengths. It uses three
primitive bit-level codes:

```
gamma():                     # used for run lengths; returns a value >= 1
    z = 0
    while read(1) == 0: z += 1
    data = read(z + 1)
    return 2^(z+1) + data - 1

rice(k):                     # used for code-length deltas; returns a value >= 0
    z = 0
    while read(1) == 0: z += 1
    rem = read(k)            # k = 0 means no remainder bits
    return (z << k) | rem

zigzag(u):                   # 0,1,2,3,4,...  ->  0,-1,+1,-2,+2,...
    return (u >> 1) XOR -(u & 1)
```

Both `gamma` and `rice` read a unary prefix: z zero bits, then a single 1 bit, then the payload bits.
(`gamma`'s code is therefore z zeros + `1` + (z+1) bits = 2z+2 bits, covering the values
1..2, 3..6, 7..14, ... .)

The two prefixes are **not** interchangeable and their lengths are very different:

* `gamma` codes a *run length*, so its value never exceeds 713 and `z <= 9` (because `2^(z+1) <= 713`).
* `rice` codes a *delta between code lengths*, not a run length, so it is **not bounded by the alphabet
  size**. The predictor stays in `0 <= pred <= 64` (it converges to `4*v`) and the value check below
  limits the delta to -15..+15, hence `u <= 30`: `z <= 30` for `k = 0`, and `z <= 30 >> k` in general.
  Jumps of this size do occur in 2016-era data: blocks contain a delta of -13 (predicted length 14 down
  to a length-2 code), i.e. a 25-zero `rice` prefix. A decoder must accept a `rice` prefix of at least
  30 zero bits; capping it at `ceil(log2(713)) = 10`, 16 or 24 rejects valid blocks
  (`tests/vectors/codelen_delta_16k` needs 25). A prefix longer than the bound cannot occur in a valid
  stream and may be rejected as corrupt.

```
mode = read(1)                       # == 1
k    = read(2)                       # rice parameter, 0..3
first = read(1)                      # 1: a value run comes first; 0: a zero run comes first

pred = NB * 4                        # prediction for the next code length, fixed point (x4);
                                     # NB = 10, so the initial predicted length is 10
pos  = 0
state = (first ? VALUE_RUN : ZERO_RUN)

while pos < 713:
    if state == ZERO_RUN:
        n = gamma()                  # number of consecutive symbols with no code
        require pos + n <= 713
        len[pos .. pos+n-1] = 0
        pos += n
        if pos == 713: break
        state = VALUE_RUN
    else:
        n = gamma()                  # number of consecutive symbols that do have a code
        require pos + n <= 713
        for j in 0 .. n-1:
            u = rice(k)
            d = zigzag(u)            # signed delta
            v = ((pred + 2) >> 2) + d        # code length for this symbol
            require 1 <= v <= 16
            len[pos] = v
            pos += 1
            pred = ((pred * 3 + 2) >> 2) + v # update the predictor (3/4 of the old value + v)
        if pos == 713: break
        state = ZERO_RUN
```

Notes:

* A quantum's description must fill exactly 713 entries; after a zero run stops at 713 the loop ends
  without a following value run.
* `pred` is a fixed-point value: `(pred + 2) >> 2` rounds the prediction to an integer code length, and
  the update keeps 3/4 of the previous prediction. The very first value run therefore starts from a
  predicted length of 10.
* Everything is bits; there is no alignment inside the description.

Worked example (the table of `tests/vectors/text_1000.lzh`, see §9.1):

```
mode=1  k=2  first=0
zero run  gamma=32   -> 32 zeros            (symbols   0.. 31)
value run gamma=1    -> 1 value             symbol 32, rice: z=3 rem=3 u=15 d=-8, pred 40 -> v=2
zero run  gamma=64   -> 64 zeros            (symbols  33.. 96)
value run gamma=4    -> 4 values            symbols 97..100, lengths 4,4,4,2
zero run  gamma=174  -> 174 zeros           (symbols 101..274)
value run gamma=2    -> 2 values            symbols 275,276, lengths 4,2
zero run  gamma=436  -> 436 zeros           (symbols 277..712) -> total 713
```

### 3.3 Consequences a decoder should enforce

* A multi-symbol table must satisfy the Kraft equality: `sum over symbols with len>0 of 2^(16-len)`
  must equal `2^16`. The reference decoder rejects tables that do not (they cannot describe a complete
  prefix code). A one-symbol table is the only exception (its length is 0).
* Code lengths are 1..16. A code length of 0 means "no code".
* The unary prefixes of §3.2 have different domains: `gamma`'s `z` is at most 9 (it codes a run length,
  bounded by 713), while `rice`'s `z` codes a delta and may reach 30 (k = 0). Only `gamma` is bounded by
  the alphabet size.
* Symbols in the simple encoding must be strictly increasing, which is also a good consistency check.

---

## 4. The LZH symbol alphabet

### 4.1 Symbol numbering

| symbol range | meaning |
|---|---|
| 0 .. 255 | literal byte: emit `symbol` |
| 256 .. 275 | match, distance taken from the recent-distance list (2-bit index) |
| 276 .. 712 | match, explicit distance (19 length classes x 23 distance slots) |

So there are 20 "recent-distance" codes and 437 explicit codes; 256 + 20 + 437 = 713.

### 4.2 Length classes

Every match symbol implies a base length and a number of "length extra bits"; the actual length is
`base + read(extra)`. One base length (157) is an escape that switches to a tiered extension code
instead.

For the 20 recent-distance codes, `t = symbol - 256` (0..19):

| t | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| base length | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 11 | 13 | 15 | 17 | 21 | 25 | 29 | 37 | 45 | 61 | 93 | 157 |
| length extra bits | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 1 | 1 | 1 | 1 | 2 | 2 | 2 | 3 | 3 | 4 | 5 | 6 | esc |

For the explicit-distance codes, `t = symbol - 276`, `class = t / 23` (0..18), `slot = t % 23` (0..22):

| class | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| base length | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 11 | 13 | 15 | 17 | 21 | 25 | 29 | 37 | 45 | 61 | 93 | 157 |
| length extra bits | 0 | 0 | 0 | 0 | 0 | 0 | 1 | 1 | 1 | 1 | 2 | 2 | 2 | 3 | 3 | 4 | 5 | 6 | esc |

The base-length row is the same sequence as above minus length 2 (a length-2 match can only use a
recent distance). `esc` marks the base length 157, whose extra-bit count is never used because the
escape code of §4.4 replaces it. Without the escape the length ranges tile completely:

```
2..8 | 9..10 | 11..12 | 13..14 | 15..16 | 17..20 | 21..24 | 25..28 | 29..36 | 37..44 |
45..60 | 61..92 | 93..156 | 157..18012
```

### 4.3 Distance slots (explicit-distance codes)

| slot | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 | 21 | 22 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| base | 0 | 16 | 32 | 64 | 128 | 256 | 512 | 768 | 1024 | 1536 | 2048 | 3072 | 4096 | 5120 | 6144 | 8192 | 12288 | 16384 | 24576 | 32768 | 49152 | 65536 | 98304 |
| extra bits | 4 | 4 | 5 | 6 | 7 | 8 | 8 | 8 | 9 | 9 | 10 | 10 | 10 | 10 | 11 | 12 | 12 | 13 | 13 | 14 | 14 | 15 | 15 |

```
distance = base[slot] + 1 + read(extra[slot])
```

The ranges tile 1..131072, so **131072 (128 KiB) is the maximum match distance** the format can express.
There is no separate "offset" Huffman table: the distance slot and the length class are encoded together
in the single match symbol, which is why the alphabet is laid out as 19 x 23 explicit codes.

### 4.4 The length escape (base length 157)

When the base length is 157, no length extra bits are read; instead read a tiered prefix code:

| prefix bits | length | bits after the prefix |
|---|---|---|
| `0` | 157 + value (157..220) | 6 |
| `10` | 221 + value (221..348) | 7 |
| `110` | 349 + value (349..604) | 8 |
| `1110` | 605 + value (605..1628) | 10 |
| `1111` | 1629 + value (1629..18012) | 14 |

The prefix is read one bit at a time (0 ends after the first bit; each 1 continues), and the value bits
follow, MSB first. This is the only way to encode matches longer than 156 bytes, and it is also used for
the very long matches that repeated data produces.

---

## 5. The token stream

The token stream is a sequence of Huffman codes, decoded one symbol at a time, until the quantum's
output size has been produced.

### 5.1 Decoding a symbol

Apply the Huffman code from §3: read bits MSB-first and follow the canonical prefix code. A symbol is a
literal if `symbol < 256` and a match otherwise. Any correct decoder for the canonical code of §3 gives
the same symbols; a simple bit-at-a-time walk is enough, and a 10-bit lookup table plus a small
secondary table for the longer codes is a fast alternative.

### 5.2 Match codes

The decoder keeps a 4-entry list of recent distances, `recent[0..3]`, initialised at the start of every
quantum to **`{20, 24, 28, 32}`**. The list is small state: it lives for the duration of one quantum and
is re-initialised for the next quantum (it is *not* carried across quanta or blocks).

**Recent-distance codes** (`symbol = 256 + t`, `t` in 0..19):

```
idx    = read(2)
dist   = recent[idx]
# move the chosen entry to the front:
for i = idx down to 1: recent[i] = recent[i-1]
recent[0] = dist
length = decode_length(base[t], extra[t])       # §4.2 / §4.4
```

**Explicit-distance codes** (`symbol >= 276`, `t = symbol - 276`):

```
class  = t / 23
slot   = t % 23
dist   = base[slot] + 1 + read(extra[slot])     # §4.3
if base[slot] != 0:                             # distances 1..16 do **not** update the list
    recent[3] = recent[2]
    recent[2] = recent[1]
    recent[1] = dist                            # note: recent[0] is not touched
length = decode_length(base_of_class[class], extra_of_class[class])
```

The asymmetry in the update rules is part of the format: a recent-distance code moves the selected
entry to `recent[0]`, while an explicit distance is inserted at `recent[1]` (leaving `recent[0]` alone),
and the 16 shortest explicit distances (distance slot 0, i.e. distances 1..16) do not update the list at
all.

### 5.3 Copy

A match copies `length` bytes from `distance` bytes back in the *already produced* output:

```
for i in 0 .. length-1:
    output.append(output[-distance])
```

The copy is byte-by-byte and overlapping copies are legal and meaningful: when `distance < length` the
source pointer chases the destination pointer and the byte pattern repeats (this is how runs are
encoded; a run of `n` identical bytes is `literal, literal, match(distance=1, length=n-2)`).

Distance and history:

* The token-stream encoding can express distances 1..131072 (§4.3), so 131072 is the largest token-match
  distance a conforming encoder can produce. This limit does **not** apply to whole-match quanta (§2.3).
* Matches may cross quantum boundaries within a block: the history is the whole output produced so far,
  not just the current quantum's, so a match can also reach into earlier blocks of the same stream when
  the encoder was allowed to do so (§2.4).
* Validity rule for a decoder: `distance` must be at least 1 and at most the number of bytes produced so
  far in the stream (and, for `restart = 1` blocks, a strict decoder may additionally require it not to
  reach before the block's first byte). Note that the reference decoder performs *no* check at all for
  token matches: an out-of-range distance makes it read whatever its window holds (in a fresh output
  buffer, zeros), so such a stream is corrupt even though it may decode "successfully". See §7.

### 5.4 End of the quantum

The decoder stops as soon as the quantum's output size is reached. A decoder should require that the
bits consumed by the token stream fit within the quantum payload (the reference decoder compares the
consumed *byte* count with the quantum's `compressed_size`; the unused bits of the last byte, typically
0..7, are ignored). It is an error if the output overruns the quantum size, if a match's length would
overrun it, or if the bit stream is exhausted before the output is complete.

---

## 6. Decoding procedure (pseudocode)

```python
def decompress(stream, decompressed_size):
    out = bytearray()
    pos = 0                                   # position in stream
    huff = None                               # current Huffman table (array of 713 code lengths)
    while len(out) < decompressed_size:
        hdr = parse_block_header(stream, pos) # §1
        pos = hdr.payload_start
        block_end = min(len(out) + 262144, decompressed_size)
        if hdr.uncompressed:
            n = block_end - len(out)
            out += stream[pos:pos+n]; pos += n
            continue
        block_start = len(out)                # for the restart=1 whole-match bound
        huff = None                           # a block always starts without a table
        while len(out) < block_end:
            v = be16(stream, pos); pos += 2
            qsize = min(16384, block_end - len(out))
            size = v & 0x3FFF
            if size != 0x3FFF:                # data quantum
                comp = size + 1
                if hdr.checksums: pos += 3     # 3 checksum bytes, not part of comp (§1.4)
                payload_end = pos + comp
                qpos = pos
                if (v >> 14) & 1:             # new Huffman table
                    huff, qpos = parse_huffman_table(stream, qpos)   # §3, byte-aligned after
                else if huff is None:
                    error("no Huffman table before data")
                decode_tokens(stream, qpos, payload_end, out, qsize, huff)  # §5
                pos = payload_end
            else:
                f = v >> 14
                if f == 1:                    # memset
                    out += bytes([stream[pos]]) * qsize; pos += 1
                elif f == 2:                  # stored (carries a checksum, unlike memset/whole-match)
                    if hdr.checksums: pos += 3
                    out += stream[pos:pos+qsize]; pos += qsize
                elif f == 0:                  # whole match (no checksum bytes)
                    dist, pos = read_whole_match_distance(stream, pos)   # §2.3
                    limit = (len(out) - block_start) if hdr.restart else len(out)
                    if dist < 2 or dist > limit: error("whole-match distance out of range")
                    for _ in range(qsize): out.append(out[-dist])
                else:
                    error("invalid quantum header")
    return out
```

`decode_tokens(stream, bit_pos, payload_end, out, qsize, huff)`:

```python
start = len(out)
recent = [20, 24, 28, 32]
while len(out) - start < qsize:
    sym = huffman_decode(stream, bit_pos, huff)
    if sym < 256:
        out.append(sym)
        continue
    if sym < 276:
        t = sym - 256
        idx = read_bits(2)
        dist = recent[idx]
        recent[1:idx+1] = recent[0:idx]
        recent[0] = dist
        length = decode_length_by_class(t)      # §4.2 + escape §4.4
    else:
        t = sym - 276
        cls, slot = t // 23, t % 23
        dist = DIST_BASE[slot] + 1 + read_bits(DIST_EXTRA[slot])
        if DIST_BASE[slot] != 0:
            recent[3], recent[2], recent[1] = recent[2], recent[1], dist
        length = decode_length_by_class(cls)    # the explicit class table
    # distance rule (§5.3): 1 <= dist <= bytes produced so far in the stream; a strict decoder may
    # additionally reject dist > bytes produced in this block when the block has restart = 1.
    if dist < 1 or dist > len(out): error("invalid distance")
    if len(out) - start + length > qsize: error("match overruns the quantum")
    for _ in range(length): out.append(out[-dist])
```

---

## 7. Error conditions a decoder should check

Header / container:

* Block header first byte neither has the `0x0C` marker nor old class 3 → invalid header.
* Modern header with `b0[5:4] != 0` → invalid header.
* Decode type not 7 (after the 7..9 remap) → not LZH; subcode != 0 → unsupported.
* Block body shorter than the header/quantum structure claims (truncated input), including a quantum
  whose checksum + payload would run past the end of the input.
* A data quantum whose `compressed_size` exceeds the quantum's output size (the reference decoder
  rejects this).
* A data quantum with `flag_new_table = 0` when no table has been seen in this block ("no Huff before
  data").
* Special quantum kind 3.
* Whole-match distance `< 2` or larger than the available history: the block's own output for
  `restart = 1`, the whole stream's output for `restart = 0` (§2.3). The reference decoder rejects both.
* Stored quantum whose payload would run past the end of the input.

Huffman table description:

* `gotNumSymbols > 713`.
* simple encoding: `k > 5`; a symbol >= 713; symbols not strictly increasing; code length 0 or > 16.
* complex encoding: a run that would write past symbol 712; a code length outside 1..16; the description
  running out of bits.
* complex encoding: a `rice` unary prefix longer than the bound of §3.2 (a code-length delta outside
  -15..+15 cannot occur in a valid stream). Note that a prefix of 20-30 zero bits is *normal* and must
  not be treated as corruption.
* A multi-symbol table that violates the Kraft equality (incomplete or over-subscribed prefix code).
* `gotNumSymbols == 0` in a quantum that then needs to decode tokens.

Token stream:

* A bit sequence that is not a valid code (or a table with no codes at all) while output is still
  required.
* `distance == 0` (impossible by construction, but check), `distance >` bytes produced so far in the
  stream, or `distance > 131072`. The reference decoder checks none of these for token matches and
  silently reads its window instead (§5.3), so a decoder that wants to detect corruption must check.
  A strict decoder may also reject distances that cross a `restart = 1` block boundary (§2.4).
* A match that would write past the quantum's output size.
* Bit stream exhausted before the quantum's output size is reached.

A checksum mismatch is an error only for a decoder that implements checksum verification (§1.4); it is
not part of decoding proper.

---

## 8. Worked example

`tests/vectors/period2_16k.lzh` — 16384 bytes of `ababab…`, compressed to 15 bytes:

```
8c 07 40 0a 00 64 61 8c 4a ca 98 ff 33 b2 00
```

Bits (all 120 of them, MSB first per byte):

```
1000 1100  0000 0111   0100 0000 0000 1010   0000 0000 0110 0100 0110 0001 1000 1100
0100 1010 1100 1010 1001 1000 1111 1111 0011 0011 1011 0010 0000 0000
```

**1. Block header (bytes 0..1).** `8c` = `1000 1100`: low nibble `1100` = the modern marker `0x0C`,
bit 7 = 1 (restart), bit 6 = 0 (compressed), bits 5:4 = 0. `07`: decode type 7 = LZH, no checksums.
So this is a compressed LZH block. Payload starts at byte 2.

**2. Quantum header (bytes 2..3).** `40 0a` = `0100 0000 0000 1010` big-endian = 0x400A.
`size = 0x000A`, so `compressed_size = 11`, `flag_new_table = (0x400A >> 14) & 1 = 1`,
`flag_reserved = 0`. The quantum payload is bytes 4..14 (11 bytes); the quantum's output size is
min(16384, 16384) = 16384.

**3. Huffman table (starts at bit 32).**

| bits | value | meaning |
|---|---|---|
| 32 | `0` | mode: simple encoding |
| 33..42 | `0000000011` = 3 | `gotNumSymbols = 3` |
| 43..45 | `001` = 1 | `k = 1` (1 bit per code length, minus one) |
| 46..56 | `0001100001` = 97, then `1` | entry: symbol 97 (`'a'`), length = 1+1 = **2** |
| 57..67 | `0001100010` = 98, then `0` | entry: symbol 98 (`'b'`), length = 0+1 = **1** |
| 68..78 | `1010110010` = 690, then `1` | entry: symbol 690 (match), length = 1+1 = **2** |

(For each entry the `NB = 10` symbol bits come first, then `k = 1` length bits; the length is that value
plus one.)

Canonical codes: length 1 has one symbol (98) with code `0`; length 2 has symbols 97 and 690 with codes
`10` and `11`. So `'b' = 0`, `'a' = 10`, and the match symbol is `11`. Kraft check: 2^-1 + 2^-2 + 2^-2
= 1.

The table description consumed bits 32..78; bit 79 is padding, so the token stream starts at byte 10.

**4. Tokens (bytes 10..14, bits 80..).**

The token bits are

```
1001 1000 1111 1111 0011 0011 1011 0010 0
```

and decode as follows (remember: distance bits come before length bits inside a match token):

| bits | token | effect |
|---|---|---|
| 80..81 `10` | literal `97` (`'a'`) | output `a` |
| 82 `0` | literal `98` (`'b'`) | output `ab` |
| 83..84 `11` | symbol 690 (match) | — |
| 85..88 `0001` = 1 | distance bits of slot 0 (4 bits) | distance = 0 + 1 + 1 = **2** |
| 89..92 `1111` | length-escape prefix | last tier: 1629 + 14 bits |
| 93..106 `11100110011101` = 14749 | escape value | length = 1629 + 14749 = **16378** |
| | | copy 16378 bytes from distance 2 → `abab…`, output now 16380 bytes |
| 107..108 `10` | literal `'a'` | output `a` |
| 109 `0` | literal `'b'` | output `b` |
| 110..111 `10` | literal `'a'` | output `a` |
| 112 `0` | literal `'b'` | output `b` |

After the 4 trailing literals the output is exactly 16384 bytes, i.e. the quantum's output size, so
decoding stops; bits 113..119 are unused padding. The quantum's payload was bytes 4..14 (11 bytes =
`compressed_size`), the block is complete, and the result is `abababab…` (16384 bytes).

Two details worth noticing in this example:

* the match symbol 690 means `t = 690 - 276 = 414`, `class = 414 / 23 = 18`, `slot = 414 % 23 = 0`, so
  the base length is 157 (the escape) and the distance slot is 0 (distance 1..16, 4 extra bits);
* the encoder spent 4 extra literals rather than a second match for the last 4 bytes; a different
  encoder could finish with one longer match as long as the quantum's output size is not exceeded.

---

## 9. More walkthroughs

### 9.1 A complex table in full

`tests/vectors/text_1000.lzh`: 1000 bytes, 26 bytes total (block `8c 07`, quantum header `40 15` →
`compressed_size = 22`, one quantum of 1000 bytes). The payload is
`c0 86 1c 10 55 d7 b8 15 fd 50 1b 50 c8 0d 80 e8 06 03 ce 5c d5 00`:

```
bits 32..35  : 1 10 0        -> mode=1 (complex), k=2, first=0 (zero run first)
bits 36..45  : gamma = 32    -> 32 zeros                symbols   0.. 31
bits 46..47  : gamma = 1     -> 1 value
bits 48..53  : rice(k=2): z=3, rem=3 -> u=15 -> delta = -8;
                               pred = 40 -> length = ((40+2)>>2) - 8 = 2
bits 54..65  : gamma = 64    -> 64 zeros                symbols  33.. 96
bits 66..69  : gamma = 4     -> 4 values                symbols  97..100, lengths 4,4,4,2
bits 70..84  : (the four rice codes of the value run, 3..4 bits each)
bits 85..98  : gamma = 174   -> 174 zeros               symbols 101..274
bits 99..100 : gamma = 2     -> 2 values                symbols 275,276, lengths 4,2
bits 101..107: (their rice codes)
bits 108..123: gamma = 436   -> 436 zeros               symbols 277..712
bits 124..127: padding; the token stream starts at byte 16
```

The values decode as: symbol 32 → 2; symbol 97 → 4; 98 → 4; 99 → 4; 100 → 2; 275 → 4; 276 → 2.
That is exactly the table a short repetitive text needs: a code for the space, a few letters and two
match codes.

### 9.2 A multi-quantum block with table reuse

`tests/vectors/text_262144.lzh` (262144 bytes, 16 quanta): quanta 1, 5, 9 and 13 carry a table
(`flag_new_table = 1`) and the twelve quanta in between have `flag_new_table = 0` and reuse it. The
recent-distance list, by contrast, is re-initialised to `{20,24,28,32}` at the start of *every* quantum.
This is the normal shape of a real 256 KiB package block.

---

## 10. Test vectors

`tests/vectors/manifest.tsv` lists 53 vectors as `name  raw_size  compressed_size  sha1(raw)  sha1(compressed)  notes`.
`tests/vectors/<name>.raw` is the input and `tests/vectors/<name>.lzh` is the compressed stream (one
block of at most 262144 bytes of output, except the two `multi_*` vectors and the two cross-block
vectors `crossblock_restart0` / `wholematch_far`, which have two blocks). Every vector round-trips through the reference decoder and through the
prototype used to write this document — a decoder that reproduces `sha1(raw)` for every `.lzh` file is
byte-exact.

| vector | format features exercised |
|---|---|
| `empty_1`, `random_1`, `random_2`, `random_3`, `random_15`, `random_16`, `random_255`, `random_256`, `random_1000`, `byte_ff_100`, `text_100`, `ramp_256` | uncompressed block header (stored body, no quanta) |
| `random_16383` | uncompressed block, one byte short of a quantum |
| `random_16384` | uncompressed block, exactly one quantum |
| `random_49159`, `random_262144` | uncompressed block, several quanta; full 256 KiB block |
| `zeros_16k` | single memset quantum |
| `zeros_256k` | 16 memset quanta (no entropy layer at all) |
| `repeat_p1` | memset quanta from repeated bytes |
| `text_5000` | partial last quantum (5000 bytes); complex table; recent-distance codes; length escape |
| `text_16384` | exactly one full data quantum; simple table |
| `text_50000` | 4 quanta; table reuse (`flag_new_table = 0`); length escapes |
| `text_262144` | 16 quanta; table reuse; length escapes |
| `ramp_64k` | 4 quanta; complex table; far distances; length escapes |
| `repeat_p2`, `repeat_p3`, `repeat_p7` | tiny alphabets, recent-distance codes, very long matches (escape) |
| `repeat_p64`, `repeat_p1000`, `repeat_p5000` | periodic data; far matches |
| `records_256k` | full block, many recent-distance codes, mixed literals/matches |
| `mix0_262144`, `mix1_262144`, `mix2_81920`, `mix3_70001`, `mix4_123456`, `mix5_262141` | mixtures of runs, literals and far matches; partial last quanta |
| `stored_q_32k` | stored quantum inside a compressed block (quantum kind 2) |
| `fardist_116k` | distances above 64 KiB, stored + data quanta, table reuse |
| `period2_16k` | simple table with a 3-symbol alphabet; 15-byte block (worked example, §8) |
| `longrun_13k` | single very long match (length escape), partial last quantum |
| `text_1000` | small complex table (worked example, §9.1) |
| `text_5000_oldhdr`, `oldhdr_mix` | *derived*: the legacy one-byte `0xB7` header over the same payloads |
| `wholematch_32k` | *crafted*: stored quantum followed by a whole-match quantum (quantum kind 0) |
| `multi_text_600000` | 3 blocks: a new block header after every 262144 output bytes; partial last block; blocks 2-3 have `restart = 0` and contain 510/494 matches reaching into an earlier block |
| `multi_repeat_300000` | 2 blocks of periodic data; the second block header falls mid-pattern (`restart = 0`, cross-block matches) |
| `crossblock_restart0` | block 2 with `restart = 0` whose *first* token is a one-symbol match-table match at distance 131072 into block 1 (§2.4) |
| `wholematch_far` | whole-match quantum at distance 262144, i.e. above the 131072 token-match limit (§2.3) |
| `cks_data_16k` | `use-checksums` set; 3 checksum bytes before the one data quantum's payload; accepts `checkCRC = 2` (§1.4) |
| `cks_mixed_64k` | `use-checksums` set over data + memset + stored + whole-match quanta: pins that data *and stored* carry checksum bytes while memset/whole-match do not (§1.4, §2.2) |
| `onesym_match_32k` | one-symbol tables whose symbol is a match code: an explicit-distance code and a recent-distance code, each consuming zero bits for the symbol (§3.1) |
| `codelen_delta_16k` | *crafted*: complex table whose code lengths drop 16,16,16,16,1,...,14, so one delta is -13 and the `rice` prefix is 25 zero bits — the unary bound of §3.2 (§7 error condition) |


`tests/vectors/lzhlw/` holds a *different, non-LZH* corpus (see appendix A): it is the same generator run
with compressor index 1, which writes decode type 0 (LZHLW). Those files must **not** decode as LZH;
they are kept as a discriminating negative test and as a reminder that "the other byte next to LZH in
the compressor enum" produces an entirely different entropy layer.

---

## 11. Confidence notes

What is *verified*: a private Python prototype implementing exactly the above decodes, byte for byte,

* all 53 vectors (including the ones added in 1.1 and 1.2, which are also accepted by the reference
  decoder with checksum verification switched on where they carry checksums),
* 180 real Destiny 1 package blocks (2880 quanta, 2016-era encoder, blocks with 16 quanta, table reuse,
  memset quanta and stored quanta) against the reference DLL's own output,
* 270 reference-DLL-compressed fuzz cases (LZH levels 1..9, sizes 1..262144, random/text/structured
  data, multi-block streams up to 1140 KiB),
* the full compressed-block corpus of the installed 2016-era game packages (42,096 blocks), scanned
  with the reference DLL as the oracle: 42,092 agree with the prototype, and the four exceptions
  (cinematic/level packages) are the ones that exposed the `rice` unary bound of §3.2. Each of those
  four contains exactly one table whose code-length delta is -13, i.e. a 25-zero `rice` prefix; the
  prototype decodes all four to the reference DLL's output byte for byte, and a sample of 80 other
  blocks never goes above 14 zero bits there. That scan is how 1.1's silence about the prefix length
  became a concrete rule in 1.2.

Bit-level facts were confirmed by tracing the reference decoder's own symbol stream, recent-distance
list and Huffman tables while it processed individual quanta, i.e. the prototype's tables and tokens
match the reference decoder token-for-token, not just byte-for-byte at the output.

As a clean-room check on this document itself, two further decoders were written by separate agents given only
this text and the vectors (no reference implementation, disassembly or prototype); both reproduce the
47-vector corpus of version 1.0, and the second one also matches the reference on real package data. That check raised the five questions
answered in 1.1 (§Changes), so the 1.1 text has been validated against those specific edge cases by
direct experiment with the reference decoder.

What is *inferred* or *not exercised*, and how confident to be:

* **Checksums** (block header bit): the bytes are present exactly on data and stored quanta (§1.4,
  verified on crafted streams with verification switched on), and absent on memset and whole-match
  quanta. The *algorithm* is deliberately not described: it is a table-driven CRC-like function over the
  quantum's compressed bytes whose polynomial/initial value are not publicly documented, and it only
  matters to a verifying decoder. The vectors carry checksums computed by the reference itself, so a
  decoder that implements Oodle's checksum function will accept them; one that skips the bytes accepts
  them too.
* **Whole-match quanta** (kind 0): the LZH encoder never emits them (tried many repeated-data shapes at
  levels 1..9). The layout and its distance rules (§2.3, including the `restart`-dependent history bound
  and the minimum distance of 2) were established with crafted streams that the reference decoder
  accepts and rejects as described. Low risk, low importance.
* **`flag_reserved`** (quantum header bit 15): no observable effect; the reference decoder ignores it.
* **Old one-byte header classes 0/1/2**: not documented here; only class 3 with decode type 7 (byte
  `0xB7`) occurs, and every compressed block in the reference corpus is exactly `0xB7`.
* **LZH subcodes 1..3**: the format reserves them (modern header type bytes 8/9, and legacy class 1);
  real data never uses them, and payloads encoded for subcode 0 are rejected when tagged 8/9, so they
  are genuinely different variants. Not implemented.
* **Compression level**: LZH payloads produced at levels 1, 2, 3, 4, 5, 6 and 9 all decode with this
  specification (the level only changes encoder decisions and hence table/token statistics).
* **Reference-implementation laxness** (documented, not copied): the reference decoder does not
  range-check token-match distances (§5.3) and does not enforce the `restart = 1` promise (§2.4); a
  stream that violates either may decode to garbage rather than fail. The error list in §7 is what a
  decoder *should* check.
* **Reference-implementation quirk**: an *uncompressed* block whose decompressed size is greater than
  one quantum and not a multiple of it (e.g. 16385 bytes) is rejected by the reference API, although the
  format is unambiguous (copy `size` bytes). Do not copy that quirk; it is not part of the format.
* **Streaming/`restart = 0`**: a block with `restart = 0` is accepted by the reference decoder and may
  legitimately refer to output of earlier blocks (§2.4). The Huffman table is still not carried over
  from the previous block (verified: a next block starting with `flag_new_table = 0` is rejected), so a
  fresh table per block is always required.

---

## 12. References

* powzix/ooz — an open-source decoder for the Oodle codecs that share the *container* with LZH. Used for
  the quantum-header and whole-match layouts (`LZNA_ParseQuantumHeader`, `LZNA_ParseWholeMatchInfo`,
  `Kraken_DecodeStep`): https://github.com/powzix/ooz (GPL-3.0-or-later).
* Epic Games, Oodle Data documentation (compressor list, levels, the public `OodleLZ_Decompress` API
  whose output-length argument supplies the decompressed length):
  https://dev.epicgames.com/documentation/en-us/unreal-engine/oodle-data
* The test vectors in `tests/vectors/` were produced with the reference encoder (LZH, level 3) from synthetic
  inputs (seeded random bytes, word text, periodic and record-like data); they contain no Oodle code and
  no game data.

---

## Appendix A. What is *not* LZH (and how to tell)

Oodle's compressor list has LZH next to LZHLW, and the two are easy to confuse:

| | block header of a 1-quantum example | decode type | entropy layer |
|---|---|---|---|
| LZH (this document) | `8C 07` | 7 | 1 Huffman table, 713 symbols |
| LZHLW | `8C 00` | 0 | 3 Huffman tables, different token layer |
| LZNA / Kraken / Mermaid / BitKnit | `8C 05` / `8C 06` / `8C 0A` / `8C 0B` | 5 / 6 / 10 / 11 | adaptive rANS, 0x40000 quanta for Kraken/Mermaid |

A file that starts with `8C 00` is LZHLW and will not decode with an LZH decoder even though the
container (block header flags, quantum headers, memset/stored/whole-match quanta) is identical.
`tests/vectors/lzhlw/` contains 38 such files, produced from the same inputs as the first part of the LZH
corpus; they are useful to confirm that an implementation rejects or mis-decodes them rather than
silently producing wrong bytes.

The two subcodes of LZH (decode types 8 and 9) are *not* variants of the same bit stream: retagging a
subcode-0 payload as `8C 08` or `8C 09` makes the reference decoder reject it. Subcodes 1..3 remain
undocumented here; they never occur in real data.
