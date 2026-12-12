#!/usr/bin/env python3
"""Run JSON argv cases against the pinned CMake and the Rust candidate.

Each side gets a private work directory. A case supplies "argv" or a sequence
of "steps" (each with "argv" and optional "cwd" or "stdin"), plus optional
"files", "dirs", "links", "env", and "inspect" paths. File values are UTF-8
strings or objects with "hex" and/or "mode". The substitutions {cmake} and
{work} work in argv, environment and fixture contents.
"""
import argparse
import concurrent.futures
import contextlib
import difflib
import json
import os
import re
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from difftest import DATA_ROOT, DATA_ROOT_ALIASES, ORACLE, ROOT, TEST_PATH


class Unrepresentable(Exception):
    """A case argument that the platform cannot pass on a command line."""


def run(binary, case, *, oracle, installed_data=False):
    with tempfile.TemporaryDirectory(prefix="clitest.") as temp:
        work = Path(temp).resolve()

        def expand(value):
            if isinstance(value, dict) and "hex" in value:
                # os.fsdecode uses surrogateescape on POSIX, so subprocess
                # encodes the argument back to the exact original bytes.
                try:
                    return os.fsdecode(bytes.fromhex(value["hex"]))
                except UnicodeDecodeError as error:
                    # Windows command lines are UTF-16: a non-UTF-8 byte
                    # argument cannot reach either executable.
                    raise Unrepresentable(str(error)) from None
            return value.replace("{work}", str(work)).replace("{cmake}", str(binary))

        def normalize(data):
            # Each path in both spellings: native and with forward slashes
            # (CMake reports Windows paths with '/').
            # Longest first, so a path inside another is not split by it.
            paths = ((binary, b"<CMAKE>"), (binary.parent.parent, b"<PREFIX>"),
                     (work, b"<WORK>"), *((Path(root), b"<ROOT>") for root in DATA_ROOT_ALIASES))
            for path, token in sorted(paths, key=lambda item: -len(os.fsencode(item[0]))):
                native = os.fsencode(path)
                for spelling in (native, native.replace(b"\\", b"/"), native.replace(b"/", b"\\")):
                    data = data.replace(spelling, token)
                    if installed_data and b" " in spelling:
                        # Ninja build edges escape literal spaces in the prefix.
                        data = data.replace(spelling.replace(b" ", b"$ "), token)
            # cmGeneratedFileStream temporaries end in a random hex suffix.
            return re.sub(rb"\.tmp[0-9a-f]{5}\b", b".tmp<R>", data)

        for name in case.get("dirs", []):
            (work / name).mkdir(parents=True, exist_ok=True)
        for name, fixture in case.get("files", {}).items():
            path = work / name
            path.parent.mkdir(parents=True, exist_ok=True)
            if isinstance(fixture, str):
                fixture = {"text": fixture}
            data = (bytes.fromhex(fixture["hex"]) if "hex" in fixture
                    else expand(fixture.get("text", "")).encode())
            path.write_bytes(data)
            if "mode" in fixture:
                path.chmod(int(fixture["mode"], 8))
        for name, target in case.get("links", {}).items():
            path = work / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.symlink_to(expand(target))
        env = {
            "PATH": TEST_PATH,
            "HOME": str(work),
            "LANG": "C",
            "LC_ALL": "C",
            "TZ": "UTC",
            **({} if installed_data else {"CMAKE_RUST_DATA_ROOT": DATA_ROOT}),
            **{name: expand(value) for name, value in case.get("env", {}).items()},
        }
        result = {}
        for index, step in enumerate(case.get("steps", [case]), start=1):
            args = [expand(arg) for arg in step["argv"]]
            cwd = work / step.get("cwd", ".")
            try:
                with contextlib.ExitStack() as stack:
                    output = subprocess.PIPE
                    if step.get("closed_pipe"):
                        # Close before spawning so even a single byte reliably sees EPIPE.
                        reader, output = os.pipe()
                        os.close(reader)
                        stack.callback(os.close, output)
                    proc = subprocess.run(
                        [str(binary), *args], cwd=cwd, env={**env, "PWD": str(cwd)},
                        stdout=output, stderr=subprocess.PIPE,
                        input=step.get("stdin", "").encode(), timeout=30,
                    )
            except subprocess.TimeoutExpired:
                result[f"step {index}"] = "timeout"
                continue
            except OSError as error:
                # For example an earlier step removed this step's cwd.
                result[f"step {index}"] = f"spawn error: {error.strerror}"
                continue
            # Configure/generate wall time is the one nondeterministic field
            # of a project run; RunCMake's expectations accept any value too.
            stdout = re.sub(
                rb"(?m)^-- (Configuring|Generating) done \([0-9]+\.[0-9]s\)$",
                rb"-- \1 done (<SECONDS>)", normalize(proc.stdout or b""),
            )
            if step.get("elapsed"):
                stdout = re.sub(
                    rb"(?m)^Elapsed time \(seconds\): [0-9.eE+-]+$",
                    b"Elapsed time (seconds): <SECONDS>", stdout,
                )
            if step.get("ninja_capabilities") and oracle:
                # Project the pinned build onto this implementation's supported
                # capabilities entries. Preserve their ordering on each host.
                xcode = (b'{"extraGenerators":[],"name":"Xcode",'
                         b'"platformSupport":false,"toolsetSupport":true},'
                         if sys.platform == "darwin" else b"")
                stdout = re.sub(
                    rb'"generators":\[.*?\],"serverMode"',
                    b'"generators":[' + xcode
                    + b'{"extraGenerators":["Kate"],"name":"Ninja Multi-Config",'
                    b'"platformSupport":false,"toolsetSupport":false},'
                    b'{"extraGenerators":["CodeBlocks","CodeLite",'
                    b'"Eclipse CDT4","Kate","Sublime Text 2"],"name":"Ninja",'
                    b'"platformSupport":false,"toolsetSupport":false}],"serverMode"',
                    stdout, count=1,
                )
            result[f"step {index} exit"] = proc.returncode
            result[f"step {index} stdout"] = stdout
            result[f"step {index} stderr"] = normalize(proc.stderr)
        for name in case.get("inspect", []):
            path = work / name
            if path.is_symlink():
                value = ("symlink", normalize(os.fsencode(path.readlink())))
            elif path.is_dir():
                value = ("directory", sorted(child.name for child in path.iterdir()))
            elif path.is_file():
                value = ("file", stat.S_IMODE(path.stat().st_mode), normalize(path.read_bytes()))
            else:
                value = ("absent",)
            result[f"path {name}"] = value
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path, default=ROOT / "target/release/cmake")
    parser.add_argument("--oracle", type=Path, default=ORACLE)
    parser.add_argument("--installed-data", action="store_true",
                        help="use each executable's sibling share directory without a data override")
    parser.add_argument("-j", type=int, default=6)
    parser.add_argument("-v", action="store_true")
    parser.add_argument("paths", nargs="*", type=Path)
    args = parser.parse_args()
    cases = []
    for path in args.paths or sorted((ROOT / "tests/cli").glob("*.json")):
        cases.extend((f"{path.stem}/{case['name']}", case) for case in json.loads(path.read_text()))

    if os.name == "posix" and not args.paths:
        for argv in (["--version"], ["--help-full"], ["-E", "echo", "hello"]):
            cases.append((f"closed-pipe/{argv[0]}", {"argv": argv, "closed_pipe": True}))

    def compare(item):
        name, case = item
        # The pinned Windows oracle crashes with 0xC0000005 when this helper
        # is invoked without a compiler command, so there is no meaningful
        # behavior for the candidate to reproduce.
        if sys.platform == "win32" and name == "msvc-tools/cl-depends-empty-command":
            return name, "oracle-crash", None
        try:
            return (name,
                    run(args.oracle.resolve(), case, oracle=True, installed_data=args.installed_data),
                    run(args.candidate.resolve(), case, oracle=False, installed_data=args.installed_data))
        except Unrepresentable:
            return name, None, None

    failures = 0
    skipped = 0
    with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
        for name, expected, actual in pool.map(compare, cases):
            if expected is None:
                skipped += 1
                print(f"SKIP {name} (argument not representable on this platform)")
                continue
            if expected == "oracle-crash":
                skipped += 1
                print(f"SKIP {name} (Windows oracle crashes with 0xC0000005)")
                continue
            failed = expected != actual or any(value == "timeout" for value in actual.values())
            failures += failed
            print(f"{'FAIL' if failed else 'PASS'} {name}")
            if failed and args.v:
                for key in sorted(expected.keys() | actual.keys()):
                    before, after = expected.get(key), actual.get(key)
                    if before == after:
                        continue
                    print(f"  {key}")
                    if isinstance(before, bytes) and isinstance(after, bytes):
                        # repr of each line exposes CRLF and final-newline differences.
                        for line in difflib.unified_diff(
                            list(map(repr, before.splitlines(keepends=True))),
                            list(map(repr, after.splitlines(keepends=True))),
                            "oracle", "candidate", lineterm="",
                        ):
                            print(f"    {line}")
                    else:
                        print(f"    oracle={before!r}\n    candidate={after!r}")
    note = f" ({skipped} skipped)" if skipped else ""
    print(f"{len(cases) - skipped - failures}/{len(cases) - skipped} passed{note}")
    return bool(failures)


if __name__ == "__main__":
    raise SystemExit(main())
