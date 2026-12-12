#!/usr/bin/env bash
# Run from the repository root after cargo build --release --locked --bin cmake.
# Each invocation uses a fresh workspace and retains all logs, traces and trees.
set -euo pipefail
case "${1:-}" in
    ""|--configure-only|--with-reference) ;;
    *) echo "usage: $0 [--configure-only|--with-reference]" >&2; exit 2 ;;
esac
export CMAKE_RUST_VALIDATION="$(realpath "${CMAKE_RUST_VALIDATION:?set to the directory containing kitware, kitware-reference and llvm-project}")"
root=$CMAKE_RUST_VALIDATION
jobs=${JOBS:-4}
unset MAKEFLAGS CMAKE_RUST_DATA_ROOT CMAKE_RUST_ORACLE
mkdir -p target
# Freeze the runner before starting any long commands. Bash can otherwise
# resume reading a changed script at the old byte offset after Ninja exits.
if [[ ${BASH_SOURCE[0]} != "$PWD"/target/linux-gate-????????/runner.sh ]]; then
    work=$(mktemp -d "$PWD/target/linux-gate-XXXXXXXX")
    cp -- "${BASH_SOURCE[0]}" "$work/runner.sh"
    exec bash "$work/runner.sh" "$@"
fi
work=$(dirname -- "${BASH_SOURCE[0]}")
echo "Evidence in $work"
exec > >(tee "$work/run.log") 2>&1
check_pin() {
    git -C "$1" rev-parse HEAD
    test "$(git -C "$1" rev-parse HEAD)" = "$2"
    test -z "$(git -C "$1" status --porcelain --untracked-files=normal)"
}
check_pin "$root/llvm-project" 87f0227cb60147a26a1eeb4fb06e3b505e9c7261
check_pin "$root/kitware" 2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1
git rev-parse HEAD
git status --short
scripts/stage-prefix.sh "$work/rust"
candidate=$work/rust/bin/cmake
# The in-tree oracle treats Modules/ as part of the Kitware project.
# Stage both installations identically so backtrace paths, implicit module
# dependencies and the number of physical input paths are comparable.
mkdir -p "$work/oracle"/{bin,share}
install -m 755 "$root/kitware-reference/bin/"{cmake,ctest,cpack} "$work/oracle/bin/"
ln -s "$root/kitware" "$work/oracle/share/cmake-4.1"
oracle=$work/oracle/bin/cmake
cmp "$oracle" "$root/kitware-reference/bin/cmake"
sha256sum "$candidate" "$oracle" "$work/rust/bin/ctest"
"$oracle" --version
"$candidate" --version
ninja --version
/usr/bin/cc --version
# Expose host tools under a private PATH without the system CMake tools.
mkdir "$work/tools"
python3 - "$work/tools" <<'PY'
import os, pathlib, sys
for f in pathlib.Path('/usr/bin').iterdir():
    if f.name not in ('cmake','cmake-gui','ccmake','ctest','cpack') and f.is_file() and os.access(f,os.X_OK):
        (pathlib.Path(sys.argv[1])/f.name).symlink_to(f)
PY
export PATH="$work/rust/bin:$work/tools"
export LIT_OPTS="-j $jobs" CMAKE_BUILD_PARALLEL_LEVEL="$jobs"
echo "jobs=$jobs PATH=$PATH LIT_OPTS=$LIT_OPTS"
trace_candidate() {
    local log=$1 rc=0
    shift
    strace --seccomp-bpf -f -s 512 -e trace=execve,execveat -o "$log.trace" "$@" >"$log.log" 2>&1 || rc=$?
    tail -15 "$log.log"
    python3 - "$log.trace" "$candidate" <<'PY'
import pathlib, re, sys
paths=set()
with open(sys.argv[1]) as f:
    for line in f:
        m=re.search(r'execve(?:at\([^,]+, |\()"([^"]+)"',line)
        if m and pathlib.Path(m[1]).name=='cmake':
            paths.add(m[1])
print('cmake exec paths:', sorted(paths))
if paths - {sys.argv[2]}:
    sys.exit('unexpected cmake invocation, inspect trace')
PY
    return "$rc"
}
compare() {
    local d=$1 source=$2
    shift 2
    mkdir -p "$d"/{o,c}
    local args=(-S "$source" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_EXPORT_COMPILE_COMMANDS=ON "$@")
    printf '%q ' "${args[@]}" > "$d/args.txt"
    PATH="$work/oracle/bin:$work/tools" "$oracle" -B "$d/o/build" "${args[@]}" > "$d/oracle.log" 2>&1
    trace_candidate "$d/configure" "$candidate" -B "$d/c/build" "${args[@]}"
    python3 - "$d" "$oracle" "$candidate" <<'PY'
from pathlib import Path
import json,sys
sys.path.insert(0,'scripts')
import treediff
d=Path(sys.argv[1])
def tree(side,tool):
    build=d/side/'build'
    return treediff.gather(build,treediff.normalizer(build,Path(tool)))
o,c=tree('o',sys.argv[2]),tree('c',sys.argv[3])
keys=sorted(o.keys()|c.keys())
diff=[k for k in keys if o.get(k)!=c.get(k)]
report=dict(oracle=len(o),candidate=len(c),compared=len(keys),differences=diff)
(d/'comparison.json').write_text(json.dumps(report,indent=2)+'\n')
print(d,report)
for k in diff[:10]:
    for line in treediff.describe_diff(k,o.get(k),c.get(k)):
        print(line[:500])
PY
}
llvm=$work/llvm
compare "$llvm" "$root/llvm-project/llvm" -DCMAKE_C_COMPILER=/usr/bin/cc -DCMAKE_CXX_COMPILER=/usr/bin/c++ \
    -DLLVM_ENABLE_PROJECTS=clang -DLLVM_TARGETS_TO_BUILD=X86 -DLLVM_INCLUDE_BENCHMARKS=OFF
kit=$work/kitware
compare "$kit" "$root/kitware"
python3 scripts/compare-ninja-graph.py "$work"
build_side() {
    local side=$1
    local bin=$work/rust/bin
    if [[ $side == o ]]; then bin=$work/oracle/bin; fi
    local PATH="$bin:$work/tools"
    local lb="$llvm/$side/build" kb="$kit/$side/build"
    local ld="$llvm/$side" kd="$kit/$side"
    echo "Building $side with $(command -v cmake)"
    if [[ $side == c ]]; then
        trace_candidate "$ld/clang" ninja -C "$lb" -j "$jobs" clang
        trace_candidate "$ld/check-clang" ninja -C "$lb" -j "$jobs" check-clang
        trace_candidate "$kd/build" ninja -C "$kb" -j "$jobs"
    else
        ninja -C "$lb" -j "$jobs" clang > "$ld/clang.log" 2>&1
        ninja -C "$lb" -j "$jobs" check-clang > "$ld/check-clang.log" 2>&1
        ninja -C "$kb" -j "$jobs" > "$kd/build.log" 2>&1
    fi
    # The test suite intentionally exercises the newly built Kitware binaries.
    "$root/kitware-reference/bin/ctest" --test-dir "$kb" -N > "$kd/inventory.log"
    grep -E 'Test +#[0-9]+:' "$kd/inventory.log" > "$kd/test-names.txt"
    "$root/kitware-reference/bin/ctest" --test-dir "$kb" -j "$jobs" --output-on-failure > "$kd/ctest.log" 2>&1 || { tail -40 "$kd/ctest.log"; exit 1; }
    tail -12 "$kd/ctest.log"
    grep -E '^(Total Discovered Tests:|  (Passed|Skipped|Unsupported|Expectedly Failed|Failed) *:)' "$ld/check-clang.log" > "$ld/lit-counts.txt"
    grep -q '^  Passed ' "$ld/lit-counts.txt"
    cat "$ld/lit-counts.txt"
    grep 'tests passed, .* tests failed out of' "$kd/ctest.log" > "$kd/ctest-counts.txt"
    ninja -C "$lb" -j "$jobs" clang | tee "$ld/rebuild.log"
    ninja -C "$kb" -j "$jobs" | tee "$kd/rebuild.log"
    grep -Fxq 'ninja: no work to do.' "$ld/rebuild.log"
    grep -Fxq 'ninja: no work to do.' "$kd/rebuild.log"
}
if [[ ${1:-} != --configure-only ]]; then
    build_side c
    if [[ ${1:-} == --with-reference ]]; then
        build_side o
        diff -u "$llvm/"{o,c}/lit-counts.txt
        diff -u "$kit/"{o,c}/test-names.txt
        diff -u "$kit/"{o,c}/ctest-counts.txt
    fi
fi
for project in "$llvm" "$kit"; do
    python3 -c 'import json,sys; sys.exit(bool(json.load(open(sys.argv[1]))["differences"]))' "$project/comparison.json"
done
