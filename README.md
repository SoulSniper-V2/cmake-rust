<p align="center">
  <img src="docs/assets/readme-hero.png" width="800" alt="cmake-rust: CMake 4.1 rewritten in Rust. Clang built with it has the same SHA-256 as Clang built with Kitware CMake.">
</p>

# cmake-rust

[![CI](https://github.com/SoulSniper-V2/cmake-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/SoulSniper-V2/cmake-rust/actions/workflows/ci.yml)

A reimplementation of CMake 4.1 in Rust, written by AI coding agents and checked against Kitware's CMake at every step.

Configure LLVM + Clang 20.1.8 with it, build with Ninja, and `clang-20` comes out the same as when Kitware CMake 4.1.0 configures the build: 150,242,720 bytes, SHA-256 `471d1d549b4d624e7d5bc015f15e1a7ba9c350022c0c193118a4b1f3db536bac`. On those two builds, all 46,315 Clang lit tests have the same outcome, including skips and expected failures.

## Try it

```sh
name=cmake-rust-linux-x86_64    # or cmake-rust-macos-arm64, cmake-rust-macos-x86_64
curl -LO https://github.com/SoulSniper-V2/cmake-rust/releases/download/v0.3.0/$name.tar.gz
tar xzf $name.tar.gz
export PATH="$PWD/$name/bin:$PATH"
cmake -S path/to/project -B build -G Ninja
cmake --build build
ctest --test-dir build
```

On Windows, in a Visual Studio developer PowerShell:

```powershell
curl.exe -LO https://github.com/SoulSniper-V2/cmake-rust/releases/download/v0.3.0/cmake-rust-windows-x86_64.zip
Expand-Archive cmake-rust-windows-x86_64.zip .
$env:PATH = "$PWD\cmake-rust-windows-x86_64\bin;$env:PATH"
cmake -S path\to\project -B build
cmake --build build --config Release
```

The Linux build needs glibc 2.31 or newer (Ubuntu 20.04+, Debian 11+, RHEL 9+), the macOS builds need macOS 11 or newer, and the Windows build runs on 64-bit Windows 10 or newer with any Visual Studio generator, Ninja or NMake. The archive has the Rust `cmake`, `ctest` and `cpack`, so the `test` and `package` targets work too.

On Linux, downloads (`file(DOWNLOAD)`, FetchContent) and archive commands (`cmake -E tar`, ExternalProject) load the system's `libcurl.so.4` and `libarchive.so.13` when first used. Desktop installs usually have both; minimal containers may need their distribution's libcurl and libarchive packages (`libcurl4 libarchive13` on Debian and Ubuntu 22.04, `libcurl libarchive` on Fedora and RHEL). Configuring also needs a build tool (Ninja or make) and compilers, as with Kitware's CMake.

It reads unmodified `CMakeLists.txt` files, presets and caches. Ninja is the most tested generator. Anything it doesn't support fails with an explicit error rather than silently. If your project configures differently than with Kitware CMake 4.1.0, that is a bug: please [open an issue](https://github.com/SoulSniper-V2/cmake-rust/issues) with a link to the project.

### Faster repeat configures (Linux, Ninja)

Most of a fresh configure goes into compiling small feature checks. Point `CMAKE_RUST_CHECK_CACHE` at a directory, and later fresh configures reuse those results instead of compiling them again:

```sh
export CMAKE_RUST_CHECK_CACHE="$HOME/.cache/cmake-rust"
```

| Fresh configure | Kitware CMake 4.1.0 | cmake-rust | cmake-rust, filled cache |
|---|---:|---:|---:|
| curl 8.11.1 | 6.84 s | 5.42 s | 1.22 s (5.6x faster than Kitware) |
| SDL 2.30.9 | 9.68 s | 7.90 s | 1.54 s (6.3x) |
| zlib-ng 2.2.2 | 2.58 s | 2.32 s | 0.40 s (6.4x) |
| OpenCV 4.10.0 (core, imgproc) | 10.46 s | 9.28 s | 2.20 s (4.7x) |

These are medians of 3 or 5 runs on a Core i7-12700H; [`scripts/check_cache_benchmark.py`](scripts/check_cache_benchmark.py) repeats them. Only the configure step gets faster, not the build itself.

The cache is off unless you set the variable. A stored result is used only if everything the check can see is unchanged: its generated build files and sources, the compiler and linker, the related environment variables, and every header and library directory it can search. Installing or removing a library makes the affected checks run again. It covers C, C++ and Objective-C checks with GCC or Clang; everything else is built as usual. Delete the directory to clear it. [`scripts/verify-check-cache.sh`](scripts/verify-check-cache.sh) changes a system in 24 steps and compares every answer with an uncached configure.

## Results

The Rust executable passed all **5,866 of 5,866** eligible Kitware CMake 4.1.0 RunCMake cases in two audited runs on Linux x86-64. Of 336 registered suites, 275 passed, 60 covered separate tools, and Swift produced no verdict without a configured compiler. Eight standalone CTest cases in mixed suites were also excluded. The score applies to this test configuration. Other generators and platforms have separate results below.

The [paired build record](compatibility/linux-paired-build.json) and [RunCMake case ledger](compatibility/linux-ninja-cases.json) identify the same Rust executable by SHA-256. See [reproduction and exclusions](docs/conformance.md). Standalone Rust CTest and CPack results are separate from this evidence.

| Project | What was compared | Result |
|---|---|---|
| **LLVM + Clang 20.1.8** | every configured and generated file | **619 / 619 identical** (after tool-path normalization) |
| | `ninja check-clang` on the candidate's build | 42,430 passed, 29 expected failures, 3,846 unsupported, 10 skipped and zero unexpected failures on both builds |
| **Kitware CMake 4.1.0** (CMake building itself) | configured tree, build, then the upstream CTest suite | **343 / 343** normalized files identical, 1,198 build steps and **684 / 684** tests passed on both builds |
| **zlib 1.3.1** | configure, generate, build, install, tests | all match |
| **Upstream RunCMake suite** | Ninja, Ninja Multi-Config and extra-generator cases | **5,866 / 5,866** eligible cases pass; with C++ module compilation enabled (clang 20.1.8 with `clang-scan-deps`, `--cxx-modules-compiler`), `RunCMake.CXXModules` passes **273 / 273** (Ninja) and **278 / 278** (Ninja Multi-Config) |
| **`cpack`** (Rust port) | Kitware's RunCMake CPack suites scored with the Rust `cpack`; packaging CMake itself and zlib | **421 / 421** cases pass; the extracted packages are identical (3,995 entries for CMake 4.1.0) |
| **Unix Makefiles** generator | RunCMake with the Makefiles-configured reference; LLVM and Kitware configure trees; Kitware self-build; zlib; project fuzzing | **5,567 / 5,567** scored RunCMake cases pass, including the `<IDE> - Unix Makefiles` extra generators; the LLVM 20.1.8 + clang configure tree matches in 22,010 of 22,011 files (the other differs only in CMake-root module paths); CMake configured by the candidate builds itself with `make -j6` and passes **683 / 683** tests; zlib builds, tests, installs and rebuilds identically (74/74 tree files) |
| **`ctest`** (Rust port) | ctest differential suite; Kitware's CTest RunCMake suites scored with the Rust `ctest`; every RunCMake suite driven by the Rust `ctest` | **349 / 349** differential cases; **296 / 296** scored suite cases (submit, command line, test, fixtures, environment, resource allocation, labels); with the Rust `ctest` installed as `bin/ctest` and driving every suite, **6,720 / 6,720** scored RunCMake cases pass with Ninja and **6,003 / 6,003** with Unix Makefiles (26 memcheck cases need a memory checker the oracle lane lacks) |
| **Windows** (x86_64, Windows Server 2025) | whole build trees of 243 test projects against Kitware's 4.1.0 release; 20 open-source projects (curl, SDL, Abseil, fmt, libpng, ...) with Visual Studio 2022 | Visual Studio 2022: **238 / 243** identical (four of the others use Fortran, which the Visual Studio generators here don't support, and one is broken on purpose); Ninja: **243 / 243**; NMake: **243 / 243**; the open-source projects: **20 / 20** identical, and the 18 that Kitware's CMake can build also build here. See [Windows results](docs/windows-status.md). |
| **macOS** (arm64, macOS 27.2, Xcode 27.0) | Kitware's RunCMake suite on a Namespace devbox, scored against Kitware CMake 4.1.0 configured with the same generator | **Xcode** generator: **5,709 / 5,709** eligible cases; **Ninja**: **6,106 / 6,106** (both at `cfd8b7c1`, with libarchive 3.7.9 — the version CMake bundles — installed next to the binary); CPack `DragNDrop`, `Bundle` and `productbuild` are ported; see [docs/macos-status.md](docs/macos-status.md) |

The Linux Ninja results above come from the paired run at `b4e19163` and the two-pass audited RunCMake run at `efec1d55`. Other generators, projects and standalone tools have their own measurement histories. The reference is Kitware CMake 4.1.0 (`2a2c2e0b`). Ninja ran the builds, LLVM lit ran Clang tests and the pinned Kitware CTest ran CMake’s own tests.

### Real-world projects

Beyond those four, about 95 unmodified open-source projects were configured with both tools. For each one, the end-of-configure interpreter state (`statediff.py`) and every file in the generated build tree (`treediff.py`) were compared, then the candidate's tree was built and its tests run. All of them match, except as noted below:

| Group | Projects |
|---|---|
| Libraries | fmt, spdlog, nlohmann/json, abseil, protobuf, libpng, curl, SDL2, glfw, Catch2, google benchmark, yaml-cpp, tinyxml2, libjpeg-turbo, brotli, zstd, lz4, libuv, pugixml, cJSON, flatbuffers, OpenCV (core, imgproc), googletest, freetype2, xz |
| More libraries, 2026-11 batch | oneTBB, zlib-ng, libtiff, opus, c-ares, libzmq, mimalloc, glm, Imath, OpenEXR, msgpack-c, SFML, Embree (with ISPC), openal-soft, glslang, simdjson, taskflow, EnTT, meshoptimizer, libogg, libsndfile, json-c, libyaml, PCRE2 |
| More libraries | libgit2, libarchive, expat, libxml2, mbedtls, wolfssl, libssh2, jsoncpp, eigen, gflags, glog, leveldb, raylib, assimp, box2d, bullet3, llama.cpp, whisper.cpp, libwebp, openjpeg, harfbuzz, double-conversion, snappy, nghttp2, libevent, SQLiteCpp, cmocka, Unity, CUDA deviceQuery |
| Fetch at configure time | CLI11, cpr, magic_enum, a CPM.cmake project, an ExternalProject superbuild |
| Install, then `find_package` from a consumer | fmt, spdlog, yaml-cpp, glfw, nlohmann/json, libjpeg-turbo: the installed trees match too |
| Python extensions, KDE, presets | pybind11, nanobind, extra-cmake-modules (its 88 tests give identical per-test results), Catch2 and microsoft/GSL through their CMake presets (`--preset`, `--build --preset`, `ctest --preset`) |
| Configure-only, large | grpc, VTK (minimal modules), Kokkos |
| Toolchain file (`CMAKE_SYSROOT`, `CMAKE_FIND_ROOT_PATH` modes) | double-conversion, jsoncpp, snappy |
| Host packages via Find modules | SDL2, TBB, GTest, Vulkan, BLAS, OpenBLAS, LAPACK, PkgConfig, Threads, OpenSSL, ZLIB, CURL, Python3 |
| Unix Makefiles, 2026-11 sweep | 47 projects (34 above plus argparse, capnproto, cpp-httplib, crow, csv-parser, curlpp, indicators, minizip-ng, nanopb, physfs, poco, quill, rapidyaml, sdl3, tracy, websocketpp, xtensor and more), 4,548 generated files, 41 built with `make -j4`; CodeBlocks/Eclipse CDT4/Kate over Makefiles in Debug with shared libraries; `make install DESTDIR=` trees |

Twelve of the libraries were also run in Ninja Multi-Config, Debug and RelWithDebInfo with shared libraries, and the CodeBlocks generator, comparing installed trees as well. LLVM was compared in ten more configurations: more subprojects (lld, mlir, polly, bolt, flang, lldb, clang-tools-extra), the runtimes (both from the top level and standalone), Debug with assertions and shared libraries, the dylib build, all targets, Ninja Multi-Config, and the nested native tablegen build. Every one of those is identical as well.

A re-run on 2026-12-01 of the 57 locally checked-out projects (the first two library rows plus the Unix Makefiles sweep's additions), now also requesting File API replies (codemodel, cache, cmakeFiles, toolchains) and covering Ninja, Unix Makefiles and Ninja Multi-Config, found differences the earlier sweeps had not exercised. In the first pass, 21 of the 114 Ninja and Unix Makefiles runs differed. The real bugs were:

- `add_definitions` flags missing from File API compile fragments
- a subdirectory's own `CMAKE_BUILD_TYPE` being ignored in single-config generators (argparse)
- missing backtraces on custom-command utility dependencies
- per-source compile groups (OpenCV)
- static-library PDB clean paths
- relative-path tops for sources under the build tree

All are fixed with regression tests (`de1daa3`). With `treediff.py --same-path` (both tools configure the same directory in turn), 168 of the 171 project × generator trees are byte-identical. The other three are libcbor's `_CMakeLTOTest` objects, whose GCC LTO section names carry a per-compile random suffix, plus, in Ninja Multi-Config, the order in which Ninja finished that check's two compiles in `CMakeConfigureLog.yaml`. The LTO differences appear identically when the oracle is compared with itself.

The same 57 projects were also run under five extra generators: CodeBlocks - Ninja, CodeLite - Unix Makefiles, Eclipse CDT4 - Ninja, Kate - Ninja and Sublime Text 2 - Unix Makefiles. Against the `de1daa3` build, 277 of the 285 trees were identical. Two real differences were fixed with regression tests (`4d5ca62`):
- CodeBlocks and Kate project files now list `file(GENERATE)` inputs registered during generation (SDL, tinyxml2).
- CodeLite projects now use the top project's configuration name (argparse).

The other five are libcbor's LTO objects again.

The earlier sweeps found and fixed six bugs, each with a regression test. The only remaining byte differences are outside CMake's control: a Meson subbuild that cpr runs at configure time (timestamps, random directory names), and linker build IDs in libjpeg-turbo's installed executables, which embed the differing install prefix. The few remaining test failures were checked against the Kitware-configured build and are environmental (fixed ports, missing model files, Docker).

About 165,000 lines of Rust, not counting blank and comment lines. The only dependencies are small crates for hashing, compression, tar, regex and JSON; the CMake language, generator expressions, policies, the target model, link computation and the Ninja generator are all implemented here.

## Build from source

```sh
export CMAKE_RUST_DATA_ROOT=/path/to/kitware-4.1.0
cargo build --locked --release
target/release/cmake -S path/to/source -B path/to/build -G Ninja
target/release/cmake --build path/to/build
ctest --test-dir path/to/build --output-on-failure
```

You need Rust 1.87+ (edition 2024), Ninja, and a host C/C++ toolchain.

For a relocatable Linux x86-64 archive, run
`KITWARE_SOURCE=/path/to/kitware-4.1.0 scripts/package-linux.sh` with the
clean pinned Git checkout. Extract the reported archive and keep `bin`
and `share` together. The package discovers its modules, templates and help
relative to the executable. Unset `CMAKE_RUST_DATA_ROOT` to use that data.
The package contains the Rust `cmake`, `ctest` and `cpack` executables in
`bin`. Supply Ninja or make and your compilers.
Downloads and archive operations use host libcurl and libarchive.
Run `scripts/verify-linux-package.sh ARCHIVE` with `CMAKE_RUST_VALIDATION`
set as in [the Linux checks](docs/conformance.md) to compare installations
in directories containing spaces.

## How it is verified

The project has one rule: **real CMake is the oracle.** Kitware CMake 4.1.0 is treated as the specification, and every change is tested by running both tools on the same input and diffing what comes out. A feature counts as done when the outputs match exactly, not when its code compiles.

```
            CMakeLists.txt
           /              \
  Kitware CMake 4.1.0   cmake-rust
           \              /
       build.ninja, CTest files, install manifests,
       file-API replies, exported targets, interpreter state
                    |
              byte-for-byte diff
```

The harnesses in `scripts/`:

| Harness | Compares | Size |
|---|---|---|
| `difftest.py` | script mode (`cmake -P`): output, errors, exit codes | 1,459 cases |
| `clitest.py` | the command line: `-E` tools, `--build`, `--install`, presets | 644 cases |
| `projdiff.py` | project mode: generated files, configure logs, install-tree exports, file-API replies, builds, no-op and touch-rebuild checks; run for Ninja and Unix Makefiles | 574 projects each |
| `ctestdiff.py`, `cpackdiff.py` | the Rust `ctest` and `cpack` against Kitware's: streams, exit codes, dashboard XML, packages | 361 and 168 cases |
| `installcasediff.py` | producer/consumer pairs: install and export trees (incl. ELF `RUNPATH`/`SONAME`), then a second project's `find_package` configure and build | 36 cases |
| `statediff.py` | end-of-configure interpreter state: every variable, cache entry and property | LLVM: 94,998 lines, 0 differences |
| `treediff.py` | every file of a freshly configured build tree, for any generator (`--same-path` configures both tools in the same directory) | ~95 real-world projects; 2026-12-01 re-run: 168 / 171 trees identical, the rest oracle-nondeterministic (see above) |
| `fuzzdiff.py`, `fuzz_lang.py`, `fuzz_regex.py`, `fuzz_file.py`, `fuzz_find.py`, `fuzz_cli.py`, `fuzz_project.py` | random scripts, language-core `cmake -P` scripts (`string`/`list`/`math`/JSON, conditions, loops, functions and macros, `block`, argument parsing), generator expressions, regexes, `file()` sequences, `find_*`/`find_package` searches, `cmake -E` sequences and whole projects (target graphs, usage requirements, PCH, unity, custom commands, install/export), deterministic per `--seed`; output, errors, traces, generated build trees, builds and `cmake --install` results | 100,000+ cases across Ninja, Ninja Multi-Config and every extra generator: 0 differences outside one crash case and compressed-archive bytes (which depend on the linked liblzma) |
| `conformance/` | Kitware's own RunCMake test suite | see [`docs/conformance.md`](docs/conformance.md) |
| `ninjadiff.py`, `dapdiff.py`, `autogendiff.py` | `build.ninja` structure, the debugger protocol, Qt AUTOGEN | |

`statediff.py` injects itself through `CMAKE_PROJECT_TOP_LEVEL_INCLUDES`, so it compares the full interpreter state without modifying the project under test. At `daa1f60` it shows no differing lines for LLVM, Kitware CMake, zlib, or any of the 128 `tests/projects` cases whose configure completes, including on a second `--reconfigure` pass.

To reproduce the zlib check:

```sh
cargo test --locked
scripts/stage-prefix.sh                     # <root>/rust-prefix/bin/cmake + share/cmake-4.1
RUST_CMAKE=<root>/rust-prefix/bin/cmake scripts/verify-zlib.sh
```

`verify-zlib.sh` needs Git, Python 3, Ninja, a C toolchain and a reference Kitware CMake with CTest. It uses two clean copies of zlib v1.3.1 (`51b7f2ab`) and isolates the Rust side's executable search path. It checks the generated header, the normalized per-target compiler arguments, the upstream tests, the installed paths and exported symbols, four gzip encode/decode pairings, and that a second `ninja` run is a no-op. Override tool paths with `RUST_CMAKE`, `UPSTREAM_CMAKE`, `CTEST` or `NINJA`, and set `ZLIB_PIN_DIR` to reuse a checkout.

The candidate is staged as an installed CMake: `bin/cmake`, plus `share/cmake-4.1` holding the pinned 4.1.0 distribution modules, which are read as data. The Kitware `cmake` binary is never called by the candidate. The repository also builds a Rust `cpack` and a Rust `ctest`; the pinned Kitware `ctest` remains the independent test runner for the cmake evidence above.

## What's implemented

- **The CMake language:** lexer, interpreter, scoping, `if()` conditions, lists, strings, math, regex (a port of CMake's own regex engine), `file()`, and the policy table up to 4.1.
- **Generator expressions:** the full evaluator, including context checks and diagnostics.
- **The target model:** usage requirements, link features and strategies, link-line and runtime-path computation, imported targets, `install()` and `export()`, CPS and pkg-config package info.
- **Generators:** Ninja and Ninja Multi-Config, with the CodeBlocks, CodeLite, Eclipse CDT4, Kate and Sublime Text 2 extra generators. Watcom WMake (all 659 `tests/projects` cases and 262 / 262 RunCMake cases with Open Watcom v2) and Green Hills MULTI (all 17 upstream `Tests/GhsMulti` projects and the 659-case corpus generate files identical to Kitware's; compiler identification uses the stand-in toolchain in `tests/toolchains/ghs-fake`, because a real Green Hills toolchain needs a license, so the generated projects are not built). Also C++20 module scanning, precompiled headers and unity builds, Swift, the Fortran pipeline, and CUDA (separable compilation and device linking, checked against nvcc 12; HIP is ported but untested here).
- **Around the generator:** `try_compile` / `try_run`, CMake presets, the file API, the DAP debugger, Qt AUTOGEN, instrumentation, SARIF output, `--system-information`, `--graphviz`, and `cmake -E` including the MSVC-side `vs_link_*` / `__create_def` tools.
- **Byte-exact values:** CMake strings are byte strings, not UTF-8. Latin-1 files, high-byte tool output and non-UTF-8 cache entries round-trip unchanged, and terminal colors match CMake 4.1.
- **Cross-compiling configurations** (Darwin, MSVC/clang-cl, Android, AIX, Cygwin/MSYS and others) are generated to match the reference. The build itself runs on the host toolchain.
- **`--explain <target> <flag>`** reports the dependency path and source line for tracked compile definitions, include directories and options. For example, adding `--explain LLVMSupport -D_GNU_SOURCE` to the LLVM configure command traced the definition to `llvm/cmake/config-ix.cmake:90` in LLVM 20.1.8. All 154 LLVMSupport compile commands contained the flag. [The compiler test](scripts/verify-explain.sh) checks transitive and direct requirements, conditional expressions and cached regeneration. Toolchain defaults and raw global flags may have no tracked origin.

## Known gaps

- Windows: the Visual Studio generators write C, C++, resource, MASM and NASM projects. C#, CUDA, Fortran, Android and Windows Store projects stop with an error that says so. The Ninja and NMake generators don't have that limit.
- Unix Makefiles: Kitware's own configured tree matches the reference file for file except `Makefile.cmake` (CMake-root module paths, because the reference reads its modules from its source tree) and the configure log (random try-compile names). All 194 `tests/projects` cases match in both the Ninja and Unix Makefiles lanes; `Makefile2` dependency lines, which upstream orders by object pointer value, are compared sorted. [`docs/unix-makefiles-status.md`](docs/unix-makefiles-status.md) has the details.

Some upstream outputs are ordered by pointer or hash value and can't be reproduced exactly: the file-API `dependencies` order, the order of some reserved-name build-database errors, and the order of multiple linked Swift module dependencies in one target.

`file(DOWNLOAD)` and `file(UPLOAD)` load the host's `libcurl.so.4` at the first transfer. Status and error strings come from the `curl_easy_strerror` table of the curl 8.14.1 that CMake vendors. `LOG` output comes from the host libcurl, so its wording can differ.

## Repository layout

```
src/            the implementation (interpreter, commands/, genex/, generator/, presets/, fileapi/, debugger/ ...)
tests/          integration tests: cli/ JSON cases, projects/ end-to-end projects, scripts/ cmake -P cases
scripts/        differential harnesses and oracle runners
compatibility/  the RunCMake conformance baseline
docs/           architecture, target model, conformance notes
legacy/         the first interpreter, kept for reference
```

Start with [`docs/architecture.md`](docs/architecture.md).

## How this was built

I directed AI coding agents to write this; I did not write the Rust by hand. My part was the setup: real CMake 4.1.0 is the oracle, every change is checked by running both tools on the same input and diffing the output, and work is split into scoped tasks (one CMake subsystem or one RunCMake suite each). A change landed only when the diffs against Kitware came back clean.

- **Timeline:** first commit 2026-11-19, last 2026-12-12; 994 commits.
- **Models:** GPT-6.2 Sol wrote the first interpreter (it configured zlib) and handed off. Claude Opus 5.5 ran the main orchestration thread from day one until December 7. GPT-6.3 Astra took over on December 11 for verification and packaging, including the paired LLVM builds.
- **Parallel agents:** the orchestrating thread launched 185 child agent threads, mostly SWE-2.1 and SWE-2 through Devin, plus GPT-6.2 Sol, Opus 5.5 and Gemini 4 Hydrogen. Each worked on one area in its own worktree.
- **Who committed what:** of 891 non-merge commits, 806 can be matched to the agent run that made them. The main Opus thread made 358, SWE-2.1 agents 317, and the rest were spread across the other models.
- **Tokens:** the main thread recorded about 4.7 billion tokens, 99% of its input cache reads; the child threads recorded about 5.4 billion more. Output was about 28 million tokens in total.
- **Cost:** roughly $3,000 at public list prices for the tokens that were recorded. The work ran on subscriptions, so that is an estimate of its size and not what was paid. 21 of the 185 child threads have no usage record, so the full figure is somewhat higher.

The first scored run of the full RunCMake suite reached 5,866 / 5,866 on November 23. Most of the work after that went into what the suite doesn't cover: whole real-world projects, other generators, `ctest` and `cpack`, Windows and macOS.

## FAQ

**Why?** To find out whether agents could port a large, heavily used C++ program if they had a strict oracle. CMake has a huge upstream test suite and deterministic outputs, so "done" can be checked byte by byte.

**Can I use it in production?** That is the goal, and Linux with Ninja is the closest: LLVM, CMake itself and about 95 other real projects configure the same as with Kitware CMake 4.1.0. It is also a new release with few users so far, so try it beside your current CMake first: configure the same source with both and compare the builds and test results. It implements CMake 4.1.0, so projects that need a newer CMake will not configure. Any difference from 4.1.0 is a bug; please [open an issue](https://github.com/SoulSniper-V2/cmake-rust/issues).

**Is it faster?** Configuring is, a little by default and about 5x with the [check cache](#faster-repeat-configures-linux-ninja) filled. CMake only configures; Ninja runs the build, so build times are identical. In three-run medians on one machine (early December), a fresh LLVM + Clang configure took 7.0 s vs 7.9 s for Kitware, CMake configuring itself 14.8 s vs 19.9 s, and a no-change reconfigure was within noise. Details in [docs/performance.md](docs/performance.md).

**Why does `cmake --version` print the Kitware text?** Generated files and many tests depend on CMake's exact version output, so it reports itself as CMake 4.1.0 for compatibility. It is not Kitware's CMake (see below).

**How much `unsafe`?** 349 `unsafe` blocks, 8 `unsafe fn`s and 8 `unsafe impl`s, plus 117 `unsafe extern` blocks (edition 2024's syntax for FFI declarations). Almost all of it is FFI: process spawning, terminal and file-system calls, Windows and Visual Studio setup, and loading libcurl and libarchive at run time.

**Is this license-washing CMake?** No. It is a port, and it keeps CMake's license: like CMake, it is BSD-3-Clause. The agents worked from CMake's source, documentation and test suite. Code translated from a CMake source file says "Port of cm…" in a comment, and some test inputs and help text are copied verbatim. [NOTICE](NOTICE) lists what is derived and carries Kitware's copyright notice. The release package also ships CMake's own modules, templates and help, as any CMake install does.

## License and attribution

BSD-3-Clause; see [LICENSE](LICENSE). This is not Kitware's CMake and is not affiliated with or endorsed by Kitware. "CMake" is a trademark of Kitware, Inc. Behaviour is ported from CMake 4.1.0, and some test inputs are copied verbatim from its test suite with their origin noted in each file. See [NOTICE](NOTICE).
