//! Corpus tests: decode every publishable vector, check the LZHLW negatives,
//! and hammer the decoder with truncations and bit flips.
//!
//! Run with `cargo test --release`.

use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use oodle_lzh::{decompress, decompress_into};

struct Vector {
    name: String,
    raw_size: usize,
    compressed_size: usize,
    sha1: String,
}

fn vectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors")
}

fn read_manifest(path: &Path) -> Vec<Vector> {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let mut lines = text.lines();
    let header = lines.next().expect("manifest has a header");
    let columns: Vec<&str> = header.split('\t').collect();
    assert!(columns.len() >= 4, "unexpected manifest header: {header:?}");
    let mut out = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        assert!(cols.len() >= 4, "unexpected manifest row: {line:?}");
        out.push(Vector {
            name: cols[0].to_string(),
            raw_size: cols[1].parse().expect("raw size"),
            compressed_size: cols[2].parse().expect("compressed size"),
            sha1: cols[3].to_string(),
        });
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0xF) as usize] as char);
    }
    out
}

/// A small, dependency-free SHA-1, used to verify the manifest itself.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = Vec::with_capacity(data.len() + 72);
    message.extend_from_slice(data);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([
                chunk[j],
                chunk[j + 1],
                chunk[j + 2],
                chunk[j + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[test]
fn all_manifest_vectors_decode() {
    let dir = vectors_dir();
    let rows = read_manifest(&dir.join("manifest.tsv"));
    assert_eq!(rows.len(), 53, "the corpus should have 53 vectors");

    for row in &rows {
        let compressed = fs::read(dir.join(format!("{}.lzh", row.name)))
            .unwrap_or_else(|e| panic!("{}: cannot read .lzh: {e}", row.name));
        let raw = fs::read(dir.join(format!("{}.raw", row.name)))
            .unwrap_or_else(|e| panic!("{}: cannot read .raw: {e}", row.name));
        assert_eq!(compressed.len(), row.compressed_size, "{}", row.name);
        assert_eq!(raw.len(), row.raw_size, "{}", row.name);
        assert_eq!(hex(&sha1(&raw)), row.sha1, "{}: corpus SHA-1", row.name);

        let decoded = decompress(&compressed, row.raw_size)
            .unwrap_or_else(|e| panic!("{}: decode failed: {e}", row.name));
        assert_eq!(decoded, raw, "{}: decoded bytes differ", row.name);
        assert_eq!(
            hex(&sha1(&decoded)),
            row.sha1,
            "{}: decoded SHA-1 differs",
            row.name
        );

        let mut buffer = vec![0u8; row.raw_size];
        let consumed = decompress_into(&compressed, &mut buffer)
            .unwrap_or_else(|e| panic!("{}: decompress_into failed: {e}", row.name));
        assert_eq!(buffer, raw, "{}: decompress_into bytes differ", row.name);
        assert_eq!(
            consumed,
            compressed.len(),
            "{}: decoder consumed {} of {} input bytes",
            row.name,
            consumed,
            compressed.len()
        );
    }
}

#[test]
fn crafted_one_symbol_table() {
    // Simple table: got=1, symbol 65 ('A'). The single code consumes no bits,
    // so the token stream is empty and the quantum is 100 copies of 'A'.
    let data = [0x8C, 0x07, 0x40, 0x02, 0x00, 0x22, 0x08];
    assert_eq!(decompress(&data, 100).unwrap(), vec![b'A'; 100]);
}

#[test]
fn crafted_checksum_placement() {
    // Spec 1.1 §1.4/§2.2: data and stored quanta carry three checksum bytes;
    // memset and whole-match quanta do not.

    // Data quantum: use period2_16k's payload, set the checksum flag, and
    // insert three bytes after the quantum header.
    let dir = vectors_dir();
    let original = fs::read(dir.join("period2_16k.lzh")).unwrap();
    let raw = fs::read(dir.join("period2_16k.raw")).unwrap();
    let mut data = Vec::with_capacity(original.len() + 3);
    data.extend_from_slice(&[original[0], 0x87]);
    data.extend_from_slice(&original[2..4]);
    data.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
    data.extend_from_slice(&original[4..]);
    assert_eq!(decompress(&data, raw.len()).unwrap(), raw);

    // memset: qsize is the whole 10-byte output; no checksum bytes before
    // the fill byte.
    let memset = [0x8C, 0x87, 0x7F, 0xFF, b'Z'];
    assert_eq!(decompress(&memset, 10).unwrap(), vec![b'Z'; 10]);

    // stored: three checksum bytes before the 10-byte body.
    let mut stored = vec![0x8C, 0x87, 0xBF, 0xFF, 0xAA, 0xBB, 0xCC];
    stored.extend_from_slice(b"0123456789");
    assert_eq!(decompress(&stored, 10).unwrap(), b"0123456789");

    // stored (with checksum) followed by a whole-match with no checksum.
    // The whole-match distance is 16384, encoded as w=0xBFFF.
    let pattern: Vec<u8> = (0..16384).map(|i| (i & 0xFF) as u8).collect();
    let mut mixed = vec![0x8C, 0x87, 0xBF, 0xFF, 0xAA, 0xBB, 0xCC];
    mixed.extend_from_slice(&pattern);
    mixed.extend_from_slice(&[0x3F, 0xFF, 0xBF, 0xFF]);
    let mut expected = pattern.clone();
    expected.extend_from_slice(&pattern);
    assert_eq!(decompress(&mixed, 32768).unwrap(), expected);
}

#[test]
fn spec_1_1_new_vectors_decode() {
    let dir = vectors_dir();
    for name in [
        "crossblock_restart0",
        "wholematch_far",
        "cks_data_16k",
        "cks_mixed_64k",
        "onesym_match_32k",
    ] {
        let compressed = fs::read(dir.join(format!("{name}.lzh"))).unwrap();
        let raw = fs::read(dir.join(format!("{name}.raw"))).unwrap();
        let decoded = decompress(&compressed, raw.len())
            .unwrap_or_else(|e| panic!("{name}: decode failed: {e}"));
        assert_eq!(decoded, raw, "{name}: decoded bytes differ");
    }
}

#[test]
fn crafted_whole_match_distance_above_131072() {
    // Nine stored quanta give 147456 bytes of history; the tenth quantum is a
    // whole-match from distance 131073 (LZNA distance w=0, extension x=3).
    let pattern: Vec<u8> = (0..16384).map(|i| ((i * 7 + 3) & 0xFF) as u8).collect();
    let mut compressed = vec![0x8C, 0x07];
    for _ in 0..9 {
        compressed.extend_from_slice(&[0xBF, 0xFF]);
        compressed.extend_from_slice(&pattern);
    }
    compressed.extend_from_slice(&[0x3F, 0xFF, 0x00, 0x00, 0x83]);

    let mut raw = Vec::with_capacity(10 * 16384);
    for _ in 0..9 {
        raw.extend_from_slice(&pattern);
    }
    let tail = raw[raw.len() - 131073..raw.len() - 131073 + 16384].to_vec();
    raw.extend_from_slice(&tail);

    assert_eq!(decompress(&compressed, raw.len()).unwrap(), raw);
}

#[test]
fn spec_1_2_rice_prefix_bound_vector_decodes() {
    // codelen_delta_16k's complex table has a code-length delta of -13,
    // encoded with a 25-zero rice unary prefix. A cap of 24 or lower rejects
    // it even though the reference decoder accepts it (spec 1.2 §3.2/§3.3).
    let dir = vectors_dir();
    let name = "codelen_delta_16k";
    let compressed = fs::read(dir.join(format!("{name}.lzh"))).unwrap();
    let raw = fs::read(dir.join(format!("{name}.raw"))).unwrap();
    let decoded = decompress(&compressed, raw.len())
        .unwrap_or_else(|e| panic!("{name}: decode failed: {e}"));
    assert_eq!(decoded, raw, "{name}: decoded bytes differ");
}

#[test]
fn lzhlw_corpus_never_decodes_correctly_and_never_panics() {
    let dir = vectors_dir().join("lzhlw");
    let rows = read_manifest(&dir.join("manifest.tsv"));
    assert!(!rows.is_empty());

    for row in &rows {
        let lzh_path = dir.join(format!("{}.lzh", row.name));
        if !lzh_path.exists() {
            continue;
        }
        let compressed = fs::read(&lzh_path).unwrap();
        let raw = fs::read(dir.join(format!("{}.raw", row.name)))
            .unwrap_or_else(|e| panic!("{}: cannot read .raw: {e}", row.name));

        let result = catch_unwind(AssertUnwindSafe(|| {
            decompress(&compressed, row.raw_size)
        }))
        .unwrap_or_else(|_| panic!("{}: decoder panicked on LZHLW input", row.name));

        if let Ok(decoded) = result {
            assert_ne!(
                decoded, raw,
                "{}: LZHLW input decoded to the correct LZH output",
                row.name
            );
        }
    }
}

fn mutation_positions(len: usize) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    let mut positions = vec![
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        len / 8,
        len / 4,
        len / 3,
        len / 2,
        (len * 2) / 3,
        (len * 3) / 4,
        len.saturating_sub(2),
        len.saturating_sub(1),
    ];
    positions.retain(|&p| p < len);
    positions.sort_unstable();
    positions.dedup();
    positions
}

#[test]
fn truncations_and_bit_flips_never_panic() {
    let dir = vectors_dir();
    let rows = read_manifest(&dir.join("manifest.tsv"));

    for row in &rows {
        let compressed = fs::read(dir.join(format!("{}.lzh", row.name))).unwrap();
        let raw_size = row.raw_size;
        let mut variants: Vec<Vec<u8>> = Vec::new();

        let truncations = [
            0,
            1,
            2,
            3,
            5,
            8,
            13,
            21,
            34,
            compressed.len() / 4,
            compressed.len() / 2,
            compressed.len().saturating_sub(1),
            compressed.len(),
        ];
        for &n in &truncations {
            if n <= compressed.len() {
                variants.push(compressed[..n].to_vec());
            }
        }

        for &pos in &mutation_positions(compressed.len()) {
            for mask in [0x01u8, 0x80, 0xFF] {
                let mut mutated = compressed.clone();
                mutated[pos] ^= mask;
                variants.push(mutated);
            }
        }

        for (index, variant) in variants.iter().enumerate() {
            let result = catch_unwind(AssertUnwindSafe(|| {
                let _ = decompress(variant, raw_size);
                let mut buffer = vec![0u8; raw_size];
                let _ = decompress_into(variant, &mut buffer);
            }));
            assert!(
                result.is_ok(),
                "{}: panic on mutation variant {index}",
                row.name
            );
        }
    }
}

/// A small deterministic mutation loop over a few small vectors. This is not
/// coverage-guided fuzzing, but it keeps exercising malformed headers and
/// tables without requiring `cargo fuzz`.
#[test]
fn self_contained_mutation_loop() {
    let dir = vectors_dir();
    let names = [
        "text_1000",
        "text_5000",
        "period2_16k",
        "stored_q_32k",
        "wholematch_32k",
        "fardist_116k",
        "cks_mixed_64k",
        "wholematch_far",
        "onesym_match_32k",
        "codelen_delta_16k",
    ];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for name in names {
        let compressed = fs::read(dir.join(format!("{name}.lzh"))).unwrap();
        let raw_size = fs::read(dir.join(format!("{name}.raw"))).unwrap().len();
        for _ in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if compressed.is_empty() {
                break;
            }
            let pos = (state as usize) % compressed.len();
            let bit = ((state >> 32) as usize) % 8;
            let mut mutated = compressed.clone();
            mutated[pos] ^= 1u8 << bit;
            let result = catch_unwind(AssertUnwindSafe(|| {
                let _ = decompress(&mutated, raw_size);
            }));
            assert!(result.is_ok(), "{name}: panic in mutation loop");
        }
    }
}
