#!/usr/bin/env bash
# Reference only. Never use this executable to configure a candidate project.
set -euo pipefail
root=$(realpath "${CMAKE_RUST_VALIDATION:?set to pinned validation directory}")
src="$root/kitware"
test "$(git -C "$src" rev-parse HEAD)" = 2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1
test -z "$(git -C "$src" status --porcelain)"
build="$PWD/target/kitware-reference-multi"
mkdir -p "$build"
"$root/kitware-reference/bin/cmake" -S "$src" -B "$build" -G 'Ninja Multi-Config' \
    -DBUILD_TESTING=ON -DBUILD_CursesDialog=OFF |& tee "$build/configure.log"
ninja -C "$build" -f build-Release.ninja -j "${JOBS:-2}" |& tee "$build/build.log"
sha256sum "$build"/bin/Release/{cmake,ctest,cpack}
"$build/bin/Release/ctest" --test-dir "$build" -C Release --show-only=json-v1 > "$build/registered.json"
python3 - "$build/registered.json" <<'PY'
import json, sys
tests = [t for t in json.load(open(sys.argv[1]))["tests"] if t["name"].startswith("RunCMake.")]
print(len(tests), "registered suites")
if not tests or any("-DRunCMake_GENERATOR=Ninja Multi-Config" not in t["command"] for t in tests):
    sys.exit("Unexpected Multi-Config registrations")
PY
