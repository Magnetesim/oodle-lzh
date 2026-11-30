#!/usr/bin/env python3
"""Optional faster adapter for the readable pure-Python LZH decoder.

Importing this module patches a few hot paths in :mod:`oodle_lzh`: a buffered
bit reader and an inlined Huffman decode path.  The block, table and token
decoding logic stays in the readable module, so there is only one copy of the
format semantics.

    import oodle_lzh_fast as oodle_lzh
    raw = oodle_lzh.decompress(compressed, 262144)

The command line is the same as ``python/oodle_lzh.py``.
"""

from __future__ import annotations

import sys

import oodle_lzh as _base
from oodle_lzh import LZHError, NB

_LOOKUP_MASK = (1 << NB) - 1


class _Bits:
    """MSB-first bit reader with a small integer reservoir.

    This has the same interface as ``oodle_lzh._Bits`` (and the same bit
    numbering: bit 0 is 0x80 of the first byte).  Bytes are appended to the
    reservoir as needed instead of recomputing a byte offset for every read.
    """

    __slots__ = ("data", "pos", "buf", "nbits", "bitpos", "endbit", "end")

    def __init__(self, data: bytes, start: int = 0, end: int | None = None):
        self.data = data
        self.pos = start
        self.buf = 0
        self.nbits = 0
        self.bitpos = start * 8
        self.end = len(data) if end is None else end
        self.endbit = self.end * 8

    def remaining(self) -> int:
        return self.endbit - self.bitpos

    def _fill(self, n: int) -> None:
        data = self.data
        pos = self.pos
        buf = self.buf
        nbits = self.nbits
        end = self.end
        while nbits < n and pos < end:
            buf = (buf << 8) | data[pos]
            pos += 1
            nbits += 8
        self.pos = pos
        self.buf = buf
        self.nbits = nbits
        if nbits < n:
            raise LZHError("bit stream exhausted")

    def read(self, n: int) -> int:
        if n == 0:
            return 0
        if n < 0 or self.bitpos + n > self.endbit:
            raise LZHError("bit stream exhausted")
        if self.nbits < n:
            self._fill(n)
        nbits = self.nbits - n
        value = (self.buf >> nbits) & ((1 << n) - 1)
        self.buf &= (1 << nbits) - 1
        self.nbits = nbits
        self.bitpos += n
        return value

    def peek(self, n: int) -> int:
        if n == 0:
            return 0
        if n < 0 or self.bitpos + n > self.endbit:
            raise LZHError("bit stream exhausted")
        if self.nbits < n:
            self._fill(n)
        return (self.buf >> (self.nbits - n)) & ((1 << n) - 1)

    def skip(self, n: int) -> None:
        if n < 0 or self.bitpos + n > self.endbit:
            raise LZHError("bit stream exhausted")
        if self.nbits < n:
            self._fill(n)
        nbits = self.nbits - n
        self.buf &= (1 << nbits) - 1
        self.nbits = nbits
        self.bitpos += n

    def align(self) -> None:
        n = (-self.bitpos) & 7
        if self.bitpos + n > self.endbit:
            raise LZHError("bit stream exhausted")
        if n:
            self.skip(n)


class _Huffman(_base._Huffman):
    """The readable decoder's table, with the common decode path inlined."""

    __slots__ = ()

    def decode(self, bits: _Bits) -> int:
        if self.one_symbol is not None:
            return self.one_symbol
        lookup = self.lookup
        if not lookup:
            raise LZHError("Huffman table has no codes")

        buf = bits.buf
        nbits = bits.nbits
        if nbits < NB:
            if bits.bitpos + NB > bits.endbit:
                return self._decode_slow(bits)
            data = bits.data
            pos = bits.pos
            end = bits.end
            while nbits < NB and pos < end:
                buf = (buf << 8) | data[pos]
                pos += 1
                nbits += 8
            bits.pos = pos
            if nbits < NB:
                bits.buf = buf
                bits.nbits = nbits
                return self._decode_slow(bits)

        entry = lookup[(buf >> (nbits - NB)) & _LOOKUP_MASK]
        if entry is not None:
            sym, length = entry
            nbits -= length
            bits.buf = buf & ((1 << nbits) - 1)
            bits.nbits = nbits
            bits.bitpos += length
            return sym

        bits.buf = buf
        bits.nbits = nbits
        return self._decode_slow(bits)

    def _decode_slow(self, bits: _Bits) -> int:
        # Long codes, and the last few bits of a payload shorter than NB.
        code = 0
        by_code = self.by_code
        for length in range(1, 17):
            code = (code << 1) | bits.read(1)
            sym = by_code.get((length, code))
            if sym is not None:
                return sym
        raise LZHError("invalid Huffman code")


# The readable module looks these names up at call time, so replacing them
# here makes decompress()/decompress_into() use the fast path without copying
# any of the block, table or token logic.
_base._Bits = _Bits
_base._Huffman = _Huffman

decompress = _base.decompress
decompress_into = _base.decompress_into
LZHError = _base.LZHError
main = _base.main

__all__ = ["decompress", "decompress_into", "LZHError", "main"]


if __name__ == "__main__":
    sys.exit(main(sys.argv))
