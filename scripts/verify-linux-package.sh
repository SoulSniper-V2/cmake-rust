#!/usr/bin/env bash
# Test an archive produced by package-linux.sh against a matching oracle layout.
set -euo pipefail
root=$(realpath "${CMAKE_RUST_VALIDATION:?set to the pinned validation directory}")
archive=$(realpath "${1:?pass the cmake-rust-linux-x86_64.tar.gz archive}")
mkdir -p target
work=$(mktemp -d "$PWD/target/relocation-XXXXXXXX")
echo "Evidence in $work"
mkdir "$work/with spaces"
tar xzf "$archive" -C "$work/with spaces"
candidate="$work/with spaces/cmake-rust-linux-x86_64"
oracle="$work/with spaces/oracle"
(cd "$candidate" && sha256sum -c SHA256SUMS)
test "$(ls -A "$candidate/bin")" = cmake
test -z "$(find "$candidate" -type l -print -quit)"
mkdir -p "$oracle/bin" "$oracle/share/cmake-4.1"
install -m755 "$root/kitware-reference/bin/cmake" "$oracle/bin/cmake"
git -C "$root/kitware" archive 2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1 Modules Templates Help |
    tar -xf - -C "$oracle/share/cmake-4.1"
diff -qr "$oracle/share/cmake-4.1" "$candidate/share/cmake-4.1"
unset CMAKE_RUST_DATA_ROOT CMAKE_RUST_ORACLE
sha256sum "$archive" "$candidate/bin/cmake" "$oracle/bin/cmake"
python3 scripts/clitest.py --installed-data --oracle "$oracle/bin/cmake" \
    --candidate "$candidate/bin/cmake" -j "${JOBS:-3}" -v > "$work/cli.log" ||
    { grep '^FAIL' "$work/cli.log"; exit 1; }
tail -1 "$work/cli.log"
scripts/verify-explain.sh "$candidate/bin/cmake" > "$work/explain.log"
mkdir "$work/zlib"
WORK_ROOT="$work/zlib" UPSTREAM_CMAKE="$oracle/bin/cmake" RUST_CMAKE="$candidate/bin/cmake" \
    CTEST="$root/kitware-reference/bin/ctest" CMAKE_BUILD_PARALLEL_LEVEL="${JOBS:-3}" \
    scripts/verify-zlib.sh | tee "$work/zlib.log"
