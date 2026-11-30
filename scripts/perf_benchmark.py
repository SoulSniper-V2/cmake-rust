#!/usr/bin/env python3
"""Measure output-neutral configure/script performance against the pinned oracle.

The harness keeps at most one project build tree at a time and deletes each
fresh tree after measuring its no-change reconfigure and ninja dry-run.
"""
import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
from pathlib import Path

ROOT = Path("/tmp/cmake-rust-validation.hSLgEZHR")
REPO = Path(__file__).resolve().parents[1]
ORACLE = ROOT / "kitware-reference/bin/cmake"
LLVM_SOURCE = ROOT / "llvm-project/llvm"
KITWARE_SOURCE = ROOT / "kitware"

LLVM_ARGS = [
    "-DCMAKE_BUILD_TYPE=Release",
    "-DCMAKE_C_COMPILER=/usr/bin/cc",
    "-DCMAKE_CXX_COMPILER=/usr/bin/c++",
    "-DLLVM_ENABLE_PROJECTS=clang",
    "-DLLVM_TARGETS_TO_BUILD=X86",
    "-DLLVM_INCLUDE_BENCHMARKS=OFF",
]
KITWARE_ARGS = ["-DCMAKE_BUILD_TYPE=Release"]


def parse_elapsed(value):
    parts = value.split(":")
    if len(parts) == 2:
        return int(parts[0]) * 60 + float(parts[1])
    if len(parts) == 3:
        return int(parts[0]) * 3600 + int(parts[1]) * 60 + float(parts[2])
    raise ValueError(value)


def timed(argv, cwd, log, env_extra=None):
    timefile = Path(str(log) + ".time")
    env = os.environ.copy()
    env.pop("MAKEFLAGS", None)
    env.pop("CMAKE_RUST_DATA_ROOT", None)
    if env_extra:
        env.update(env_extra)
    with open(log, "wb") as stream:
        proc = subprocess.run(
            ["/usr/bin/time", "-v", "-o", str(timefile), *argv],
            cwd=cwd,
            env=env,
            stdout=stream,
            stderr=stream,
        )
    text = timefile.read_text()
    elapsed = re.search(r"Elapsed \(wall clock\) time \(h:mm:ss or m:ss\): ([^\n]+)", text)
    rss = re.search(r"Maximum resident set size \(kbytes\): (\d+)", text)
    data = {
        "exit": proc.returncode,
        "wall": parse_elapsed(elapsed.group(1).strip()),
        "rss_kib": int(rss.group(1)),
    }
    output = Path(log).read_text(errors="replace")
    for kind in ("Configuring", "Generating"):
        match = re.search(rf"-- {kind} done \(([0-9.]+)s\)", output)
        if match:
            data[kind.lower()] = float(match.group(1))
    return data


def median(rows, key):
    return statistics.median(row[key] for row in rows)


def summarize(rows):
    keys = ("wall", "rss_kib", "configuring", "generating")
    return {key: median(rows, key) for key in keys if rows and key in rows[0]}


def project_rounds(label, source, cmake_args, oracle, candidate, work, repetitions):
    results = {}
    for side, cmake in (("oracle", oracle), ("candidate", candidate)):
        fresh = []
        reconfigure = []
        ninja = []
        for index in range(1, repetitions + 1):
            build = work / f"{label}-{side}-{index}"
            shutil.rmtree(build, ignore_errors=True)
            argv = [str(cmake), "-S", str(source), "-B", str(build), "-G", "Ninja", *cmake_args]
            row = timed(argv, work, work / f"{label}-{side}-{index}.fresh.log")
            if row["exit"] != 0:
                raise RuntimeError(f"{label} {side} fresh configure failed: {build}")
            fresh.append(row)
            row = timed(argv, work, work / f"{label}-{side}-{index}.reconfigure.log")
            if row["exit"] != 0:
                raise RuntimeError(f"{label} {side} reconfigure failed: {build}")
            reconfigure.append(row)
            row = timed(["ninja", "-n"], build, work / f"{label}-{side}-{index}.ninja.log")
            if row["exit"] != 0:
                raise RuntimeError(f"{label} {side} ninja dry-run failed: {build}")
            ninja.append(row)
            shutil.rmtree(build, ignore_errors=True)
        results[side] = {
            "fresh": fresh,
            "reconfigure": reconfigure,
            "ninja-dry": ninja,
            "fresh_summary": summarize(fresh),
            "reconfigure_summary": summarize(reconfigure),
            "ninja_dry_summary": summarize(ninja),
        }
    return results


def script_rounds(oracle, candidate, repetitions):
    results = {}
    scripts = sorted((REPO / "benchmarks").glob("*-loop.cmake"))
    for script in scripts:
        entry = {}
        for side, cmake in (("oracle", oracle), ("candidate", candidate)):
            rows = []
            for index in range(1, repetitions + 1):
                row = timed(
                    [str(cmake), "-P", str(script)],
                    REPO,
                    REPO / f"benchmarks/.{script.stem}-{side}-{index}.log",
                    {"PATH": "/usr/bin:/bin"},
                )
                if row["exit"] != 0:
                    raise RuntimeError(f"{script} {side} failed")
                rows.append(row)
                Path(REPO / f"benchmarks/.{script.stem}-{side}-{index}.log").unlink(missing_ok=True)
                Path(REPO / f"benchmarks/.{script.stem}-{side}-{index}.log.time").unlink(missing_ok=True)
            entry[side] = {"runs": rows, "summary": summarize(rows)}
        results[script.stem] = entry
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--oracle", type=Path, default=ORACLE)
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument("--work", type=Path, default=ROOT / "perf-work")
    parser.add_argument("--skip-projects", action="store_true")
    args = parser.parse_args()

    args.work.mkdir(parents=True, exist_ok=True)
    result = {
        "oracle": str(args.oracle),
        "candidate": str(args.candidate),
        "repetitions": args.repetitions,
        "machine": {
            "kernel": os.uname().release,
            "cpus": os.cpu_count(),
        },
    }
    if not args.skip_projects:
        result["llvm"] = project_rounds(
            "llvm", LLVM_SOURCE, LLVM_ARGS, args.oracle, args.candidate, args.work, args.repetitions
        )
        result["kitware"] = project_rounds(
            "kitware", KITWARE_SOURCE, KITWARE_ARGS, args.oracle, args.candidate, args.work, args.repetitions
        )
    result["scripts"] = script_rounds(args.oracle, args.candidate, args.repetitions)
    args.json.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    print(json.dumps({
        section: {
            side: {
                kind: values.get(f"{kind}_summary", values.get("summary"))
                for kind in ("fresh", "reconfigure", "ninja_dry")
                if values.get(f"{kind}_summary") or values.get("summary")
            } if section in ("llvm", "kitware") else {side: values["summary"]}
            for side, values in sides.items()
        }
        for section, sides in ((k, v) for k, v in result.items() if k in ("llvm", "kitware"))
    }, indent=2))
    print("wrote", args.json)


if __name__ == "__main__":
    main()
