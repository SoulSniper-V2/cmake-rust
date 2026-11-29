#!/usr/bin/env python3
"""Deterministic producer/consumer install-export differential cases.

Each case is a directory under tests/installcases/<name>/:
  case.json          run configuration (see below)
  producer/**        producer project source tree
  consumer/**        optional consumer project source tree

case.json fields mirror fuzz_install.py's internal case representation:
  generator           Ninja or Ninja Multi-Config (default: Ninja)
  config_args         extra producer configure arguments
  build_configs       producer configurations to build ([""] for single-config)
  install_runs        objects overriding these defaults:
                      incremental=false, prefix_override=true, destdir=false,
                      component="", config="", strip=false, verbose=false,
                      default_dir_perms="", jobs=0, always=false,
                      install_mode=""
  consumer            object with optional keys:
                      test_install_tree (default true when consumer/ exists)
                      test_build_tree   (default false)
                      uses_user_registry (default false)
                      pkg_name, dep_pkg_name, cps_mode
                      config             consumer build config
                      producer_install_config  config used for the packaging install
                      generator          consumer generator (default producer generator)
                      args               extra consumer configure arguments

The runner uses fuzz_install.run_side, so it compares producer configure
output/generated state, builds, every requested install tree (including ELF
RPATH/RUNPATH dynamic tags), the packaging install used by the consumer, and
consumer configure output/generated state/build results for both the install
tree and the build-tree export.

Usage: scripts/installcasediff.py [--candidate PATH] [-j N] [-v] [cases...]
"""
import argparse
import concurrent.futures
import importlib.util
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("fuzz_install", HERE / "fuzz_install.py")
fuzz_install = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fuzz_install)
treediff = fuzz_install.treediff
ORACLE = treediff.ORACLE
DATA_ROOT = os.path.realpath("/tmp/cmake-rust-validation.hSLgEZHR/kitware")
CASES_ROOT = ROOT / "tests/installcases"

INSTALL_RUN_DEFAULTS = {
    "incremental": False,
    "prefix_override": True,
    "destdir": False,
    "component": "",
    "config": "",
    "strip": False,
    "verbose": False,
    "default_dir_perms": "",
    "jobs": 0,
    "always": False,
    "install_mode": "",
}


def read_source_files(root: Path) -> dict[str, object]:
    files: dict[str, object] = {}
    if not root.is_dir():
        return files
    for path in sorted(root.rglob("*")):
        rel = path.relative_to(root).as_posix()
        if path.is_symlink():
            files[rel] = ("link", os.readlink(path))
        elif path.is_file():
            text = path.read_bytes().decode("utf-8")
            mode = stat.S_IMODE(path.stat().st_mode)
            files[rel] = (text, mode) if mode != 0o644 else text
    return files


def load_case(case_dir: Path) -> dict:
    meta = json.loads((case_dir / "case.json").read_text())
    install_runs = []
    for spec_obj in meta.get("install_runs", [{}]):
        run = dict(INSTALL_RUN_DEFAULTS)
        run.update(spec_obj)
        install_runs.append(run)

    case = {
        "files": read_source_files(case_dir / "producer"),
        "config_args": list(meta.get("config_args", [])),
        "build_configs": list(meta.get("build_configs", [""])),
        "install_runs": install_runs,
        "install_parallel": bool(meta.get("install_parallel", False)),
        "consumer": None,
        "generator": meta.get("generator", "Ninja"),
    }

    consumer_dir = case_dir / "consumer"
    if consumer_dir.is_dir() or "consumer" in meta:
        consumer = {
            "test_install_tree": True,
            "test_build_tree": False,
            "uses_user_registry": False,
            "pkg_name": "",
            "dep_pkg_name": None,
            "config": "",
            "cps_mode": False,
        }
        consumer.update(meta.get("consumer", {}))
        consumer["files"] = read_source_files(consumer_dir)
        case["consumer"] = consumer
    return case


def stage_candidate(candidate: Path) -> tuple[Path, Path]:
    stage_root = Path(tempfile.mkdtemp(prefix="installcasediff.stage."))
    stage = stage_root / "bin"
    stage.mkdir(parents=True)
    shutil.copy2(candidate.resolve(), stage / "cmake")
    for tool in ("ctest", "cpack"):
        (stage / tool).symlink_to(ORACLE.parent / tool)
    share = stage_root / "share" / "cmake-4.1"
    share.mkdir(parents=True)
    for sub in ("Modules", "Templates"):
        (share / sub).symlink_to(Path(DATA_ROOT) / sub)
    return stage_root, stage / "cmake"


def tree_diff_details(label: str, oracle_tree: dict, candidate_tree: dict) -> list[str]:
    parts = []
    for rel in sorted(set(oracle_tree) | set(candidate_tree)):
        ov, cv = oracle_tree.get(rel), candidate_tree.get(rel)
        if ov != cv:
            parts.append(
                fuzz_install.format_diff(
                    f"{label}:{rel}",
                    ov[1] if ov else b"<missing>",
                    cv[1] if cv else b"<missing>",
                )
            )
    return parts


def detail_parts(oracle: dict, candidate: dict) -> list[str]:
    parts = []
    if oracle["conf_out"] != candidate["conf_out"]:
        parts.append(fuzz_install.format_diff("configure output", oracle["conf_out"], candidate["conf_out"]))
    parts.extend(tree_diff_details("tree", oracle["tree"], candidate["tree"]))
    for idx, (ores, cres) in enumerate(zip(oracle["install_results"], candidate["install_results"])):
        if ores[1] != cres[1]:
            parts.append(fuzz_install.format_diff(f"install[{idx}] output", ores[1], cres[1]))
        if ores[2] != cres[2]:
            parts.append(fuzz_install.format_diff(f"install[{idx}] tree", ores[2], cres[2]))
        for mname in sorted(set(ores[3]) | set(cres[3])):
            if ores[3].get(mname) != cres[3].get(mname):
                parts.append(
                    fuzz_install.format_diff(
                        f"install[{idx}] manifest:{mname}",
                        ores[3].get(mname, b"<missing>"),
                        cres[3].get(mname, b"<missing>"),
                    )
                )
    for kind in sorted(set(oracle["consumer_results"]) | set(candidate["consumer_results"])):
        oc = oracle["consumer_results"].get(kind)
        cc = candidate["consumer_results"].get(kind)
        if not oc or not cc:
            continue
        if oc[1] != cc[1]:
            parts.append(fuzz_install.format_diff(f"consumer:{kind} configure", oc[1], cc[1]))
        if oc[4] is not None and cc[4] is not None:
            opkg, cpkg = oc[4], cc[4]
            if opkg[1] != cpkg[1]:
                parts.append(fuzz_install.format_diff(f"consumer:{kind} package install output", opkg[1], cpkg[1]))
            if opkg[2] != cpkg[2]:
                parts.append(fuzz_install.format_diff(f"consumer:{kind} package install tree", opkg[2], cpkg[2]))
        parts.extend(tree_diff_details(f"consumer:{kind} tree", oc[3], cc[3]))
    return parts


def run_case(case_dir: Path, oracle: Path, candidate: Path) -> tuple[Path, list[str], list[str]]:
    case = load_case(case_dir)
    root = Path(tempfile.mkdtemp(prefix=f"icase-{case_dir.name}-"))
    try:
        src = root / "src"
        src.mkdir()
        fuzz_install.materialize_tree(src, case["files"])
        expected = fuzz_install.run_side(oracle, src, root, case)
        actual = fuzz_install.run_side(candidate, src, root, case)
        return case_dir, fuzz_install.compare_sides(expected, actual), detail_parts(expected, actual)
    finally:
        fuzz_install.wipe(root)


def resolve_cases(names: list[str]) -> list[Path]:
    if not names:
        return sorted(p for p in CASES_ROOT.iterdir() if (p / "case.json").exists())
    cases = []
    for name in names:
        path = Path(name)
        if not path.is_absolute():
            candidate = CASES_ROOT / name
            path = candidate if candidate.is_dir() else Path(name)
        cases.append(path.resolve())
    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--candidate", type=Path, default=ROOT / "target/release/cmake")
    parser.add_argument("--oracle", type=Path, default=ORACLE)
    parser.add_argument("-j", type=int, default=4)
    parser.add_argument("-v", action="store_true")
    parser.add_argument("cases", nargs="*")
    args = parser.parse_args()

    stage_root, staged = stage_candidate(args.candidate)
    cases = resolve_cases(args.cases)
    try:
        failures = 0
        with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
            results = pool.map(lambda case: run_case(case, args.oracle, staged), cases)
            for case, diffs, details in results:
                name = case.relative_to(ROOT) if case.is_relative_to(ROOT) else case
                if diffs:
                    failures += 1
                    print(f"FAIL {name} ({len(diffs)} differing: {', '.join(diffs[:8])}{'...' if len(diffs) > 8 else ''})")
                    if args.v:
                        for part in details[:24]:
                            print(part, end="" if part.endswith("\n") else "\n")
                else:
                    print(f"PASS {name}")
        print(f"{len(cases) - failures}/{len(cases)} passed")
        return 1 if failures else 0
    finally:
        shutil.rmtree(stage_root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
