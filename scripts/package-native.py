#!/usr/bin/env python3
"""Package release cmake, ctest and cpack for the macOS or Windows host.

Run `cargo build --release --locked --bins` first. The archive has the same
layout as the one scripts/package-linux.sh makes: bin/ next to
share/cmake-4.1. On Windows, pass --dll-prefix with the vcpkg installed
directory that provides archive.dll and libcurl.dll.
"""

import argparse
import hashlib
import io
import json
import pathlib
import shutil
import subprocess
import sys
import tarfile
import zipfile

PIN = "2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1"
ROOT = pathlib.Path(__file__).resolve().parents[1]


def output(*args, cwd=ROOT):
    return subprocess.run(args, cwd=cwd, check=True, stdout=subprocess.PIPE).stdout


def git_export(kitware, paths, destination):
    destination.mkdir(parents=True, exist_ok=True)
    # Write the files as they are in Git, with no line-ending conversion.
    data = output("git", "-c", "core.autocrlf=false", "archive", PIN, *paths, cwd=kitware)
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        archive.extractall(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("name", help="archive name, for example cmake-rust-macos-arm64")
    parser.add_argument("--kitware", type=pathlib.Path, required=True)
    parser.add_argument("--target", required=True, help="Rust target triple")
    parser.add_argument("--output", type=pathlib.Path, required=True)
    parser.add_argument("--dll-prefix", type=pathlib.Path)
    args = parser.parse_args()

    assert output("git", "rev-parse", "HEAD", cwd=args.kitware).decode().strip() == PIN
    prefix = args.output / args.name
    docs = prefix / "share/doc/cmake-rust"
    (prefix / "bin").mkdir(parents=True)
    docs.mkdir(parents=True)
    windows = sys.platform == "win32"
    for tool in ("cmake", "ctest", "cpack"):
        name = tool + (".exe" if windows else "")
        shutil.copy(ROOT / "target" / args.target / "release" / name, prefix / "bin" / name)
    git_export(args.kitware, ["Modules", "Templates", "Help"], prefix / "share/cmake-4.1")
    git_export(args.kitware, ["LICENSE.rst", "Licenses"], docs)
    for name in ("LICENSE", "NOTICE", "Cargo.lock"):
        shutil.copy(ROOT / name, docs / name)
    (docs / "kitware-commit.txt").write_text(PIN + "\n")

    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1",
                                 "--filter-platform", args.target))
    for package in metadata["packages"]:
        if not package["source"]:
            continue
        folder = docs / "crates" / f"{package['name']}-{package['version']}"
        folder.mkdir(parents=True)
        (folder / "license-expression.txt").write_text(package["license"] + "\n")
        for file in pathlib.Path(package["manifest_path"]).parent.iterdir():
            if file.is_file() and file.name.upper().startswith(("LICENSE", "NOTICE", "COPYING")):
                shutil.copy(file, folder / file.name)

    if windows:
        for name in ("archive.dll", "libcurl.dll"):
            shutil.copy(args.dll_prefix / "bin" / name, prefix / "bin" / name)
        # Both DLLs link their dependencies statically, so carry every license.
        for notice in sorted((args.dll_prefix / "share").glob("*/copyright")):
            folder = docs / "libraries" / notice.parent.name
            folder.mkdir(parents=True)
            shutil.copy(notice, folder / "copyright.txt")

    sums = "".join(f"{hashlib.sha256(file.read_bytes()).hexdigest()}  bin/{file.name}\n"
                   for file in sorted((prefix / "bin").iterdir()))
    (prefix / "SHA256SUMS").write_bytes(sums.encode())

    if windows:
        archive = args.output / f"{args.name}.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as package:
            for file in sorted(prefix.rglob("*")):
                if file.is_file():
                    package.write(file, file.relative_to(args.output))
    else:
        def owner(info):
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            return info

        archive = args.output / f"{args.name}.tar.gz"
        with tarfile.open(archive, "w:gz") as package:
            package.add(prefix, args.name, filter=owner)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_name(archive.name + ".sha256").write_bytes(f"{digest}  {archive.name}\n".encode())
    print(digest, archive.name, archive.stat().st_size)


main()
