#!/usr/bin/env bash
# Rust-only extension. Check the explanation against the actual compiler.
set -euo pipefail
candidate=${1:-target/release/cmake}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/include"
cat > "$work/CMakeLists.txt" <<'CMAKE'
cmake_minimum_required(VERSION 3.20)
project(provenance C)
add_library(req INTERFACE)
target_compile_definitions(req INTERFACE "$<$<COMPILE_LANGUAGE:CXX>:OTHER>")
target_compile_definitions(req INTERFACE "$<$<COMPILE_LANGUAGE:C>:ENABLE_FEATURE=17>")
target_compile_options(req INTERFACE "SHELL:-DFROM_SHELL=8")
target_include_directories(req INTERFACE "${CMAKE_CURRENT_SOURCE_DIR}/include")
add_library(middle INTERFACE)
target_link_libraries(middle INTERFACE req)
add_executable(app main.c)
target_compile_definitions(app PRIVATE LOCAL=1)
target_link_libraries(app PRIVATE middle)
set_target_properties(middle PROPERTIES INTERFACE_COMPILE_OPTIONS "-DFROM_PROPERTY=2")
set_property(TARGET middle APPEND PROPERTY INTERFACE_COMPILE_OPTIONS "-DADDED=")
set_property(TARGET middle APPEND_STRING PROPERTY INTERFACE_COMPILE_OPTIONS "4")
CMAKE
echo '#define EXPECTED 32' > "$work/include/expected.h"
cat > "$work/main.c" <<'C'
#include <expected.h>
int main(void) { return LOCAL + ENABLE_FEATURE + FROM_SHELL + FROM_PROPERTY + ADDED != EXPECTED; }
C
configure() {
    "$candidate" -S "$work" -B "$work/build" -G Ninja -DCMAKE_BUILD_TYPE=Release "$@"
}
configure
# Compare cached runs with one another. The initial run also tracks compiler probes.
configure
cp "$work/build/build.ninja" "$work/original"
check_origin() {
    configure --explain app "$1" > "$work/output"
    cat "$work/output"
    grep -Fx "  $2" "$work/output"
    grep -F "CMakeLists.txt:$3 ($4)" "$work/output"
    cmp "$work/original" "$work/build/build.ninja"
}
check_origin -DENABLE_FEATURE=17 'app -> middle -> req' 5 target_compile_definitions
check_origin -DFROM_SHELL=8 'app -> middle -> req' 6 target_compile_options
check_origin "-I$work/include" 'app -> middle -> req' 7 target_include_directories
check_origin -DLOCAL=1 app 11 target_compile_definitions
check_origin -DFROM_PROPERTY=2 'app -> middle' 13 set_target_properties
check_origin -DADDED=4 'app -> middle' 15 set_property
ninja -C "$work/build" -v app
"$work/build/app"
if configure --explain app -DOTHER > "$work/output" 2>&1; then exit 1; fi
grep -F 'no tracked compile flag' "$work/output"
if configure --explain absent -DLOCAL=1 > "$work/output" 2>&1; then exit 1; fi
grep -F 'unknown target absent' "$work/output"
if grep -F 'Generate step failed' "$work/output"; then exit 1; fi
cmp "$work/original" "$work/build/build.ninja"
ninja -C "$work/build" app | grep -F 'ninja: no work to do.'
