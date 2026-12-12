#!/usr/bin/env bash
# Rerun only lit in a completed Linux gate. Preserve the original logs.
set -euo pipefail
work=$(realpath "${1:?expected gate directory}")
case "${2:-}" in
    o) prefix=oracle ;;
    c) prefix=rust ;;
    *) echo "Expected o (oracle) or c (candidate)" >&2; exit 2 ;;
esac
dir="$work/llvm/$2"
out=$(mktemp -d "$dir/inventory-XXXXXXXX")
echo "Evidence in $out"
export PATH="$work/$prefix/bin:$work/tools"
export LIT_OPTS="-j ${JOBS:-2} --show-pass --show-xfail --show-unsupported --show-skipped"
sha256sum "$work/$prefix/bin/cmake" "$dir/build/bin/clang" > "$out/binaries.sha256"
ninja -C "$dir/build" -n check-clang > "$out/dry-run.log"
[[ $(wc -l < "$out/dry-run.log") == 2 ]] && grep -Fxq '[0/1] Running the Clang regression tests' "$out/dry-run.log" || {
    cat "$out/dry-run.log" >&2
    exit 1
}
strace --seccomp-bpf -f -s 512 -e trace=execve,execveat -o "$out/check.trace" \
    ninja -C "$dir/build" -j "${JOBS:-2}" check-clang > "$out/check.log" 2>&1 || {
    tail -20 "$out/check.log"; exit 1
}
sha256sum --check "$out/binaries.sha256"
python3 scripts/conformance/clang_inventory.py "$out" "$work/$prefix/bin/cmake"
sha256sum "$out/results.tsv"
if [[ -n ${3:-} ]]; then
    diff -u "$3" "$out/results.tsv" > "$out/outcomes.diff" || {
        head -60 "$out/outcomes.diff"
        exit 1
    }
    echo "All named lit outcomes match"
fi
