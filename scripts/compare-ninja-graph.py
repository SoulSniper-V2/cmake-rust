#!/usr/bin/env python3
"""Compare pre-build Ninja targets, compile database and full command sequences."""
import difflib
import hashlib
import json
from pathlib import Path
import subprocess
import sys

from treediff import normalizer


def collect(work, project, side, prefix):
    build = work / project / side / "build"
    normalize = normalizer(build, work / prefix / "bin/cmake")

    def ninja(*args):
        return normalize(subprocess.check_output(["ninja", "-t", *args], cwd=build))

    targets = ninja("targets", "all")
    commands = ninja("commands", "check-clang" if project == "llvm" else "all")
    database = normalize((build / "compile_commands.json").read_bytes())
    return {"targets": targets, "commands": commands, "compile_commands": database}


def main():
    work = Path(sys.argv[1]).resolve()
    failed = False
    for project in ("llvm", "kitware"):
        oracle = collect(work, project, "o", "oracle")
        candidate = collect(work, project, "c", "rust")
        report = {}
        for name, left in oracle.items():
            right = candidate[name]
            def stats(data):
                count = len(json.loads(data)) if name == "compile_commands" else len(data.splitlines())
                return {"count": count, "sha256": hashlib.sha256(data).hexdigest()}
            report[name] = {"oracle": stats(left), "candidate": stats(right), "match": left == right}
            print(project, name, report[name])
            if left != right:
                failed = True
                diff = difflib.unified_diff(left.decode().splitlines(True), right.decode().splitlines(True),
                                            "oracle", "candidate", n=1)
                (work / project / f"{name}.diff").write_text("".join(diff))
        (work / project / "graph.json").write_text(json.dumps(report, indent=2) + "\n")
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
