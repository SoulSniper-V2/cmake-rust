#!/usr/bin/env bash
# Re-run the reviewed cmake CLI inventory on Linux with an independent oracle.
set -euo pipefail
root=$(realpath "${CMAKE_RUST_VALIDATION:?set to the pinned validation directory}")
mkdir -p target
work=$(mktemp -d "$PWD/target/ledger-XXXXXXXX")
echo "Evidence in $work"
cargo build --release --locked --bin cmake -j "${JOBS:-2}"
scripts/stage-prefix.sh "$work/rust"
sha256sum "$work/rust/bin/cmake" "$root/kitware-reference/bin/cmake"
scripts/conformance/run.py --kitware "$root/kitware" --oracle-build "$root/kitware-reference" \
    --candidate "$work/rust/bin/cmake" --out "$work/official" \
    --official --repeat 2 -j "${JOBS:-2}" --timeout 420 --score-generator 'Ninja Multi-Config' \
    --score-generator 'CodeBlocks - Ninja' --score-generator 'CodeLite - Ninja' \
    --score-generator 'Eclipse CDT4 - Ninja' --score-generator 'Kate - Ninja' \
    --score-generator 'Sublime Text 2 - Ninja'
scripts/conformance/check-ledger.py "$work/official/report.json"
