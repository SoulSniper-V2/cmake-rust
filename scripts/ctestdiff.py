#!/usr/bin/env python3
"""Compare CTest's streams, exit status and output files with Kitware CTest.

Each case configures an input project once. The oracle and candidate run against
copies of the same initial build tree at the same path. Multiple invocations in
a case share their side's Testing/ state.
"""
import argparse
import base64
import concurrent.futures
import difflib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

sys.dont_write_bytecode = True
from difftest import DATA_ROOT, ORACLE, ROOT

FIXTURES = ROOT / "tests/ctest"


def cases():
    for pattern in ("case-1$", "^nested$", "case-[2468]$", "^case-1[012]$", "^missing$", ".*"):
        for label in ("", "common", "parity-0", "parity-1", "nested"):
            for mode, flags in (("list", ["-N"]), ("json", ["--show-only=json-v1"]),
                                ("labels", ["--print-labels"])):
                yield "selection", f"{pattern}/{label}/{mode}", [
                    [*flags, "-R", pattern, *(["-L", label] if label else [])]
                ], {}
    for index in ("2,5,2", ",,3", ",,0,2,9,13", "2,3,1", "99,100,1"):
        for flags in ([], ["-R", "case-1"], ["-R", "^nested$", "-U", "1"]):
            yield "selection", f"{index}/{flags}", [["-N", "-I", index, *flags]], {}
    for name, flags in (
        ("exclude", ["-N", "-E", "^case-1"]),
        ("exclude-combined", ["-V", "-N", "-R", "case-", "-E", "1"]),
        ("labels-and", ["-N", "-L", "common", "-L", "parity-1"]),
        ("labels-exclude-and", ["-N", "-LE", "common", "-LE", "parity-1"]),
        ("include-file", ["-N", "--tests-from-file", "names.txt"]),
        ("exclude-file", ["-N", "--exclude-from-file", "names.txt"]),
        ("parallel-one", ["-j1", "-R", "case-[234]$"]),
        ("progress", ["--progress", "-R", "case-1$"]),
        ("verbose", ["-V", "-R", "case-1$"]),
        ("extra-verbose", ["-VV", "-R", "case-1$"]),
        ("quiet", ["-Q", "-R", "case-1$"]),
        ("output-log", ["-V", "-R", "case-1$", "--output-log", "console.log"]),
        ("random", ["--schedule-random", "--schedule-random-seed", "257", "-R", "case-[2345]$"]),
        ("quiet-output-log", ["-Q", "-R", "case-1$", "--output-log", "console.log"]),
        ("long-tests-regex", ["-N", "--tests-regex", "case-1"]),
        ("long-exclude-regex", ["-N", "--exclude-regex", "case-1"]),
        ("long-label-regex", ["-N", "--label-regex", "common"]),
        ("long-label-exclude", ["-N", "--label-exclude", "common"]),
        ("long-tests-information", ["-N", "--tests-information", "2,3,1"]),
        ("long-union", ["-N", "--union", "1", "-R", "case-[12]"]),
        ("extra-verbose-long", ["--extra-verbose", "-R", "case-1$"]),
        ("max-width", ["--max-width", "24", "-N"]),
        ("interactive-debug-off", ["-N", "--interactive-debug-mode", "OFF"]),
    ):
        yield "selection", name, [flags], {}
    for name, env in (
        ("parallel-env-one", {"CTEST_PARALLEL_LEVEL": "1"}),
        ("parallel-env-invalid", {"CTEST_PARALLEL_LEVEL": "invalid"}),
        ("parallel-env-unlimited", {"CTEST_PARALLEL_LEVEL": "0"}),
    ):
        yield "selection", name, [["-R", "^nested$"]], env
    for name in ("pass", "fail", "will-fail", "required-regex", "missing-regex", "forbidden-regex",
                 "skipped-regex", "skipped-code", "disabled", "environment", "work-dir",
                 "missing-file", "missing-executable", "timeout", "timeout-partial",
                 "timeout-after-match", "timeout-signal", "no-timeout", "with-properties",
                 "depender", "large-output", "large-unicode", "xml-chars", "xml-invalid",
                 "xml-labels"):
        for mode, flags in (("regular", []), ("verbose", ["-V", "--output-on-failure"]),
                            ("junit", ["--output-junit", "junit.xml"]), ("json", ["--show-only=json-v1"])):
            yield "properties", f"{name}/{mode}", [["-R", f"^{name}$", *flags]], {}
    for name, flags in (
        ("eventual-pass", ["-R", "^eventual-pass$", "--repeat", "until-pass:3"]),
        ("eventual-fail", ["-R", "^eventual-fail$", "--repeat", "until-fail:3"]),
        ("retry-timeout", ["-R", "^retry-timeout$", "--repeat", "after-timeout:3"]),
        ("global-timeout", ["-R", "^global-timeout$", "--timeout", "0.05"]),
        ("process-tree-timeout", ["-R", "^tree-", "-V"]),
        ("stop-time", ["-R", "^pass$", "--stop-time", "00:00"]),
        ("stop-time-invalid", ["-R", "^pass$", "--stop-time", "not-a-time"]),
        ("stop-on-failure", ["-R", "^(fail|skipped-code)$", "--stop-on-failure"]),
        ("deps-and-cost", ["-R", "^depend", "--parallel", "2"]),
        ("parallel-missing", ["-R", "^(missing-executable|pass)$", "--parallel", "2"]),
        ("quiet-failure", ["-R", "^fail$", "-Q"]),
        ("output-on-failure-env", ["-R", "^fail$"]),
    ):
        yield "properties", name, [flags], {"CTEST_OUTPUT_ON_FAILURE": "ON"} if name.endswith("-env") else {}
    yield "properties", "stop-time-kathmandu", [["-R", "^pass$", "-V", "--stop-time", "00:00"]], {"TZ": "Asia/Kathmandu"}
    yield "properties", "rerun-failed", [["-R", "^(fail|pass)$"], ["--rerun-failed"]], {}
    yield "selection", "index-reverse-open-range", [["-N", "-I", "3,1,1"]], {}
    yield "selection", "random-dry-log", [["-N", "--schedule-random", "--schedule-random-seed", "257"]], {}
    for name, flags in (
        ("pre-post", []),
        ("verbose-ignore", ["-V"]),
        ("passed-truncation", ["-R", "^passing-output$", "-V"]),
        ("failed-truncation", ["-R", "^failing-output$", "-V", "--output-on-failure"]),
        ("json", ["--show-only=json-v1"]),
    ):
        yield "fuzzcustom", name, [flags], {}
    for name, flags in (
        ("missing-regex", ["-R", "^missing-regex$", "-V"]),
        ("disabled-badwork", ["-R", "^disabled-badwork$", "-V"]),
        ("dependent-missing-work", ["-R", "^dependent-missing-work$", "-V"]),
    ):
        yield "fuzzstart", name, [flags], {}
    for name, flags in (
        ("verbose", ["-V"]),
        ("json", ["--show-only=json-v1"]),
    ):
        yield "fuzzinvalid", name, [flags], {}
    yield "fuzzresource", "missing-generated", [["-V"]], {}
    for name, flags in (
        ("present", ["-R", "^allocated$"]),
        ("all", ["--resource-spec-file", "resources.json", "-V"]),
        ("junit", ["--resource-spec-file", "resources.json", "--output-junit", "junit.xml"]),
        ("json", ["--resource-spec-file", "resources.json", "--show-only=json-v1"]),
        ("nonexistent", ["--resource-spec-file", "does-not-exist.json"]),
    ):
        yield "resources", name, [flags], {}
    for name, flags, env in (
        ("attached", ["-j2"], {}),
        ("long", ["--parallel", "2"], {}),
        ("environment", [], {"CTEST_PARALLEL_LEVEL": "2"}),
    ):
        yield "parallel", name, [flags], env
    for config in ("", "Debug", "Release"):
        for flags in (["-N"], ["--show-only=json-v1"], ["-V"]):
            yield "config", f"{config}/{flags}", [[*flags, *(["-C", config] if config else [])]], {}
    yield "config", "long-build-config", [["-N", "--build-config", "Debug"]], {}
    for name, flags in (
        ("include", ["-R", "^consumer$", "-V"]),
        ("exclude-all", ["-R", "^consumer$", "-FA", "store", "-V"]),
        ("exclude-setup", ["-R", "^consumer$", "-FS", "store", "-V"]),
        ("exclude-cleanup", ["-R", "^consumer$", "-FC", "store", "-V"]),
        ("cleanup-only", ["-R", "^cleanup$", "-V"]),
        ("failed-setup", ["-R", "^broken-consumer$", "-V"]),
        ("failed-setup-json", ["-R", "^broken-consumer$", "--show-only=json-v1"]),
    ):
        yield "fixtures", name, [flags], {}
    yield "fixtures", "rerun-failed", [["-R", "^broken-"], ["--rerun-failed"]], {}
    for name, flags in (
        ("success", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--test-command", "bt"]),
        ("args-noclean", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-noclean", "--test-command", "bt", "one", "two words"]),
        ("missing-generator", ["--build-and-test", "bt-src", "bt-build", "--test-command", "bt"]),
        ("missing-executable", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--test-command", "missing"]),
        ("no-test-command", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja"]),
        ("no-cmake-empty", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-nocmake", "--test-command", "bt"]),
        ("test-failure", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-options", "-DTEST_RESULT=7", "--test-command", "bt"]),
        ("build-failure", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-options", "-DBREAK_BUILD=ON", "--test-command", "bt"]),
        ("target", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-target", "bt", "--test-command", "bt"]),
        ("two-config", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-two-config", "--test-command", "bt"]),
        ("makeprogram", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-makeprogram", "/usr/bin/ninja", "--test-command", "bt"]),
        ("exe-dir", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-exe-dir", "bin", "--build-options", "-DCMAKE_RUNTIME_OUTPUT_DIRECTORY=bin", "--test-command", "bt"]),
        ("run-dir", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-run-dir", "..", "--test-command", "bt"]),
        ("config-sample", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--build-config-sample", "bt", "--test-command", "bt"]),
        ("timeout", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja", "--test-timeout", "3", "--test-command", "sleep", "5"]),
        ("unix-makefiles", ["--build-and-test", "bt-src", "bt-build", "--build-generator", "Unix Makefiles", "--test-command", "bt"]),
        ("multi-config", ["-C", "Debug", "--build-and-test", "bt-src", "bt-build", "--build-generator", "Ninja Multi-Config", "--test-command", "bt"]),
        ("binary-is-file", ["--build-and-test", "bt-src", "bt-file", "--build-generator", "Ninja", "--test-command", "bt"]),
    ):
        yield "buildtest", name, [flags], {}
    for name, flags in (
        ("pass-v", ["-S", "pass.cmake", "-V"]),
        ("pass-vv", ["-S", "pass.cmake", "-VV"]),
        ("fail-v", ["-S", "fail.cmake", "-V"]),
        ("empty-v", ["-S", "empty.cmake", "-V"]),
        ("output-log", ["-S", "pass.cmake", "-V", "--output-log", "console.log"]),
        ("configure-build", ["-S", "scriptbuild.cmake", "-V"]),
        ("empty-attrs", ["-S", "emptyattrs.cmake", "-V"]),
        ("empty-binary", ["-S", "emptybin.cmake"]),
        ("empty-binary-error", ["-S", "emptybinfail.cmake"]),
        ("command-test-v", ["-D", "ExperimentalTest", "-V"]),
        ("command-test", ["-D", "ExperimentalTest"]),
        ("action-test-v", ["-T", "test", "-V"]),
        ("command-start-error", ["-D", "ExperimentalStart", "-V"]),
        ("invalid-type", ["-D", "Bad"]),
        ("invalid-action", ["-T", "bad"]),
        ("invalid-model", ["-M", "bad"]),
        ("continuous-update", ["-D", "ContinuousUpdate", "-V"]),
        ("no-compress", ["-D", "ExperimentalTest", "--no-compress-output"]),
        ("commands", ["-S", "commands.cmake", "-V"]),
        ("update-unknown", ["-S", "updateunknown.cmake", "-V"]),
        ("update-none", ["-S", "updatenone.cmake", "-V"]),
        ("submit-fail", ["-S", "submitfail.cmake", "-V"]),
        ("upload-file", ["-S", "uploadfile.cmake", "-V"]),
        ("nested-script", ["-S", "nested.cmake"]),
        ("read-custom", ["-S", "custom.cmake"]),
        ("error-continue", ["-S", "errorcontinue.cmake"]),
        ("build-gcc", ["-S", "buildgcc.cmake", "-V"]),
        ("build-exceptions", ["-S", "buildexceptions.cmake", "-V"]),
        ("build-custom", ["-S", "buildcustom.cmake", "-V"]),
        ("build-max", ["-S", "buildmax.cmake", "-V"]),
        ("build-failquiet", ["-S", "buildfail.cmake", "-V"]),
        ("build-failedstart", ["-S", "buildfailedstart.cmake", "-V"]),
        ("build-launch", ["-S", "buildlaunch.cmake", "-V"]),
        ("build-spawn", ["-S", "buildspawn.cmake", "-V"]),
        ("build-subst", ["-S", "buildsubst.cmake", "-V"]),
        ("build-submit-index", ["-S", "buildsubmit.cmake", "-V"]),
        ("configure-spawn-submit", ["-S", "configurespawn.cmake", "-V"]),
        ("build-launch-fallback", ["-S", "buildlaunchfallback.cmake", "-V"]),
        ("build-launch-spawn", ["-S", "buildlaunchspawn.cmake", "-V"]),
    ):
        yield "dashboard", name, [flags], {}
    for name, scripts in (
        ("append-nomodel", ["startgroup.cmake", "appendnomodel.cmake"]),
        ("append-model", ["startgroup.cmake", "appendmodel.cmake"]),
        ("append-group", ["startgroup.cmake", "appendgroup.cmake"]),
        ("append-missing", ["appendnomodel.cmake"]),
    ):
        yield "dashboard", name, [["-S", script, "-V"] for script in scripts], {}
    for name, flags in (
        ("list", ["-N"]),
        ("json", ["--show-only=json-v1"]),
        ("junit", ["--output-junit", "junit.xml"]),
        ("xml", ["-T", "test"]),
    ):
        yield "quotefile", name, [flags], {}
    for name, flags in (
        ("site-attrs", ["-T", "test"]),
        ("site-attrs-group", ["-T", "test", "--group", "Custom Group"]),
        ("site-attrs-v", ["-T", "test", "-V"]),
        ("site-attrs-nocompress", ["-T", "test", "--no-compress-output"]),
        ("site-attrs-submit", ["-D", "ExperimentalTest"]),
        ("long-model-action", ["--test-model", "Experimental", "--test-action", "test"]),
        ("long-dashboard-command", ["--dashboard", "ExperimentalTest"]),
    ):
        yield "dashsite", name, [flags], {}
    for name, flags in (
        ("smoke", ["--preset", "smoke"]),
        ("smoke-attached", ["--preset=smoke"]),
        ("json", ["--preset", "json"]),
        ("exclude-fail", ["--preset", "exclude-fail"]),
        ("quiet-failure", ["--preset", "quiet-failure"]),
        ("list", ["--list-presets"]),
        ("missing", ["--preset", "missing"]),
    ):
        yield "preset", name, [flags], {}
    for mode in ("", "error", "ignore"):
        for option in ([], ["-N"], ["--show-only=json-v1"], ["-Q"], ["-V"], ["--print-labels"]):
            yield "empty", f"{mode}/{option}", [[*option, *([f"--no-tests={mode}"] if mode else [])]], {}
    for arg in ("-U", "--foo", "--test-dir=absent", "--no-tests=incorrect", "--show-only=incorrect",
                "--repeat=invalid", "--parallel=invalid"):
        yield "empty", f"invalid/{arg}", [[arg]], {}


def _inflate_compressed_values(data):
    """Expand <Value encoding="base64" compression="gzip"> blobs in Test.xml.

    The blob wraps the raw test output, which contains inherently variable
    content (framework seeds, durations). Splice the decompressed text in
    place so the normal rules below normalize it like any other output.
    """
    def repl(match):
        try:
            text = zlib.decompress(base64.b64decode(match.group(2)))
        except Exception:
            return match.group(0)
        return match.group(1) + text + match.group(3)

    return re.sub(
        rb'(<Value encoding="base64" compression="gzip">)([^<]+)(</Value>)',
        repl, data)


# The cmake/ctest beside the candidate ctest (CMAKE_EXECUTABLE_NAME and
# CTEST_EXECUTABLE_NAME in its scripts).
CANDIDATE_CMAKE = ROOT / "target/release/cmake"
CANDIDATE_CTEST = ROOT / "target/release/ctest"
ORACLE_CMAKE = ORACLE
ORACLE_CTEST = ORACLE.with_name("ctest")


def normalize(data, work, path, inflate_compressed=True):
    if inflate_compressed:
        data = _inflate_compressed_values(data)
    data = data.replace(os.fsencode(work), b"<WORK>").replace(os.fsencode(FIXTURES), b"<FIXTURES>")
    data = data.replace(os.fsencode(ORACLE_CMAKE), b"<CMAKE>")
    data = data.replace(os.fsencode(ORACLE_CMAKE.resolve()), b"<CMAKE>")
    data = data.replace(os.fsencode(CANDIDATE_CMAKE), b"<CMAKE>")
    data = data.replace(os.fsencode(ORACLE_CTEST), b"<CTEST>")
    data = data.replace(os.fsencode(ORACLE_CTEST.resolve()), b"<CTEST>")
    data = data.replace(os.fsencode(CANDIDATE_CTEST), b"<CTEST>")
    # Wall-clock durations print with %6.2f-style padding whose width
    # depends on the magnitude, so consume the padding as well.
    data = re.sub(rb" +\d+\.\d+(?= sec\b)", b" <SECONDS>", data)
    data = re.sub(rb"(?<=Test timeout computed to be: )\d+", b"<MS>", data)
    data = re.sub(rb"(?m)(?<=: )\w{3} \d{2} \d{2}:\d{2} UTC$", b"<DATETIME>", data)
    data = re.sub(rb"(?m)(?<=time elapsed: )\d\d:\d\d:\d\d$", b"<DURATION>", data)
    data = re.sub(rb"(?<=\()\d+\.\d+(?=s\))", b"<SECONDS>", data)
    data = re.sub(rb"\d{8}-\d{4}", b"<STAMP>", data)
    # Build-tool progress counters ([1/9], [23/41]) are renumbered by
    # completion order, which is inherently variable.
    data = re.sub(rb"(?m)^\[\d+/\d+\]", b"[<STEP>]", data)
    data = re.sub(rb"(?<=Performing coverage: )\d+", b"<CLOCK>", data)
    data = re.sub(rb"(?<=after )\d+(?= ms: Could not connect)", b"<MS>", data)
    data = re.sub(
        rb"\(\d+(?:\.\d+)? ?(?:ms|s|us|\xc2\xb5s|ns|min)\b[^)]*\)",
        b"(<DUR>)", data)
    if path.name == "CTestCostData.txt":
        values, found, rest = data.partition(b"---\n")
        # A zero cost with zero runs is part of the scheduling state.
        values = re.sub(rb"(?m)( [1-9]\d* )[-0-9.e+]+$", rb"\1<SECONDS>", values)
        data = values + found + rest
    if path.suffix == ".xml":
        data = re.sub(rb'(?<=timestamp=")[^"]*', b"<DATETIME>", data)
        data = re.sub(rb'(?<=time=")[^"]*', b"<SECONDS>", data)
    # Wall-clock epochs and dates in every dashboard part.
    if re.fullmatch(
            r"(?:Test|Configure|Build|Done|Upload|Update|Coverage|MemCheck|Notes)(?:_\d+)?\.xml",
            path.name):
        data = re.sub(rb"(?<=Time>)\d+(?=</)", b"<EPOCH>", data)
        data = re.sub(rb"(?<=time>)\d+(?=</)", b"<EPOCH>", data)
        data = re.sub(rb"(?<=ElapsedMinutes>)\d+", b"<MIN>", data)
        data = re.sub(rb"(?<=DateTime>)[^<]+", b"<DATETIME>", data)
        data = re.sub(rb'(?<=ProcessorClockFrequency=")[^"]*', b"<CLOCK>", data)
        data = re.sub(
            rb'(name="Execution Time">\n\s*<Value>)[^<]+', rb"\1<SECONDS>", data)
    return data


def run_case(case, binaries, configure):
    fixture, _, steps, extra = case
    with tempfile.TemporaryDirectory(prefix="ct-diff.") as directory:
        root = Path(directory)
        build = root / "build"
        env = {
            "PATH": "/usr/bin:/bin", "HOME": directory, "LANG": "C", "LC_ALL": "C", "TZ": "UTC",
            "CMAKE_RUST_DATA_ROOT": DATA_ROOT, **extra,
        }
        command = [str(configure), "-S", str(FIXTURES / fixture), "-B", str(build),
                   "-G", "Ninja Multi-Config" if fixture == "config" else "Ninja"]
        subprocess.run(command, check=True, capture_output=True, env=env, timeout=30)
        if fixture == "quotefile":
            # CMake's generator emits legacy unquoted add_test commands, so
            # names containing spaces or quotes need a hand-written file to
            # exercise the CTestTestfile parser itself.
            cmake = str(configure).replace("\\", "\\\\").replace('"', '\\"')
            (build / "CTestTestfile.cmake").write_text(
                f'add_test("odd name" "{cmake}" "-E" "echo" "odd")\n'
                f'add_test("quo\\"te" "{cmake}" "-E" "echo" "quo")\n')
        snapshot = root / "snapshot"
        shutil.copytree(build, snapshot)
        results = []
        for side in binaries:
            result = {}
            for number, flags in enumerate(steps):
                where = root if fixture == "config" else build
                argv = ["--test-dir", "build", *flags] if where == root else flags
                proc = subprocess.run([str(side), *argv], cwd=where, env=env, capture_output=True, timeout=15)
                result[(number, "exit")] = proc.returncode
                for key in ("stdout", "stderr"):
                    result[(number, key)] = normalize(
                        getattr(proc, key), root, Path(key), inflate_compressed=False)
                for path in sorted(build.rglob("*")):
                    if path.is_file() and not (snapshot / path.relative_to(build)).exists():
                        relative = path.relative_to(build)
                        if fixture == "buildtest" and relative.parts[0] == "bt-build":
                            continue
                        if (fixture == "dashboard" and relative.parts[0] in ("scriptbin", "buildlaunch-bin", "buildlaunchfallback-bin", "buildlaunchspawn-bin")
                                and (len(relative.parts) < 2 or relative.parts[1] != "Testing")):
                            continue
                        key = str(relative)
                        # Launcher fragment hashes include the side's own cmake
                        # executable in the top-level build command.
                        key = re.sub(r"(?:error|warning)-[0-9a-f]{32}\.xml$",
                                     lambda match: match.group(0)[:match.group(0).index('-') + 1] + "<HASH>.xml",
                                     key)
                        result[(number, key)] = normalize(
                            path.read_bytes(), root, path, inflate_compressed=False)
            results.append(result)
            shutil.rmtree(build)
            shutil.copytree(snapshot, build)
        return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path, default=ROOT / "target/release/ctest")
    parser.add_argument("--oracle", type=Path, default=ORACLE.with_name("ctest"))
    parser.add_argument("--oracle-cmake", type=Path, default=ORACLE)
    parser.add_argument("-j", type=int, default=4)
    parser.add_argument("-v", action="store_true")
    parser.add_argument("pattern", nargs="*", help="run cases containing these strings")
    args = parser.parse_args()
    global CANDIDATE_CMAKE, CANDIDATE_CTEST, ORACLE_CMAKE, ORACLE_CTEST
    CANDIDATE_CMAKE = args.candidate.with_name("cmake")
    CANDIDATE_CTEST = args.candidate
    ORACLE_CMAKE = args.oracle_cmake
    ORACLE_CTEST = args.oracle
    selected = [case for case in cases() if not args.pattern or any(
        pattern in f"{case[0]}/{case[1]}" for pattern in args.pattern)]
    failures = 0
    binaries = [args.oracle.resolve(strict=True), args.candidate.resolve(strict=True)]
    configure = args.oracle_cmake.resolve(strict=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.j) as pool:
        for case, (reference, candidate) in zip(
                selected, pool.map(lambda case: run_case(case, binaries, configure), selected)):
            if reference == candidate:
                continue
            failures += 1
            print(f"FAIL {case[0]}/{case[1]}")
            if args.v:
                for key in sorted(reference.keys() | candidate.keys()):
                    a, b = reference.get(key), candidate.get(key)
                    if a == b:
                        continue
                    print(f"  {key}")
                    if isinstance(a, bytes) and isinstance(b, bytes):
                        print("".join(difflib.unified_diff(a.decode(errors="replace").splitlines(True),
                                                          b.decode(errors="replace").splitlines(True),
                                                          "Kitware CTest", "Rust CTest")), end="")
                    else:
                        print(f"    Kitware {a!r}\n    Rust    {b!r}")
    print(f"{len(selected) - failures}/{len(selected)} matched")
    return failures != 0


if __name__ == "__main__":
    sys.exit(main())
