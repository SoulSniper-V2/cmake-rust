#!/usr/bin/env bash
# Exercise the Rust extension in a fresh tree so the original evidence stays intact.
set -euo pipefail
root=$(realpath "${CMAKE_RUST_VALIDATION:?set the pinned checkout directory}")
src=$root/llvm-project
test "$(git -C "$src" rev-parse HEAD)" = 87f0227cb60147a26a1eeb4fb06e3b505e9c7261
test -z "$(git -C "$src" status --porcelain)"
mkdir -p target
work=$(mktemp -d "$PWD/target/llvm-origin-XXXXXXXX")
echo "Evidence in $work"
scripts/stage-prefix.sh "$work/rust"
export PATH="$work/rust/bin:/usr/bin:/bin"
unset CMAKE_RUST_DATA_ROOT CMAKE_RUST_ORACLE MAKEFLAGS
sha256sum "$work/rust/bin/cmake" | tee "$work/sha256"
build=$work/build
configure() {
    "$work/rust/bin/cmake" -S "$src/llvm" -B "$build" -G Ninja \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=/usr/bin/cc -DCMAKE_CXX_COMPILER=/usr/bin/c++ \
        -DLLVM_ENABLE_PROJECTS=clang -DLLVM_TARGETS_TO_BUILD=X86 -DLLVM_INCLUDE_BENCHMARKS=OFF \
        -DCMAKE_EXPORT_COMPILE_COMMANDS=ON "$@"
}
configure --explain LLVMSupport -D_GNU_SOURCE > "$work/definition.log" 2>&1
grep -F 'llvm/cmake/config-ix.cmake:90 (add_compile_definitions)' "$work/definition.log"
cp "$build/compile_commands.json" "$work/first.json"
inc="-I$src/third-party/unittest/googletest/include"
opt=-Wno-suggest-override
check_interface() {
    local log=$work/$1.log
    configure --explain SupportTests "$2" > "$log" 2>&1
    grep -Fx '  SupportTests -> llvm_gtest_main -> llvm_gtest' "$log"
    grep -F "third-party/unittest/CMakeLists.txt:$3" "$log"
    cmp "$work/first.json" "$build/compile_commands.json"
}
check_interface option "$opt" '70 (set_target_properties)'
check_interface include "$inc" '77 (target_include_directories)'
python3 - "$work/first.json" "$inc" "$opt" <<'PY'
import json, shlex, sys
with open(sys.argv[1]) as f:
    rows = json.load(f)
for target, flags in [('SupportTests', sys.argv[2:]), ('LLVMSupport', ['-D_GNU_SOURCE'])]:
    commands = [shlex.split(r['command']) for r in rows if f'CMakeFiles/{target}.dir/' in r['command']]
    if not commands or any(not set(flags).issubset(cmd) for cmd in commands):
        raise SystemExit(f'Unconfirmed flags for {target}')
    print(target, len(commands), 'commands verified')
PY
obj=unittests/Support/CMakeFiles/SupportTests.dir/AddressRangeTest.cpp.o
ninja -C "$build" -j2 -v "$obj" > "$work/object.log" 2>&1
test -s "$build/$obj"
grep -F -- "$obj" "$work/object.log" | grep -F -- "$inc" | grep -F -- "$opt"
