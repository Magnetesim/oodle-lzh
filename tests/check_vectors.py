#!/usr/bin/env python3
"""Check a decoder against the publishable vector corpus.

    python3 tests/check_vectors.py --decoder "cmd" [--dir tests/vectors]

Without --decoder this only verifies the corpus itself: that every manifest row has both files, that the
file sizes match the manifest, and that sha1(<name>.raw) matches.  That catches a corrupted or
half-regenerated corpus without needing Oodle.

With --decoder, `cmd` is a command template (e.g. --decoder "python3 mydec.py {size}") that reads the
compressed block on stdin and writes the decompressed bytes on stdout; {size} is replaced by the
vector's decompressed size. It is run once per vector and its sha1 compared with the manifest.
"""
import hashlib, os, subprocess, sys

def rows(d):
    with open(os.path.join(d, "manifest.tsv")) as f:
        lines = f.read().splitlines()
    head = lines[0].split("\t")
    out = []
    for ln in lines[1:]:
        if not ln.strip():
            continue
        f_ = ln.split("\t")
        out.append(dict(zip(head, f_)))
    return out

def main(argv):
    d = os.path.join(os.path.dirname(os.path.abspath(__file__)), "vectors")
    dec = None
    i = 1
    while i < len(argv):
        if argv[i] == "--decoder": dec = argv[i + 1]; i += 2
        elif argv[i] == "--dir": d = argv[i + 1]; i += 2
        else: sys.exit(__doc__)
    ok = bad = 0
    for r in rows(d):
        name = r["name"]
        rawp = os.path.join(d, name + ".raw")
        lzhp = os.path.join(d, name + ".lzh")
        try:
            raw = open(rawp, "rb").read()
            comp = open(lzhp, "rb").read()
        except OSError as e:
            print("%-20s MISSING %s" % (name, e)); bad += 1; continue
        if (len(raw), len(comp)) != (int(r["raw"]), int(r["compressed"])):
            print("%-20s SIZE MISMATCH manifest" % name); bad += 1; continue
        if hashlib.sha1(raw).hexdigest() != r["sha1"]:
            print("%-20s SHA1 MISMATCH" % name); bad += 1; continue
        if dec:
            try:
                p = subprocess.run(dec.format(size=int(r["raw"])), shell=True, input=comp, stdout=subprocess.PIPE)
                if hashlib.sha1(p.stdout).hexdigest() != r["sha1"]:
                    print("%-20s DECODER MISMATCH" % name); bad += 1; continue
            except Exception as e:
                print("%-20s DECODER ERROR %s" % (name, e)); bad += 1; continue
        ok += 1
    print("%d ok, %d bad" % (ok, bad))
    return 1 if bad else 0

if __name__ == "__main__":
    sys.exit(main(sys.argv))
