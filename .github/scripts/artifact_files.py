"""The files of a client-oracle artifact, listed before its upload and checked after its download.

actions/download-artifact can stop in the middle of a large artifact and still succeed (run
51283795954, 2026-12-23: 622 MB, neither the digest nor "completed successfully" in its log), and
the comparisons then fail on files that are missing, or compare less than they should.

    artifact_files.py list <root> <artifact> [<glob> ...]
        writes <root>/files-<artifact>.csv: the size and path of every file under <root>, or of
        those the globs name, then a line with their number.
    artifact_files.py check <root> <artifact> [--numbers <JSON list>]
        exits 1 and names what is missing when a file of the list is not under <root> at its
        size, when the list itself is missing or cut off, or when a run of <root>/exit.csv has no
        session.jsonl. With --numbers, <artifact> has a `*` that stands for each number.
"""

import json
import sys
from pathlib import Path

# How many missing files are named; the runs they belong to all are.
SHOWN = 20


def list_path(root, artifact):
    return root / f"files-{artifact}.csv"


def hidden(relative):
    # upload-artifact leaves hidden files out.
    return any(part.startswith(".") for part in relative.parts)


def write_list(root, artifact, globs):
    target = list_path(root, artifact)
    found = set()
    for path in [p for g in globs for p in root.glob(g)] if globs else [root]:
        found.update(p for p in (path.rglob("*") if path.is_dir() else [path]) if p.is_file())
    files = sorted(
        (p.relative_to(root).as_posix(), p.stat().st_size)
        for p in found
        if p != target and not hidden(p.relative_to(root))
    )
    lines = [f"{size},{name}" for name, size in files]
    root.mkdir(parents=True, exist_ok=True)
    target.write_text("\n".join([*lines, f"end,{len(files)}"]) + "\n", encoding="utf-8")
    print(f"{target.name}: {len(files)} files, {sum(s for _, s in files)} bytes")


def missing_files(root, artifact):
    """The listed files that are not there; None without a whole list."""
    source = list_path(root, artifact)
    if not source.is_file():
        print(f"{artifact}: no {source.name}: the artifact is missing or cut off")
        return None
    *lines, end = source.read_text(encoding="utf-8").splitlines() or [""]
    if end != f"end,{len(lines)}":
        print(f"{artifact}: {source.name} is cut off")
        return None
    missing = []
    for line in lines:
        size, name = line.split(",", 1)
        path = root / name
        if not path.is_file():
            missing.append((name, "missing"))
        elif path.stat().st_size != int(size):
            missing.append((name, f"{path.stat().st_size} of {size} bytes"))
    print(f"{artifact}: {len(lines) - len(missing)} of {len(lines)} files are there")
    return missing


def runs_without_session(root):
    exits = root / "exit.csv"
    if not exits.is_file():
        return []
    runs = [line.split(",")[0].strip() for line in exits.read_text(encoding="utf-8-sig").splitlines()]
    return [run for run in runs if run and not (root / run / "session.jsonl").is_file()]


def check(root, artifacts):
    good = True
    for artifact in artifacts:
        missing = missing_files(root, artifact)
        if missing is None:
            good = False
            continue
        if missing:
            good = False
            folders = sorted({name.split("/")[0] for name, _ in missing})
            print(f"{artifact}: incomplete: {', '.join(folders)}")
            for name, what in missing[:SHOWN]:
                print(f"  {name}: {what}")
            if len(missing) > SHOWN:
                print(f"  and {len(missing) - SHOWN} more")
    runs = runs_without_session(root)
    if runs:
        good = False
        print(f"runs of exit.csv without session.jsonl: {', '.join(runs)}")
    if not good:
        print("::warning::The download is not whole: the lines above name what is missing.")
    return good


def main(arguments):
    # A file name the console's code page lacks must not stop the check.
    sys.stdout.reconfigure(errors="replace")
    if len(arguments) >= 3 and arguments[0] == "list":
        write_list(Path(arguments[1]), arguments[2], arguments[3:])
        return 0
    if len(arguments) in (3, 5) and arguments[0] == "check":
        artifacts = [arguments[2]]
        if len(arguments) == 5:
            if arguments[3] != "--numbers":
                sys.exit(__doc__)
            artifacts = [arguments[2].replace("*", str(n)) for n in json.loads(arguments[4])]
        if not artifacts:
            print(f"{arguments[2]}: no numbers, so no artifact to check")
            return 1
        return 0 if check(Path(arguments[1]), artifacts) else 1
    sys.exit(__doc__)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
