#!/usr/bin/env python3
"""Check a decoder against the vector corpus.

Without --decoder this only verifies the corpus itself: that every manifest row
has both files, that the file sizes match the manifest, and that sha1(<name>.raw)
matches.  When the manifest has a `sha1_compressed` column, the .lzh files are
checked too.  That catches a corrupted or half-regenerated corpus without
needing Oodle.

With --decoder, `cmd` is a command template (e.g. --decoder "python3 mydec.py
{size}") that reads the compressed block on stdin and writes the decompressed
bytes on stdout; {size} is replaced by the vector's decompressed size.  It is
run once per vector and its stdout sha1 compared with the manifest.
"""
import argparse
import hashlib
import os
import subprocess
import sys

REQUIRED_COLUMNS = ("name", "raw", "compressed", "sha1")


def error(message):
    sys.stderr.write("error: %s\n" % message)
    sys.exit(2)


def sha1(data):
    return hashlib.sha1(data).hexdigest()


def rows(directory):
    path = os.path.join(directory, "manifest.tsv")
    try:
        with open(path, encoding="utf-8") as f:
            lines = f.read().splitlines()
    except OSError as exc:
        error("%s: %s" % (path, exc))
    if not lines:
        error("%s: empty manifest" % path)

    header = lines[0].split("\t")
    if len(set(header)) != len(header):
        error("%s: duplicate column names" % path)
    missing = [c for c in REQUIRED_COLUMNS if c not in header]
    if missing:
        error("%s: missing column(s): %s" % (path, ", ".join(missing)))

    out = []
    seen = set()
    for lineno, line in enumerate(lines[1:], start=2):
        if not line.strip():
            continue
        cols = line.split("\t")
        if len(cols) != len(header):
            error("%s:%d: expected %d columns, got %d"
                  % (path, lineno, len(header), len(cols)))
        row = dict(zip(header, cols))
        name = row["name"]
        if not name or name in (".", "..") or "/" in name or "\\" in name:
            error("%s:%d: invalid vector name %r" % (path, lineno, name))
        if name in seen:
            error("%s:%d: duplicate vector name %r" % (path, lineno, name))
        seen.add(name)
        for column in ("raw", "compressed"):
            try:
                row[column] = int(row[column])
            except ValueError:
                error("%s:%d: %s is not an integer" % (path, lineno, column))
            if row[column] < 0:
                error("%s:%d: %s is negative" % (path, lineno, column))
        out.append(row)
    return out


def stderr_text(data, limit=500):
    if not data:
        return ""
    text = data.decode("utf-8", errors="replace").strip()
    text = " | ".join(text.splitlines())
    return text[:limit] + ("..." if len(text) > limit else "")


def run_decoder(template, size, compressed, timeout):
    """Return (stdout, error_message, stderr)."""
    command = template.replace("{size}", str(size))
    try:
        proc = subprocess.run(
            command,
            shell=True,
            input=compressed,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired as exc:
        return None, "timed out after %gs" % timeout, stderr_text(exc.stderr)
    except OSError as exc:
        return None, str(exc), ""
    stderr = stderr_text(proc.stderr)
    if proc.returncode != 0:
        return None, "exited with status %d" % proc.returncode, stderr
    return proc.stdout, None, stderr


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--decoder",
        metavar="CMD",
        help='command template reading .lzh on stdin and writing raw on stdout '
             '(e.g. "python3 mydec.py {size}")',
    )
    parser.add_argument(
        "--dir",
        default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "vectors"),
        metavar="DIR",
        help="corpus directory (default: tests/vectors)",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=60.0,
        metavar="SECONDS",
        help="per-vector decoder timeout (default: 60)",
    )
    args = parser.parse_args(argv)
    if args.timeout <= 0:
        parser.error("--timeout must be positive")

    ok = 0
    bad = 0
    for row in rows(args.dir):
        name = row["name"]
        raw_path = os.path.join(args.dir, name + ".raw")
        lzh_path = os.path.join(args.dir, name + ".lzh")
        try:
            with open(raw_path, "rb") as f:
                raw = f.read()
            with open(lzh_path, "rb") as f:
                compressed = f.read()
        except OSError as exc:
            print("%-20s MISSING %s" % (name, exc))
            bad += 1
            continue

        if (len(raw), len(compressed)) != (row["raw"], row["compressed"]):
            print("%-20s SIZE MISMATCH manifest" % name)
            bad += 1
            continue
        actual = sha1(raw)
        if actual != row["sha1"]:
            print("%-20s RAW SHA1 MISMATCH (got %s)" % (name, actual))
            bad += 1
            continue
        if "sha1_compressed" in row:
            actual = sha1(compressed)
            if actual != row["sha1_compressed"]:
                print("%-20s COMPRESSED SHA1 MISMATCH (got %s)" % (name, actual))
                bad += 1
                continue

        if args.decoder:
            stdout, message, stderr = run_decoder(
                args.decoder, row["raw"], compressed, args.timeout
            )
            if message is not None:
                print("%-20s DECODER %s" % (name, message))
                if stderr:
                    print("%-20s   %s" % ("", stderr))
                bad += 1
                continue
            actual = sha1(stdout)
            if actual != row["sha1"]:
                print("%-20s DECODER MISMATCH (got %s)" % (name, actual))
                if stderr:
                    print("%-20s   %s" % ("", stderr))
                bad += 1
                continue
        ok += 1
    print("%d ok, %d bad" % (ok, bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
