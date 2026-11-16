# Specification questions and errata

This file records the places where `spec/LZH_FORMAT.md` was ambiguous,
internally inconsistent, or silent, and how this implementation resolves them.
The first five questions below were raised against spec 1.0; spec 1.1 answers
them in its "Changes in 1.1" section and adds a vector for each. Q6 is an
erratum in 1.1 found by testing on real data (and pinned by a new vector), and
answered in spec 1.2. The code follows the 1.1/1.2 answers. Nothing here was
inferred from another decoder's source.

## Q1. Is match history per block or per stream? (answered in 1.1)

**The 1.0 question.** §5.3/§7 said "current block", §6 checked the whole
stream, and §11 distinguished `restart = 0/1`.

**Spec 1.1 answer (§2.4, §5.3, §6, §7).** Token-match distances are resolved
against the whole output produced so far, not just the current block. The
`restart` bit is an *encoder promise*: `restart = 1` promises the block is
self-contained, but the reference decoder does not enforce that promise for
token matches. A strict decoder may additionally reject token distances that
cross a `restart = 1` block boundary; conforming streams never need that.
Whole-match quanta are different: their bound is the block's own output for
`restart = 1` and the whole stream output for `restart = 0` (§2.3). The
Huffman table is still reset at every block boundary.

**Implementation.** Token matches use the whole stream history regardless of
`restart` (reference behaviour). Whole-match uses the `restart`-dependent
bound. The Huffman table is per block.

**Evidence.** `crossblock_restart0` has a second, `restart = 0` block whose
first token is a one-symbol match at distance 131072 into block 1.
`multi_text_600000` and `multi_repeat_300000` also contain cross-block
matches. All decode byte-exactly.

## Q2. Are checksum bytes present on special quanta? (answered in 1.1)

**The 1.0 question.** §1.4 said every compressed quantum header had three
checksum bytes, while §2.2/§6 showed them only for data quanta.

**Spec 1.1 answer (§1.4, §2.1, §2.2, §6).** Checksums are present on **data
and stored quanta only**. memset and whole-match quanta carry no checksum
bytes, and neither do uncompressed blocks. For a data quantum the three bytes
precede the `compressed_size` payload; for a stored quantum they precede the
`qsize` stored bytes. The algorithm remains unspecified and is not verified;
a non-verifying decoder consumes and skips the bytes.

**Implementation.** Data quanta skip three bytes before the payload; stored
quanta skip three bytes before the body; memset and whole-match read their
payload immediately after the two-byte quantum header.

**Evidence.** `cks_data_16k` covers a checksummed data quantum.
`cks_mixed_64k` contains data + memset + stored + whole-match quanta in one
checksummed block and pins the placement. The test suite also has crafted
cases for data, stored, memset and whole-match checksum placement.

## Q3. Is the 131072 distance limit also a whole-match limit? (answered in 1.1)

**The 1.0 question.** §5.3 capped token-match distances at 131072; §2.3/§7
did not repeat the cap for whole-match quanta.

**Spec 1.1 answer (§2.3, §7).** 131072 is a **token-match** limit only. A
whole-match distance is bounded only by the available history and must be at
least 2 (a reference-implementation quirk). The exact rule is
`2 <= distance <= bytes produced in this block` for `restart = 1`, and
`2 <= distance <= bytes produced in the stream` for `restart = 0`.

**Implementation.** Token matches require `1 <= distance <= 131072` and
`distance <= produced`. Whole-match requires `2 <= distance` and the
`restart`-dependent history bound; it is not capped at 131072.

**Evidence.** `wholematch_far` uses a whole-match distance of 262144.
`wholematch_32k` and the crafted 131073-distance case also decode.

## Q4. A one-symbol table whose symbol is a match code (answered in 1.1)

**The 1.0 question.** §3.1's example called the one-symbol result a literal,
while its general rule said every token decodes to `sym`.

**Spec 1.1 answer (§3.1, §5.1).** A one-symbol table may name any symbol. The
symbol itself consumes no bits; if it is a match code, the usual distance and
length extra bits still follow. Literal one-symbol tables therefore have an
empty token stream; match-symbol tables do not.

**Implementation.** A one-symbol literal fills the quantum directly. A
one-symbol recent-distance or explicit-distance match goes through the normal
match path (2-bit recent index or distance extra bits, length bits, recent-list
update, copy) with zero bits spent on the symbol itself.

**Evidence.** `onesym_match_32k` exercises a one-symbol explicit-match table
and a one-symbol recent-distance table. The crafted literal table
(`8c 07 40 02 00 22 08`) decodes to 100 `A` bytes.

## Q5. Zero decompressed length (answered in 1.1)

**The 1.0 question.** The format is `stream := block+` and the caller supplies
the size; the specification did not say what a request for 0 bytes means.

**Spec 1.1 answer (§2.5).** A request for 0 bytes succeeds and produces
nothing, without decoding any quantum. The reference accepts any input of at
least two bytes for such a request and does not inspect it; a zero-length
input is rejected even when 0 bytes are requested. Implementations should
short-circuit on a 0-byte request.

**Implementation.** `decompress(input, 0)` and
`decompress_into(input, &mut [])` return success and consume no stream bytes
when `input.len() >= 2`; empty or one-byte input returns a truncated-input
error. The stream is not parsed. Python behaves identically.

**Evidence.** Unit tests cover both APIs with empty, one-byte and two-byte
inputs. No manifest vector requests 0 bytes.

## Q6. How long may `rice()`'s unary prefix be? (1.1 erratum, found on real data)

**The 1.1 omission.** §3.2 described `gamma()` and `rice()` as both using a
unary prefix but did not distinguish their domains. `gamma()` codes a run
length, so it is bounded by the 713-symbol alphabet. `rice()` codes a *delta
between code lengths*, which is not bounded that way. The 1.1-era decoder in
this repository capped both prefixes at 24 zero bits, which turned out to be
wrong: it rejected four real 2016-era package blocks (and the new vector) with
"invalid Huffman table".

**Spec 1.2 answer (§3.2, §3.3, §7).** `gamma`'s prefix has `z <= 9`.
`rice`'s prefix is not bounded by the alphabet: the valid delta range implies
`u <= 30`, i.e. `z <= 30` for `k = 0` and `z <= (30 >> k)` in general. Real
data needs `z = 25` (a delta of -13). Caps at 10, 16 or 24 are wrong; prefixes
longer than 30 cannot occur in a valid stream and may be rejected as corrupt.

**Implementation.** `gamma` rejects `z > 9`; `rice` rejects `z > (30 >> k)`
and also rejects `u > 30`. A dedicated unit test checks the 25-, 30- and
31-zero boundaries.

**Evidence.** `codelen_delta_16k` is crafted so its complex table needs a
25-zero `rice` prefix; it now decodes byte-exactly. Spec 1.2 records that the
same 25-zero prefix occurs in four blocks among 42,096 real game-package
blocks, which is how the erratum was found. The full 53-vector corpus passes.
