//! Small in-process throughput benchmark for the decoder.
//!
//!     cargo run --release --example bench
//!
//! The vectors are read from `tests/vectors/`; the timing excludes process
//! startup and file I/O. The numbers are decompressed bytes per second.

use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use oodle_lzh::decompress;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectors");
    let names = [
        "text_262144",
        "mix0_262144",
        "mix1_262144",
        "records_256k",
        "random_262144",
        "multi_text_600000",
        "zeros_256k",
        "fardist_116k",
        "ramp_64k",
        "text_50000",
    ];

    for name in names {
        let raw = fs::read(dir.join(format!("{name}.raw")))
            .unwrap_or_else(|e| panic!("{name}.raw: {e}"));
        let compressed = fs::read(dir.join(format!("{name}.lzh")))
            .unwrap_or_else(|e| panic!("{name}.lzh: {e}"));

        let out = decompress(&compressed, raw.len())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out, raw, "{name}: decoded bytes differ");
        drop(out);

        let iterations = if raw.len() < 128 * 1024 { 400 } else { 200 };
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(decompress(&compressed, raw.len()).unwrap());
        }
        let seconds = start.elapsed().as_secs_f64() / f64::from(iterations);
        println!(
            "{name:20} {:9.1} MB/s  ({:.3} ms)",
            raw.len() as f64 / seconds / 1e6,
            seconds * 1e3
        );
    }
}
