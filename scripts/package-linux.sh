#!/usr/bin/env bash
# Produce a local, relocatable Linux x86_64 package with the Rust cmake, ctest
# and cpack. No oracle binaries.
set -euo pipefail
cd "$(dirname "$0")/.."
test "$(uname -sm)" = "Linux x86_64"
kit=$(realpath "${KITWARE_SOURCE:?set to the pinned Kitware checkout}")
pin=2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1
test "$(git -C "$kit" rev-parse HEAD)" = "$pin"
test -z "$(git -C "$kit" status --porcelain)"
cargo build --release --locked --bins -j "${JOBS:-2}"
out=$(mktemp -d "$PWD/target/package-XXXXXXXX")
echo "Evidence in $out"
name=cmake-rust-linux-x86_64
prefix=$out/$name
docs=$prefix/share/doc/cmake-rust
mkdir -p "$prefix/bin" "$prefix/share/cmake-4.1" "$docs"
for tool in cmake ctest cpack; do
    install -m755 "${CARGO_TARGET_DIR:-target}/release/$tool" "$prefix/bin/$tool"
done
git -C "$kit" archive "$pin" Modules Templates Help | tar -xf - -C "$prefix/share/cmake-4.1"
git -C "$kit" archive "$pin" LICENSE.rst Licenses | tar -xf - -C "$docs"
cp LICENSE NOTICE Cargo.lock "$docs/"
cargo metadata --locked --format-version 1 --filter-platform x86_64-unknown-linux-gnu > "$out/metadata.json"
python3 - "$out/metadata.json" "$docs" <<'PY'
import json, pathlib, shutil, sys
for pkg in json.loads(pathlib.Path(sys.argv[1]).read_text())['packages']:
    if not pkg['source']:
        continue
    folder = pathlib.Path(sys.argv[2]) / 'crates' / (pkg['name'] + '-' + pkg['version'])
    folder.mkdir(parents=True)
    (folder / 'license-expression.txt').write_text(pkg['license'] + '\n')
    for f in pathlib.Path(pkg['manifest_path']).parent.iterdir():
        if f.is_file() and f.name.upper().startswith(('LICENSE', 'NOTICE', 'COPYING')):
            shutil.copyfile(f, folder / f.name)
PY
(cd "$prefix" && sha256sum bin/cmake bin/ctest bin/cpack > SHA256SUMS)
echo "$pin" > "$docs/kitware-commit.txt"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --mode='u+rwX,go+rX,go-w' -C "$out" -cf - "$name" | gzip -n > "$out/$name.tar.gz"
(cd "$out" && sha256sum "$name.tar.gz" | tee "$name.tar.gz.sha256")
