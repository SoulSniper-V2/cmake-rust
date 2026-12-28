#!/usr/bin/env python3
"""Project-mode differential test: configure (and optionally build/test) a
project with the pinned Kitware CMake 4.1.0 oracle and with the candidate,
then compare stdout/stderr/exit code and the generated files byte-for-byte
after normalizing tool paths.

Each case is a directory under tests/projects/<area>/<case>/ containing a
CMakeLists.txt (and sources). Optional files in the case directory:
  args.txt     extra configure arguments, one per line
  generator.txt  the generator to configure with (default: Ninja)
  build.txt    if present, run `<make-program>` after configure and compare
               the build exit code and the set of produced files
  build-content.txt  optional build-tree-relative files whose post-build
               bytes are compared as text
  rebuild.txt  optional rebuild scenarios, one per line.  `touch <path>`
               touches a source file, `touch-build <path>` a build file,
               `rm-build <path>` removes a build file, `target <name>` and
               `config <name>` select later build invocations, and `build`
               only re-runs the selected build.  After every operation the
               verbose serial build output and a final no-op rebuild are
               compared.
  ctest.txt    if present, run the oracle's ctest in both trees and compare
               the pass/fail summary; its lines are extra ctest arguments
  requires-swift.txt
               skip the case on both sides unless --swift-compiler or a
               swiftc on PATH is available; the compiler's directory is put
               first in the identical oracle/candidate environments
  generated-files.txt
               optional build-tree-relative files produced during generation
               (typically file(GENERATE) outputs) whose bytes are compared
Generated files compared (when present on either side): every *.ninja file
(build.ninja and CMakeFiles/rules.ninja, plus the Ninja Multi-Config
build-<Config>.ninja, CMakeFiles/impl-<Config>.ninja and common.ninja),
CMakeCache.txt (with volatile entries dropped), CTestTestfile.cmake,
cmake_install.cmake (all directories), CMakeFiles/clean_additional.cmake,
compile_commands.json, AutogenInfo.json, AutoRcc_*_Info.json, *DependInfo.json, *.cps,
TargetDirectories.txt, Labels.json/Labels.txt, InstallScripts.json, Android.mk-style `*.mk` exports, every file under
CMakeFiles/Export/ (install-tree export files), and extra generator project
files (*.cbp, *.workspace, *.project, .project, .cproject, .kateproject*,
*.sublime-project, .settings/*), and Xcode project, scheme and workspace files.

Usage: scripts/projdiff.py [--candidate PATH] [--oracle PATH] [--generator NAME] [-j N] [-v] [--keep DIR] [cases...]
"""
import argparse
import json
import concurrent.futures
import difflib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.dont_write_bytecode = True
from treediff import canonical_fileapi_target, sort_fileapi_dependencies
from difftest import DATA_ROOT, DATA_ROOT_ALIASES, ORACLE, ROOT, TEST_PATH
OPENWATCOM = Path("/tmp/cmake-rust-validation.hSLgEZHR/toolchains/openwatcom")
FILE_API = False
VOLATILE_CACHE = re.compile(
    r"^(CMAKE_COMMAND|CMAKE_CTEST_COMMAND|CMAKE_CPACK_COMMAND|CMAKE_ROOT|CMAKE_CACHEFILE_DIR"
    r"|CMAKE_PLATFORM_INFO_INITIALIZED)[:=]")


# Synthetic C++ module target names hash the importing directory's absolute
# binary directory (cmGeneratorTarget::DiscoverSyntheticTargets), which also
# differs between the two work directories.  RunCMake.CXXModules compares the
# exact names from identical build paths.
SYNTH_NAME = re.compile(r"(?:@|\.40)synth_[0-9a-f]{12}")
# cmGeneratorTarget::GetFamilyName hashes the same directory.
FAMILY_NAME = re.compile(r'("family-name" : "[^"@]*@)[0-9a-f]{12}"')


def normalize(text, work, binary, oracle):
    text = text.replace(str(work), "<WORK>")
    text = text.replace(str(binary.parent.parent), "<PREFIX>")
    for root in sorted(DATA_ROOT_ALIASES, key=len, reverse=True):
        text = text.replace(root, "<ROOT>")
    text = text.replace(str(OPENWATCOM), "<OPENWATCOM>")
    text = text.replace(str(oracle.parent.parent), "<PREFIX>")
    # CMP0116 internal depfile names hash the absolute depfile path, which
    # differs between the two work directories.
    text = re.sub(r"CMakeFiles/d/[0-9a-f]{64}\.d", "CMakeFiles/d/<SHA256>.d", text)
    text = SYNTH_NAME.sub(lambda m: m.group(0)[:-12] + "<HASH>", text)
    text = FAMILY_NAME.sub(r'\1<HASH>"', text)
    # try_compile scratch directories and generated test targets carry random
    # names (mkdtemp / cmSystemTools::RandomNumber).
    text = re.sub(r"TryCompile-[0-9A-Za-z]+", "TryCompile-<RAND>", text)
    # A long command's script holds absolute paths, and so does its hash.
    text = re.sub(r"(?m)^(  COMMAND = /bin/sh \S+\.sh) [0-9a-f]{16}$", r"\1 <HASH>", text)
    text = re.sub(r"cmTC_[0-9a-f]+", "cmTC_<RAND>", text)
    # Configure-log compiler output mentions gcc/nvcc temporary files.
    text = re.sub(r"/tmp/cc[A-Za-z0-9]{6}\.", "/tmp/cc<TMP>.", text)
    text = re.sub(r"tmpxft_[0-9a-f]+", "tmpxft_<TMP>", text)
    text = re.sub(r"/tmp/TemporaryDirectory\.[A-Za-z0-9]+", "/tmp/TemporaryDirectory.<RAND>", text)
    return text


def normalize_configure_log(text):
    """Normalize inherently parallel try-compile build output in configure logs."""
    text = re.sub(r"(?m)\[\d+/\d+\]", "[N/N]", text)
    lines = text.split("\n")
    out = []
    compile_line = re.compile(r"^(\s*)\[N/N\].*\s-c(?:\s|$)")
    i = 0
    while i < len(lines):
        match = compile_line.match(lines[i])
        if not match:
            out.append(lines[i])
            i += 1
            continue
        indent = match.group(1)
        j = i
        group = []
        while j < len(lines):
            next_match = compile_line.match(lines[j])
            if not next_match or next_match.group(1) != indent:
                break
            group.append(lines[j])
            j += 1
        out.extend(sorted(group))
        i = j
    return "\n".join(out)


def gather(build_dir):
    files = {}
    if not build_dir.exists():
        return files
    for path in sorted(build_dir.rglob("*")):
        rel = path.relative_to(build_dir).as_posix()
        if "CMakeFiles/CMakeScratch" in rel or "/4.1.0/" in rel or rel.startswith("CMakeFiles/4.1.0"):
            continue
        name = path.name
        if path.is_symlink():
            # Apple bundle/framework layouts create symlinks at generate
            # time (Versions/Current, content folder links); compare their
            # targets.
            files[rel] = "symlink -> " + os.readlink(path)
            continue
        if not path.is_file():
            continue
        if (name.endswith(".ninja") or name in ("CMakeCache.txt", "CTestTestfile.cmake", "clean_additional.cmake",
                     "cmake_install.cmake", "compile_commands.json", "CMakeConfigureLog.yaml",
                     "FortranDependInfo.json", "CXXDependInfo.json",
                     "AutogenInfo.json", "InstallScripts.json", "TargetDirectories.txt",
                     "Labels.json", "Labels.txt",
                     # Unix Makefiles generator output.
                     "Makefile", "Makefile2", "Makefile.cmake", "build.make", "flags.make",
                     "link.txt", "relink.txt", "DependInfo.cmake", "depend.make",
                     "compiler_depend.make", "compiler_depend.ts", "progress.make",
                     "progress.marks", "cmake_clean.cmake", "cmake_clean_target.cmake",
                     "cmake.check_cache", "cmake_directory_clean.cmake", "CMakeDirectoryInformation.cmake")
                or (name.startswith("AutoRcc_") and name.endswith("_Info.json"))
                or name.endswith((".mk", ".cps", "_build_database.json.in", ".gpj", ".bod", ".int", ".tgt"))
                or (".dir/" in rel and name.endswith((".sh", ".bat")))
                or name == "project.pbxproj" or name.endswith((".xcscheme", ".xcworkspacedata", ".xcsettings"))
                or rel.startswith("CMakeFiles/Export/")
                # Extra generator outputs (CodeBlocks, CodeLite, Eclipse CDT4,
                # Kate, Sublime Text 2).
                # Bundle Info.plist, generated module definitions and the
                # __create_def object lists written at generate time.
                or name.endswith((".plist", ".def", ".def.objs"))
                or name.endswith((".cbp", ".workspace", ".project", ".cproject", ".sublime-project"))
                or name.startswith(("cmake_pch", "unity_", ".kateproject", "copy_idb_pdb_")) or rel.startswith(".settings/")):
            files[rel] = path.read_text(errors="replace")
    return files


def sort_makefile2_target_depends(text):
    """Sort each run of consecutive `<target>/all: <dependency>` or
    `<target>/codegen: <dependency>` lines that share one target in a
    CMakeFiles/Makefile2.  cmGlobalUnixMakefileGenerator3 writes both through
    cmTargetDependSet, whose cmTargetDepend::operator< orders by
    cmGeneratorTarget pointer value, so their order changes between runs of
    Kitware's own CMake; everything else in the file stays compared as is."""
    lines = text.split("\n")
    out, i = [], 0
    pattern = re.compile(r"^(\S+/(?:all|codegen)): \S+$")
    while i < len(lines):
        m = pattern.match(lines[i])
        if not m:
            out.append(lines[i])
            i += 1
            continue
        j = i
        while j < len(lines) and pattern.match(lines[j]) and pattern.match(lines[j]).group(1) == m.group(1):
            j += 1
        out.extend(sorted(lines[i:j]))
        i = j
    return "\n".join(out)


# cmGlobalXCodeGenerator::GetObjectId hashes keyed objects and uses CFUUIDCreate
# for unkeyed ones. Identify the random IDs by configuring Kitware twice at
# the same path. SortXCodeObjects also orders each section by those IDs.
PBX_ID = re.compile(r"\b[0-9A-F]{24}\b")
PBX_RECORD = re.compile(r"^\t\t([0-9A-F]{24}) (?:/\*.*?\*/ )?= \{", re.M)
PBX_SECTION = re.compile(r"(^/\* Begin [^\n]+ section \*/\n)(.*?)(?=^/\* End )", re.M | re.S)
PBX_ROOT = re.compile(r"^\trootObject = ([0-9A-F]{24})\b", re.M)


def pbx_records(section):
    locations = list(PBX_RECORD.finditer(section))
    for index, location in enumerate(locations):
        end = locations[index + 1].start() if index + 1 < len(locations) else len(section)
        yield location[1], section[location.start():end]


def pbx_ids(text):
    return {match[1] for match in PBX_RECORD.finditer(text)}


def normalize_pbx(text, stable):
    records = {
        identifier: contents
        for section in PBX_SECTION.finditer(text)
        for identifier, contents in pbx_records(section[2])
    }
    root = PBX_ROOT.search(text)
    if root is None or root[1] not in records or len(records) != len(pbx_ids(text)):
        return text, {}

    # Assign numbers by first reference from the project object. Attribute
    # order and reference order are preserved in each record.
    ids, visited = {}, set()

    def visit(identifier):
        todo = [identifier]
        while todo:
            current = todo.pop()
            if current in visited:
                continue
            visited.add(current)
            if current not in stable:
                ids[current] = f"<UUID{len(ids):05}>"
            todo.extend(reversed([
                value for value in PBX_ID.findall(records[current])
                if value in records and value != current
            ]))

    visit(root[1])

    def replace_id(match):
        return ids.get(match[0], match[0])

    # Unreferenced objects can appear in the file. Match them by their
    # attributes and by the references already reached from the project.
    def unreferenced_key(identifier):
        return PBX_ID.sub(lambda m: ids.get(m[0], "<UUID>") if m[0] in records
                          and m[0] not in stable else m[0], records[identifier])

    for identifier in sorted(records.keys() - visited, key=unreferenced_key):
        visit(identifier)

    def replace_section(match):
        section = match[2]
        first = PBX_RECORD.search(section)
        if first is None:
            return match[0]
        ordered = sorted(pbx_records(section), key=lambda pair: ids.get(pair[0], pair[0]))
        return match[1] + section[:first.start()] + "".join(
            PBX_ID.sub(replace_id, record) for _, record in ordered
        )

    normalized = PBX_SECTION.sub(replace_section, text)
    normalized = PBX_ROOT.sub(lambda match: PBX_ID.sub(replace_id, match[0]), normalized)
    return normalized, ids


def normalize_xcode_trees(oracle, repeat, candidate):
    for key, expected in list(oracle.items()):
        if not key.endswith(".xcodeproj/project.pbxproj") or key not in repeat:
            continue
        stable = pbx_ids(expected) & pbx_ids(repeat[key])
        for side in (oracle, candidate):
            if key not in side:
                continue
            side[key], ids = normalize_pbx(side[key], stable)
            project = key.removesuffix("/project.pbxproj")
            for path, text in list(side.items()):
                if path.startswith(project + "/") and path.endswith(".xcscheme"):
                    side[path] = re.sub(
                        r'(?<=BlueprintIdentifier = ")[0-9A-F]{24}(?=")',
                        lambda match: ids.get(match[0], match[0]), text,
                    )
                elif path == "file:CMakeCache.txt":
                    side[path] = re.sub(
                        r"(?m)(^.+_GUID_CMAKE:INTERNAL=)([0-9A-F]{24})$",
                        lambda match: match[1] + ids.get(match[2], match[2]), text,
                    )


def xcode_tree_file(key):
    return (".xcodeproj/" in key or ".xcworkspace/" in key) and key.endswith(
        ("project.pbxproj", ".xcscheme", ".xcworkspacedata", ".xcsettings")
    )


def produced_files(build):
    files = (p.relative_to(build) for p in build.rglob("*")
             if p.is_file() and "CMakeFiles" not in p.parts and not p.name.startswith(".ninja"))
    # The names of the file API replies contain a hash of their contents.
    return "\n".join(sorted(p.as_posix() for p in files if p.parts[:2] != (".cmake", "api")))


def build_invocation(generator, build, target="", config="", verbose=False):
    if generator == "Watcom WMake":
        # WMake has neither GNU make's -C directory selection nor parallel
        # jobs.  It is invoked in the build directory by run_build below.
        command = ["wmake", "-f", "Makefile"]
        if verbose:
            command.append("VERBOSE=1")
        if target:
            command.append(target)
    elif generator == "Xcode":
        command = ["xcodebuild", "-configuration", config or "Debug",
                   "-jobs", "1" if verbose else "4"]
        if target:
            command += ["-target", target]
    elif generator in ("Unix Makefiles", "MinGW Makefiles"):
        command = ["make", "-C", str(build)]
        if verbose:
            command += ["-j1", "VERBOSE=1"]
        else:
            command += ["-j4"]
        if target:
            command.append(target)
    else:
        command = ["ninja", "-C", str(build)]
        if verbose:
            command += ["-j1", "-v"]
        else:
            command += ["-j4"]
        if generator == "Ninja Multi-Config" and config:
            command += ["-f", f"build-{config}.ninja"]
        if target:
            command.append(target)
    return command


def run_build(generator, build, env, work, target="", config="", verbose=False):
    cwd = build if generator in ("Watcom WMake", "Xcode") else work
    return subprocess.run(build_invocation(generator, build, target, config, verbose),
                          cwd=cwd, env=env, capture_output=True, timeout=1800)


def record_build(result, key, proc, build):
    result[f"{key}.exit"] = str(proc.returncode)
    result[f"{key}.stdout"] = proc.stdout.decode(errors="replace")
    result[f"{key}.stderr"] = proc.stderr.decode(errors="replace")
    result[f"{key}.outputs"] = produced_files(build)


def safe_child(root, relative):
    path = Path(relative)
    if path.is_absolute() or ".." in path.parts:
        raise ValueError(f"unsafe rebuild path {relative!r}")
    return root / path


def wait_next_second():
    now = time.time()
    wait = int(now) + 1.02 - now
    if wait > 0:
        time.sleep(wait)


def touch_rebuild_path(path, coarse_mtime=False):
    if coarse_mtime:
        # WMake compares file times with one-second resolution.  Advance past
        # the current second before touching so the touched input is strictly
        # newer than prior build products, and advance again afterwards so
        # products remade by the next build are strictly newer than the input.
        wait_next_second()
    else:
        # Get past the clock tick in which the previous build ended.
        time.sleep(0.02)
    path.touch()
    if coarse_mtime:
        wait_next_second()


def run_rebuild_scenarios(result, case, generator, build, env, work, src):
    # A verbose serial build is deterministic and its output is effectively
    # the rebuild command list (plus the shell's own tracing/output).
    proc = run_build(generator, build, env, work, verbose=True)
    record_build(result, "rebuild.initial-noop", proc, build)
    coarse_mtime = generator == "Watcom WMake"
    target, config = "", ""
    step = 0
    for raw in (case / "rebuild.txt").read_text().splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        op, _, argument = line.partition(" ")
        argument = argument.strip()
        if op == "target":
            target = argument
            continue
        if op == "config":
            config = argument
            continue
        step += 1
        if op == "touch":
            touch_rebuild_path(safe_child(src, argument), coarse_mtime)
        elif op == "touch-src":
            touch_rebuild_path(safe_child(src, argument), coarse_mtime)
        elif op == "touch-build":
            touch_rebuild_path(safe_child(build, argument), coarse_mtime)
        elif op == "rm-build":
            safe_child(build, argument).unlink()
        elif op != "build":
            raise ValueError(f"unknown rebuild operation {op!r} in {case}")
        proc = run_build(generator, build, env, work, target, config, verbose=True)
        record_build(result, f"rebuild.step{step}-{op}", proc, build)
    proc = run_build(generator, build, env, work, target, config, verbose=True)
    record_build(result, "rebuild.final-noop", proc, build)


def run_side(binary, case, work, oracle, *, configure_only=False):
    src = work / "src"
    shutil.copytree(case, src, symlinks=True)
    build = work / "build"
    args = []
    args_file = case / "args.txt"
    if args_file.exists():
        args = [line for line in args_file.read_text().splitlines() if line.strip()]
    path = TEST_PATH
    if (case / "requires-swift.txt").exists() and getattr(run_side, "swift_compiler", None):
        path = f"{Path(getattr(run_side, 'swift_compiler')).parent}:{path}"
    env = {
        "PATH": path,
        "HOME": str(work),
        "LANG": "C",
        "LC_ALL": "C",
        "CMAKE_RUST_DATA_ROOT": DATA_ROOT,
        # Lets the whole suite run with the candidate's optional check cache.
        **{k: v for k, v in os.environ.items() if k.startswith("CMAKE_RUST_CHECK_CACHE")},
    }
    # fileapi.txt lists file-API query kinds (e.g. codemodel-v2) to request.
    fileapi_file = case / "fileapi.txt"
    kinds = fileapi_file.read_text().split() if fileapi_file.exists() else []
    if FILE_API and not kinds:
        kinds = ["codemodel-v2", "cache-v2", "cmakeFiles-v1", "toolchains-v1"]
    if kinds:
        query = build / ".cmake/api/v1/query"
        query.mkdir(parents=True)
        for kind in kinds:
            (query / kind).touch()
    generator_file = case / "generator.txt"
    cli_generator = getattr(run_side, "generator", None)
    generator = generator_file.read_text().strip() if generator_file.exists() else (cli_generator or "Ninja")
    if generator == "Green Hills MULTI":
        toolset = ROOT / "tests/toolchains/ghs-fake"
        args.extend([
            "-T", "comp_202415",
            f"-DGHS_TOOLSET_ROOT={toolset}",
            f"-DGHS_OS_ROOT={toolset}",
            f"-DCMAKE_C_COMPILER={toolset}/comp_202415/ccarm",
            f"-DCMAKE_CXX_COMPILER={toolset}/comp_202415/cxarm",
        ])
    if generator == "Watcom WMake":
        wmake = OPENWATCOM / "binl64" / ("wmake.exe" if os.name == "nt" else "wmake")
        if not wmake.is_file():
            return {"skipped": "Open Watcom toolchain unavailable"}
        env.update({
            "WATCOM": str(OPENWATCOM),
            "EDPATH": str(OPENWATCOM / "eddat"),
            "INCLUDE": str(OPENWATCOM / "lh"),
            "PATH": os.pathsep.join([
                str(OPENWATCOM / "binl64"), str(OPENWATCOM / "binl"), "/usr/bin", "/bin"
            ]),
        })
    proc = subprocess.run([str(binary), "-S", str(src), "-B", str(build), "-G", generator, *args],
                          cwd=work, env=env, capture_output=True, timeout=600)
    result = {
        "configure.exit": str(proc.returncode),
        "configure.stdout": re.sub(r"\(\d+\.\ds\)", "(Xs)", proc.stdout.decode(errors="replace")),
        "configure.stderr": proc.stderr.decode(errors="replace"),
    }
    generated_file = case / "generated-files.txt"
    if generated_file.exists():
        for rel in generated_file.read_text().splitlines():
            if rel.strip():
                path = safe_child(build, rel.strip())
                result[f"generated:{rel.strip()}"] = path.read_text(errors="replace") if path.exists() else "<missing>"
    for rel, text in gather(build).items():
        if rel == "CMakeCache.txt":
            text = "\n".join(line for line in text.splitlines() if not VOLATILE_CACHE.match(line))
            text = re.sub(r"# It was generated by CMake: .*", "# It was generated by CMake: <CMAKE>", text)
        if rel == "CMakeFiles/Makefile2":
            text = sort_makefile2_target_depends(text)
        if rel == "CMakeFiles/CMakeConfigureLog.yaml":
            text = normalize_configure_log(text)
        result[f"file:{rel}"] = text
    reply = build / ".cmake/api/v1/reply"
    if reply.is_dir():
        # Reply objects are named by content hash: key them by kind and name,
        # and hide the hashed references between them.
        for path in sorted(reply.glob("*.json")):
            if path.name.startswith("index-"):
                continue
            key = re.sub(r"-[0-9a-f]{20}\.json$", "", path.name)
            # A failed generation writes its index as error-<timestamp>.json:
            # cmFileAPI::WriteReplies passes ComputeSuffixTime to WriteJsonFile.
            # That name is genuinely time-derived, unlike the content hashes
            # used for a successful reply.
            key = re.sub(r"^error-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{4}\.json$",
                         "error-<TIME>.json", key)
            # Byte-compare the text (jsoncpp's layout included); only the
            # hashed references between reply objects are hidden.
            text = path.read_text()
            if key.startswith("target-"):
                text = canonical_fileapi_target(text) if FILE_API else sort_fileapi_dependencies(text)
            result[f"fileapi:{key}"] = re.sub(r'"jsonFile" ?: "[^"]*"', '"jsonFile" : "<HASH>"', text)
    if not configure_only and (case / "build.txt").exists() and proc.returncode == 0:
        b = run_build(generator, build, env, work)
        result["build.exit"] = str(b.returncode)
        result["build.outputs"] = produced_files(build)
        content_file = case / "build-content.txt"
        if content_file.exists():
            for rel in content_file.read_text().splitlines():
                if rel.strip():
                    path = safe_child(build, rel.strip())
                    result[f"build-content:{rel.strip()}"] = path.read_text(errors="replace") if path.exists() else "<missing>"
        if b.returncode == 0 and (case / "rebuild.txt").exists():
            run_rebuild_scenarios(result, case, generator, build, env, work, src)
        # The merged build databases at the top of the build tree.
        for merged in sorted(build.glob("build_database*.json")):
            result[f"file:{merged.name}"] = merged.read_text()
        # Compare the actual module edges, not just the final binary names.
        for tdi in build.rglob("*DependInfo.json"):
            for path in tdi.parent.rglob("*"):
                scan_dep = path.suffix == ".d" and ("-pp." in path.name or path.name.endswith(".ddi.d"))
                if (path.name in ("Fortran.dd", "FortranModules.json", "CXX.dd", "CXXModules.json",
                                  "CXX_build_database.json")
                        or path.suffix in (".ddi", ".modmap") or scan_dep):
                    result[f"file:{path.relative_to(build)}"] = path.read_text()
    if not configure_only and (case / "ctest.txt").exists() and proc.returncode == 0:
        ctest_args = ["-C", "Debug"] if generator == "Xcode" else []
        ctest_args.extend(line for line in (case / "ctest.txt").read_text().splitlines() if line.strip())
        t = subprocess.run([str(oracle.parent / "ctest"), "--test-dir", str(build), *ctest_args], cwd=work, env=env,
                           capture_output=True, timeout=1800)
        summary = [line for line in t.stdout.decode(errors="replace").splitlines()
                   if "tests passed" in line or "Passed" in line or "Failed" in line]
        result["ctest"] = re.sub(r"\s+[\d.]+ sec", "", "\n".join(summary))
    return {SYNTH_NAME.sub(lambda m: m.group(0)[:-12] + "<HASH>", key): normalize(value, work, binary, oracle)
            for key, value in result.items()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--candidate", type=Path, default=ROOT / "target/release/cmake")
    parser.add_argument("--swift-compiler", type=Path,
                        help="swiftc used by requires-swift.txt cases (default: search PATH)")
    parser.add_argument("--oracle", type=Path, default=ORACLE)
    parser.add_argument("--generator", default=None,
                        help="generator for cases without generator.txt (default: Ninja)")
    parser.add_argument("-j", type=int, default=4)
    parser.add_argument("-v", action="store_true")
    parser.add_argument("--file-api", action="store_true",
                        help="request the file API's replies from every case")
    parser.add_argument("cases", nargs="*")
    args = parser.parse_args()
    global FILE_API
    FILE_API = args.file_api
    oracle = args.oracle.absolute()
    # Stage the candidate as <prefix>/bin/cmake (with the oracle's ctest and
    # cpack beside it) so tool paths normalize identically on both sides.
    stage = Path(tempfile.mkdtemp(prefix="projdiff.stage.")) / "bin"
    stage.mkdir(parents=True)
    shutil.copy2(args.candidate.resolve(), stage / "cmake")
    for tool in ("ctest", "cpack"):
        (stage / tool).symlink_to(oracle.parent / tool)
    share = stage.parent / "share" / "cmake-4.1"
    share.mkdir(parents=True)
    for sub in ("Modules", "Templates"):
        (share / sub).symlink_to(Path(DATA_ROOT) / sub)
    args.candidate = stage / "cmake"
    run_side.generator = args.generator
    swift_compiler = args.swift_compiler or (Path(shutil.which("swiftc")) if shutil.which("swiftc") else None)
    run_side.swift_compiler = swift_compiler.resolve() if swift_compiler else None
    roots = [Path(c) for c in args.cases] or [ROOT / "tests/projects"]
    cases = []
    for root in roots:
        if (root / "CMakeLists.txt").exists():
            cases.append(root.resolve())
        else:
            cases += sorted(p.parent.resolve() for p in root.rglob("CMakeLists.txt")
                            if not any((q / "CMakeLists.txt").exists() for q in p.parent.parents
                                       if q in [r.resolve() for r in roots] and q != p.parent and False))
    # Keep only top-level case directories (skip nested subdirectory CMakeLists).
    tops = []
    for case in cases:
        if not any(case != other and case.is_relative_to(other) for other in cases):
            tops.append(case)

    skipped = [case for case in tops if (case / "requires-swift.txt").exists() and not run_side.swift_compiler]
    for case in skipped:
        name = case.relative_to(ROOT) if case.is_relative_to(ROOT) else case
        print(f"SKIP {name} (no swiftc)")
    tops = [case for case in tops if case not in skipped]

    def one(case):
        generator_file = case / "generator.txt"
        generator = generator_file.read_text().strip() if generator_file.exists() else args.generator
        if generator == "Xcode":
            # Keyed PBX IDs hash source and build paths. Configure each side
            # at the identical real path to preserve those IDs verbatim.
            with tempfile.TemporaryDirectory(prefix="projdiff-xcode-") as directory:
                work = Path(directory).resolve() / "case"
                expected = run_side(oracle, case, work, oracle)
                if any(xcode_tree_file(key) for key in expected):
                    shutil.rmtree(work)
                    repeat = run_side(oracle, case, work, oracle, configure_only=True)
                else:
                    repeat = {}
                shutil.rmtree(work)
                actual = run_side(args.candidate.resolve(), case, work, oracle)
                normalize_xcode_trees(expected, repeat, actual)
                return case, expected, actual

        # Equal-length prefixes keep path-derived output comparable; no dots,
        # so a random suffix cannot spell "<name>.c.o" for cases that regex
        # over compiler output (try_compile/try_run_output_variable).
        with tempfile.TemporaryDirectory(prefix="projdiff-o-") as a, tempfile.TemporaryDirectory(prefix="projdiff-c-") as b:
            wa, wb = Path(a).resolve(), Path(b).resolve()
            expected = run_side(oracle, case, wa, oracle)
            actual = run_side(args.candidate.resolve(), case, wb, oracle)
            # Normalize work dirs to the same placeholder already.
            return case, expected, actual

    failures = tree_count = tree_passes = 0
    with concurrent.futures.ThreadPoolExecutor(args.j) as pool:
        for case, expected, actual in pool.map(one, tops):
            name = case.relative_to(ROOT) if case.is_relative_to(ROOT) else case
            keys = sorted(set(expected) | set(actual))
            bad = [k for k in keys if expected.get(k) != actual.get(k)]
            if any(xcode_tree_file(key) for key in expected):
                tree_count += 1
                tree_passes += not any(xcode_tree_file(key) for key in bad)
            if not bad:
                print(f"PASS {name}")
                continue
            failures += 1
            print(f"FAIL {name} ({len(bad)} differing: {', '.join(bad[:6])}{'...' if len(bad) > 6 else ''})")
            if args.v:
                for key in bad:
                    print(f"  --- {key}")
                    diff = difflib.unified_diff((expected.get(key) or "<missing>").splitlines(),
                                                (actual.get(key) or "<missing>").splitlines(),
                                                "oracle", "candidate", lineterm="", n=1)
                    for line in list(diff)[:40]:
                        print("    " + line)
    suffix = f", {len(skipped)} skipped" if skipped else ""
    if tree_count:
        print(f"Xcode trees: {tree_passes}/{tree_count} matched")
    print(f"{len(tops) - failures}/{len(tops)} passed{suffix}")
    shutil.rmtree(stage.parent, ignore_errors=True)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
