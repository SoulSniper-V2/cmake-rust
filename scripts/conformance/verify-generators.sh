#!/usr/bin/env bash
# Run independent Makefile and multi-config comparisons of the same Rust binary.
set -euo pipefail
root=$(realpath "${CMAKE_RUST_VALIDATION:?set to the pinned validation directory}")
work=$(mktemp -d "$PWD/target/generators-XXXXXXXX")
echo "Evidence in $work"
cargo build --release --locked --bin cmake -j "${JOBS:-2}"
scripts/stage-prefix.sh "$work/rust"
sha256sum "$work/rust/bin/cmake"
result=0
run_lane() {
    local label=$1 build=$2
    shift 2
    scripts/conformance/run.py --kitware "$root/kitware" --oracle-build "$root/$build" \
        --candidate "$work/rust/bin/cmake" --out "$work/$label" --official --repeat 2 \
        -j "${JOBS:-2}" --timeout 480 "$@" || result=1
    if [[ -f "$work/$label/scoreboard.md" ]]; then
        head -16 "$work/$label/scoreboard.md"
    fi
}
run_lane make kitware-reference-make2
run_lane multi kitware-reference --primary-generator 'Ninja Multi-Config' --score-generator Ninja
exit "$result"
