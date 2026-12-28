#!/usr/bin/env python3
"""Time fresh Ninja configures: Kitware CMake, this cmake, and this cmake with
a filled CMAKE_RUST_CHECK_CACHE. The tools alternate and medians are printed.
"""

import argparse
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

PROJECTS = {
    "curl": ("https://github.com/curl/curl.git", "curl-8_11_1", ["-DCURL_USE_LIBPSL=OFF"]),
    "SDL": ("https://github.com/libsdl-org/SDL.git", "release-2.30.9", []),
    "zlib-ng": ("https://github.com/zlib-ng/zlib-ng.git", "2.2.2", []),
    "opencv": ("https://github.com/opencv/opencv.git", "4.10.0",
               ["-DBUILD_LIST=core,imgproc", "-DWITH_IPP=OFF", "-DWITH_ITT=OFF"]),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oracle", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--sources", type=Path, required=True, help="clones are kept here")
    parser.add_argument("--repetitions", type=int, default=5)
    parser.add_argument("--project", action="append", choices=PROJECTS)
    args = parser.parse_args()
    args.sources.mkdir(parents=True, exist_ok=True)
    print("| project | Kitware CMake 4.1.0 | cmake-rust | cmake-rust, filled cache |\n|---|---:|---:|---:|")
    with tempfile.TemporaryDirectory(prefix="check-cache-bench.") as temporary:
        for name, (url, tag, options) in PROJECTS.items():
            if args.project and name not in args.project:
                continue
            source = args.sources / name
            if not source.is_dir():
                subprocess.run(["git", "clone", "-q", "--depth", "1", "--branch", tag, url, source],
                               check=True, stderr=subprocess.DEVNULL)
            build = Path(temporary) / f"build-{name}"

            def configure(tool, **environment):
                shutil.rmtree(build, ignore_errors=True)
                env = {k: v for k, v in os.environ.items() if k != "CMAKE_RUST_CHECK_CACHE"}
                start = time.monotonic()
                subprocess.run([tool.resolve(), "-S", source, "-B", build, "-G", "Ninja", "-Wno-dev",
                                "-DCMAKE_BUILD_TYPE=Release", *options], check=True,
                               env={**env, **environment}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                return time.monotonic() - start

            cache = {"CMAKE_RUST_CHECK_CACHE": str(Path(temporary) / f"cache-{name}")}
            os.mkdir(cache["CMAKE_RUST_CHECK_CACHE"])
            configure(args.candidate, **cache)
            times = [(configure(args.oracle), configure(args.candidate), configure(args.candidate, **cache))
                     for _ in range(args.repetitions)]
            kitware, plain, cached = (statistics.median(column) for column in zip(*times))
            print(f"| {name} {tag} | {kitware:.2f} s | {plain:.2f} s | {cached:.2f} s ({kitware / cached:.1f}x) |", flush=True)


main()
