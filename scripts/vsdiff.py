#!/usr/bin/env python3
"""Compare whole Visual Studio build trees with Kitware CMake 4.1.0.

Configures each project with both tools in the same build directory, one after
the other, and compares every generated file, the exit code and the standard
error output byte for byte after replacing the path of each tool.  Windows
only.  With --cache, Kitware's results are kept and reused while the project
stays the same.

Usage: scripts/vsdiff.py --candidate BIN --oracle BIN [--generator NAME]
                         [--work DIR] [--cache DIR] [-j N] [projects...]
"""

import argparse
import concurrent.futures
import ctypes
import difflib
import hashlib
import os
import pathlib
import pickle
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
AREAS = ("basic", "targets", "install", "export", "genex", "multi_config", "custom_graph",
         "pch_unity", "link", "visual_studio")
# Error output and temporary results that name a random directory or a time,
# and the compiler checks' own builds (only Kitware's package has cmake-gui).
IGNORED = re.compile(r"/\.git/|CMakeConfigureLog|_CMakeLTOTest|CMakeScratch|CompilerId|\.dir[\\/]|x64[\\/]|\.bin$"
                     r"|CMakeCache.txt|\.ninja_log|\.ninja_deps|cmake\.verify_globs")
# Kitware's order of these rules follows the targets' memory addresses.
UNORDERED = re.compile(r"(?m)(?:^\S+\\all: \S+\\all\n){2,}")
# Kitware writes an item without a name for a project whose configuration
# failed; Visual Studio cannot open it.
KNOWN = {"targets/generate_errors"}


def short_path(path):
    buffer = ctypes.create_unicode_buffer(1024)
    return buffer.value if ctypes.windll.kernel32.GetShortPathNameW(str(path), buffer, 1024) else str(path)


def normalized(data, prefix, build, short):
    text = data.decode("utf-8", "replace")
    # Windows numbers short names in the order the directories were made.
    text = text.replace(short, str(build))
    prefix = str(prefix)
    for path in (prefix, prefix.replace("\\", "/"), prefix.replace("\\", "\\\\")):
        # A Ninja file escapes the colon and spaces.
        for spelling in (path, path.replace(":", "$:").replace(" ", "$ ")):
            text = re.sub(re.escape(spelling), lambda _: "<CMAKE>", text, flags=re.I)
    text = re.sub(r"TryCompile-\w+", "TryCompile-X", text)
    # Rule hashes contain the tool's path.
    text = re.sub(r"(?m)^[0-9a-f]{32}(?= )", "<HASH>", text)
    text = UNORDERED.sub(lambda rules: "".join(sorted(rules[0].splitlines(True))), text)
    # The tools' paths may differ in whether they need quotes.
    return re.sub(r'"(<CMAKE>[^" ]*)"', r"\1", text)


def arguments(source, generator):
    # Only Kitware's package has cmake-gui.
    result = [] if generator.startswith("Visual Studio") else ["-DCMAKE_EDIT_COMMAND=edit"]
    if (source / "args.txt").exists() and (source.parent.name == "visual_studio" or ROOT not in source.parents):
        result += (source / "args.txt").read_text().split()
    return result


def configure(tool, source, build, generator):
    """The generated files, the exit code, the error output and the short path."""
    shutil.rmtree(build, ignore_errors=True)
    done = subprocess.run([tool / "cmake.exe", "-S", source, "-B", build, "-G", generator, *arguments(source, generator)],
                          stdin=subprocess.DEVNULL, capture_output=True)
    files = {}
    for path in build.rglob("*"):
        name = path.relative_to(build).as_posix()
        if path.is_file() and not IGNORED.search(name):
            data = path.read_bytes()
            # Linked programs differ in time stamps and identifiers.
            files[name] = b"<binary>" if b"\0" in data else data
    files["<exit code>"] = str(done.returncode).encode()
    files["<stderr>"] = done.stderr
    return files, short_path(build)


def comparable(result, tool, build):
    files, short = result
    return {name: normalized(data, tool.parent, build, short)
            for name, data in files.items() if not IGNORED.search(name)}


def cache_entry(cache, source, build, generator):
    inputs = (generator, source, build, arguments(source, generator))
    digest = hashlib.sha256(repr(inputs).encode())
    for path in sorted(source.rglob("*")):
        if path.is_file():
            digest.update(str(path.relative_to(source)).encode() + b"\0" + path.read_bytes() + b"\0")
    return cache / f"{digest.hexdigest()}.pickle"


def compare(args, source):
    build = args.work / f"{source.parent.name}-{source.name}"
    saved = args.cache and cache_entry(args.cache, source, build, args.generator)
    if saved and saved.exists():
        oracle = pickle.loads(saved.read_bytes())
    else:
        oracle = configure(args.oracle, source, build, args.generator)
        if saved:
            saved.write_bytes(pickle.dumps(oracle))
    candidate = comparable(configure(args.candidate, source, build, args.generator), args.candidate, build)
    oracle = comparable(oracle, args.oracle, build)
    differences = []
    for name in sorted(oracle.keys() | candidate.keys()):
        if name not in candidate:
            differences.append(f"missing {name}")
        elif name not in oracle:
            differences.append(f"extra {name}")
        elif oracle[name] != candidate[name]:
            differences += list(difflib.unified_diff(
                oracle[name].splitlines(), candidate[name].splitlines(),
                f"kitware/{name}", f"ours/{name}", lineterm="", n=1))[:args.lines]
    return differences


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", type=pathlib.Path, required=True, help="bin directory")
    parser.add_argument("--oracle", type=pathlib.Path, required=True, help="bin directory")
    parser.add_argument("--generator", default="Visual Studio 17 2022")
    parser.add_argument("--work", type=pathlib.Path, default=ROOT / "target/vsdiff")
    parser.add_argument("--cache", type=pathlib.Path)
    parser.add_argument("--lines", type=int, default=40, help="most lines shown per file")
    parser.add_argument("-j", type=int, default=os.cpu_count())
    parser.add_argument("projects", type=pathlib.Path, nargs="*")
    args = parser.parse_args()
    args.candidate, args.oracle = args.candidate.resolve(), args.oracle.resolve()
    args.work = args.work.resolve()
    for directory in filter(None, (args.work, args.cache)):
        directory.mkdir(parents=True, exist_ok=True)
    projects = [path.resolve() for path in args.projects] or sorted(
        path.parent for area in AREAS for path in (ROOT / "tests/projects" / area).glob("*/CMakeLists.txt"))
    same = known = 0
    with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
        for project, differences in zip(projects, pool.map(lambda path: compare(args, path), projects)):
            name = f"{project.parent.name}/{project.name}"
            if not differences:
                same += 1
                print(f"SAME {name}", flush=True)
                continue
            known += name in KNOWN
            print(f"{'KNOWN' if name in KNOWN else 'DIFF'} {name}")
            print("\n".join(f"  {line}" for line in differences), flush=True)
    print(f"{same}/{len(projects)} the same, {known} known differences")
    sys.exit(same + known != len(projects))


if __name__ == "__main__":
    main()
