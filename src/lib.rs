//! A decoder for Oodle's LZH compressed format.
//!
//! This crate implements the format described in `spec/LZH_FORMAT.md`. It was
//! written from that document and the public test vectors only; see
//! `CLEANROOM.md` for provenance.
//!
//! The public entry points are [`decompress`] and [`decompress_into`]. The
//! decoder is table driven (a 16-bit first-level Huffman lookup table and a
//! zero-copy-within-`Vec` overlapping match copy) and contains no `unsafe`
//! code.

#![forbid(unsafe_code)]

use std::fmt;

/// Maximum decompressed bytes in one block (spec §1).
pub const BLOCK_SIZE: usize = 0x40000;
/// Maximum decompressed bytes in one quantum (spec §2).
pub const QUANTUM_SIZE: usize = 0x4000;
/// Number of symbols in the LZH alphabet (spec §4.1).
pub const NUM_SYMBOLS: usize = 713;
/// Bits used to transmit a symbol index (spec §3).
const NB: u32 = 10;
/// Maximum token-match distance the explicit-distance encoding can express.
/// Whole-match quanta are not limited to this (spec 1.1 §2.3).
pub const MAX_DISTANCE: usize = 131072;

/// Errors returned for malformed or unsupported input.
///
/// The variants cover the conditions listed in spec §7. No input causes a
/// panic, an unbounded loop, or an unbounded allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The input ends in the middle of a header, quantum, table or checksum.
    TruncatedInput,
    /// A quantum's token stream needs bits that are not in its payload.
    BitstreamExhausted,
    /// The block header does not have a known class/marker.
    InvalidBlockHeader,
    /// The block header names a codec other than LZH (types 0..6, 10..11...).
    UnsupportedDecodeType(u8),
    /// An LZH subcode other than 0 was requested (types 8/9).
    UnsupportedSubcode(u8),
    /// An unknown special-quantum kind (kind 3).
    InvalidQuantumHeader,
    /// `compressed_size` is larger than the quantum's output size.
    DataQuantumTooLarge,
    /// A data quantum has no Huffman table and no earlier table exists.
    MissingHuffmanTable,
    /// A table description is malformed, incomplete, or not a valid prefix code.
    InvalidHuffmanTable,
    /// A match distance is zero, beyond the available history, below the
    /// whole-match minimum of 2, or (for a token-stream match) above 131072.
    InvalidDistance,
    /// A literal or match would write past the quantum's output size.
    QuantumOverrun,
    /// The caller's output buffer could not be allocated (or is too large).
    OutputTooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TruncatedInput => f.write_str("truncated input"),
            Error::BitstreamExhausted => f.write_str("bit stream exhausted"),
            Error::InvalidBlockHeader => f.write_str("invalid block header"),
            Error::UnsupportedDecodeType(t) => {
                write!(f, "not LZH (decode type {t})")
            }
            Error::UnsupportedSubcode(s) => {
                write!(f, "unsupported LZH subcode {s}")
            }
            Error::InvalidQuantumHeader => f.write_str("invalid quantum header"),
            Error::DataQuantumTooLarge => {
                f.write_str("data quantum is larger than its output")
            }
            Error::MissingHuffmanTable => {
                f.write_str("no Huffman table before data")
            }
            Error::InvalidHuffmanTable => f.write_str("invalid Huffman table"),
            Error::InvalidDistance => f.write_str("invalid match distance"),
            Error::QuantumOverrun => f.write_str("quantum output overrun"),
            Error::OutputTooLarge => f.write_str("output buffer too large"),
        }
    }
}

impl std::error::Error for Error {}

// ---------------------------------------------------------------------------
// Bit reader
// ---------------------------------------------------------------------------

/// MSB-first bit reader over a byte slice. Bits are numbered from the most
/// significant bit of the first byte, as in the specification.
struct Bits<'a> {
    data: &'a [u8],
    bitpos: usize,
    endbit: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            bitpos: 0,
            endbit: data.len() * 8,
        }
    }

    fn at(data: &'a [u8], byte: usize) -> Result<Self, Error> {
        let bitpos = byte.checked_mul(8).ok_or(Error::TruncatedInput)?;
        if bitpos > data.len() * 8 {
            return Err(Error::TruncatedInput);
        }
        Ok(Self {
            data,
            bitpos,
            endbit: data.len() * 8,
        })
    }

    fn remaining(&self) -> usize {
        self.endbit - self.bitpos
    }

    /// Return the next `n` bits without consuming them. `n` is at most 32.
    fn peek(&self, n: u32) -> Result<u32, Error> {
        if n == 0 {
            return Ok(0);
        }
        let n = n as usize;
        if n > 32 || self.bitpos + n > self.endbit {
            return Err(Error::BitstreamExhausted);
        }
        let byte = self.bitpos >> 3;
        let mut buf = [0u8; 8];
        let avail = self.data.len().saturating_sub(byte).min(8);
        if avail == 0 {
            return Err(Error::BitstreamExhausted);
        }
        buf[..avail].copy_from_slice(&self.data[byte..byte + avail]);
        let word = u64::from_be_bytes(buf);
        let off = (self.bitpos & 7) as u32;
        Ok(((word << off) >> (64 - n as u32)) as u32)
    }

    fn skip(&mut self, n: usize) -> Result<(), Error> {
        if self.bitpos + n > self.endbit {
            return Err(Error::BitstreamExhausted);
        }
        self.bitpos += n;
        Ok(())
    }

    fn read(&mut self, n: u32) -> Result<u32, Error> {
        let value = self.peek(n)?;
        self.skip(n as usize)?;
        Ok(value)
    }

    /// Skip the rest of the current byte, as the table description does.
    fn align(&mut self) -> Result<(), Error> {
        let aligned = (self.bitpos + 7) & !7;
        if aligned > self.endbit {
            return Err(Error::BitstreamExhausted);
        }
        self.bitpos = aligned;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Huffman tables
// ---------------------------------------------------------------------------

/// A canonical Huffman table over the 713-symbol alphabet.
///
/// A 16-bit first-level lookup table makes every valid code length (1..=16) a
/// direct lookup. Code lengths are at most 16, so an entry is either zero
/// (invalid) or `(length << 16) | symbol`. A one-symbol table is special: its
/// symbol has length zero and consumes no bits.
struct Huffman {
    one_symbol: Option<u16>,
    lookup: Vec<u32>,
}

impl Huffman {
    fn build(lengths: &[u8; NUM_SYMBOLS], one_symbol: Option<u16>) -> Result<Self, Error> {
        if one_symbol.is_some() {
            return Ok(Self {
                one_symbol,
                lookup: Vec::new(),
            });
        }

        let mut max_len = 0usize;
        for &len in lengths {
            if len > 0 {
                if len > 16 {
                    return Err(Error::InvalidHuffmanTable);
                }
                max_len = max_len.max(len as usize);
            }
        }
        if max_len == 0 {
            // A table with no codes. It is well-formed but cannot decode a
            // token; decode() reports that when output is still required.
            return Ok(Self {
                one_symbol: None,
                lookup: Vec::new(),
            });
        }

        // Kraft equality: a complete prefix code is required.
        let mut kraft: u64 = 0;
        for &len in lengths {
            if len > 0 {
                kraft += 1u64 << (16 - len as u32);
            }
        }
        if kraft != (1u64 << 16) {
            return Err(Error::InvalidHuffmanTable);
        }

        let mut count = [0u32; 17];
        for &len in lengths {
            if len > 0 {
                count[len as usize] += 1;
            }
        }
        let mut next_code = [0u32; 17];
        let mut code = 0u32;
        for len in 1..=16 {
            code = (code + count[len - 1]) << 1;
            next_code[len] = code;
        }

        let mut lookup = vec![0u32; 1 << 16];
        for (sym, &len) in lengths.iter().enumerate() {
            if len == 0 {
                continue;
            }
            let len = len as usize;
            let c = next_code[len];
            next_code[len] = c + 1;
            let entry = ((len as u32) << 16) | sym as u32;
            let start = (c as usize) << (16 - len);
            let fill = 1usize << (16 - len);
            for slot in &mut lookup[start..start + fill] {
                *slot = entry;
            }
        }
        Ok(Self {
            one_symbol: None,
            lookup,
        })
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
        if let Some(sym) = self.one_symbol {
            return Ok(sym);
        }
        if self.lookup.is_empty() {
            return Err(Error::InvalidHuffmanTable);
        }
        let remaining = bits.remaining();
        if remaining == 0 {
            return Err(Error::BitstreamExhausted);
        }
        if remaining >= 16 {
            let entry = self.lookup[bits.peek(16)? as usize];
            if entry == 0 {
                return Err(Error::InvalidHuffmanTable);
            }
            bits.skip((entry >> 16) as usize)?;
            return Ok((entry & 0xFFFF) as u16);
        }

        // Fewer than 16 bits remain. Try each code length that still fits;
        // the 16-bit table lookup with zero padding then validates the code.
        let available = remaining;
        let peek = bits.peek(available as u32)?;
        for len in 1..=available {
            let prefix = (peek >> (available - len)) as usize;
            let entry = self.lookup[prefix << (16 - len)];
            if entry != 0 && ((entry >> 16) as usize) == len {
                bits.skip(len)?;
                return Ok((entry & 0xFFFF) as u16);
            }
        }
        Err(Error::InvalidHuffmanTable)
    }
}

fn gamma(bits: &mut Bits<'_>) -> Result<usize, Error> {
    let mut zeros: u32 = 0;
    while bits.read(1)? == 0 {
        zeros += 1;
        // gamma codes a run length (<= 713), so spec 1.2 §3.2/§3.3 caps
        // its unary prefix at z <= 9.
        if zeros > 9 {
            return Err(Error::InvalidHuffmanTable);
        }
    }
    let data = bits.read(zeros + 1)? as u64;
    Ok(((1u64 << (zeros + 1)) + data - 1) as usize)
}

fn rice(bits: &mut Bits<'_>, k: u32) -> Result<u64, Error> {
    let mut zeros: u32 = 0;
    // rice codes a code-length delta, not a run, so its prefix is not bounded
    // by the alphabet: u <= 30, i.e. z <= 30 for k=0 and z <= (30 >> k)
    // otherwise (spec 1.2 §3.2/§3.3). 2016-era data needs z = 25.
    let max_zeros = 30u32 >> k;
    while bits.read(1)? == 0 {
        zeros += 1;
        if zeros > max_zeros {
            return Err(Error::InvalidHuffmanTable);
        }
    }
    let rem = bits.read(k)? as u64;
    let u = ((zeros as u64) << k) | rem;
    if u > 30 {
        return Err(Error::InvalidHuffmanTable);
    }
    Ok(u)
}

fn zigzag(u: u64) -> i64 {
    ((u >> 1) as i64) ^ -((u & 1) as i64)
}

/// Parse a Huffman table description from the beginning of `payload`.
///
/// Returns the table and the byte offset of the token stream (the description
/// is padded to a byte boundary, which this function skips).
fn parse_huffman(payload: &[u8]) -> Result<(Huffman, usize), Error> {
    let mut bits = Bits::new(payload);
    let mut lengths = [0u8; NUM_SYMBOLS];
    let mode = bits.read(1)?;

    if mode == 0 {
        // Simple encoding (spec §3.1).
        let got = bits.read(NB)? as usize;
        let mut one_symbol = None;
        if got == 1 {
            let sym = bits.read(NB)? as usize;
            if sym >= NUM_SYMBOLS {
                return Err(Error::InvalidHuffmanTable);
            }
            one_symbol = Some(sym as u16);
        } else if got > 1 {
            if got > NUM_SYMBOLS {
                return Err(Error::InvalidHuffmanTable);
            }
            let k = bits.read(3)?;
            if k > 5 {
                return Err(Error::InvalidHuffmanTable);
            }
            let mut prev: i32 = -1;
            for _ in 0..got {
                let sym = bits.read(NB)? as usize;
                let len = bits.read(k)? as u8 + 1;
                if sym >= NUM_SYMBOLS {
                    return Err(Error::InvalidHuffmanTable);
                }
                if (sym as i32) <= prev || len == 0 || len > 16 {
                    return Err(Error::InvalidHuffmanTable);
                }
                lengths[sym] = len;
                prev = sym as i32;
            }
        }
        bits.align()?;
        let token_offset = bits.bitpos / 8;
        let table = Huffman::build(&lengths, one_symbol)?;
        return Ok((table, token_offset));
    }

    // Complex encoding (spec §3.2).
    let k = bits.read(2)?;
    let first = bits.read(1)?;
    let mut pred: i64 = (NB * 4) as i64;
    let mut pos: usize = 0;
    let mut zero_run = first == 0;

    while pos < NUM_SYMBOLS {
        if zero_run {
            let n = gamma(&mut bits)?;
            if n > NUM_SYMBOLS - pos {
                return Err(Error::InvalidHuffmanTable);
            }
            pos += n;
            if pos == NUM_SYMBOLS {
                break;
            }
            zero_run = false;
        } else {
            let n = gamma(&mut bits)?;
            if n > NUM_SYMBOLS - pos {
                return Err(Error::InvalidHuffmanTable);
            }
            for _ in 0..n {
                let u = rice(&mut bits, k)?;
                let delta = zigzag(u);
                let value = ((pred + 2) >> 2) + delta;
                if !(1..=16).contains(&value) {
                    return Err(Error::InvalidHuffmanTable);
                }
                lengths[pos] = value as u8;
                pos += 1;
                pred = ((pred * 3 + 2) >> 2) + value;
            }
            if pos == NUM_SYMBOLS {
                break;
            }
            zero_run = true;
        }
    }

    bits.align()?;
    let token_offset = bits.bitpos / 8;
    let table = Huffman::build(&lengths, None)?;
    Ok((table, token_offset))
}

// ---------------------------------------------------------------------------
// Symbols and lengths
// ---------------------------------------------------------------------------

const RECENT_BASE: [u16; 20] = [
    2, 3, 4, 5, 6, 7, 8, 9, 11, 13, 15, 17, 21, 25, 29, 37, 45, 61, 93, 157,
];
const RECENT_EXTRA: [u8; 20] = [
    0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5, 6, 0,
];
const CLASS_BASE: [u16; 19] = [
    3, 4, 5, 6, 7, 8, 9, 11, 13, 15, 17, 21, 25, 29, 37, 45, 61, 93, 157,
];
const CLASS_EXTRA: [u8; 19] = [
    0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5, 6, 0,
];
const DIST_BASE: [u32; 23] = [
    0, 16, 32, 64, 128, 256, 512, 768, 1024, 1536, 2048, 3072, 4096, 5120,
    6144, 8192, 12288, 16384, 24576, 32768, 49152, 65536, 98304,
];
const DIST_EXTRA: [u8; 23] = [
    4, 4, 5, 6, 7, 8, 8, 8, 9, 9, 10, 10, 10, 10, 11, 12, 12, 13, 13, 14,
    14, 15, 15,
];

/// Decode a length for a base/extra pair, including the base-157 escape.
fn decode_length(bits: &mut Bits<'_>, base: u16, extra: u8) -> Result<usize, Error> {
    if base != 157 {
        return Ok(base as usize + bits.read(extra as u32)? as usize);
    }
    if bits.read(1)? == 0 {
        return Ok(157 + bits.read(6)? as usize);
    }
    if bits.read(1)? == 0 {
        return Ok(221 + bits.read(7)? as usize);
    }
    if bits.read(1)? == 0 {
        return Ok(349 + bits.read(8)? as usize);
    }
    if bits.read(1)? == 0 {
        return Ok(605 + bits.read(10)? as usize);
    }
    Ok(1629 + bits.read(14)? as usize)
}

/// Append an overlapping LZ copy of `length` bytes from `distance` bytes back.
fn append_match(
    out: &mut Vec<u8>,
    distance: usize,
    length: usize,
) -> Result<(), Error> {
    let start = out.len();
    if distance == 0 || distance > start {
        return Err(Error::InvalidDistance);
    }
    out.try_reserve(length).map_err(|_| Error::OutputTooLarge)?;
    if distance >= length {
        out.extend_from_within(start - distance..start - distance + length);
        return Ok(());
    }
    if distance == 1 {
        let byte = out[start - 1];
        out.resize(start + length, byte);
        return Ok(());
    }
    // The source is a repeating pattern of the last `distance` bytes. Copy it
    // in chunks; each chunk comes from the (still unchanged) pattern before
    // the original end of the output.
    let mut done = 0usize;
    while done < length {
        let take = (length - done).min(distance);
        out.extend_from_within(start - distance..start - distance + take);
        done += take;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Token stream and quanta
// ---------------------------------------------------------------------------

fn decode_tokens(
    payload: &[u8],
    token_offset: usize,
    qsize: usize,
    huff: &Huffman,
    out: &mut Vec<u8>,
) -> Result<(), Error> {
    let mut bits = Bits::at(payload, token_offset)?;
    let quantum_start = out.len();
    let mut produced = 0usize;
    let mut recent = [20usize, 24, 28, 32];

    // A one-symbol literal table is a useful fast path: it consumes no bits.
    if let Some(sym) = huff.one_symbol {
        if sym < 256 {
            out.try_reserve(qsize).map_err(|_| Error::OutputTooLarge)?;
            out.resize(quantum_start + qsize, sym as u8);
            return Ok(());
        }
    }

    while produced < qsize {
        let sym = huff.decode(&mut bits)?;
        if sym < 256 {
            if produced + 1 > qsize {
                return Err(Error::QuantumOverrun);
            }
            out.push(sym as u8);
            produced += 1;
            continue;
        }

        let (distance, length) = if sym < 276 {
            // Recent-distance code (spec §5.2).
            let t = (sym - 256) as usize;
            let index = bits.read(2)? as usize;
            let distance = recent[index];
            for i in (1..=index).rev() {
                recent[i] = recent[i - 1];
            }
            recent[0] = distance;
            let length =
                decode_length(&mut bits, RECENT_BASE[t], RECENT_EXTRA[t])?;
            (distance, length)
        } else {
            // Explicit-distance code (spec §5.2).
            let t = (sym - 276) as usize;
            let class = t / 23;
            let slot = t % 23;
            let dist_base = DIST_BASE[slot];
            let distance = dist_base as usize
                + 1
                + bits.read(DIST_EXTRA[slot] as u32)? as usize;
            if dist_base != 0 {
                recent[3] = recent[2];
                recent[2] = recent[1];
                recent[1] = distance;
            }
            let length =
                decode_length(&mut bits, CLASS_BASE[class], CLASS_EXTRA[class])?;
            (distance, length)
        };

        // Token matches are resolved against the whole output produced so
        // far (spec 1.1 §2.4/§5.3); restart=1 is only an encoder promise.
        if distance == 0 || distance > MAX_DISTANCE || distance > out.len() {
            return Err(Error::InvalidDistance);
        }
        if produced + length > qsize {
            return Err(Error::QuantumOverrun);
        }
        append_match(out, distance, length)?;
        produced += length;
    }
    Ok(())
}

/// Read an LZNA-style whole-match distance (spec §2.3).
fn read_whole_match_distance(input: &[u8], pos: usize) -> Result<(usize, usize), Error> {
    let after_header = pos.checked_add(2).ok_or(Error::TruncatedInput)?;
    if after_header > input.len() {
        return Err(Error::TruncatedInput);
    }
    let w = ((input[pos] as u32) << 8) | input[pos + 1] as u32;
    let mut p = after_header;
    if w >= 0x8000 {
        return Ok(((w - 0x8000 + 1) as usize, p));
    }

    let mut x: u128 = 0;
    let mut shift: u32 = 0;
    loop {
        if p >= input.len() {
            return Err(Error::TruncatedInput);
        }
        let b = input[p];
        p += 1;
        if (b & 0x80) != 0 {
            x += ((b - 128) as u128) << shift;
            break;
        }
        x += ((b as u128) + 0x80) << shift;
        shift += 7;
        if shift > 42 {
            return Err(Error::InvalidDistance);
        }
    }
    let distance = 0x8000u128 + w as u128 + (x << 15) + 1;
    if distance > usize::MAX as u128 {
        return Err(Error::InvalidDistance);
    }
    Ok((distance as usize, p))
}

// ---------------------------------------------------------------------------
// Block headers and blocks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct BlockHeader {
    uncompressed: bool,
    restart: bool,
    checksums: bool,
}

fn parse_block_header(input: &[u8], pos: usize) -> Result<(BlockHeader, usize), Error> {
    let b0 = *input.get(pos).ok_or(Error::TruncatedInput)?;

    if (b0 & 0x0F) == 0x0C {
        // Modern two-byte header (spec §1.1).
        let b1_pos = pos.checked_add(1).ok_or(Error::TruncatedInput)?;
        let b1 = *input.get(b1_pos).ok_or(Error::TruncatedInput)?;
        if ((b0 >> 4) & 0x03) != 0 {
            return Err(Error::InvalidBlockHeader);
        }
        let decode_type = b1 & 0x3F;
        if matches!(decode_type, 8 | 9) {
            return Err(Error::UnsupportedSubcode(decode_type - 7));
        }
        if decode_type != 7 {
            return Err(Error::UnsupportedDecodeType(decode_type));
        }
        return Ok((
            BlockHeader {
                uncompressed: (b0 & 0x40) != 0,
                restart: (b0 & 0x80) != 0,
                checksums: (b1 & 0x80) != 0,
            },
            pos + 2,
        ));
    }

    // Legacy one-byte header (spec §1.2).
    if (b0 & 0x03) != 3 {
        return Err(Error::InvalidBlockHeader);
    }
    let z = (b0 >> 2) as u32;
    if z < 16 {
        return Ok((
            BlockHeader {
                uncompressed: true,
                restart: false,
                checksums: false,
            },
            pos + 1,
        ));
    }
    let z = z - 16;
    let restart = (z & 1) != 0;
    let checksums = ((z >> 1) & 1) != 0;
    let mut decode_type = z >> 2;
    if decode_type >= 7 {
        let subcode = decode_type - 7;
        decode_type = 7;
        if subcode != 0 {
            return Err(Error::UnsupportedSubcode(subcode as u8));
        }
    }
    if decode_type != 7 {
        return Err(Error::UnsupportedDecodeType(decode_type as u8));
    }
    Ok((
        BlockHeader {
            uncompressed: false,
            restart,
            checksums,
        },
        pos + 1,
    ))
}

fn skip_checksum(input: &[u8], pos: usize, checksums: bool) -> Result<usize, Error> {
    if !checksums {
        return Ok(pos);
    }
    let next = pos.checked_add(3).ok_or(Error::TruncatedInput)?;
    if next > input.len() {
        return Err(Error::TruncatedInput);
    }
    Ok(next)
}

/// Decode the whole stream into `out`, which must be empty. Returns the number
/// of input bytes consumed.
fn decode(input: &[u8], total: usize, out: &mut Vec<u8>) -> Result<usize, Error> {
    out.clear();
    if total == 0 {
        // Spec 1.1 §2.5: a zero-byte request succeeds without inspecting the
        // stream, but a zero-length (or one-byte) input is still rejected.
        return if input.len() >= 2 {
            Ok(0)
        } else {
            Err(Error::TruncatedInput)
        };
    }
    let mut pos = 0usize;

    while out.len() < total {
        let (header, payload_start) = parse_block_header(input, pos)?;
        pos = payload_start;
        let block_start = out.len();
        let block_end = block_start.saturating_add(BLOCK_SIZE).min(total);

        if header.uncompressed {
            let n = block_end - block_start;
            let end = pos.checked_add(n).ok_or(Error::TruncatedInput)?;
            if end > input.len() {
                return Err(Error::TruncatedInput);
            }
            out.try_reserve(n).map_err(|_| Error::OutputTooLarge)?;
            out.extend_from_slice(&input[pos..end]);
            pos = end;
            continue;
        }

        // The Huffman table never survives a block boundary, even when the
        // block header has restart=0.
        let mut huff: Option<Huffman> = None;

        while out.len() < block_end {
            let v_pos = pos.checked_add(2).ok_or(Error::TruncatedInput)?;
            if v_pos > input.len() {
                return Err(Error::TruncatedInput);
            }
            let v = ((input[pos] as u32) << 8) | input[pos + 1] as u32;
            pos += 2;
            let qsize = QUANTUM_SIZE.min(block_end - out.len());
            let size_field = (v & 0x3FFF) as usize;

            if size_field != 0x3FFF {
                // Normal data quantum (spec §2.1).
                let compressed_size = size_field + 1;
                if compressed_size > qsize {
                    return Err(Error::DataQuantumTooLarge);
                }
                pos = skip_checksum(input, pos, header.checksums)?;
                let payload_end = pos
                    .checked_add(compressed_size)
                    .ok_or(Error::TruncatedInput)?;
                if payload_end > input.len() {
                    return Err(Error::TruncatedInput);
                }
                let payload = &input[pos..payload_end];
                let (table, token_offset) = if ((v >> 14) & 1) != 0 {
                    let (table, token_offset) = parse_huffman(payload)?;
                    (table, token_offset)
                } else {
                    let table = huff.take().ok_or(Error::MissingHuffmanTable)?;
                    (table, 0)
                };
                if token_offset > payload.len() {
                    return Err(Error::TruncatedInput);
                }
                decode_tokens(payload, token_offset, qsize, &table, out)?;
                huff = Some(table);
                pos = payload_end;
                continue;
            }

            // Special quantum (spec 1.1 §1.4/§2.2). Only stored quanta carry
            // checksum bytes; memset and whole-match do not.
            let kind = v >> 14;
            match kind {
                1 => {
                    // memset
                    let fill = *input.get(pos).ok_or(Error::TruncatedInput)?;
                    pos += 1;
                    out.try_reserve(qsize).map_err(|_| Error::OutputTooLarge)?;
                    let new_len = out.len() + qsize;
                    out.resize(new_len, fill);
                }
                2 => {
                    // stored: 3 checksum bytes (if enabled) then the body
                    pos = skip_checksum(input, pos, header.checksums)?;
                    let end = pos.checked_add(qsize).ok_or(Error::TruncatedInput)?;
                    if end > input.len() {
                        return Err(Error::TruncatedInput);
                    }
                    out.try_reserve(qsize).map_err(|_| Error::OutputTooLarge)?;
                    out.extend_from_slice(&input[pos..end]);
                    pos = end;
                }
                0 => {
                    // whole match
                    let (distance, next) = read_whole_match_distance(input, pos)?;
                    pos = next;
                    // Whole-match distances are not limited to 131072. They
                    // must be at least 2 and no farther than this block's
                    // output (restart=1) or the whole stream output.
                    let limit = if header.restart {
                        out.len() - block_start
                    } else {
                        out.len()
                    };
                    if distance < 2 || distance > limit {
                        return Err(Error::InvalidDistance);
                    }
                    if qsize > block_end - out.len() {
                        return Err(Error::QuantumOverrun);
                    }
                    append_match(out, distance, qsize)?;
                }
                _ => return Err(Error::InvalidQuantumHeader),
            }
        }
    }

    Ok(pos)
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Decompress `input` into exactly `output_len` bytes.
///
/// `output_len` is the decompressed size supplied by the container; the
/// compressed stream does not record it. A zero-byte request succeeds only
/// for an input of at least two bytes and does not inspect it (spec 1.1 §2.5).
pub fn decompress(input: &[u8], output_len: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(output_len)
        .map_err(|_| Error::OutputTooLarge)?;
    decode(input, output_len, &mut out)?;
    Ok(out)
}

/// Decompress into a caller-supplied buffer.
///
/// The buffer length is the decompressed size. On success the buffer is
/// filled and the number of input bytes consumed is returned. Trailing input
/// bytes (if any) are not required to belong to the stream. A zero-length
/// buffer follows the spec 1.1 §2.5 zero-output rule.
pub fn decompress_into(input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(output.len())
        .map_err(|_| Error::OutputTooLarge)?;
    let consumed = decode(input, output.len(), &mut out)?;
    if out.len() != output.len() {
        return Err(Error::TruncatedInput);
    }
    output.copy_from_slice(&out);
    Ok(consumed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_length_output() {
        // Spec 1.1 §2.5: a zero-byte request succeeds without inspecting a
        // stream of at least two bytes, but empty/one-byte input is rejected.
        assert_eq!(decompress(&[0x00, 0x00], 0).unwrap(), Vec::<u8>::new());
        let mut out = [];
        assert_eq!(decompress_into(&[0x00, 0x00], &mut out).unwrap(), 0);
        assert!(matches!(decompress(&[], 0), Err(Error::TruncatedInput)));
        assert!(matches!(decompress(&[0x8C], 0), Err(Error::TruncatedInput)));
        assert!(matches!(
            decompress_into(&[], &mut out),
            Err(Error::TruncatedInput)
        ));
    }

    #[test]
    fn absurd_output_size_is_an_error_not_an_abort() {
        assert!(decompress(&[], usize::MAX).is_err());
    }

    #[test]
    fn rice_prefix_bounds() {
        // Spec 1.2 §3.2/§3.3: z may be 30 for k=0 (u=30), but no more.
        assert_eq!(rice(&mut Bits::new(&[0, 0, 0, 0x40]), 0).unwrap(), 25);
        assert_eq!(rice(&mut Bits::new(&[0, 0, 0, 0x02]), 0).unwrap(), 30);
        assert!(matches!(
            rice(&mut Bits::new(&[0, 0, 0, 0x01]), 0),
            Err(Error::InvalidHuffmanTable)
        ));
        // For k=1, z=15/rem=0 gives u=30 (accepted); rem=1 gives u=31.
        assert_eq!(rice(&mut Bits::new(&[0, 0x01, 0x00]), 1).unwrap(), 30);
        assert!(matches!(
            rice(&mut Bits::new(&[0, 0x01, 0x80]), 1),
            Err(Error::InvalidHuffmanTable)
        ));
    }

    #[test]
    fn rejects_short_header() {
        assert!(matches!(decompress(&[], 1), Err(Error::TruncatedInput)));
        assert!(matches!(decompress(&[0x8C], 1), Err(Error::TruncatedInput)));
    }

    #[test]
    fn rejects_unknown_codec() {
        assert!(matches!(
            decompress(&[0x8C, 0x00], 1),
            Err(Error::UnsupportedDecodeType(0))
        ));
        assert!(matches!(
            decompress(&[0x8C, 0x08], 1),
            Err(Error::UnsupportedSubcode(1))
        ));
    }

    #[test]
    fn legacy_header_is_equivalent() {
        // A compressed legacy 0xB7 header with an empty body is truncated, but
        // it must parse as LZH rather than as an invalid header.
        assert!(matches!(
            decompress(&[0xB7], 1),
            Err(Error::TruncatedInput)
        ));
    }
}
