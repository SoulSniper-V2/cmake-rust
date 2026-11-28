#!/usr/bin/env python3
"""Differential comparison of two Makefile-generator build trees.

The trees are normally produced on Windows with the Kitware oracle and the
Rust candidate.  Paths are normalized in both slash spellings so the trees can
be copied off the VM before comparison.
"""

import argparse
import difflib
import os
from pathlib import Path

BINARY_SUFFIXES = {
    ".bin", ".d", ".def", ".dll", ".exe", ".exp", ".idb", ".ilk", ".lib",
    ".manifest", ".obj", ".pdb", ".res", ".rsp", ".so", ".ts",
}
SKIP_NAMES = {
    "CMakeConfigureLog.yaml", "CMakeError.log", "CMakeOutput.log",
    "cmake.check_cache", "progress.marks", "manifest.rc", "intermediate.manifest",
    "embed.manifest",
}
SKIP_DIRS = {"CMakeScratch"}


def variants(path: str) -> list[str]:
    if not path:
        return []
    norm = os.path.normpath(path)
    values = {path, norm, norm.replace("\\", "/"), norm.replace("/", "\\")}
    if norm and norm[1:2] == ":":
        values.update({v.lower() for v in list(values)})
    return sorted(values, key=len, reverse=True)


def normalize(data: bytes, replacements: list[tuple[str, str]]) -> bytes:
    # Generated files are UTF-8/ANSI text. Preserve BOMs naturally by decoding
    # with utf-8-sig and re-emitting one when present.
    bom = data.startswith(b"\xef\xbb\xbf")
    text = data.decode("utf-8-sig", "replace")
    for old, new in replacements:
        for form in variants(old):
            if form:
                text = text.replace(form, new)
    # Configure/build-dependent compiler temporary directory names.
    import re
    text = re.sub(r"CMakeFiles[/\\]CMakeScratch[/\\]TryCompile-[A-Za-z0-9_.-]+", "CMakeFiles/CMakeScratch/TryCompile", text)
    # Normalize line endings for comparison only.
    text = text.replace("\r\n", "\n")
    encoded = text.encode()
    return (b"\xef\xbb\xbf" if bom else b"") + encoded


def files(root: Path):
    for base, dirs, names in os.walk(root):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        for name in names:
            path = Path(base) / name
            if name in SKIP_NAMES or path.suffix.lower() in BINARY_SUFFIXES:
                continue
            yield path.relative_to(root)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("oracle", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--oracle-tree", default="", help="original VM oracle build path")
    parser.add_argument("--candidate-tree", default="", help="original VM candidate build path")
    parser.add_argument("--source-tree", default="", help="original VM source path")
    parser.add_argument("--oracle-cmake", default="", help="oracle cmake executable path")
    parser.add_argument("--candidate-cmake", default="", help="candidate cmake executable path")
    parser.add_argument("--max-files", type=int, default=8)
    parser.add_argument("--max-lines", type=int, default=180)
    args = parser.parse_args()

    replacements = []
    if args.oracle_tree:
        replacements.append((args.oracle_tree, "<BUILD>"))
    if args.candidate_tree:
        replacements.append((args.candidate_tree, "<BUILD>"))
    if args.source_tree:
        replacements.append((args.source_tree, "<SOURCE>"))
    for cmake in (args.oracle_cmake, args.candidate_cmake):
        if cmake:
            replacements.append((cmake, "<CMAKE>"))
            normalized = os.path.normpath(cmake)
            parent = os.path.dirname(normalized)
            if parent:
                replacements.append((parent, "<BIN>"))
    # Replace longer paths first so build-tree executables normalize before
    # the build-tree prefix or executable basename prefixes can interfere.
    replacements.sort(key=lambda item: len(item[0]), reverse=True)

    oracle_files = set(files(args.oracle))
    candidate_files = set(files(args.candidate))
    all_files = sorted(oracle_files | candidate_files, key=str)
    differing = []
    missing = []
    for rel in all_files:
        left = args.oracle / rel
        right = args.candidate / rel
        if rel not in oracle_files or rel not in candidate_files:
            missing.append(rel)
            continue
        a = normalize(left.read_bytes(), replacements)
        b = normalize(right.read_bytes(), replacements)
        if a != b:
            differing.append((rel, a, b))

    if not differing and not missing:
        print(f"PASS {len(all_files)} files identical ({args.oracle} vs {args.candidate})")
        return 0
    print(f"FAIL {len(differing)} differing, {len(missing)} missing/extra of {len(all_files)} files")
    for rel in missing[: args.max_files]:
        side = "oracle-only" if rel in oracle_files else "candidate-only"
        print(f"  {side}: {rel}")
    shown_lines = 0
    for rel, a, b in differing[: args.max_files]:
        print(f"--- {rel}")
        alines = a.decode("utf-8-sig", "replace").splitlines()
        blines = b.decode("utf-8-sig", "replace").splitlines()
        diff = list(difflib.unified_diff(alines, blines, "oracle", "candidate", lineterm=""))
        for line in diff[: max(0, args.max_lines - shown_lines)]:
            print(line)
        shown_lines += len(diff)
        if shown_lines >= args.max_lines:
            break
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
