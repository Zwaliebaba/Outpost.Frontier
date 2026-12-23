"""Runs a test program and fails when one of its comparisons was skipped.

A comparison with the C++ prints "notice: OUTPOST_... is not set" and passes
when the variable of its folder is missing, so that `cargo test` works on any
machine. In a job whose purpose the comparison is, that would be a check that
checks nothing. Cargo starts the job's test programs through this script
(action.yml), which passes everything on and turns such a notice into a
failure.
"""

import re
import subprocess
import sys

SKIPPED = re.compile(
    rb"OUTPOST_[A-Z0-9_]+ (?:or OUTPOST_[A-Z0-9_]+ )?(?:is not set|are not both set)"
)


def main() -> int:
    program = subprocess.Popen(sys.argv[1:], stdout=subprocess.PIPE)
    skipped = []
    out = sys.stdout.buffer
    for line in program.stdout:
        out.write(line)
        out.flush()
        if SKIPPED.search(line):
            skipped.append(line.strip())
    code = program.wait()
    for line in skipped:
        out.write(b"::error::a comparison was skipped: " + line + b"\n")
    out.flush()
    return code if code != 0 else int(bool(skipped))


if __name__ == "__main__":
    sys.exit(main())
