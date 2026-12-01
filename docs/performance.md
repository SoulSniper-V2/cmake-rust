# Performance

Measurements compare the Rust candidate with the pinned Kitware CMake 4.1.0
oracle.  Wall time and peak RSS are measured with `/usr/bin/time -v`; each
median is over three runs.  `configuring` and `generating` are CMake's own
reported phase times where available.

## Machine

- Host: `arushserver`
- CPU: 12th Gen Intel Core i7-12700H, 20 logical CPUs
- Kernel: Linux 6.8.0-147-generic x86_64
- Date: 2026-11-30
- Oracle: `/tmp/cmake-rust-validation.hSLgEZHR/kitware-reference/bin/cmake`
- Baseline candidate: commit `f21b613` (`main`), staged with
  `scripts/conformance/stage-candidate.sh target/release/cmake /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613`

## Benchmark commands

The baseline was collected with:

```sh
cargo build --release --locked
scripts/conformance/stage-candidate.sh target/release/cmake \
  /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613
python3 scripts/perf_benchmark.py \
  --candidate /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613/bin/cmake \
  --repetitions 3 \
  --json /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613.json \
  --work /tmp/cmake-rust-validation.hSLgEZHR/perf-work
```

The project benchmark performs a fresh Ninja configure, a no-change
reconfigure in the same tree, and `ninja -n` in that tree, three times for
each side.  LLVM uses the arguments in `scripts/llvm-configure.sh` with
source `/tmp/cmake-rust-validation.hSLgEZHR/llvm-project/llvm`; Kitware
CMake self-configure uses `scripts/kitware-configure.sh` arguments with
source `/tmp/cmake-rust-validation.hSLgEZHR/kitware`.  Script benchmarks run
`cmake -P benchmarks/<name>.cmake` with a reduced `PATH`.

## Baseline (`f21b613`)

### LLVM + clang Ninja configure

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| fresh configure | 8.04 | 11.55 | 1.44x | 347.5 MiB | 905.1 MiB |
| no-change reconfigure | 4.04 | 8.57 | 2.12x | 340.0 MiB | 858.2 MiB |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 88.5 MiB | 88.8 MiB |

CMake-reported phase medians:

| measurement | oracle configuring (s) | oracle generating (s) | candidate configuring (s) | candidate generating (s) |
|---|---:|---:|---:|---:|
| fresh configure | 6.0 | 1.8 | 5.6 | 5.9 |
| no-change reconfigure | 2.0 | 1.8 | 2.5 | 5.9 |

### Kitware CMake self-configure (Ninja)

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| fresh configure | 19.95 | 15.05 | 0.75x | 84.8 MiB | 84.9 MiB |
| no-change reconfigure | 0.67 | 0.72 | 1.07x | 38.5 MiB | 47.5 MiB |
| `ninja -n` no-op | 0.02 | 0.01 | 0.50x | 9.1 MiB | 9.1 MiB |

CMake-reported phase medians:

| measurement | oracle configuring (s) | oracle generating (s) | candidate configuring (s) | candidate generating (s) |
|---|---:|---:|---:|---:|
| fresh configure | 19.9 | 0.1 | 14.8 | 0.2 |
| no-change reconfigure | 0.6 | 0.1 | 0.5 | 0.2 |

### Loop-heavy script benchmarks

| script | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| `list-loop.cmake` | 0.84 | 0.89 | 1.06x | 12.8 MiB | 7.7 MiB |
| `regex-loop.cmake` | 0.22 | 0.19 | 0.86x | 12.7 MiB | 7.7 MiB |
| `string-loop.cmake` | 0.06 | 0.04 | 0.67x | 12.8 MiB | 7.7 MiB |

## Optimization log

### Generation dependency closures and compile-variable reuse

Changes:

- Cache fully source-invariant `CompileVars` per target, configuration, and
  language.  Cache keys use a process-unique target id assigned at target
  construction, so they remain valid if target objects move in memory.  Sources with per-source properties or PCH variants bypass the
  cache, and a result is cached only when computing it emits no new generation
  diagnostics.
- Cache Ninja target artifact paths per target, configuration, and dependency
  kind, likewise only when no new generation diagnostics are emitted.
- Represent custom-command target dependency closures as interned bitsets
  instead of copying and intersecting `BTreeSet`s of output path strings.
  Bits are decoded and sorted only when the final Ninja order-only dependency
  list is written.
- Memoize directory-qualified target keys instead of rescanning the target
  map for targets whose key is directory-scoped.
- Avoid the process-working-directory lookup in lexical path collapse when
  the input path is already rooted, write collapsed paths into one output
  allocation, and encode single-config Unix Ninja paths in one pass.

Validation for these changes:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (`scripts/treediff.py`, comparing the `f21b613` candidate and the optimized
  candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

### Batch generation-cache invalidation

`ComputeTargetCompileFeatures` intentionally ends the source-derived cache
epoch for every target before generation.  The flattened Rust cache formerly
scanned each source, memo, usage, and link cache once per target.  The batch
form computes the same union of keys to remove and scans each cache once.
This reduced a single LLVM fresh-configure measurement from 10.0 s to 9.8 s
wall time (CMake-reported generation 4.4 s to 4.1 s); three-run medians are
below.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences.
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Optimized medians, measured against the oracle in the same harness run:

### LLVM + clang Ninja configure after optimization

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.85 | 9.81 | 1.25x | 11.55 | 15.1% |
| no-change reconfigure | 4.10 | 6.67 | 1.63x | 8.57 | 22.2% |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |

CMake-reported candidate generation time fell from 5.9 s to 4.0 s for both
fresh configures and no-change reconfigures.  Fresh-configure peak RSS fell
from 905.1 MiB to 884.0 MiB; the oracle's was 348.7 MiB in the optimized
measurement run.

### Kitware CMake self-configure after optimization

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) |
|---|---:|---:|---:|---:|
| fresh configure | 19.57 | 14.83 | 0.76x | 15.05 |
| no-change reconfigure | 0.65 | 0.66 | 1.02x | 0.72 |
| `ninja -n` no-op | 0.01 | 0.02 | 2.00x | 0.01 |

### Loop-heavy script benchmarks after optimization

| script | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) |
|---|---:|---:|---:|---:|
| `list-loop.cmake` | 0.83 | 0.87 | 1.05x | 0.89 |
| `regex-loop.cmake` | 0.22 | 0.19 | 0.86x | 0.19 |
| `string-loop.cmake` | 0.06 | 0.04 | 0.67x | 0.04 |


### Fast generation memoization hashing

Generation memoization tables and dependency-graph side tables now use a
small non-cryptographic integer mixer rather than SipHash.  These tables are
internal generation caches, not security boundaries; output-producing code
continues to use ordered maps or explicit sorting wherever ordering matters.
Three-run LLVM medians improved from 9.81 s to 9.52 s wall time for a fresh
configure (CMake-reported generation 4.0 s to 3.8 s) and from 6.67 s to 6.50 s
for a no-change reconfigure.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the immediately preceding candidate compared with the fast-hash candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: pass
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Optimized medians, measured against the oracle in the same harness run:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| LLVM fresh configure | 7.71 | 9.52 | 1.23x | 11.55 | 17.6% |
| LLVM no-change reconfigure | 4.11 | 6.50 | 1.58x | 8.57 | 24.2% |
| LLVM `ninja -n` no-op | 0.26 | 0.27 | 1.04x | 0.27 | 0.0% |
| Kitware fresh self-configure | 19.60 | 14.80 | 0.76x | 15.05 | 1.7% |
| Kitware no-change reconfigure | 0.68 | 0.63 | 0.93x | 0.72 | 12.5% |

CMake-reported candidate generation time is now 3.8 s for both LLVM fresh
configures and no-change reconfigures (baseline 5.9 s).  Fresh-configure peak
RSS was 886.7 MiB for the candidate and 349.6 MiB for the oracle in this run.


### Generation serialization, compile-command copies, and wider fast hashing

This batch writes Ninja build statements directly into the output buffer
instead of assembling intermediate build-line, dependency, and variable
strings; writes encoded Unix Ninja paths directly; keeps the untrimmed compile
`FLAGS` string in the build-variable map (Ninja variable emission performs the
same trim) so compile-command export no longer clones that map for every
object; borrows compile-command rule variables during rule expansion; and uses
the fast memoization hasher for interpreter variable tables and target/source
state tables as well as the generation caches.

Controlled three-run LLVM medians improved from 9.52 s to 9.03 s wall time
for a fresh configure (CMake-reported generation 3.8 s to 3.6 s) and from
6.50 s to 6.18 s for a no-change reconfigure.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the `9b690eb` candidate compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Optimized medians, measured against the oracle in the same harness run:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| LLVM fresh configure | 7.90 | 9.03 | 1.14x | 11.55 | 21.8% |
| LLVM no-change reconfigure | 4.01 | 6.18 | 1.54x | 8.57 | 27.9% |
| LLVM `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |
| Kitware fresh self-configure | 19.38 | 14.70 | 0.76x | 15.05 | 2.3% |
| Kitware no-change reconfigure | 0.67 | 0.63 | 0.94x | 0.72 | 12.5% |

CMake-reported LLVM phase medians in this run were 5.9 s configuring and
1.8 s generating for the oracle versus 5.3 s configuring and 3.6 s generating
for the candidate.  Fresh-configure peak RSS was 886.9 MiB for the candidate
and 349.4 MiB for the oracle.

Loop-heavy script medians in this run:

| script | oracle wall (s) | candidate wall (s) | candidate/oracle |
|---|---:|---:|---:|
| `list-loop.cmake` | 0.84 | 0.84 | 1.00x |
| `regex-loop.cmake` | 0.21 | 0.16 | 0.76x |
| `string-loop.cmake` | 0.06 | 0.04 | 0.67x |

### Generated-output streaming and identity-keyed generation caches

This batch reduces memory traffic rather than changing generated content.
Lexical path collapse now returns already-normal rooted paths directly instead
of building and joining a component vector.  Directory-qualified target keys
and recursive link-closure visited sets use each target's process-unique id
rather than repeatedly cloning target-key strings.  The single-config Ninja
build buffer starts with its fixed header and is moved into the final file
list instead of being copied into a new prepended string, compile commands are
streamed as fragments rather than first joined into one large JSON string, and
Unix generated-file writes pass already-encoded bytes directly rather than
paying for the Windows newline-conversion copy.

Controlled three-run LLVM candidate medians improved from 9.03 s wall,
3.6 s generation, and 886.9 MiB peak RSS to 9.00 s wall, 3.4 s generation,
and 795.9 MiB peak RSS for fresh configures.  No-change reconfigure medians
improved from 6.18 s wall and 3.6 s generation to 5.98 s wall and 3.4 s
generation, with peak RSS falling to 750.9 MiB.  Against the original
`f21b613` baseline this is a 22.1% fresh-configure wall improvement and a
30.2% no-change-reconfigure wall improvement; CMake-reported generation is
down from 5.9 s to 3.4 s.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the pinned Kitware oracle compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Current LLVM + clang Ninja medians:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.90 | 9.00 | 1.14x | 11.55 | 22.1% |
| no-change reconfigure | 4.01 | 5.98 | 1.49x | 8.57 | 30.2% |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |

The oracle values in this comparison table are the quiet-machine measurements
from the preceding batch; the candidate values are the three-run medians
reported above.  The remaining large gaps are generation time (1.8 s oracle
versus 3.4 s candidate) and peak RSS (about 349 MiB oracle versus 795.9 MiB
candidate).

### Shared cached link-item strings

Link implementation and interface cache hits formerly materialized every
cached item by deep-copying its text, feature, and provenance fields.  LLVM
performs more than half a million cached interface lookups during generation;
the copies were allocator traffic only, because cached items are immutable in
practice.  Item text and feature strings are now reference-counted, so
materializing a cache entry copies small shared handles rather than cloning
every string.  Public helper APIs that expose owned strings convert at their
boundary, leaving observable output unchanged.

Interleaved three-run LLVM medians improved from 8.96 s wall and 3.4 s
generation to 8.46 s wall and 3.0 s generation for fresh configures.  Peak RSS
fell from 796.0 MiB to 789.5 MiB.  Three no-change reconfigure medians were
5.59 s wall, 3.0 s generation, and 745.4 MiB peak RSS.  Against the original
`f21b613` baseline this is a 26.8% fresh-configure wall improvement and a
34.8% no-change-reconfigure wall improvement; CMake-reported generation is
down from 5.9 s to 3.0 s.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the pinned Kitware oracle compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Current LLVM + clang Ninja medians:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.90 | 8.46 | 1.07x | 11.55 | 26.8% |
| no-change reconfigure | 4.01 | 5.59 | 1.39x | 8.57 | 34.8% |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |

The remaining generation-time gap is about 1.2 s (1.8 s oracle versus 3.0 s
candidate).  Peak RSS remains the larger gap at about 349 MiB oracle versus
789.5 MiB candidate.

### Shared cached link-item backtraces

After sharing item text and features, cache-memory accounting showed that
stored link items still carried independently allocated backtrace vectors and
that cached interface materialization cloned them at high volume.  Item and
stored-item backtraces are now immutable reference-counted slices.  Diagnostic
and file-API boundaries that require owned vectors copy only there, while
ordinary cache hits clone one reference-counted handle.

Interleaved three-run LLVM fresh-configure medians improved from 8.59 s wall
and 3.0 s generation to 8.43 s wall and 2.7 s generation.  No-change
reconfigure medians improved to 5.25 s wall and 2.7 s generation, with peak
RSS of 745.0 MiB.  Against the original `f21b613` baseline this is a 27.0%
fresh-configure wall improvement and a 38.7% no-change-reconfigure wall
improvement; CMake-reported generation is down from 5.9 s to 2.7 s.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the pinned Kitware oracle compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Current LLVM + clang Ninja medians:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.90 | 8.43 | 1.07x | 11.55 | 27.0% |
| no-change reconfigure | 4.01 | 5.25 | 1.31x | 8.57 | 38.7% |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |

The remaining generation-time gap is about 0.9 s (1.8 s oracle versus 2.7 s
candidate).  Peak RSS remains about 789.7 MiB for fresh candidate configures
versus about 349 MiB for the oracle.

### Shared generator-expression link dependencies

Generator-expression usage evaluation repeatedly asked for the same resolved
link implementation and interface dependency lists.  The underlying link-item
computations were already memoized, but every query still materialized the
cached link items, filtered target items, cloned target keys, and interned or
copied backtraces.  LLVM performs hundreds of thousands of these queries while
evaluating transitive target properties.  Resolved dependency vectors are now
reference-counted and memoized per generation epoch by target, head,
configuration, language, usage, and interface/implementation selection.
Callers iterate the shared immutable vector instead of receiving a fresh deep
copy.

Interleaved three-run LLVM fresh-configure medians improved from 8.34 s wall
and 2.7 s generation to 8.03 s wall and 2.4 s generation.  Fresh-configure
peak RSS fell from 790.3 MiB to 585.1 MiB.  Three no-change reconfigure
medians were 4.93 s wall, 2.4 s generation, and 541.4 MiB peak RSS.  Against
the original `f21b613` baseline this is a 30.5% fresh-configure wall
improvement and a 42.5% no-change-reconfigure wall improvement;
CMake-reported generation is down from 5.9 s to 2.4 s, and fresh-configure
peak RSS is down from 905.1 MiB to 585.1 MiB.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the pinned Kitware oracle compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Current LLVM + clang Ninja medians:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.90 | 8.03 | 1.02x | 11.55 | 30.5% |
| no-change reconfigure | 4.01 | 4.93 | 1.23x | 8.57 | 42.5% |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |

The remaining generation-time gap is about 0.6 s (1.8 s oracle versus 2.4 s
candidate).  Peak RSS is now about 585.1 MiB for fresh candidate configures
versus about 349 MiB for the oracle.

### Preserving silent mutation-free generation cache epochs

`ComputeTargetCompileFeatures` populates source, usage, and link-item caches
before automatic-source processing.  The generation pipeline formerly ended
that cache epoch for every target even when automatic-source processing was
inert (no unity builds or precompiled headers) and C++ module finalization
had not mutated any target.  LLVM is such a project, so the same source and
link graphs were computed once before the boundary and again after it.

The cache epoch is now retained when all three conditions hold: module
finalization did not mutate targets, automatic-source processing made no
changes, and the cached computations emitted no diagnostics.  If any
condition fails, the previous full invalidation is preserved.  The diagnostic
condition is required for output identity because upstream recomputation can
repeat generation diagnostics after the cache epoch ends.

Interleaved three-run LLVM fresh-configure medians improved from 8.00 s wall
and 2.4 s generation to 7.72 s wall and 2.2 s generation.  Fresh-configure
peak RSS fell from 585.3 MiB to 564.8 MiB.  Three no-change reconfigure
medians were 4.66 s wall, 2.2 s generation, and 523.0 MiB peak RSS.  Against
the original `f21b613` baseline this is a 33.2% fresh-configure wall
improvement and a 45.6% no-change-reconfigure wall improvement;
CMake-reported generation is down from 5.9 s to 2.2 s, and fresh-configure
peak RSS is down from 905.1 MiB to 564.8 MiB.

Validation for this change:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (the pinned Kitware oracle compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked -j3`: 956 passed
- difftest: 1459/1459 passed
- clitest: 644/644 passed
- ctestdiff: 361/361 matched
- cpackdiff: 168/168 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- installcasediff: 36/36 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Current LLVM + clang Ninja medians:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.90 | 7.72 | 0.98x | 11.55 | 33.2% |
| no-change reconfigure | 4.01 | 4.66 | 1.16x | 8.57 | 45.6% |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 0.27 | 0.0% |

The remaining generation-time gap is about 0.4 s (1.8 s oracle versus 2.2 s
candidate).  Peak RSS is now about 564.8 MiB for fresh candidate configures
versus about 349 MiB for the oracle.

### Directory snapshots, dependency provenance, link caches, and streamed Ninja output

This round attacked the remaining LLVM generation-time and peak-memory gaps
without changing generated bytes:

- Per-directory variable snapshots are stored once and shared by generation
  and directory-property queries instead of being duplicated into separate
  hash and ordered maps.  Explicitly unset variables remain represented so
  they continue to shadow later cache fallback where the original snapshots
  did so.
- Target dependency names are interned, and all dependencies added by one
  `add_dependencies` invocation share one immutable provenance backtrace.
  Dependency-graph construction reuses that shared provenance instead of
  copying it again.
- Ninja output is assembled in bounded chunks.  For single-config Ninja the
  chunks are written incrementally to the same kind of temporary generated
  file stream used for the final atomic replacement, so peak memory no longer
  includes a complete second copy of `build.ninja`.
- Memoized link implementation/interface entries are materialized directly
  from the cache rather than deep-cloning the cache entry first.  Hot cache
  keys use interned target and canonical configuration strings, avoiding
  repeated key-string allocation while preserving exact key equality.

Validation for these changes:

- Normalized LLVM generated trees: 619 files on each side, 0 differences
  (`scripts/treediff.py`, pinned Kitware oracle compared with this candidate).
- `cargo build --release --locked`: pass
- `cargo fmt --check`: pass
- `cargo clippy --release --locked --all-targets -- -D warnings`: pass
- `cargo test --release --locked`: 956 passed
- difftest: 1459/1459 passed
- projdiff Ninja: 551/551 passed
- projdiff Unix Makefiles: 551/551 passed
- Windows cross-clippy (`x86_64-pc-windows-msvc`): pass

Final three-run LLVM + clang Ninja medians, measured against the oracle in the
same harness run:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | baseline candidate wall (s) | wall improvement |
|---|---:|---:|---:|---:|---:|
| fresh configure | 7.95 | 7.02 | 0.88x | 11.55 | 39.2% |
| no-change reconfigure | 3.96 | 4.04 | 1.02x | 8.57 | 52.9% |
| `ninja -n` no-op | 0.26 | 0.26 | 1.00x | 0.27 | 3.8% |

CMake-reported phase medians:

| measurement | oracle configuring (s) | oracle generating (s) | candidate configuring (s) | candidate generating (s) |
|---|---:|---:|---:|---:|
| fresh configure | 5.9 | 1.8 | 5.0 | 2.0 |
| no-change reconfigure | 2.0 | 1.8 | 2.0 | 2.0 |

Peak RSS medians:

| measurement | oracle peak RSS | candidate peak RSS | baseline candidate peak RSS |
|---|---:|---:|---:|
| fresh configure | 349.0 MiB | 365.0 MiB | 905.1 MiB |
| no-change reconfigure | 341.4 MiB | 339.8 MiB | 858.2 MiB |

Thus the original 0.4 s generation overhead is reduced to about 0.2 s, while
the original 556 MiB fresh-configure peak-RSS excess is reduced to about 16
MiB.  The complete fresh-configure wall time is now faster than the oracle,
and no-change reconfigure is within measurement noise of it.

Final three-run Kitware CMake self-configure medians from the same harness:

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| fresh configure | 19.93 | 14.83 | 0.74x | 84.8 MiB | 85.0 MiB |
| no-change reconfigure | 0.66 | 0.60 | 0.91x | 38.3 MiB | 40.6 MiB |
| `ninja -n` no-op | 0.02 | 0.01 | 0.50x | 9.1 MiB | 9.2 MiB |

Final loop-heavy script medians:

| script | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| `list-loop.cmake` | 0.82 | 0.89 | 1.09x | 13.3 MiB | 7.8 MiB |
| `regex-loop.cmake` | 0.20 | 0.17 | 0.85x | 12.7 MiB | 7.9 MiB |
| `string-loop.cmake` | 0.06 | 0.04 | 0.67x | 12.8 MiB | 8.0 MiB |

### Unix Makefiles generation on LLVM (2026-12-01)

A Unix Makefiles configure of LLVM 20.1.8 with
`-DCMAKE_BUILD_TYPE=Debug -DBUILD_SHARED_LIBS=ON
-DLLVM_ENABLE_PROJECTS=clang;lld;mlir;polly;clang-tools-extra` (46145 build-tree
files) spent 93.4 s generating, against the oracle's 9.2 s, in a single
sweep run at `0032df0`.  Phase timing found three quadratic paths:

- Each directory's `Makefile` built the support-directory path of every
  target in the project before discarding the other directories' targets
  (83 s).  Non-root directories now skip those targets first, as
  `WriteLocalMakefileTargets` only visits the local generator's targets.
- Progress marks were looked up by a linear search of a target list, including
  inside the transitive `CountProgressMarksInTarget` walk for every
  `Makefile2` rule.  The list now has a name index.
- `Makefile2` recomputed each dependee's relative support directory for every
  dependency edge.  It is now computed once per target.

Generated output is unchanged.  All 14797 `Makefile`, `Makefile2`,
`build.make`, `progress.make` and progress-mark files are byte-identical
before and after, and the projdiff, RunCMake and LLVM sweep comparisons are
unchanged.

Three-run medians afterwards, run sequentially on an otherwise idle host:

| measurement | oracle | candidate |
|---|---:|---:|
| fresh configure wall | 24.9 s | 28.2 s |
| CMake-reported configuring | 15.6 s | 13.5 s |
| CMake-reported generating | 8.6 s | 14.6 s |
| peak RSS | 645 MiB | 1119 MiB |

Generation remains about 1.7x the oracle, close to the Ninja generator's
ratio on the same configuration (7.2 s vs 4.9 s).  Most of the rest is in
per-target link rules, object rules and flag files, which share their
computation with Ninja.  Peak RSS is 1.7x the oracle for this configuration.

`Makefile2` is 64 MB for this configuration.  It was held in one string and
then copied again by `encoded_makefile_bytes`, which always cloned even when
encoding was a no-op.  `Makefile2` is now streamed to its generated file in
1 MiB chunks through `GeneratedFileStream`; the NMake UTF-8 BOM case keeps
the buffered write.  The encoder borrows unless it must change bytes, and
`compile_commands.json` (13.5 MB) is written in parts without an extra
copy.  Peak RSS drops from 1119 MiB to 972 MiB, and both files are
byte-identical.  The remainder is configure state (728 MiB RSS when
generation starts) and generation caches shared with Ninja, where the
same configuration peaks at 985 MiB against the oracle's 874 MiB.


### Generation hot spots found by stack sampling (2026-12-01)

`perf` is not available on the shared host (`perf_event_paranoid` 4), so the
same LLVM Unix Makefiles configuration was profiled by running the candidate
under gdb and sampling stacks with `SIGUSR1` every 150 ms during generation
(about 90 samples per run).  Four costs stood out; each change ports a memo
that upstream already has, or removes repeated work, without changing output:

- `CountProgressMarksInTarget` (14% of samples) walked each target's
  dependency closure with string-keyed sets and hash lookups for every
  `Makefile2` rule and directory.  The walk now runs over an index graph of
  in-build-system targets with mark counts and a stamped visited array.
  `Makefile2` writing fell from 1.84 s to 0.28 s.
- Every DAG-checker construction recomputed the link and compile closures
  behind `GetCustomTransitiveProperties`.  Evaluating each dependency's
  `INTERFACE_POSITION_INDEPENDENT_CODE` for the compatible-property check
  (19% of samples) made this quadratic in the link closure.  The closures are
  now memoized per target, configuration and interface, as upstream's
  `CustomTransitiveBuildPropertiesMap` / `CustomTransitiveInterfacePropertiesMap`,
  and dropped by `ClearSourcesCache`.
- The Makefile generator recomputed a target's per-language compile flags,
  defines and includes for every object rule (18312 computations for about
  1500 targets).  They are now memoized per target, configuration, language
  and architecture like `cmMakefileTargetGenerator`'s `FlagsByLanguage`,
  `DefinesByLanguage` and `IncludesByLanguage` (1639 computations).
- Implicit include directory filtering resolved real paths with an uncached
  `realpath` per directory and target (1.8 million `readlink` calls against
  the oracle's 0.35 million).  It now uses a memo like
  `cmGlobalGenerator::GetRealPath`; the `appendAllImplicitDirs` re-emission
  keeps upstream's uncached `cmSystemTools::GetRealPath`.

All 46144 files of the LLVM Unix Makefiles build tree are byte-identical
before and after once the build and staged-executable paths are normalized
(only `CMakeRuleHashes.txt`, which hashes the executable path, differs).
Gates, projdiff (562 + 562), the LLVM Ninja tree diff (619/0) and the
RunCMake lanes (6287/6287 Ninja, 5567/5567 Makefiles, Watcom 262/262, Swift
26/26 and 29/29) are unchanged.

Three-run medians, oracle and candidate alternating on an idle host:

| measurement | oracle | candidate |
|---|---:|---:|
| Unix Makefiles fresh configure wall | 23.5 s | 23.2 s |
| Unix Makefiles CMake-reported generating | 7.7 s | 9.4 s |
| Unix Makefiles peak RSS | 608 MiB | 1038 MiB |
| Ninja fresh configure wall | 16.3 s | 15.7 s |
| Ninja CMake-reported generating | 5.2 s | 6.4 s |
| Ninja peak RSS | 835 MiB | 1039 MiB |

Fresh-configure wall time is now at parity with the oracle for both
generators: configuring is faster, and generation is about 1.2x the oracle.
The remaining generation profile is flat.  Peak RSS remains higher.

### Interned directory snapshots and shared generation backtraces (2026-12-01)

`mallinfo2` checkpoints around generation (temporary instrumentation, not
committed) showed that most of the candidate's peak RSS on the LLVM
all-projects configure came from two tables:

- `Interp::dir_final_vars`, the final variable state recorded for every
  directory (`cmMakefile` definitions after configure), held a separate
  flattened copy of every binding: 2.1 million entries and 120 MB of string
  bytes across 1286 directories.  Snapshots now intern names and values
  (`src/dirvars.rs`), so every directory shares one copy of each string.
  The candidate's RSS at the start of generation fell from about 485 MiB to
  249 MiB.
- The generation backtrace table appended a fresh copy of the whole stack
  for every item that recorded one, never reusing an entry.  At the end of
  generation it held 281 MiB.  Equal stacks now share one entry, compared by
  each frame's `cmListFileBacktrace` identity as well as its content.  Copies
  of one upstream backtrace share their stack nodes in the same way.

The gate chain, projdiff (562 + 562), the LLVM Ninja tree diff (619/0) and
the RunCMake lanes (6287/6287 Ninja, 5567/5567 Makefiles, Watcom 262/262,
Swift 26/26 and 29/29) are unchanged.

Three-run medians, oracle and candidate alternating on an idle host:

| measurement | oracle | candidate |
|---|---:|---:|
| Unix Makefiles fresh configure wall | 23.1 s | 22.7 s |
| Unix Makefiles CMake-reported generating | 7.7 s | 9.2 s |
| Unix Makefiles peak RSS | 607 MiB | 523 MiB |
| Ninja fresh configure wall | 16.1 s | 15.6 s |
| Ninja CMake-reported generating | 5.2 s | 6.3 s |
| Ninja peak RSS | 835 MiB | 525 MiB |

Peak RSS fell from 1038 MiB to 523 MiB (Unix Makefiles) and from 1039 MiB
to 525 MiB (Ninja), and is now below the oracle's for both generators.
Generation remains about 1.2x the oracle.

### Per-directory target lists, partial ELF reads and output-converter tops (2026-12-01)

Stack sampling of LLVM all-projects generation (gdb with periodic
`SIGUSR1`, since `perf` is unavailable on the measurement host) found three
remaining hot spots:

- Several directory loops (the Ninja and Makefile target generation,
  `TargetDirectories.txt`, install scripts, autogen initialization and the
  linker-language check) rebuilt and filtered the whole ordered target list
  once per directory.  On LLVM that is about 1300 directories times every
  target.  Each generation context now groups the target order by directory
  once, like `cmLocalGenerator`'s own `GeneratorTargets` list.
- `elf_soname` read whole shared libraries into memory for every runtime
  ordering constraint.  It now reads only the ELF header, program headers,
  dynamic segment and the name itself, as `cmELF` does.
- `MaybeRelativeTo` recomputed the relative-path tops and their
  `TopRelation` by walking the directory's ancestors on every call.  They are
  now computed once per directory, as upstream does when it constructs a
  `cmOutputConverter`.  `is_subdirectory` also no longer allocates for paths
  that slash normalization leaves unchanged.

All 1471 Ninja files and 46145 Unix Makefiles files of the LLVM all-projects
trees are byte-identical to `180c499`'s once the staged-executable path is
normalized.  The exceptions are `CMakeConfigureLog.yaml`, which is written by
the configure step these changes do not touch (its difference was not
inspected), and `CMakeRuleHashes.txt`, which hashes the executable path.
Gates, projdiff (562 + 562), the LLVM Ninja tree diff (619/0) and the
RunCMake lanes (6287/6287 Ninja, 5567/5567 Makefiles, Watcom 262/262, Swift
26/26 and 29/29) are unchanged.

Three-run medians, oracle and candidate alternating on an idle host:

| measurement | oracle | candidate |
|---|---:|---:|
| Unix Makefiles fresh configure wall | 23.2 s | 21.5 s |
| Unix Makefiles CMake-reported generating | 7.7 s | 7.9 s |
| Unix Makefiles peak RSS | 607 MiB | 523 MiB |
| Ninja fresh configure wall | 16.2 s | 14.5 s |
| Ninja CMake-reported generating | 5.3 s | 5.1 s |
| Ninja peak RSS | 835 MiB | 526 MiB |

Ninja generation is now at parity with the oracle, and Unix Makefiles
generation is within about 3%.  Fresh-configure wall time and peak RSS are
below the oracle's for both generators.

### No-change reconfigure on LLVM (2026-12-01)

The same LLVM all-projects configuration as above, with `cmake .` run three
times in an existing build tree.  The candidate is `c2c4ae6`; medians:

| measurement | oracle | candidate |
|---|---:|---:|
| Ninja reconfigure wall | 9.6 s | 9.5 s |
| Ninja CMake-reported configuring / generating | 3.7 s / 5.3 s | 4.3 s / 5.1 s |
| Ninja peak RSS | 819 MiB | 524 MiB |
| Unix Makefiles reconfigure wall | 16.7 s | 16.7 s |
| Unix Makefiles CMake-reported configuring / generating | 8.4 s / 7.9 s | 8.0 s / 8.0 s |
| Unix Makefiles peak RSS | 592 MiB | 521 MiB |

The earlier 1.63x no-change reconfigure gap (LLVM + clang, Ninja) is closed.
The Ninja reconfigure's configure step was about 0.6 s slower.  Stack
sampling showed it was snapshotting directory variables: every
`add_subdirectory` flattened the paused parent's 1600 bindings, and every
new child got a creation snapshot that its own configure replaced.  A paused
directory is now queried through the live scope stack, which also follows
upstream: `get_directory_property(DIRECTORY <ancestor> DEFINITION ...)` sees
`PARENT_SCOPE` changes the child makes
(`basic/paused_parent_definitions`).  A child configured at once is no
longer snapshotted at creation.  The Ninja reconfigure's configure step is
now 3.7 s, the oracle's, and a fresh Ninja configure fell from 14.7 s to
14.0 s in a single paired run.  The LLVM trees are unchanged.
