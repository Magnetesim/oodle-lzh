#![forbid(unsafe_code)]

//! Command-line front end: `oodle-lzh decompress SIZE [IN [OUT]]`.
//!
//! With no IN/OUT (or "-") the compressed stream is read from stdin and the
//! decompressed bytes are written to stdout, which is the interface used by
//! `tests/check_vectors.py`.

use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use oodle_lzh::{decompress, Error};

fn usage() -> ExitCode {
    eprintln!("usage: oodle-lzh decompress SIZE [IN [OUT]]");
    ExitCode::from(2)
}

fn parse_size(text: &str) -> Result<usize, String> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        usize::from_str_radix(hex, 16).map_err(|_| format!("invalid SIZE: {text}"))
    } else {
        text.parse::<usize>()
            .map_err(|_| format!("invalid SIZE: {text}"))
    }
}

fn read_input(path: Option<&str>) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    match path {
        None | Some("-") => {
            let mut data = Vec::new();
            io::stdin().lock().read_to_end(&mut data)?;
            Ok(data)
        }
        Some(path) => Ok(fs::read(path)?),
    }
}

fn write_output(path: Option<&str>, data: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    match path {
        None | Some("-") => {
            let stdout = io::stdout();
            let mut lock = stdout.lock();
            lock.write_all(data)?;
            lock.flush()?;
        }
        Some(path) => fs::write(path, data)?,
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 || args[0] != "decompress" {
        return Err("expected `decompress SIZE [IN [OUT]]`".into());
    }
    let size = parse_size(&args[1])?;
    let input_path = args.get(2).map(String::as_str);
    let output_path = args.get(3).map(String::as_str);
    let input = read_input(input_path)?;
    let output = decompress(&input, size)?;
    write_output(output_path, &output)?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 || args[0] != "decompress" {
        return usage();
    }
    // Validate the size early so a bad argument is a usage error, not a
    // decoder error.
    if parse_size(&args[1]).is_err() {
        return usage();
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if let Some(lzh) = err.downcast_ref::<Error>() {
                eprintln!("oodle-lzh: {lzh}");
            } else {
                eprintln!("oodle-lzh: {err}");
            }
            ExitCode::from(1)
        }
    }
}
