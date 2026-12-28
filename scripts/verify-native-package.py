#!/usr/bin/env python3
"""Use an unpacked package as a user would, next to Kitware CMake 4.1.0.

Runs a small project's build, test, install and package targets with only the
packaged tools, checks HTTPS downloads and archive commands, then builds and
tests zlib with both tools and compares the results.
"""

import argparse
import os
import pathlib
import re
import subprocess
import sys

ZLIB = "https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz"
ZLIB_SHA256 = "9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23"
PROJECT = """cmake_minimum_required(VERSION 3.20)
project(tools C)
enable_testing()
add_executable(tools main.c)
add_test(NAME runs COMMAND tools)
add_test(NAME fails COMMAND tools fail)
set_tests_properties(fails PROPERTIES WILL_FAIL ON)
install(TARGETS tools)
set(CPACK_GENERATOR TGZ)
include(CPack)
"""


def run(*args, cwd=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("CMAKE_")}
    done = subprocess.run([str(a) for a in args], cwd=cwd, env=env, text=True, errors="replace",
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if done.returncode:
        sys.exit(f"exit {done.returncode}: {args}\n{done.stdout[-6000:]}")
    return done.stdout


def installed(prefix):
    return sorted(p.relative_to(prefix).as_posix() for p in prefix.rglob("*") if p.is_file())


def tests(text):
    assert "100% tests passed" in text, text
    return sorted(re.findall(r"Test +#\d+: (\S+) \.+ +(Passed)", text))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=pathlib.Path, required=True, help="bin directory")
    parser.add_argument("--oracle", type=pathlib.Path, required=True, help="bin directory")
    parser.add_argument("--work", type=pathlib.Path, required=True)
    parser.add_argument("--generator", action="append", required=True)
    args = parser.parse_args()
    candidate, oracle = args.candidate.resolve(), args.oracle.resolve()
    work = args.work.resolve()
    work.mkdir(parents=True)
    for tool in ("cmake", "ctest", "cpack"):
        assert "4.1.0" in run(candidate / tool, "--version")

    source = work / "tools source"
    source.mkdir()
    (source / "CMakeLists.txt").write_text(PROJECT)
    (source / "main.c").write_text(
        "int main(int argc, char **argv) { (void)argv; return argc - 1; }\n")
    for generator in args.generator:
        build = work / ("tools " + generator)
        multi = generator == "Xcode" or generator.startswith("Visual Studio")
        config = ["--config", "Release"] if multi else []
        run(candidate / "cmake", "-S", source, "-B", build, "-G", generator)
        run(candidate / "cmake", "--build", build, *config)
        target = "RUN_TESTS" if multi else "test"
        run(candidate / "cmake", "--build", build, *config, "--target", target)
        tested = run(candidate / "ctest", "--test-dir", build, *(["-C", "Release"] if multi else []))
        assert len(tests(tested)) >= 1 and "out of 2" in tested, tested
        run(candidate / "cmake", "--install", build, *config, "--prefix", work / ("in " + generator))
        assert len(installed(work / ("in " + generator))) == 1
        run(candidate / "cmake", "--build", build, *config, "--target", "PACKAGE" if generator.startswith("Visual Studio") else "package")
        assert list(build.glob("tools-0.1.1-*.tar.gz")), "no package"
        print(f"PASS {generator}: build, test, install and package targets", flush=True)

    script = work / "fetch.cmake"
    script.write_text(f'file(DOWNLOAD "{ZLIB}" zlib.tar.gz EXPECTED_HASH SHA256={ZLIB_SHA256} TLS_VERIFY ON)\n'
                      "file(ARCHIVE_EXTRACT INPUT zlib.tar.gz DESTINATION zlib)\n"
                      'file(ARCHIVE_CREATE OUTPUT zlib.tar.zst PATHS zlib FORMAT paxr COMPRESSION Zstd)\n'
                      if sys.platform == "win32" else
                      f'file(DOWNLOAD "{ZLIB}" zlib.tar.gz EXPECTED_HASH SHA256={ZLIB_SHA256} TLS_VERIFY ON)\n'
                      "file(ARCHIVE_EXTRACT INPUT zlib.tar.gz DESTINATION zlib)\n")
    run(candidate / "cmake", "-P", script, cwd=work)
    print("PASS HTTPS download with hash check, and archive commands", flush=True)

    results = {}
    for side, tools in (("oracle", oracle), ("candidate", candidate)):
        # Configuring zlib renames a source header, so each side gets a copy.
        run(tools / "cmake", "-E", "copy_directory", work / "zlib/zlib-1.3.1", work / side / "src")
        build = work / side / "build"
        run(tools / "cmake", "-S", work / side / "src", "-B", build, "-G", "Ninja",
            "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
            "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON", f"-DCMAKE_INSTALL_PREFIX={work / side / 'install'}")
        run(tools / "cmake", "--build", build)
        tested = tests(run(tools / "ctest", "--test-dir", build))
        run(tools / "cmake", "--install", build)
        normal = []
        for name in ("compile_commands.json", "zconf.h", "build.ninja"):
            text = (build / name).read_text(errors="replace")
            for path, token in ((work / side, "<SIDE>"), (tools, "<BIN>"), (tools.parent, "<PREFIX>")):
                native = str(path)
                for spelling in (native.replace("\\", "\\\\"), native, native.replace("\\", "/"),
                                 native.replace(":", "$:").replace("\\", "/"), native.replace(":", "$:")):
                    for escaped in (spelling.replace(" ", "$ "), spelling):
                        text = text.replace(escaped, token)
            normal.append(text)
        results[side] = (tested, installed(work / side / "install"), *normal[:2])
    assert results["oracle"][0] and results["oracle"] == results["candidate"], results
    print("PASS zlib: compile commands, header, tests and installed files match Kitware CMake")


main()
