# Test vectors

Every `.raw` file is a synthetic input (seeded random bytes, word text, periodic and record-like data; no game data,
no third-party content). The matching `.lzh` file is the reference Oodle LZH encoder's output for it
(compressor enum index 0 = LZH, decode type 7, compression level 3 unless noted), except for the few
vectors marked `derived:` or `crafted:` in `manifest.tsv`.

`manifest.tsv` columns:

```
name    raw    compressed    sha1(raw)    sha1_compressed    notes
```

`sha1_compressed` pins the `.lzh` files as well as the `.raw` files, so a
corrupted compressed vector is detected without running a decoder.

`notes` names the format features the vector is meant to exercise; `spec/LZH_FORMAT.md` §10 has the same
mapping with more detail. Five vectors were added in spec version 1.1 (`crossblock_restart0`, `wholematch_far`,
`cks_data_16k`, `cks_mixed_64k`, `onesym_match_32k`) to pin down the edge cases the clean-room
implementation asked about, and one in 1.2 (`codelen_delta_16k`) for the `rice` unary-prefix bound of
§3.2 (a code-length delta of -13 needs a 25-zero prefix). A decoder is byte-exact on the corpus when, for every `name`,

```
decompress(<name>.lzh, raw_size) == <name>.raw      # i.e. sha1 matches manifest
```

Contents:

* `tests/vectors/*.lzh`, `tests/vectors/*.raw`, `tests/vectors/manifest.tsv` — the LZH corpus (53 vectors).
* `tests/vectors/lzhlw/` — a second corpus produced from the same generator with compressor index 1, i.e.
  **LZHLW (decode type 0)**, not LZH. Kept as a negative/format-discrimination test (and as the record
  of the original vector set). It has its own `manifest.tsv` with the same checksum columns but no
  `notes` column.

The corpus was produced once with the reference encoder; regenerating it needs that encoder and is not part of this
repository.
