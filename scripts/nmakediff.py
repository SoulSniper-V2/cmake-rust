#!/usr/bin/env python3
"""Differential comparison of Makefile-generator build trees.

Can compare two existing trees, or configure a selected set of
tests/projects cases with an oracle and candidate.  Windows paths are
normalized in both slash spellings, so trees can also be copied off the VM
before comparison.
"""

import argparse
import difflib
import ntpath
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

from treediff import sort_makefile2_target_depends

BINARY_SUFFIXES = {
    ".a", ".bin", ".d", ".def", ".dll", ".exe", ".exp", ".idb", ".ilk", ".lib",
    ".manifest", ".obj", ".pdb", ".pch", ".res", ".so", ".ts",
}
SKIP_NAMES = {
    "CMakeConfigureLog.yaml", "CMakeError.log", "CMakeOutput.log",
    "cmake.check_cache", "progress.marks", "manifest.rc", "intermediate.manifest",
    "embed.manifest", ".ninja_log", ".ninja_deps",
}
SKIP_DIRS = {"CMakeScratch", "Testing"}
DEFAULT_CASES = [
    "basic/c_libs",
    "makefiles/custom_command_program_relative",
    "makefiles/custom_command_newline",
    "makefiles/subdir_shared_codemodel",
    "install/subdir_dest",
    "install/dll",
    "try_compile/static_lib",
]
NINJA_SMOKE_CASES = [
    "basic/c_libs",
    "basic/compiler_include_paths",
    "ninja/ctest_subdirs_relative",
    "ninja/labels",
    "ninja/response_file",
    "platform/windows_dll",
    "platform/windows_exe_exports",
    "platform/windows_export_all",
    "targets/additional_clean",
    "targets/custom",
    "targets/object_files",
    "targets/scopes",
    "targets/usage",
    "install/dll",
    "try_compile/compile_defs",
    "try_compile/link_opts",
    "try_compile/sources_basic",
    "try_compile/static_lib",
]

# Visual Studio validation starts with the basic mixed static/shared/exe
# case.  The mode configures both sides at the same path because project
# GUIDs intentionally hash the binary directory in upstream CMake.
VISUAL_STUDIO_CASES = [
    "basic/c_libs",
]


def variants(path: str) -> list[str]:
    if not path:
        return []
    norm = ntpath.normpath(path)
    values = {path, norm, norm.replace("\\", "/"), norm.replace("/", "\\")}
    if len(norm) > 1 and norm[1] == ":":
        drive_swapped = {v[0].lower() + v[1:] for v in list(values)}
        values.update(drive_swapped)
        msys = set()
        for value in list(values):
            if len(value) > 2 and value[1] == ":":
                tail = value[2:].replace("\\", "/").lstrip("/")
                msys.add(f"/{value[0]}/{tail}")
                msys.add(f"/{value[0].lower()}/{tail}")
        values.update(msys)
        values.update({v.lower() for v in list(values)})
        # cmGlobalNinjaGenerator::EncodePath writes drive colons as `$:`.
        values.update(
            v[0] + "$:" + v[2:]
            for v in list(values)
            if len(v) > 2 and v[1] == ":"
        )
    return sorted(values, key=len, reverse=True)


def normalize(data: bytes, replacements: list[tuple[str, str]]) -> bytes:
    bom = data.startswith(b"\xef\xbb\xbf")
    text = data.decode("utf-8-sig", "replace")
    for old, new in replacements:
        for form in variants(old):
            if form:
                text = text.replace(form, new)
    text = re.sub(
        r"CMakeFiles[/\\]CMakeScratch[/\\]TryCompile-[A-Za-z0-9_.-]+",
        "CMakeFiles/CMakeScratch/TryCompile",
        text,
    )
    text = re.sub(r"cmTC_[0-9a-fA-F]+", "cmTC_<RAND>", text)
    # CMP0116 depfile names hash the absolute depfile path, which differs
    # between the oracle and candidate worktrees.
    text = re.sub(r"CMakeFiles[\\/]d[\\/][0-9a-f]{64}\.d", "CMakeFiles/d/<SHA256>.d", text)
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


def cmake_replacements(oracle_cmake: str, candidate_cmake: str) -> list[tuple[str, str]]:
    replacements = []
    for cmake in (oracle_cmake, candidate_cmake):
        if cmake:
            replacements.append((cmake, "<CMAKE>"))
            parent = ntpath.dirname(ntpath.normpath(cmake))
            if parent:
                replacements.append((parent, "<BIN>"))
                prefix = ntpath.dirname(parent)
                if prefix:
                    replacements.append((ntpath.join(prefix, "share", "cmake-4.1"), "<CMAKE_ROOT>"))
    return replacements


def compare_trees(
    oracle: Path,
    candidate: Path,
    replacements: list[tuple[str, str]],
    max_files: int,
    max_lines: int,
) -> tuple[bool, str]:
    replacements = list(replacements)
    for root in (oracle, candidate):
        raw = str(root)
        for value in variants(raw):
            replacements.append((value, "<WORKTREE>"))
            # Ninja EncodePath writes drive colons as `$:` in build edges.
            replacements.append((value.replace(":$", "$$:").replace(":", "$:"), "<WORKTREE>"))
    replacements = sorted((x for x in replacements if x[0]), key=lambda item: len(item[0]), reverse=True)
    oracle_files = set(files(oracle))
    candidate_files = set(files(candidate))
    all_files = sorted(oracle_files | candidate_files, key=str)
    differing = []
    missing = []
    for rel in all_files:
        left = oracle / rel
        right = candidate / rel
        if rel not in oracle_files or rel not in candidate_files:
            missing.append(rel)
            continue
        a = normalize(left.read_bytes(), replacements)
        b = normalize(right.read_bytes(), replacements)
        if a != b and rel.as_posix() == "CMakeFiles/Makefile2":
            # cmTargetDepend sorts these prerequisites by pointer address.
            # Report order-only variation and keep all other bytes significant.
            a = sort_makefile2_target_depends(a.decode()).encode()
            b = sort_makefile2_target_depends(b.decode()).encode()
            if a == b:
                print(f"ORDER-ONLY {left} vs {right}")
        if str(rel).replace("\\", "/") == "CMakeFiles/CMakeRuleHashes.txt":
            # Rule hashes cover absolute build and tool paths before
            # normalization. Their rows, order, and count remain compared;
            # digest bytes are inherently installation dependent when two
            # separate prefixes are compared.
            a = re.sub(rb"(?m)^[0-9a-f]{32}(?= )", b"<RULE-HASH>", a)
            b = re.sub(rb"(?m)^[0-9a-f]{32}(?= )", b"<RULE-HASH>", b)
        if a != b:
            differing.append((rel, a, b))

    out = []
    if not differing and not missing:
        out.append(f"PASS {len(all_files)} files identical ({oracle} vs {candidate})")
        return True, "\n".join(out)
    out.append(f"FAIL {len(differing)} differing, {len(missing)} missing/extra of {len(all_files)} files")
    for rel in missing[:max_files]:
        side = "oracle-only" if rel in oracle_files else "candidate-only"
        out.append(f"  {side}: {rel}")
    shown_lines = 0
    for rel, a, b in differing[:max_files]:
        out.append(f"--- {rel}")
        alines = a.decode("utf-8-sig", "replace").splitlines()
        blines = b.decode("utf-8-sig", "replace").splitlines()
        diff = list(difflib.unified_diff(alines, blines, "oracle", "candidate", lineterm=""))
        remaining = max(0, max_lines - shown_lines)
        out.extend(diff[:remaining])
        shown_lines += len(diff)
        if shown_lines >= max_lines:
            break
    return False, "\n".join(out)


def read_args(case: Path, visual_studio: bool = False) -> list[str]:
    args = []
    args_file = case / "args.txt"
    if args_file.exists():
        args.extend(line for line in args_file.read_text().splitlines() if line.strip())
    if visual_studio:
        vs_args_file = case / "args-visual-studio.txt"
        if vs_args_file.exists():
            args.extend(line for line in vs_args_file.read_text().splitlines() if line.strip())
    return args


def run_capture(command: list[str], cwd: Path, env: dict[str, str]) -> tuple[int, str, str]:
    proc = subprocess.run(command, cwd=cwd, env=env, capture_output=True, timeout=600)
    return proc.returncode, proc.stdout.decode(errors="replace"), proc.stderr.decode(errors="replace")


def cache_value(cache: Path, name: str) -> str:
    if not cache.exists():
        return ""
    for line in cache.read_text(errors="replace").splitlines():
        key, sep, value = line.partition("=")
        if sep and key.split(":", 1)[0] == name:
            return value
    return ""


def ctest_for(cmake: str) -> str:
    suffix = ".exe" if cmake.lower().endswith(".exe") else ""
    return str(Path(cmake).with_name(f"ctest{suffix}"))


def normalize_ctest_output(text: str) -> str:
    text = re.sub(r"\s+[0-9.]+ sec", " <SEC>", text)
    return text.replace("\r\n", "\n")


def configure_case(
    case: Path,
    cmake: str,
    source: Path,
    build: Path,
    generator: str,
    build_too: bool,
    run_ctest: bool,
    ninja: str,
    cmake_args: list[str],
) -> tuple[int, int | None, int | None, str, str]:
    shutil.copytree(case, source, symlinks=True)
    build.mkdir(parents=True)
    env = os.environ.copy()
    env.setdefault("PYTHONUTF8", "1")
    command = [cmake, "-S", str(source), "-B", str(build), "-G", generator, *cmake_args, *read_args(case)]
    code, stdout, stderr = run_capture(command, source.parent, env)
    log = f"$ {' '.join(command)}\nexit={code}\n{stdout}{stderr}\n"
    build_code = None
    ctest_code = None
    ctest_output = ""
    if build_too and code == 0:
        make_program = cache_value(build / "CMakeCache.txt", "CMAKE_MAKE_PROGRAM")
        if "Ninja" in generator:
            tool_command = [ninja, "-C", str(build)]
            shown = ninja
        elif make_program and "Makefiles" in generator:
            # Build with the tool this side's configure selected (jom,
            # mingw32-make, MSYS make, nmake), as `cmake --build` would.
            tool_command = [make_program]
            # Compare post-build trees including Progress files. Parallel JOM
            # can start different siblings before the first failed rule stops it.
            if "JOM" in generator:
                tool_command.append("-j1")
            elif "NMake" in generator:
                tool_command.append("/nologo")
            shown = " ".join([Path(make_program).name, *tool_command[1:]])
        elif "NMake" in generator:
            tool_command = ["nmake", "/nologo"]
            shown = "nmake"
        else:
            tool_command = ["make"]
            shown = "make"
        code2, stdout2, stderr2 = run_capture(tool_command, build, env)
        build_code = code2
        log += f"$ {shown}\nexit={code2}\n{stdout2}{stderr2}\n"
    if run_ctest and code == 0:
        ctest = ctest_for(cmake)
        ctest_file = case / "ctest.txt"
        ctest_args = [line for line in ctest_file.read_text().splitlines() if line.strip()] if ctest_file.exists() else []
        command = [ctest, "--test-dir", str(build), *ctest_args]
        ctest_code, stdout3, stderr3 = run_capture(command, build, env)
        ctest_output = normalize_ctest_output(stdout3 + stderr3)
        log += f"$ {' '.join(command)}\nexit={ctest_code}\n{stdout3}{stderr3}\n"
    return code, build_code, ctest_code, log, ctest_output


def configure_visual_studio_side(
    case: Path,
    cmake: str,
    source: Path,
    build: Path,
    keep: Path,
    generator: str,
    cmake_args: list[str],
) -> tuple[int, dict[str, tuple[int | None, int | None, str]], str]:
    """Configure and exercise one Visual Studio build tree.

    Both sides intentionally use the same source and build paths.  Visual
    Studio project GUIDs are a hash of the binary directory upstream, so
    comparing trees generated at different paths would normalize away part
    of the format rather than compare it.
    """
    if source.exists():
        shutil.rmtree(source)
    if build.exists():
        shutil.rmtree(build)
    if keep.exists():
        shutil.rmtree(keep)
    shutil.copytree(case, source, symlinks=True)
    build.mkdir(parents=True)
    env = os.environ.copy()
    env.setdefault("PYTHONUTF8", "1")
    command = [
        cmake,
        "-S",
        str(source),
        "-B",
        str(build),
        "-G",
        generator,
        *cmake_args,
        *read_args(case, visual_studio=True),
    ]
    configure_code, stdout, stderr = run_capture(command, source.parent, env)
    log = f"$ {' '.join(command)}\nexit={configure_code}\n{stdout}{stderr}\n"
    if configure_code == 0:
        shutil.copytree(build, keep, symlinks=True)
    results: dict[str, tuple[int | None, int | None, str]] = {}
    if configure_code == 0:
        ctest = ctest_for(cmake)
        ctest_file = case / "ctest.txt"
        ctest_args = (
            [line for line in ctest_file.read_text().splitlines() if line.strip()]
            if ctest_file.exists()
            else []
        )
        build_target_file = case / "build-target.txt"
        build_target = build_target_file.read_text().splitlines()[0].strip() if build_target_file.exists() else ""
        build_parallel = (case / "build-parallel.txt").exists()
        for config in ("Debug", "Release"):
            build_command = [cmake, "--build", str(build), "--config", config]
            if build_target:
                build_command += ["--target", build_target]
            if build_parallel:
                build_command += ["--parallel"]
            build_code, build_stdout, build_stderr = run_capture(build_command, build, env)
            log += f"$ {' '.join(build_command)}\nexit={build_code}\n{build_stdout}{build_stderr}\n"
            ctest_command = [ctest, "--test-dir", str(build), "-C", config, *ctest_args]
            ctest_code, ctest_stdout, ctest_stderr = run_capture(ctest_command, build, env)
            ctest_output = normalize_ctest_output(ctest_stdout + ctest_stderr)
            log += f"$ {' '.join(ctest_command)}\nexit={ctest_code}\n{ctest_stdout}{ctest_stderr}\n"
            results[config] = (build_code, ctest_code, ctest_output)
    return configure_code, results, log


def visual_studio_project_mode(args) -> int:
    case_root = Path(args.case_root)
    work_root = Path(args.work_root)
    passed = 0
    negative = 0
    failed = 0
    reports = []
    for case_name in args.cases:
        case = case_root / case_name
        if not (case / "CMakeLists.txt").is_file():
            print(f"FAIL {case_name}: missing {case / 'CMakeLists.txt'}")
            failed += 1
            continue
        root = work_root / case_name
        if root.exists():
            shutil.rmtree(root)
        source = root / "src"
        build = root / "build"
        oracle_keep = root / "oracle-generated"
        candidate_keep = root / "candidate-generated"
        oracle_code, oracle_results, oracle_log = configure_visual_studio_side(
            case, args.oracle_cmake, source, build, oracle_keep, args.vs_generator, args.cmake_arg
        )
        candidate_code, candidate_results, candidate_log = configure_visual_studio_side(
            case, args.candidate_cmake, source, build, candidate_keep, args.vs_generator, args.cmake_arg
        )
        replacements = cmake_replacements(args.oracle_cmake, args.candidate_cmake)
        replacements.extend(
            [
                (str(build), "<BUILD>"),
                (str(source), "<SOURCE>"),
            ]
        )
        ok = True
        report = ""
        if oracle_code != candidate_code:
            ok = False
            report += f"configure exit differs: oracle={oracle_code} candidate={candidate_code}\n"
        if oracle_code == 0 and candidate_code == 0:
            tree_ok, tree_report = compare_trees(
                oracle_keep,
                candidate_keep,
                replacements,
                args.max_files,
                args.max_lines,
            )
            ok = ok and tree_ok
            report += tree_report + "\n"
        for config in ("Debug", "Release"):
            oracle_build, oracle_ctest, oracle_output = oracle_results.get(
                config, (None, None, "")
            )
            candidate_build, candidate_ctest, candidate_output = candidate_results.get(
                config, (None, None, "")
            )
            if oracle_build != candidate_build:
                ok = False
                report += (
                    f"{config} build exit differs: oracle={oracle_build} "
                    f"candidate={candidate_build}\n"
                )
            if oracle_ctest != candidate_ctest:
                ok = False
                report += (
                    f"{config} ctest exit differs: oracle={oracle_ctest} "
                    f"candidate={candidate_ctest}\n"
                )
            oracle_output = normalize(oracle_output.encode(), replacements).decode(
                "utf-8-sig", "replace"
            )
            candidate_output = normalize(candidate_output.encode(), replacements).decode(
                "utf-8-sig", "replace"
            )
            if oracle_output != candidate_output:
                ok = False
                diff = difflib.unified_diff(
                    oracle_output.splitlines(),
                    candidate_output.splitlines(),
                    f"oracle-ctest-{config}",
                    f"candidate-ctest-{config}",
                    lineterm="",
                )
                report += f"{config} ctest output differs:\n" + "\n".join(
                    list(diff)[:80]
                ) + "\n"
        if ok:
            passed += 1
            success = candidate_code == 0 and all(
                candidate_results.get(config, (None, None, ""))[:2] == (0, 0)
                for config in ("Debug", "Release")
            )
            negative += int(not success)
            label = "PASS" if success else "MATCH-NONZERO"
            print(
                f"{label} {case_name} (configure={candidate_code}, "
                f"Debug build={candidate_results.get('Debug', (None, None, ''))[0]}, "
                f"Release build={candidate_results.get('Release', (None, None, ''))[0]}, "
                f"Debug ctest={candidate_results.get('Debug', (None, None, ''))[1]}, "
                f"Release ctest={candidate_results.get('Release', (None, None, ''))[1]})"
            )
        else:
            failed += 1
            print(f"FAIL {case_name}")
            reports.append(f"===== {case_name} =====\n{report}")
        (root / "oracle.log").write_text(oracle_log, errors="replace")
        (root / "candidate.log").write_text(candidate_log, errors="replace")
    print(f"{passed}/{passed + failed} Visual Studio comparisons matched ({passed - negative} successful, {negative} nonzero)")
    if reports:
        print("\n" + "\n".join(reports))
    return 1 if failed else 0


def project_mode(args) -> int:
    case_root = Path(args.case_root)
    work_root = Path(args.work_root)
    passed = 0
    negative = 0
    failed = 0
    reports = []
    for case_name in args.cases:
        case = case_root / case_name
        if not (case / "CMakeLists.txt").is_file():
            print(f"FAIL {case_name}: missing {case / 'CMakeLists.txt'}")
            failed += 1
            continue
        root = work_root / case_name
        if root.exists():
            shutil.rmtree(root)
        oracle_build = root / "oracle" / "build"
        candidate_build = root / "candidate" / "build"
        oracle_source = root / "oracle" / "src"
        candidate_source = root / "candidate" / "src"
        oracle_code, oracle_build_code, oracle_ctest_code, oracle_log, oracle_ctest_output = configure_case(
            case, args.oracle_cmake, oracle_source, oracle_build, args.generator, args.build, args.ctest,
            args.ninja, args.cmake_arg
        )
        candidate_code, candidate_build_code, candidate_ctest_code, candidate_log, candidate_ctest_output = configure_case(
            case, args.candidate_cmake, candidate_source, candidate_build, args.generator, args.build, args.ctest,
            args.ninja, args.cmake_arg
        )
        replacements = cmake_replacements(args.oracle_cmake, args.candidate_cmake)
        replacements.extend(
            [
                (str(oracle_build), "<BUILD>"),
                (str(candidate_build), "<BUILD>"),
                (str(oracle_source), "<SOURCE>"),
                (str(candidate_source), "<SOURCE>"),
                (str(root / "oracle"), "<SIDE>"),
                (str(root / "candidate"), "<SIDE>"),
            ]
        )
        ok, report = compare_trees(
            oracle_build,
            candidate_build,
            replacements,
            args.max_files,
            args.max_lines,
        )
        if oracle_code != candidate_code:
            ok = False
            report += f"\nconfigure exit differs: oracle={oracle_code} candidate={candidate_code}"
        if args.build and oracle_build_code != candidate_build_code:
            ok = False
            report += f"\nbuild exit differs: oracle={oracle_build_code} candidate={candidate_build_code}"
        if args.ctest:
            oracle_ctest_output = normalize(
                oracle_ctest_output.encode(), replacements
            ).decode("utf-8-sig", "replace")
            candidate_ctest_output = normalize(
                candidate_ctest_output.encode(), replacements
            ).decode("utf-8-sig", "replace")
            if oracle_ctest_code != candidate_ctest_code:
                ok = False
                report += f"\nctest exit differs: oracle={oracle_ctest_code} candidate={candidate_ctest_code}"
            if oracle_ctest_output != candidate_ctest_output:
                ok = False
                diff = difflib.unified_diff(
                    oracle_ctest_output.splitlines(),
                    candidate_ctest_output.splitlines(),
                    "oracle-ctest",
                    "candidate-ctest",
                    lineterm="",
                )
                report += "\nctest output differs:\n" + "\n".join(list(diff)[:80])
        if ok:
            passed += 1
            success = (
                candidate_code == 0
                and (not args.build or candidate_build_code == 0)
                and (not args.ctest or candidate_ctest_code == 0)
            )
            negative += int(not success)
            label = "PASS" if success else "MATCH-NONZERO"
            print(
                f"{label} {case_name} (configure={candidate_code}"
                + (f", build={candidate_build_code}" if args.build else "")
                + (f", ctest={candidate_ctest_code}" if args.ctest else "")
                + ")"
            )
        else:
            failed += 1
            print(f"FAIL {case_name}")
            reports.append(f"===== {case_name} =====\n{report}")
        (root / "oracle-configure.log").write_text(oracle_log, errors="replace")
        (root / "candidate-configure.log").write_text(candidate_log, errors="replace")
    print(f"{passed}/{passed + failed} project comparisons matched ({passed - negative} successful, {negative} nonzero)")
    if reports:
        print("\n" + "\n".join(reports))
    return 1 if failed else 0


def main() -> int:
    # Windows consoles commonly default to cp1252; replacement characters in
    # unified diffs must not prevent the report itself from being printed.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(errors="replace")
    parser = argparse.ArgumentParser()
    parser.add_argument("oracle", type=Path, nargs="?")
    parser.add_argument("candidate", type=Path, nargs="?")
    parser.add_argument("--oracle-tree", default="", help="original VM oracle build path")
    parser.add_argument("--candidate-tree", default="", help="original VM candidate build path")
    parser.add_argument("--source-tree", default="", help="original VM source path")
    parser.add_argument("--oracle-cmake", default="", help="oracle cmake executable path")
    parser.add_argument("--candidate-cmake", default="", help="candidate cmake executable path")
    parser.add_argument("--case-root", default="", help="tests/projects root for project mode")
    parser.add_argument("--work-root", default="", help="scratch root for project mode")
    parser.add_argument("--cases", nargs="+", default=[], help="project case paths relative to --case-root")
    parser.add_argument("--default-cases", action="store_true", help="use the representative NMake case set")
    parser.add_argument("--generator", default="NMake Makefiles")
    parser.add_argument("--cmake-arg", action="append", default=[], help="additional cmake configure argument")
    parser.add_argument("--build", action="store_true", help="also build generated project trees")
    parser.add_argument("--ctest", action="store_true", help="also run the matching ctest in each build tree")
    parser.add_argument("--ninja", default="ninja", help="ninja executable for Ninja project builds")
    parser.add_argument("--ninja-smoke", action="store_true", help="configure, build and ctest representative Windows-suitable cases with Ninja")
    parser.add_argument("--visual-studio", action="store_true", help="configure, build Debug/Release, ctest and tree-compare Visual Studio cases")
    parser.add_argument("--vs-generator", default="Visual Studio 17 2022", help="Visual Studio generator used by --visual-studio")
    parser.add_argument("--max-files", type=int, default=8)
    parser.add_argument("--max-lines", type=int, default=180)
    args = parser.parse_args()

    if args.ninja_smoke:
        args.generator = "Ninja"
        args.build = True
        args.ctest = True
        args.cases.extend(case for case in NINJA_SMOKE_CASES if case not in args.cases)
    if args.visual_studio:
        args.generator = "Visual Studio 17 2022"
        args.build = True
        args.ctest = True
        args.cases.extend(case for case in VISUAL_STUDIO_CASES if case not in args.cases)
    if args.default_cases:
        args.cases.extend(case for case in DEFAULT_CASES if case not in args.cases)
    if args.cases:
        if not args.case_root or not args.work_root or not args.oracle_cmake or not args.candidate_cmake:
            parser.error("project mode needs --case-root, --work-root, --oracle-cmake and --candidate-cmake")
        if args.visual_studio:
            return visual_studio_project_mode(args)
        return project_mode(args)

    if args.oracle is None or args.candidate is None:
        parser.error("existing-tree mode needs oracle and candidate directories")
    replacements = cmake_replacements(args.oracle_cmake, args.candidate_cmake)
    replacements.extend(
        [
            (args.oracle_tree, "<BUILD>"),
            (args.candidate_tree, "<BUILD>"),
            (args.source_tree, "<SOURCE>"),
        ]
    )
    ok, report = compare_trees(args.oracle, args.candidate, replacements, args.max_files, args.max_lines)
    print(report)
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
