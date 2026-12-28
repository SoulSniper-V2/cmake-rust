#!/usr/bin/env bash
# Change headers, libraries, flags and compilers in a disposable container.
# After each change, the answers with CMAKE_RUST_CHECK_CACHE must equal the
# answers of a configure that does not use it. Needs Docker.
#   usage: KITWARE_SOURCE=... scripts/verify-check-cache.sh [cmake executable]
set -euo pipefail
cd "$(dirname "$0")/.."
cmake=$(realpath "${1:-target/release/cmake}")
kit=$(realpath "${KITWARE_SOURCE:?set to the pinned Kitware checkout}")
docker run --rm -i -v "$cmake:/cm/cmake:ro" -v "$kit:/kit:ro" ubuntu:24.04 bash -s <<'CONTAINER'
set -u; bad=0; export DEBIAN_FRONTEND=noninteractive CMAKE_RUST_DATA_ROOT=/kit
apt-get update -qq >/dev/null; apt-get install -y -qq gcc g++ clang ninja-build >/dev/null 2>&1
mkdir -p /s /c /inc /lib1; cat > /s/CMakeLists.txt <<'C'
cmake_minimum_required(VERSION 3.20)
project(x C CXX)
include(CheckIncludeFile)
include(CheckSymbolExists)
include(CheckLibraryExists)
include(CheckCSourceCompiles)
include(CheckCSourceRuns)
include(CheckCXXCompilerFlag)
check_include_file(zlib.h A)
check_symbol_exists(FOO_NEW "sys/foo.h" B)
check_library_exists(z deflate "" D)
check_cxx_compiler_flag(-std=c++20 E)
check_c_source_runs("int main(void){return 0;}" F)
set(CMAKE_REQUIRED_INCLUDES /inc)
check_c_source_compiles("#include <v.h>
#if V != 2
#error no
#endif
int main(void){return 0;}" G)
set(CMAKE_REQUIRED_LINK_OPTIONS -L/lib1)
check_library_exists(mine mine_fn "" H)
file(WRITE ${CMAKE_BINARY_DIR}/r.txt "A=${A} B=${B} D=${D} E=${E} F=${F} G=${G} H=${H}")
C
step() { rm -rf /b; CMAKE_RUST_CHECK_CACHE= cmake_ off; rm -rf /b; CMAKE_RUST_CHECK_CACHE=/c CMAKE_RUST_CHECK_CACHE_LOG=1 cmake_ on
  h=$(grep -c ^hit /c/log); m=$(grep -c ^miss /c/log); rm -f /c/log; r=OK; [ "$off" = "$on" ] || { r=WRONG; bad=1; }; echo "$r $1 | hit $h miss $m | $on"; }
cmake_() { /cm/cmake -S /s -B /b -G Ninja ${X:-} >/tmp/o 2>&1 || tail -3 /tmp/o; eval "$1=\"$(cat /b/r.txt)\""; }
expect() { case " $on " in *" $1 "*) ;; *) echo "UNEXPECTED: wanted $1"; bad=1;; esac; }
all_hits() { [ "$m" = 0 ] || { echo "UNEXPECTED: rebuilt $m checks"; bad=1; }; }
step "first"; expect B=; step "nothing changed"; all_hits
mkdir -p /usr/include/sys; echo '#define FOO_NEW 1' > /usr/include/sys/foo.h; step "header added in a system subfolder"; expect B=1
echo '#define FOO_OLD 1' > /usr/include/sys/foo.h; step "that header edited in place"; expect B=
rm /usr/include/sys/foo.h; step "header removed"
echo '#define V 1' > /inc/v.h; step "project header added"; expect G=; echo '#define V 2' > /inc/v.h; step "project header edited"; expect G=1
apt-get install -y -qq zlib1g-dev >/dev/null 2>&1; step "zlib package installed"; expect A=1; expect D=1
echo 'void mine_fn(void){}' | gcc -shared -fPIC -x c - -o /lib1/libmine.so; step "library added in -L folder"; expect H=1
cp /lib1/libmine.so /usr/local/lib/libmine.so; rm /lib1/libmine.so; step "library moved to /usr/local/lib"
rm /usr/local/lib/libmine.so; step "library removed"; expect H=
X=-DCMAKE_C_FLAGS=-Werror; step "different flags"; X=; step "flags back"
export C_INCLUDE_PATH=/more; mkdir /more; echo '#define FOO_NEW 1' > /tmp/f; mkdir /more/sys; cp /tmp/f /more/sys/foo.h; step "C_INCLUDE_PATH folder with header"; expect B=1; rm /more/sys/foo.h; step "header there removed"; expect B=; unset C_INCLUDE_PATH
step "before the PATH changes"; touch /usr/local/bin/unrelated; step "unrelated program installed in PATH"; all_hits
printf '#!/bin/sh\nexit 1\n' > /usr/local/bin/ld; chmod +x /usr/local/bin/ld; step "broken linker earlier in PATH"; rm /usr/local/bin/ld; step "that linker removed"; expect G=1
printf '#!/bin/sh\nexec wrapped "$@"\n' > /usr/local/bin/mycc; chmod +x /usr/local/bin/mycc; ln -s /usr/bin/gcc /usr/local/bin/wrapped
X=-DCMAKE_C_COMPILER=mycc; step "compiler is a script"; expect G=1; step "same script again"; all_hits
printf '#!/bin/sh\ncase "$*" in *CheckInc*|*src.c*) exit 1;; esac; exec /usr/bin/gcc "$@"\n' > /tmp/w; chmod +x /tmp/w; mv /tmp/w /usr/local/bin/wrapped; step "program behind the script replaced"; expect G=; X=
rm /usr/local/bin/wrapped /usr/local/bin/mycc
ln -sf /usr/bin/clang /etc/alternatives/cc; step "default compiler switched to clang"
apt-get remove -y -qq zlib1g-dev >/dev/null 2>&1; step "zlib package removed"; expect A=
[ "$bad" = 0 ] && echo "PASS: cached answers matched uncached ones after every change"
exit "$bad"
CONTAINER
