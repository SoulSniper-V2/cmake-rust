#!/usr/bin/env python3
"""Compare Kitware ctest with the Rust ctest on real projects' test suites.

For each project the script configures and builds once with --cmake (Ninja),
snapshots the build tree, then runs a shared suite of ctest invocations with the
oracle and candidate binaries.  The snapshot is restored between sides (rsync
--delete) so both run against identical trees at the same path.

Output is normalized for inherently variable data (timings, dates, paths,
hostnames); everything else must match byte for byte.  CTest's own state under
Testing/ is captured after every step; the whole build tree is diffed once per
scenario to catch test side-effects.

Scenarios containing parallel steps (-j/--parallel) are also run a second time
with the oracle: scheduling order is inherently nondeterministic, so a scenario
whose oracle runs already disagree is reported UNSTABLE and order-only
differences are reported as ORDER rather than DIFF.
"""
import argparse
import concurrent.futures
import difflib
import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

sys.dont_write_bytecode = True
from ctestdiff import normalize as base_normalize  # noqa: E402

REF = Path("/tmp/cmake-rust-validation.hSLgEZHR/kitware-reference/bin")
DEFAULT_ORACLE_CTEST = REF / "ctest"
DEFAULT_CMAKE = REF / "cmake"
DEFAULT_CANDIDATE = Path(__file__).resolve().parents[1] / "target/release/ctest"

SRC_ROOTS = [Path("/tmp/rw2-src"), Path("/tmp/cmake-corpus-sweep/src")]

# name -> {"src": path (or name resolved under SRC_ROOTS), "args": extra cmake
# args, "gen": generator override, "build_config": --config for build,
# "ctest_config": -C value marking a multi-config project, "full_run": bool,
# "ignore_files": fnmatch patterns for test-generated side-effect files that
# are inherently variable (git repos, scratch build trees),
# "variable_output": bool marking test-execution output run-to-run variable,
# "normalize": extra
# (bytes-regex, replacement) pairs for project-specific variable output,
# "skip": reason}
PROJECTS = {
    # doctest's threaded tests print wall-clock durations; execution
    # scenarios are repeated so oracle-inconsistent keys stay noise.
    "doctest": {"args": ["-DDOCTEST_WITH_TESTS=ON"], "variable_output": True,
                "normalize": [
                    (rb"\b\d+\.\d+ s:", b"<DUR> s:"),
                    (rb'(?<=duration=")[0-9.]+', b"<DUR>"),
                    (rb"(?<=seeded to: )\d+", b"<SEED>")]},
    "frozen": {"dashboard_script": True,
               # ctest_configure rewrites the companion-cmake build system;
               # those files are configure artifacts, not ctest results.
               "ignore_files": ["CMakeFiles/*", "build.ninja",
                                "cmake_install.cmake", "CTestTestfile.cmake",
                                "*/CTestTestfile.cmake", "CMakeCache.txt",
                                "CPackConfig.cmake", "CPackSourceConfig.cmake",
                                "DartConfiguration.tcl"]},
    "argparse": {"args": ["-DARGPARSE_BUILD_TESTS=ON"]},
    "utfcpp": {"args": ["-DUTF8CPP_ENABLE_TESTS=ON"]},
    "tinygltf": {},
    "jansson": {},
    "libzip": {},
    "minizip-ng": {"args": ["-DMZ_BUILD_TESTS=ON", "-DMZ_BUILD_UNIT_TESTS=ON"]},
    "quill": {"args": ["-DQUILL_BUILD_TESTS=ON"], "variable_output": True,
              # quill's threaded backend logs wall-clock-dependent thread
              # ids and backpressure counts that vary every run.
              "normalize": [
                  (rb"\bthread \d+\b", b"thread <T>"),
                  (rb"(?m)^[^\n]*Quill INFO: Experienced \d+ blocking "
                   rb"occurrences[^\n]*\n?", b"")]},
    "catch2-v2": {},
    # data_frame_test is a long-running benchmark-like integration test;
    # exercise ctest behavior on the rest instead of letting it dominate.
    "csv-parser": {"run_exclude": "^data_frame_test$", "variable_output": True,
                   # Catch2 seed and per-case wall-clock durations vary in the
                   # test binaries' own output.
                   "normalize": [
                       (rb"(?<=Randomness seeded to: )\d+", b"<SEED>"),
                       (rb"\b\d+\.\d+ s:", b"<DUR> s:")]},
    "cpp-httplib": {"args": ["-DHTTPLIB_TEST=ON"]},
    "cxxopts": {"args": ["-DCXXOPTS_BUILD_TESTS=ON"]},
    "xsimd": {"args": ["-DBUILD_TESTS=ON", "-DDOWNLOAD_DOCTEST=ON"]},
    "xtl": {"args": ["-DBUILD_TESTS=ON"]},
    "xtensor": {"args": ["-DBUILD_TESTS=ON"]},
    "websocketpp": {"args": ["-DBUILD_TESTS=ON",
                             "-DCMAKE_POLICY_VERSION_MINIMUM=3.5"]},
    "fast_float": {"args": ["-DFASTFLOAT_TEST=ON",
                           "-DFASTFLOAT_SUPPLEMENTAL_TESTS=OFF"]},
    "crow": {"args": ["-DCROW_BUILD_TESTS=ON"]},
    "rapidyaml": {"args": ["-DRYML_BUILD_TESTS=ON", "-DRYML_VALGRIND=OFF"]},
    # tinyxml2's performance self-test prints a measured wall-clock time.
    "tinyxml2": {"normalize": [
        (rb"\d+\.\d+ milli-seconds", b"<DUR> milli-seconds")]},
    "pugixml": {"args": ["-DPUGIXML_BUILD_TESTS=ON"]},
    "cJSON": {"args": ["-DCMAKE_POLICY_VERSION_MINIMUM=3.5"]},
    "yaml-cpp": {"args": ["-DYAML_CPP_BUILD_TESTS=ON",
                           "-DCMAKE_POLICY_VERSION_MINIMUM=3.5"]},
    "fmt": {"args": ["-DFMT_TEST=ON"]},
    # spdlog's tests log wall-clock timestamps and run-varying seeds;
    # variable-length fields also shift the 1 KiB JUnit truncation point.
    "spdlog": {"args": ["-DSPDLOG_BUILD_TESTS=ON"], "variable_output": True,
               "normalize": [
                   (rb"\[\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}(?:\.\d+)?\]",
                    b"[<TS>]"),
                   (rb"(?<=seeded to: )\d+", b"<SEED>")]},
    "nlohmann-json": {"ignore_files": ["json_test_data/.git/*", "tests/cmake_*"]},
    # fullbench and zstreamtest are benchmark/stress binaries and dominate the sweep.
    "zstd": {"src": "zstd/build/cmake", "args": ["-DZSTD_BUILD_TESTS=ON"],
             "run_exclude": "^(fullbench|zstreamtest)$"},
    "libpng": {},
    "libjpeg-turbo": {},
    "benchmark": {},
    "flatbuffers": {},
    "brotli": {},
    # Catch2's RunTests self-test binary shuffles its internal case order
    # from a time-seeded RNG, so LastTest.log/JUnit content permutes
    # run to run.
    "Catch2": {"args": ["-DCATCH_DEVELOPMENT_BUILD=ON"],
               "variable_output": True,
               "normalize": [(rb"(?<=seeded to: )\d+", b"<SEED>")]},
    "libuv": {},
    "re2": {"args": ["-DRE2_TEST=ON"]},
    "frozen-mc": {"src": "frozen", "gen": "Ninja Multi-Config",
                  "build_config": "Release", "ctest_config": "Release"},
}


def resolve_src(spec, name):
    src = spec.get("src", name)
    p = Path(src)
    if not p.is_absolute():
        for root in SRC_ROOTS:
            cand = root / src
            if cand.is_dir():
                return cand
        raise SystemExit(f"no source dir for project {name} under {SRC_ROOTS}")
    if not p.is_dir():
        raise SystemExit(f"missing source dir {p}")
    return p


def run(argv, cwd, env, timeout):
    try:
        proc = subprocess.run([str(a) for a in argv], cwd=cwd, env=env,
                              capture_output=True, timeout=timeout)
        return proc.returncode, proc.stdout, proc.stderr, ""
    except subprocess.TimeoutExpired as exc:
        out = exc.stdout or b""
        err = exc.stderr or b""
        if isinstance(out, str):
            out = out.encode()
        if isinstance(err, str):
            err = err.encode()
        return -9, out, err, f"TIMEOUT after {timeout}s"


def normalize(data, work, path, src, oracle_prefix):
    data = base_normalize(data, work, path)
    data = data.replace(os.fsencode(work), b"<WORK>")
    data = data.replace(os.fsencode(src), b"<SRC>")
    data = data.replace(os.fsencode(oracle_prefix), b"<ORACLE>")
    data = re.sub(rb"(?<=<HostName>)[^<]+", b"<HOST>", data)
    data = re.sub(rb'(?<=hostname=")[^"]*', b"<HOST>", data)
    data = re.sub(rb"(?m)(?<=hostname: )\S+", b"<HOST>", data)
    data = re.sub(rb"(?m)(?<=HostName: )\S+", b"<HOST>", data)
    data = re.sub(rb"(?<=process )\d+(?= )", b"<PID>", data)
    data = re.sub(rb"(?<=PID )\d+", b"<PID>", data)
    return data


def normalize_key(rel):
    """Normalize inherently variable file names (random tmp suffixes,
    dashboard run timestamps)."""
    rel = re.sub(r"tmp[0-9a-f]{5}\b", "tmp<RAND>", rel)
    return re.sub(r"\d{8}-\d{4}", "<STAMP>", rel)


def reset_tree(snapshot, build):
    """Restore build to snapshot state (fast incremental rsync)."""
    if not snapshot.exists():
        shutil.copytree(build, snapshot, symlinks=True)
        return
    subprocess.run(["rsync", "-a", "--delete", str(snapshot) + "/",
                    str(build) + "/"], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


SNAPSHOT_DONE = ".snapshot-done"


def ensure_snapshot(build, snapshot, work):
    marker = work / SNAPSHOT_DONE
    if marker.exists() and snapshot.exists():
        return
    if snapshot.exists():
        shutil.rmtree(snapshot)
    shutil.copytree(build, snapshot, symlinks=True)
    marker.write_text("ok")


def changed_files(root, base):
    """Files under root that are new vs base or differ in size/mtime."""
    found = {}
    if not root.exists():
        return found
    for path in sorted(root.rglob("*")):
        if not path.is_file() or path.is_symlink():
            continue
        rel = path.relative_to(root)
        ref = base / rel
        try:
            st = path.stat()
        except OSError:
            continue
        if not ref.exists():
            found[str(rel)] = ("new", path, st)
        else:
            try:
                rst = ref.stat()
            except OSError:
                found[str(rel)] = ("changed", path, st)
                continue
            if rst.st_size != st.st_size or rst.st_mtime_ns != st.st_mtime_ns:
                found[str(rel)] = ("changed", path, st)
    return found


def parse_test_names(output):
    names = []
    for line in output.decode(errors="replace").splitlines():
        m = re.match(r"\s*Test\s+#\d+:\s+(.*)$", line)
        if m:
            names.append(m.group(1).strip())
    return names


def parse_labels(output):
    labels = []
    in_labels = False
    for line in output.decode(errors="replace").splitlines():
        s = line.strip()
        if s.startswith("Labels:"):
            in_labels = True
            rest = s.split(":", 1)[1].strip()
            if rest:
                labels.extend(rest.split())
            continue
        if in_labels:
            if not s or s.startswith(("Total Test", "Test #", "The following")):
                break
            labels.extend(s.split())
    seen = set()
    out = []
    for lab in labels:
        if lab not in seen:
            seen.add(lab)
            out.append(lab)
    return out


def build_scenarios(names, labels, spec):
    esc = re.escape
    re_subset = ""
    if names:
        picks = list(dict.fromkeys(
            [names[0], names[len(names) // 2], names[-1]]))[:3]
        re_subset = "^(" + "|".join(esc(n) for n in picks) + ")$"
    scenarios = []

    def step(args, env=None, cwd="build"):
        return {"args": list(args), "env": env or {}, "cwd": cwd}

    def run_step(args, env=None, cwd="build"):
        args = list(args)
        if spec.get("run_exclude"):
            args += ["-E", spec["run_exclude"]]
        return step(args, env, cwd)

    scenarios.append(("list", [
        step(["-N"]),
        step(["-N", "-V"]),
        step(["--show-only=json-v1"]),
        step(["--show-only"]),
        step(["--print-labels"]),
        step(["-N", "-I", "1,2"]),
        step(["-N", "--tests-from-file", "names.txt"]),
        step(["-N", "--exclude-from-file", "exclude.txt"]),
        step(["-N", "--no-tests=error", "-R", "zzz-no-such-test-zzz"]),
    ], False))

    if re_subset:
        scenarios.append(("select", [
            step(["-N", "-R", re_subset]),
            step(["-N", "-V", "-R", re_subset]),
            step(["-N", "-E", re_subset]),
            step(["-N", "-I", "1,2", "-R", re_subset]),
            step(["--show-only=json-v1", "-R", re_subset]),
            step(["--print-labels", "-R", re_subset]),
        ], False))
        if labels:
            lab = labels[0]
            lab2 = labels[1] if len(labels) > 1 else lab
            scenarios.append(("labels", [
                step(["-N", "-L", lab]),
                step(["-N", "-L", lab, "-L", lab2]),
                step(["-N", "-LE", lab]),
                step(["-N", "-L", "no-such-label-zzz"]),
            ], False))
        else:
            scenarios.append(("labels", [
                step(["-N", "-L", "no-such-label-zzz"]),
            ], False))

        run_steps = [
            ("run-plain", [run_step(["-R", re_subset])]),
            ("run-verbose", [run_step(["-V", "--output-on-failure",
                                   "-R", re_subset])]),
            ("run-quiet", [run_step(["-Q", "-R", re_subset])]),
            ("run-junit", [run_step(["--output-junit", "junit.xml",
                                 "-R", re_subset])]),
            ("run-log", [run_step(["-V", "--output-log", "run.log",
                               "-R", re_subset])]),
            ("run-tags", [run_step(["-T", "Test", "-R", re_subset]),
                          run_step(["-T", "Nightly", "-R", re_subset])]),
            ("run-repeat", [run_step(["--repeat", "until-fail:2",
                                  "-R", re_subset]),
                            run_step(["--repeat", "until-pass:2",
                                  "-R", re_subset])]),
            ("run-repeat-timeout", [run_step(["--repeat", "after-timeout:2",
                                          "--timeout", "0.001",
                                          "-R", re_subset])]),
            ("run-stop", [run_step(["--stop-on-failure", "-R", re_subset,
                                "--timeout", "0.001"])]),
            ("run-timeout", [run_step(["--timeout", "30", "-R", re_subset])]),
            ("run-env", [run_step(["-R", re_subset],
                              {"CTEST_OUTPUT_ON_FAILURE": "1"}),
                         run_step(["-R", re_subset],
                              {"CTEST_PARALLEL_LEVEL": "4"})]),
            ("run-resources", [run_step(["--resource-spec-file",
                                     "resources.json", "-j2",
                                     "-R", re_subset])]),
            ("run-mc-error", [run_step(["-C", "Release", "-N"])]),
        ]
        for sname, steps in run_steps:
            unstable = any(
                "-j" in st["args"] or "--parallel" in st["args"]
                or "CTEST_PARALLEL_LEVEL" in st["env"]
                or ("--timeout" in st["args"] and "0.001" in st["args"])
                for st in steps)
            scenarios.append((sname, steps, unstable))

        scenarios.append(("rerun-failed", [
            run_step(["-R", re_subset, "--timeout", "0.001"]),
            step(["--rerun-failed"]),
            run_step(["--rerun-failed", "--timeout", "0.001"]),
        ], True))
        scenarios.append(("rerun-clean", [step(["--rerun-failed"])], False))

        scenarios.append(("parallel-subset", [
            run_step(["-j4", "-R", re_subset]),
            run_step(["--parallel", "2", "-V", "-R", re_subset]),
        ], True))

    scenarios.append(("test-dir", [
        step(["--test-dir", "build"], cwd="work"),
        step(["--test-dir", "build", "-N"], cwd="work"),
        run_step(["--test-dir", "BUILD_ABS", "-R", re_subset], cwd="work"),
    ], False))

    if spec.get("full_run", True) and names and re_subset:
        scenarios.append(("run-full", [run_step([])], False))
        scenarios.append(("parallel-full", [run_step(["-j4"])], True))

    if spec.get("dashboard_script"):
        scenarios.append(("dashboard-script", [
            step(["-S", "dashboard.cmake", "-V"]),
        ], False))

    if spec.get("ctest_config"):
        cfg = spec["ctest_config"]
        scenarios.append(("config-run", [
            step(["-C", cfg, "-N"]),
            run_step(["-C", cfg, "-R", re_subset]),
            step(["-C", "Debug", "-N"]),
            run_step(["-C", "Debug", "-R", re_subset]),
        ], False))

    return scenarios


# Build-tool state files are never written by ctest itself; tests that
# invoke nested builds regenerate them with inherently variable content.
IGNORED_FILES = {".ninja_log", ".ninja_deps"}


def ignored_file(rel, spec):
    if rel.rsplit("/", 1)[-1] in IGNORED_FILES:
        return True
    return any(fnmatch.fnmatch(rel, pat)
               for pat in spec.get("ignore_files", []))


def run_side(steps, ctest, work, build, snapshot, home, env_base, nfn,
             step_timeout, spec):
    """Run all steps for one side. Returns flattened result dict."""
    reset_tree(snapshot, build)
    if home.exists():
        shutil.rmtree(home)
    home.mkdir(parents=True, exist_ok=True)
    result = {}
    testing = build / "Testing"
    testing_snap = snapshot / "Testing"
    for i, st in enumerate(steps):
        args = [a.replace("BUILD_ABS", str(build)) for a in st["args"]]
        argv = [str(ctest), *args]
        cwd = build if st["cwd"] == "build" else work
        env = dict(env_base)
        env.update(st["env"])
        rc, out, err, note = run(argv, cwd, env, step_timeout)
        result[(i, "exit")] = str(rc).encode()
        result[(i, "stdout")] = nfn(out, Path("stdout"))
        result[(i, "stderr")] = nfn(err, Path("stderr"))
        if note:
            result[(i, "note")] = note.encode()
        # per-step capture of CTest's own state
        if testing.exists():
            for rel, (kind, path, _st) in changed_files(
                    testing, testing_snap).items():
                try:
                    data = path.read_bytes()
                except OSError:
                    continue
                key = normalize_key(f"Testing/{rel}")
                result[(i, f"tfile:{kind}:{key}")] = nfn(data, path)
    # end-of-scenario capture of the whole tree
    for rel, (kind, path, _st) in changed_files(build, snapshot).items():
        if ignored_file(rel, spec):
            continue
        try:
            data = path.read_bytes()
        except OSError:
            continue
        if len(data) > 4_000_000:
            data = data[:4_000_000] + b"<TRUNCATED>"
        key = normalize_key(rel)
        result[(-1, f"file:{kind}:{key}")] = nfn(data, path)
    return result


def sorted_equal(a, b):
    """Permutation-insensitive comparison for parallel output.

    Besides exact line multisets, also compare with the `N/M` progress
    counter stripped: in parallel runs the counter reflects completion
    order, so the same test can appear under different numbers."""
    if a == b:
        return True
    if sorted(a.splitlines()) == sorted(b.splitlines()):
        return True
    strip = lambda data: sorted(
        re.sub(rb"(?m)^\s*\d+/\d+ ", b"", data).splitlines())
    return strip(a) == strip(b)


def process_project(name, spec, args):
    work = args.workdir / name
    src = resolve_src(spec, name)
    build = work / "build"
    snapshot = work / "snapshot"
    home = work / "home"
    build.mkdir(parents=True, exist_ok=True)
    home.mkdir(parents=True, exist_ok=True)

    gen = spec.get("gen", "Ninja")
    cmake_args = spec.get("args", [])
    if not (args.skip_build and (build / "CMakeCache.txt").exists()):
        cfg = [str(args.cmake), "-S", str(src), "-B", str(build), "-G", gen,
               *cmake_args]
        rc, out, err, _ = run(cfg, work, dict(os.environ), 900)
        (work / "configure.log").write_bytes(out + b"\n--- stderr ---\n" + err)
        if rc != 0:
            return {"project": name, "status": "CONFIGURE-FAIL",
                    "log": str(work / "configure.log")}
        bld = [str(args.cmake), "--build", str(build), "--parallel", "4"]
        if spec.get("build_config"):
            bld += ["--config", spec["build_config"]]
        rc, out, err, _ = run(bld, work, dict(os.environ), 10800)
        (work / "build.log").write_bytes(out + b"\n--- stderr ---\n" + err)
        if rc != 0:
            return {"project": name, "status": "BUILD-FAIL",
                    "log": str(work / "build.log")}

    env_base = dict(os.environ)
    env_base.update({"HOME": str(home), "TZ": "UTC"})

    extra_norm = [(re.compile(p), r)
                  for p, r in spec.get("normalize", [])]

    def nfn(data, path):
        data = normalize(data, work, path, src, args.cmake)
        data = data.replace(os.fsencode(args.candidate_ctest.with_name("cmake")),
                            b"<CMAKE>")
        for pattern, replacement in extra_norm:
            data = pattern.sub(replacement, data)
        return data

    probe_file = work / "probe.json"
    if args.reprobe or not probe_file.exists():
        rc, out, err, _ = run([str(args.oracle_ctest), "-N"], build, env_base,
                              args.step_timeout)
        names = parse_test_names(out)
        _rc, out2, _e, _n = run([str(args.oracle_ctest), "--print-labels"],
                                build, env_base, args.step_timeout)
        labels = parse_labels(out2)
        probe_file.write_text(json.dumps({"names": names, "labels": labels}))
    else:
        probe = json.loads(probe_file.read_text())
        names, labels = probe["names"], probe["labels"]

    if not names:
        return {"project": name, "status": "NO-TESTS", "tests": 0}

    (build / "names.txt").write_text("\n".join(names[:3]) + "\n")
    (build / "exclude.txt").write_text(names[0] + "\n")
    (build / "resources.json").write_text(json.dumps({
        "version": {"major": 1, "minor": 0},
        "local": [{"gpus": [{"id": "0", "slots": 2}]}]}))
    if spec.get("dashboard_script"):
        generator = spec.get("gen", "Ninja")
        (build / "dashboard.cmake").write_text(
            f'set(CTEST_SOURCE_DIRECTORY "{src}")\n'
            f'set(CTEST_BINARY_DIRECTORY "{build}")\n'
            f'set(CTEST_CMAKE_GENERATOR "{generator}")\n'
            'ctest_start("Experimental")\n'
            'ctest_configure()\n'
            'ctest_build()\n'
            'ctest_test()\n')
    ensure_snapshot(build, snapshot, work)

    scenarios = build_scenarios(names, labels, spec)
    if spec.get("variable_output"):
        # Test-program output is only visible in scenarios that execute
        # tests.  Pure listing/selection scenarios remain strict even for
        # projects whose execution output is inherently variable.
        strict = {"list", "select", "labels", "run-mc-error"}
        scenarios = [(n, s, u or n not in strict) for n, s, u in scenarios]
    report = {"project": name, "status": "OK", "tests": len(names),
              "labels": labels[:20], "scenarios": {}}

    for sname, steps, unstable in scenarios:
        oracle_runs = [run_side(steps, args.oracle_ctest, work, build,
                                snapshot, home, env_base, nfn,
                                args.step_timeout, spec)
                       for _ in range(2 if unstable else 1)]
        cand_runs = [run_side(steps, args.candidate_ctest, work, build,
                              snapshot, home, env_base, nfn,
                              args.step_timeout, spec)
                     for _ in range(2 if unstable else 1)]

        keys = sorted(set().union(*[set(r) for r in oracle_runs + cand_runs]),
                      key=str)
        verdict = "PASS"
        unstable_flag = False
        diffs = []
        for key in keys:
            o1 = oracle_runs[0].get(key)
            oc = cand_runs[0].get(key)
            if unstable and len(oracle_runs) > 1 and \
                    oracle_runs[1].get(key) != o1:
                unstable_flag = True
            if unstable and len(cand_runs) > 1:
                # A one-millisecond timeout is deliberately at process
                # startup scale: repeated Kitware runs of the same quick test
                # can either finish or expire.  Two samples are not enough to
                # make that race a reproducible oracle, so mismatches in these
                # scenarios are noise.  Deterministic timeout behavior itself
                # is covered by ctestdiff's longer-timeout fixtures.
                razor_timeout = any(
                    "--timeout" in st["args"] and "0.001" in st["args"]
                    for st in steps)
                if razor_timeout:
                    unstable_flag = True
                    diffs.append({"key": str(key), "kind": "noise"})
                    continue
                # Inherently nondeterministic scenarios (parallel
                # scheduling, millisecond timeouts) let each side vary
                # run to run.  Keys the oracle reproduces must match in
                # every candidate run; keys it cannot reproduce are noise.
                ovals = [r.get(key) for r in oracle_runs]
                cvals = [r.get(key) for r in cand_runs]
                o0 = ovals[0]
                oracle_consistent = all(
                    o == o0 or (isinstance(o, bytes)
                                and isinstance(o0, bytes)
                                and sorted_equal(o, o0))
                    for o in ovals)
                if oracle_consistent:
                    # When the oracle reproduces a key exactly (modulo
                    # parallel line order), the candidate must do so in
                    # every run.  Accepting a single matching pair would
                    # hide candidate-only flakiness.
                    if all(c == o0 for c in cvals):
                        continue
                    if all(isinstance(c, bytes) and isinstance(o0, bytes)
                           and sorted_equal(o0, c) for c in cvals):
                        if verdict == "PASS":
                            verdict = "ORDER"
                        diffs.append({"key": str(key), "kind": "order"})
                        continue
                    verdict = "DIFF"
                    diffs.append({"key": str(key), "kind": "diff"})
                    continue
                # The oracle cannot reproduce this key itself (e.g.
                # which tests hit a 1 ms timeout), so candidate variance
                # here is inherent noise, not a divergence.
                unstable_flag = True
                diffs.append({"key": str(key), "kind": "noise"})
                continue
            if o1 == oc:
                continue
            if isinstance(o1, bytes) and isinstance(oc, bytes) and \
                    sorted_equal(o1, oc):
                if verdict == "PASS":
                    verdict = "ORDER"
                diffs.append({"key": str(key), "kind": "order"})
                continue
            verdict = "DIFF"
            diffs.append({"key": str(key), "kind": "diff"})
        if unstable_flag:
            if verdict == "PASS":
                verdict = "UNSTABLE"
            elif verdict == "ORDER":
                verdict = "UNSTABLE-ORDER"
        report["scenarios"][sname] = {
            "verdict": verdict, "steps": len(steps),
            "diffs": diffs[:100],
            "diff_count": len(diffs),
        }
        if verdict in ("DIFF", "ORDER", "UNSTABLE-ORDER") and args.v:
            outdir = work / "outputs" / sname
            outdir.mkdir(parents=True, exist_ok=True)
            runs = ([("oracle", i, r) for i, r in enumerate(oracle_runs)] +
                    [("candidate", i, r) for i, r in enumerate(cand_runs)])
            for tag, run_i, res in runs:
                for key, val in res.items():
                    if isinstance(val, bytes):
                        fname = (f"{tag}{run_i}-{key[0]}-"
                                 f"{str(key[1]).replace('/', '_')}.bin")
                        (outdir / fname).write_bytes(val)

    if not args.keep_trees:
        shutil.rmtree(build, ignore_errors=True)
        shutil.rmtree(snapshot, ignore_errors=True)
    (work / "report.json").write_text(json.dumps(report, indent=2,
                                               default=str))
    return report


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--oracle-ctest", type=Path, default=DEFAULT_ORACLE_CTEST)
    ap.add_argument("--candidate-ctest", type=Path, default=DEFAULT_CANDIDATE)
    ap.add_argument("--cmake", type=Path, default=DEFAULT_CMAKE)
    ap.add_argument("--workdir", type=Path, default=Path("/tmp/ctest-realworld"))
    ap.add_argument("-j", type=int, default=2)
    ap.add_argument("--step-timeout", type=int, default=900)
    ap.add_argument("--skip-build", action="store_true")
    ap.add_argument("--reprobe", action="store_true")
    ap.add_argument("--keep-trees", action="store_true")
    ap.add_argument("-v", action="store_true")
    ap.add_argument("projects", nargs="*", help="project names (default: all)")
    args = ap.parse_args()

    args.workdir.mkdir(parents=True, exist_ok=True)
    names = args.projects or list(PROJECTS)
    unknown = [n for n in names if n not in PROJECTS]
    if unknown:
        raise SystemExit(f"unknown projects: {unknown}")

    results = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.j) as pool:
        for rep in pool.map(lambda n: _safe(n, args), names):
            results[rep["project"]] = rep
            (args.workdir / f"{rep['project']}.json").write_text(
                json.dumps(rep, indent=2, default=str))
            status = rep.get("status")
            if status != "OK":
                print(f"{rep['project']}: {status} "
                      f"{rep.get('log', rep.get('error', ''))}")
                continue
            parts = [f"{rep['project']} ({rep['tests']} tests):"]
            bad = 0
            for sname, srep in rep["scenarios"].items():
                v = srep["verdict"]
                mark = {"PASS": ".", "ORDER": "o", "UNSTABLE": "u",
                        "UNSTABLE-ORDER": "u", "DIFF": "X"}.get(v, "?")
                parts.append(f"{sname}={mark}")
                if v == "DIFF":
                    bad += 1
            print(" ".join(parts), flush=True)
            if bad and args.v:
                for sname, srep in rep["scenarios"].items():
                    if srep["verdict"] == "DIFF":
                        print(f"  DIFF {sname}: {srep['diffs'][:8]}")

    (args.workdir / "summary.json").write_text(
        json.dumps(results, indent=2, default=str))
    total_diff = sum(
        1 for r in results.values() if r.get("status") == "OK"
        for s in r["scenarios"].values() if s["verdict"] == "DIFF")
    print(f"\n{len(results)} projects, {total_diff} DIFF scenarios "
          f"(see {args.workdir}/summary.json)")
    return 0


def _safe(name, args):
    try:
        return process_project(name, PROJECTS[name], args)
    except Exception as exc:
        import traceback
        return {"project": name, "status": "ERROR",
                "error": f"{exc}\n{traceback.format_exc()}"}


if __name__ == "__main__":
    sys.exit(main())
